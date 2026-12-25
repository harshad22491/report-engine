//! Lists that are really one list (a sheet per month, a file per month, a page break) become one region.
use crate::blocks;
use crate::cross::{self, heading, Cross, Ctx};
use crate::detect::{self, class, Class, Grid, Table};
use crate::text::{self, readings, When};
use crate::{formula, Book, Format};
use chrono::{Datelike, NaiveDate};
use model::{Cell, Field, Layout, Record, Region, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub(crate) mod spans;
mod ways;

/// One list on one sheet, straightened, with what the writer needs to find its cells again.
#[derive(Clone, Debug)]
pub(crate) struct Flat {
    pub book: usize,
    pub sheet: usize,
    /// Position among the lists of its sheet.
    pub nth: usize,
    pub table: Table,
    pub cross: Option<Cross>,
    /// Period from the sheet name; `None` when the name says nothing.
    pub period: Option<(Period, When)>,
    /// Sheet name without its period.
    pub rest: String,
    pub ctx: Ctx,
    /// A date or month that a title above the list gives.
    pub title: Option<When>,
    pub fields: Vec<Heading>,
    /// Raw cells, one per field.
    rows: Vec<Vec<Item>>,
    /// Entity and day of each row, for the writer.
    pub keys: Vec<(u32, Option<usize>)>,
    /// Fields filled from a line over a block of rows, and their values for each row.
    pub said: Vec<usize>,
    pub marks: BTreeMap<u32, Vec<Value>>,
    /// The same for a line that stands over the whole list.
    pub over: Vec<Value>,
    /// Dates of headings that were written wrong, in words.
    notes: Vec<String>,
    /// Columns whose value stands only on the first row it holds for.
    pub once: Vec<u32>,
}
#[derive(Clone, Debug, Default)]
pub(crate) struct Heading {
    pub name: String,
    pub c: u32,
    pub derived: bool,
    /// The day or the name of lists laid out in different ways: a column here, a heading there.
    pub role: bool,
}
#[derive(Clone, Debug, Default)]
struct Item {
    value: Value,
    at: Option<(u32, u32)>,
    formula: Option<String>,
    style: u32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Period {
    Day,
    Month,
    Week,
    Year,
}
pub(crate) struct Family {
    pub region: Region,
    /// Fields of the region that a line over each block fills.
    pub said: Vec<usize>,
    /// Lists it is made of, and for each of their fields the field of the region.
    pub parts: Vec<(Flat, Vec<usize>)>,
}

pub(crate) fn regions(books: &[Book]) -> Vec<Region> {
    families(books).into_iter().map(|f| f.region).collect()
}

fn stem(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |x| x.0)
}
/// The period each name stands for, judged by all names together.
/// `near`: a year the names can only be close to.
fn name_periods(names: &[String], near: Option<i32>) -> Vec<Option<(Period, When)>> {
    let kind = |w: &When| {
        Some(match (w.y, w.m, w.d, w.week) {
            (_, _, _, Some(_)) => Period::Week,
            (_, Some(_), Some(_), _) if w.span => Period::Week,
            (_, _, Some(_), _) => Period::Day,
            (_, Some(_), None, _) => Period::Month,
            (Some(_), None, None, _) => Period::Year,
            _ => return None,
        })
    };
    let all: Vec<Vec<(Period, When)>> = names
        .iter()
        .map(|n| {
            let far = |w: &When| w.y.zip(near).is_some_and(|(y, n)| (y - n).abs() > 3);
            let r: Vec<_> = readings(n)
                .into_iter()
                .filter_map(|w| Some((kind(&w)?, w)))
                .collect();
            let good: Vec<_> = r.iter().filter(|x| !far(&x.1)).cloned().collect();
            if good.is_empty() {
                r
            } else {
                good
            }
        })
        .collect();
    // how many different periods a reading gives over the names with the same other words
    let mut groups: HashMap<
        (Period, bool, bool, bool, String),
        Vec<(Option<i32>, Option<u32>, Option<u32>, Option<u32>)>,
    > = HashMap::new();
    let key = |p: &Period, w: &When| (*p, w.y.is_some(), w.m.is_some(), w.us, w.rest.clone());
    for r in &all {
        let mut seen = vec![];
        for (p, w) in r {
            let k = key(p, w);
            if seen.contains(&k) {
                continue;
            }
            let g = groups.entry(k.clone()).or_default();
            let v = (w.y, w.m, w.d, w.week);
            if !g.contains(&v) {
                g.push(v);
            }
            seen.push(k);
        }
    }
    let mut out: Vec<Option<(Period, When)>> = all
        .into_iter()
        .zip(names)
        .map(|(r, name)| {
            let mut best: Option<(usize, (Period, When))> = None;
            for (p, w) in r {
                let n = groups.get(&key(&p, &w)).map_or(0, |g| g.len());
                let bare_day = w.d.is_some() && w.m.is_none();
                let only_digits = !name.chars().any(|c| c.is_alphabetic());
                if (bare_day && n < 3 && !name.to_lowercase().contains("day"))
                    || (n < 2 && !w.rest.is_empty() && p == Period::Day && w.y.is_none())
                    || (p == Period::Year && n < 2 && !only_digits)
                {
                    continue;
                }
                // `03 March`, `04 April`: the number of the month, not a day
                let number = |b: &(usize, (Period, When))| {
                    n == b.0 && n > 1 && p == Period::Month && b.1 .1.m == b.1 .1.d
                };
                if best.as_ref().is_none_or(|b| n > b.0 || number(b)) {
                    best = Some((n, (p, w)));
                }
            }
            best.map(|b| b.1)
        })
        .collect();
    // half a month among whole ones, or halves of every month: sheets of a month all the same
    let part = |p: &(Period, When)| p.0 == Period::Week && p.1.days.is_some();
    let long = |w: &When| w.days.is_some_and(|(a, b)| b - a >= 12);
    let known: Vec<(Period, When)> = out.iter().flatten().cloned().collect();
    for x in out.iter_mut().flatten().filter(|x| part(x)) {
        let mut of = known.iter().filter(|k| k.1.rest == x.1.rest);
        let all_long = of.clone().filter(|k| part(k)).all(|k| long(&k.1));
        if all_long || of.any(|k| k.0 == Period::Month) {
            x.0 = Period::Month;
            x.1.d = None;
        }
    }
    out
}

/// `Losses 04`, `Losses 05`: sheets with the number of the month whose dates they hold.
fn numbered(book: &Book, periods: &mut [Option<(Period, When)>]) {
    let own = |s: &crate::Sheet| -> Option<(String, u32)> {
        let name = s.name.trim();
        let word = name.trim_end_matches(|c: char| c.is_ascii_digit());
        let m: u32 = name[word.len()..].parse().ok()?;
        let day = |x: &crate::Raw| match x.value.as_date() {
            None => match &x.value {
                Value::Text(t) => text::full_date(t, false).and_then(|v| v.as_date()),
                _ => None,
            },
            d => d,
        };
        // the first date of every row
        let d: Vec<NaiveDate> = s
            .rows
            .iter()
            .filter_map(|r| r.cells.iter().find_map(day))
            .collect();
        let good = d.iter().filter(|d| d.month() == m).count();
        let is = word.chars().any(|c| c.is_alphabetic()) && good >= 3 && good * 10 >= d.len() * 8;
        is.then(|| (text::norm(word), m))
    };
    let all: Vec<_> = book.sheets.iter().map(own).collect();
    let rest = |i: usize| all[i].as_ref().map(|x| x.0.clone());
    for i in 0..all.len() {
        if periods[i].is_some() {
            continue;
        }
        let same = (0..all.len()).filter(|j| rest(*j) == rest(i)).count();
        if let Some((word, m)) = all[i].as_ref().filter(|_| same > 1) {
            let when = When {
                m: Some(*m),
                rest: word.clone(),
                ..Default::default()
            };
            periods[i] = Some((Period::Month, when));
        }
    }
}
pub(crate) fn families(books: &[Book]) -> Vec<Family> {
    let book_names: Vec<String> = books.iter().map(|b| stem(&b.name).to_string()).collect();
    let book_periods = name_periods(&book_names, None);
    let mut flats: Vec<Flat> = vec![];
    for (bi, book) in books.iter().enumerate() {
        flats.extend(flatten(book, bi, book_periods[bi].as_ref().map(|x| &x.1)));
    }
    // a sheet without a figure so far does not say what its days hold; its neighbours do
    for i in 0..flats.len() {
        let bare = |f: &Flat| f.cross.as_ref().is_some_and(|c| c.measures == ["Value"]);
        if !bare(&flats[i])
            || flats[i]
                .rows
                .iter()
                .any(|r| r.last().is_some_and(|x| !x.value.is_blank()))
        {
            continue;
        }
        let text = flats.iter().any(|f| {
            f.rest == flats[i].rest && f.cross.as_ref().is_some_and(|c| c.measures == ["Status"])
        });
        if text {
            if let Some(c) = &mut flats[i].cross {
                c.measures = vec!["Status".into()];
            }
            if let Some(h) = flats[i].fields.iter_mut().rfind(|h| h.name == "Value") {
                h.name = "Status".into();
            }
        }
    }
    let kin = ways::kin(&mut flats);
    let mut house: Vec<Option<(usize, usize)>> = vec![None; flats.len()];
    for (bi, book) in books.iter().enumerate() {
        let of: Vec<usize> = (0..flats.len()).filter(|i| flats[*i].book == bi).collect();
        let own: Vec<Flat> = of.iter().map(|i| flats[*i].clone()).collect();
        for (i, h) in of.iter().zip(ways::houses(book, &own)) {
            house[*i] = h.map(|h| (bi, h));
        }
    }
    // files that differ only by their period hold the same lists
    let book_key: Vec<String> = (0..books.len())
        .map(|i| match &book_periods[i] {
            Some((p, w))
                if (0..books.len())
                    .filter(|j| {
                        book_periods[*j]
                            .as_ref()
                            .is_some_and(|(q, v)| q == p && v.rest == w.rest)
                    })
                    .count()
                    > 1 =>
            {
                format!("{p:?} {}", w.rest)
            }
            _ => format!("#{i}"),
        })
        .collect();
    let mut groups: Vec<(Vec<usize>, Vec<String>)> = vec![];
    // lists that go on under a remark: the remark is no title
    let mut plain: Vec<usize> = vec![];
    for (i, f) in flats.iter().enumerate() {
        let mine: Vec<String> = f
            .fields
            .iter()
            .filter(|h| !h.derived)
            .map(|h| h.name.clone())
            .collect();
        let mut best: Option<(f64, usize)> = None;
        for (k, (parts, names)) in groups.iter().enumerate() {
            let first = &flats[parts[0]];
            if kin[i].is_some() && kin[i] == kin[parts[0]] {
                best = Some((10.0, k));
                continue;
            }
            let last = &flats[parts[parts.len() - 1]];
            if (last.book, last.sheet) == (f.book, f.sheet) && ways::goes_on(last, f) {
                best = Some((9.5, k));
                plain.extend([parts[parts.len() - 1], i]);
                continue;
            }
            if house[i].is_some() && house[i] == house[parts[0]] {
                let own = |p: &&usize| (flats[**p].book, flats[**p].sheet) == (f.book, f.sheet);
                if !parts.iter().any(|p| own(&p)) && best.is_none() {
                    best = Some((8.0, k));
                }
                continue;
            }
            if book_key[first.book] != book_key[f.book]
                || first.cross.as_ref().map(|c| c.name) != f.cross.as_ref().map(|c| c.name)
            {
                continue;
            }
            let same_sheet = parts
                .iter()
                .any(|p| flats[*p].book == f.book && flats[*p].sheet == f.sheet);
            if same_sheet {
                if stacked(
                    &parts
                        .iter()
                        .map(|p| &flats[*p])
                        .filter(|p| p.book == f.book && p.sheet == f.sheet)
                        .collect::<Vec<_>>(),
                    f,
                    &flats,
                ) {
                    best = Some((9.0, k));
                }
                continue;
            }
            let other_file = first.book != f.book
                && first.rest == f.rest
                && (f.period.is_some() == first.period.is_some())
                && (f.period.is_some()
                    || text::norm(&books[first.book].sheets[first.sheet].name)
                        == text::norm(&books[f.book].sheets[f.sheet].name)
                    || books[f.book].sheets.len() == 1);
            let period = match (&first.period, &f.period) {
                (Some(a), Some(b)) => a.0 == b.0 && first.rest == f.rest,
                _ => false,
            };
            if !period && !other_file {
                continue;
            }
            let m = align(names, &mine);
            let mut hits = m.iter().flatten().count() as f64;
            if hits < names.len().min(mine.len()) as f64 * 0.7 {
                let all: Vec<&Flat> = parts.iter().map(|p| &flats[*p]).chain([f]).collect();
                hits += renamed(&all, &flats[parts[parts.len() - 1]], f).len() as f64;
            }
            let (few, many) = (
                names.len().min(mine.len()) as f64,
                names.len().max(mine.len()) as f64,
            );
            if hits < few * 0.7 || hits < many * 0.45 || hits < 1.0 {
                continue;
            }
            let near = if first.nth == f.nth { 0.05 } else { 0.0 };
            let s = hits / many + near;
            if best.is_none_or(|b| s > b.0) {
                best = Some((s, k));
            }
        }
        match best {
            Some((_, k)) => {
                let m = align(&groups[k].1, &mine);
                for (j, to) in m.iter().enumerate() {
                    if to.is_none() {
                        groups[k].1.push(mine[j].clone());
                    }
                }
                groups[k].0.push(i);
            }
            None => groups.push((vec![i], mine)),
        }
    }
    for i in plain {
        flats[i].table.titles.clear();
        flats[i].title = None;
    }
    let mut slots: Vec<Option<Flat>> = flats.into_iter().map(Some).collect();
    let mut out: Vec<Family> = vec![];
    for (parts, _) in groups {
        let parts: Vec<Flat> = parts.into_iter().filter_map(|i| slots[i].take()).collect();
        out.push(family(books, parts));
    }
    // stable names
    let mut seen: HashMap<String, usize> = HashMap::new();
    for f in &mut out {
        let n = seen.entry(f.region.id.clone()).or_default();
        *n += 1;
        f.region.id = format!("{} / {n}", f.region.id);
    }
    out
}

/// Whether a list goes on another one of the same sheet.
fn stacked(parts: &[&Flat], f: &Flat, all: &[Flat]) -> bool {
    let first = parts[0];
    let names = |f: &Flat| {
        f.fields
            .iter()
            .filter(|h| !h.derived)
            .map(|h| text::norm(&h.name))
            .collect::<Vec<_>>()
    };
    if names(first) != names(f) || names(f).len() < 2 {
        return false;
    }
    let left = |f: &Flat| f.table.cols.first().map_or(0, |c| c.c);
    let under = left(first) == left(f);
    let on_sheet: Vec<&Flat> = all
        .iter()
        .filter(|o| o.book == f.book && o.sheet == f.sheet && names(o) == names(f))
        .collect();
    let dated = parts.iter().all(|p| p.title.is_some() == f.title.is_some()) && f.title.is_some();
    let no_titles = |f: &Flat| f.table.titles.is_empty();
    let says = |f: &Flat| f.table.titles.first().cloned().unwrap_or_default();
    if under {
        return dated
            || no_titles(f)
            || says(f) == says(first)
            || on_sheet.len() >= 3
            || blocks::sort_of(&says(f)).is_some_and(|x| Some(x) == blocks::sort_of(&says(first)));
    }
    // side by side: only when it is plainly the next column of the same page
    let same_rows = first.table.head == f.table.head;
    let goes_on = || {
        let last = parts
            .last()
            .and_then(|p| p.rows.last())
            .and_then(|r| r[0].value.as_f64());
        let next = f.rows.first().and_then(|r| r[0].value.as_f64());
        matches!((last, next), (Some(a), Some(b)) if b == a + 1.0 && a > 1.0)
    };
    dated && on_sheet.len() >= 3
        || same_rows && goes_on()
        || on_sheet.len() >= 3
            && !no_titles(f)
            && !no_titles(first)
            && on_sheet.iter().all(|o| !no_titles(o))
}

/// Headings that changed their words but not their place nor the kind of their values, and never stand
/// side by side: (field of `new`, field of `old`). `all` holds every list both can come from.
fn renamed(all: &[&Flat], old: &Flat, new: &Flat) -> Vec<(usize, usize)> {
    let names = |f: &Flat| f.fields.iter().map(|h| h.name.clone()).collect::<Vec<_>>();
    let (a, b) = (names(old), names(new));
    let to = align(&a, &b);
    let place = |f: &Flat, n: &str| {
        f.fields
            .iter()
            .position(|h| !h.derived && text::norm(&h.name) == text::norm(n))
    };
    let column = |n: &str| -> Vec<&Item> {
        all.iter()
            .filter_map(|f| Some((f, place(f, n)?)))
            .flat_map(|(f, k)| f.rows.iter().map(move |r| &r[k]))
            .filter(|x| !x.value.is_blank())
            .collect()
    };
    let both = |x: &str, y: &str| {
        all.iter()
            .any(|f| place(f, x).is_some() && place(f, y).is_some())
    };
    let start = |s: &str| {
        text::norm(s.rsplit(" / ").next().unwrap_or(s))
            .chars()
            .next()
    };
    let free = |i: usize| i < b.len() && to[i].is_none() && !new.fields[i].derived;
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        if !free(i) {
            i += 1;
            continue;
        }
        let n = (i..).take_while(|k| free(*k)).count();
        let before = if i == 0 {
            Some(0)
        } else {
            to[i - 1].map(|k| k + 1)
        };
        let after = if i + n == b.len() {
            Some(a.len())
        } else {
            to[i + n]
        };
        let own = i;
        i += n;
        let (Some(j), Some(k)) = (before, after) else {
            continue;
        };
        if j + n != k {
            continue;
        }
        let pairs: Vec<(usize, usize)> = (0..n).map(|d| (own + d, j + d)).collect();
        // several at once: `SMALL MEDIUM LARGE` to `S M L`
        let like = |p: &&(usize, usize)| start(&b[p.0]) == start(&a[p.1]);
        let kinds = |i: usize, j: usize| same_kind(&column(&a[j]), &column(&b[i]));
        // or their values say which is which
        let plain = || {
            let of = |p: &(usize, usize)| {
                (own..own + n).all(|i| i == p.0 && kinds(i, p.1) || i != p.0 && !kinds(i, p.1))
            };
            pairs.iter().all(of)
        };
        if n > 1 && pairs.iter().filter(like).count() * 2 < n && !plain() {
            continue;
        }
        let good = |(i, j): &(usize, usize)| {
            !old.fields[*j].derived
                && !to.contains(&Some(*j))
                && !opposite(&a[*j], &b[*i])
                && !both(&a[*j], &b[*i])
                && kinds(*i, *j)
        };
        out.extend(pairs.into_iter().filter(good));
    }
    out
}
/// `DEBIT` and `CREDIT` hold the same kind of values and are still not one column.
fn opposite(a: &str, b: &str) -> bool {
    const PAIRS: [(&str, &str); 14] = [
        ("in", "out"),
        ("debit", "credit"),
        ("dr", "cr"),
        ("rec", "issu"),
        ("inward", "outward"),
        ("open", "clos"),
        ("gross", "net"),
        ("min", "max"),
        ("cgst", "sgst"),
        ("purchase", "sale"),
        ("plan", "actual"),
        ("from", "to"),
        ("start", "end"),
        ("ok", "reject"),
    ];
    let has = |s: &str, w: &str| {
        s.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .any(|x| x == w || w.len() > 2 && x.starts_with(w))
    };
    PAIRS
        .iter()
        .any(|(x, y)| has(a, x) && has(b, y) || has(a, y) && has(b, x))
}
/// Whether two columns could be one: numbers of the same size, dates, or words that agree.
fn same_kind(a: &[&Item], b: &[&Item]) -> bool {
    if a.len().min(b.len()) < 3 {
        return false;
    }
    let forms = |v: &[&Item]| {
        let f: Vec<String> = v
            .iter()
            .filter_map(|x| Some(formula::relative(x.formula.as_ref()?, x.at?.0, x.at?.1)))
            .collect();
        (f.len() * 2 > v.len(), f)
    };
    let ((fa, a_forms), (fb, b_forms)) = (forms(a), forms(b));
    if fa || fb {
        return fa && fb && a_forms.iter().any(|f| b_forms.contains(f));
    }
    // number, date, code (digits in it), words
    let kind = |x: &Item| match &x.value {
        Value::Text(t) if text::number(t).is_some() && !text::zero_code(t) => 0,
        Value::Int(_) | Value::Num(_) => 0,
        v if class(v) == Class::Date => 1,
        Value::Text(t) if t.chars().any(|c| c.is_ascii_digit()) => 2,
        _ => 3,
    };
    let most = |v: &[&Item]| {
        let mut n = [0usize; 4];
        for x in v {
            n[kind(x)] += 1;
        }
        (0..4).find(|k| n[*k] * 5 >= v.len() * 4)
    };
    let text_of = |v: &[&Item]| {
        let mut t: Vec<String> = v
            .iter()
            .filter(|x| class(&x.value) == Class::Text)
            .map(|x| text::norm(&cross::show(&x.value)))
            .collect();
        t.sort();
        t.dedup();
        t
    };
    let (ka, kb) = (most(a), most(b));
    let (x, y) = (text_of(a), text_of(b));
    let both = x.iter().filter(|v| y.binary_search(v).is_ok()).count();
    let few = x.len().min(y.len());
    if few >= 3 && both * 10 >= few * 4 {
        return true;
    }
    // even one name in both says something when the lists are long
    let shared = x.iter().any(|v| v.len() >= 4 && y.binary_search(v).is_ok());
    match (ka, kb) {
        (Some(0), Some(0)) => {
            let nums = |v: &[&Item]| {
                let mut n: Vec<f64> = v
                    .iter()
                    .filter_map(|x| match &x.value {
                        Value::Text(t) => text::number(t).map(|n| n.0),
                        v => v.as_f64(),
                    })
                    .map(f64::abs)
                    .collect();
                n.sort_by(f64::total_cmp);
                let whole = n.iter().filter(|x| x.fract() == 0.0).count() as f64 / n.len() as f64;
                (whole, n[n.len() / 2])
            };
            let ((wa, ma), (wb, mb)) = (nums(a), nums(b));
            let far = ma.max(mb) > ma.min(mb) * 10.0 && ma.max(mb) > 5.0;
            (wa - wb).abs() < 0.5 && !far
        }
        (Some(1), Some(1)) => true,
        (Some(2), Some(2)) => {
            let shapes = |v: &[String]| {
                let mut s: Vec<String> = v.iter().map(|t| shape(t)).collect();
                s.sort();
                s.dedup();
                s
            };
            let (p, q) = (shapes(&x), shapes(&y));
            let hits = p.iter().filter(|s| q.contains(s)).count();
            hits * 2 >= p.len().min(q.len())
        }
        // words: names that hardly ever come twice share none, and that is no sign against them
        (Some(3), Some(3)) => {
            let loose = |t: &[String], v: &[&Item]| t.len() * 5 >= v.len() * 3 && t.len() >= 5;
            let long = |t: &[String]| t.iter().map(|x| x.len()).sum::<usize>() / t.len().max(1);
            let (l, m) = (long(&x), long(&y));
            (shared && few >= 5 || loose(&x, a) && loose(&y, b)) && l.max(m) <= l.min(m) * 2
        }
        _ => false,
    }
}
/// `CH-400` as `A9`.
fn shape(t: &str) -> String {
    let mut s = String::new();
    for c in t.chars() {
        let k = if c.is_ascii_digit() {
            '9'
        } else if c.is_alphabetic() {
            'A'
        } else {
            continue;
        };
        if !s.ends_with(k) {
            s.push(k);
        }
    }
    s
}

/// For each heading of `new` the same heading in `old`.
pub(crate) fn align(old: &[String], new: &[String]) -> Vec<Option<usize>> {
    let mut to: Vec<Option<usize>> = vec![None; new.len()];
    let mut taken = vec![false; old.len()];
    for (i, n) in new.iter().enumerate() {
        if let Some(j) =
            (0..old.len()).find(|j| !taken[*j] && text::norm(&old[*j]) == text::norm(n))
        {
            to[i] = Some(j);
            taken[j] = true;
        }
    }
    let mut pairs: Vec<(f64, usize, usize)> = vec![];
    for i in 0..new.len() {
        for j in 0..old.len() {
            if to[i].is_none() && !taken[j] {
                let s = text::alike(&old[j], &new[i]);
                // the same place in the row counts too
                let near = (i > 0 && to[i - 1].is_some_and(|p| p + 1 == j))
                    || (i + 1 < new.len() && to[i + 1].is_some_and(|p| p == j + 1))
                    || i == j;
                if s >= if near { 0.62 } else { 0.8 } {
                    pairs.push((s + if near { 0.1 } else { 0.0 }, i, j));
                }
            }
        }
    }
    pairs.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (_, i, j) in pairs {
        if to[i].is_none() && !taken[j] {
            to[i] = Some(j);
            taken[j] = true;
        }
    }
    // a group name that came or went over the same last word
    let leaf = |s: &str| text::norm(s.rsplit(" / ").next().unwrap_or(s));
    for i in 0..new.len() {
        if to[i].is_some() {
            continue;
        }
        let l = leaf(&new[i]);
        let fits: Vec<usize> = (0..old.len())
            .filter(|j| !taken[*j] && leaf(&old[*j]) == l)
            .collect();
        let twins = (0..new.len())
            .filter(|k| to[*k].is_none() && leaf(&new[*k]) == l)
            .count();
        if let ([j], 1) = (fits.as_slice(), twins) {
            let one_level = !new[i].contains(" / ") || !old[*j].contains(" / ");
            if one_level || new.len() == old.len() && *j == i {
                to[i] = Some(*j);
                taken[*j] = true;
            }
        }
    }
    to
}

fn title_when(t: &Table) -> Option<When> {
    for s in &t.titles {
        let r = readings(s);
        if let Some(w) = r.iter().find(|w| w.full().is_some() && !w.span) {
            return Some(w.clone());
        }
        if let Some(w) = r.iter().find(|w| {
            w.m.is_some()
                && (w.y.is_some()
                    || w.rest
                        .split(' ')
                        .any(|x| matches!(x, "month" | "of" | "for"))
                    || w.rest.is_empty())
                && !w.us
        }) {
            return Some(w.clone());
        }
    }
    None
}

fn flatten(book: &Book, bi: usize, book_when: Option<&When>) -> Vec<Flat> {
    let names: Vec<String> = book.sheets.iter().map(|s| s.name.clone()).collect();
    // months seen in the dates of the workbook
    let mut seen: BTreeMap<(i32, u32), usize> = BTreeMap::new();
    for s in &book.sheets {
        for x in s.rows.iter().flat_map(|r| &r.cells) {
            if let Some(d) = x
                .value
                .as_date()
                .filter(|d| (1990..2100).contains(&d.year()))
            {
                *seen.entry((d.year(), d.month())).or_default() += 1;
            }
        }
    }
    if seen.values().sum::<usize>() < 40 {
        for s in &book.sheets {
            for x in s.rows.iter().flat_map(|r| &r.cells).take(20_000) {
                if let Value::Text(t) = &x.value {
                    if let Some(d) = text::full_date(t, false).and_then(|v| v.as_date()) {
                        *seen.entry((d.year(), d.month())).or_default() += 1;
                    }
                }
            }
        }
    }
    let name_year = readings(stem(&book.name)).iter().find_map(|w| w.y);
    let fy = text::book_year(&book.name);
    let guess = |m: Option<u32>| -> Option<i32> {
        if let Some(m) = m {
            if let Some(((y, _), _)) = seen
                .iter()
                .filter(|(k, _)| k.1 == m)
                .max_by_key(|(_, n)| **n)
            {
                return Some(*y);
            }
            // the year that puts the month nearest to the other dates
            if let Some(((y, k), _)) = seen.iter().max_by_key(|(_, n)| **n) {
                let at = |y: i32| y * 12 + m as i32;
                let to = y * 12 + *k as i32;
                return [y - 1, *y, y + 1]
                    .into_iter()
                    .min_by_key(|y| (at(*y) - to).abs());
            }
        }
        seen.iter().max_by_key(|(_, n)| **n).map(|(k, _)| k.0)
    };
    let usual = seen.iter().max_by_key(|(_, n)| **n).map(|(k, _)| k.0);
    let near = name_year.or(fy).or(usual).or(book.saved);
    let periods = name_periods(&names, near);
    let mut periods = periods;
    numbered(book, &mut periods);
    // sheets run from December into January
    let mut turn = 0;
    let mut before = 0;
    let turns: Vec<i32> = periods
        .iter()
        .map(|p| {
            if let Some(m) = p.as_ref().and_then(|p| p.1.m) {
                if before >= 11 && m <= 2 {
                    turn += 1;
                }
                before = m;
            }
            turn
        })
        .collect();
    let mut out = vec![];
    for (si, sheet) in book.sheets.iter().enumerate() {
        let g = Grid::new(book, sheet);
        for (nth, table) in detect::tables(&g).into_iter().enumerate() {
            let title = title_when(&table);
            let mut ctx = Ctx {
                book_year: fy,
                ..Default::default()
            };
            let from = periods[si].as_ref().map(|p| &p.1);
            for w in [from, title.as_ref(), book_when].into_iter().flatten() {
                // a wider period only fills what a nearer one left open
                if ctx.m.is_none() {
                    ctx.m = w.m;
                    ctx.d = ctx.d.or(w.d);
                    ctx.span |= w.span;
                } else if w.m.is_some() && w.m != ctx.m {
                    continue;
                }
                ctx.week = ctx.week.or(w.week);
                ctx.y = ctx.y.or(w.y);
            }
            if ctx.y.is_none() && fy.is_none() {
                ctx.y = title
                    .as_ref()
                    .and_then(|t| t.y)
                    .or(name_year.map(|y| y + turns[si]))
                    .or_else(|| guess(ctx.m))
                    .or(book.saved);
            }
            let cross = cross::find(&g, &table, &ctx);
            if table.cols.is_empty()
                || (cross.is_none() && table.body.is_empty() && table.cols.len() < 3)
            {
                continue;
            }
            let mut f = Flat {
                book: bi,
                sheet: si,
                nth,
                table,
                cross,
                period: periods[si].clone(),
                rest: periods[si]
                    .as_ref()
                    .map_or(String::new(), |p| p.1.rest.clone()),
                ctx,
                title,
                fields: vec![],
                rows: vec![],
                keys: vec![],
                said: vec![],
                marks: BTreeMap::new(),
                over: vec![],
                notes: vec![],
                once: vec![],
            };
            if let Some(c) = &mut f.cross {
                f.notes = std::mem::take(&mut c.notes);
            }
            out.push(f);
        }
    }
    // one block on a sheet whose sisters are cut into blocks
    let cut: Vec<(String, usize)> = out
        .iter()
        .filter(|f| f.table.body.iter().any(|l| l.section.is_some()))
        .map(|f| (f.rest.clone(), f.table.cols.len()))
        .collect();
    for f in out.iter_mut().filter(|f| f.period.is_some()) {
        let new = f.table.body.iter().all(|l| l.section.is_none());
        if new && cut.contains(&(f.rest.clone(), f.table.cols.len())) {
            let lone = f.table.lone.clone();
            for l in &mut f.table.body {
                l.section = lone.clone();
            }
        }
    }
    sisters(book, &mut out);
    // one name's block apart from the others
    let names: Vec<cross::Names> = out
        .iter()
        .filter_map(|f| cross::Names::of(&f.table, f.cross.as_ref()?))
        .collect();
    for f in out.iter_mut().filter(|f| f.cross.is_none()) {
        f.cross = names.iter().find_map(|n| cross::alone(&f.table, n));
    }
    for f in &mut out {
        let g = Grid::new(book, &book.sheets[f.sheet]);
        straighten(&g, f);
    }
    // a sheet with a few rows follows its sisters
    let known: BTreeSet<String> = out
        .iter()
        .flat_map(|f| {
            let name = |c: &u32| f.fields.iter().find(|h| h.c == *c && !h.derived);
            f.once.iter().filter_map(name).map(|h| text::norm(&h.name))
        })
        .collect();
    for f in out.iter_mut().filter(|f| f.cross.is_none()) {
        let of: Vec<usize> = (0..f.table.cols.len().min(3))
            .filter(|j| !f.once.contains(&f.table.cols[*j].c))
            .filter(|j| known.contains(&text::norm(&f.fields[*j].name)))
            .collect();
        if !of.is_empty() && !f.rows.is_empty() {
            let more = fill_down(&f.table, &mut f.rows, &of);
            f.once.extend(more);
        }
    }
    out
}

/// Days over a sheet that belong to another month or year than the sheet: a copy whose dates were
/// left as they were, or a wrong year. They are read as the sheet's own name and its sisters say.
fn sisters(book: &Book, flats: &mut [Flat]) {
    let days = |f: &Flat| -> Vec<NaiveDate> {
        f.cross
            .iter()
            .filter(|c| !c.months && c.name == "Date")
            .flat_map(|c| c.days.iter().filter_map(|b| b.key.as_date()))
            .collect()
    };
    let is_month = |f: &Flat| f.period.as_ref().is_some_and(|p| p.0 == Period::Month);
    let own = |f: &Flat| f.ctx.m.and_then(|m| Some((f.ctx.year_of(m)?, m)));
    let index = |(y, m): (i32, u32)| y * 12 + m as i32;
    let all: Vec<(String, Option<(i32, u32)>, Vec<NaiveDate>)> = flats
        .iter()
        .map(|f| (f.rest.clone(), own(f).filter(|_| is_month(f)), days(f)))
        .collect();
    for i in 0..flats.len() {
        let (f, d) = (&flats[i], &all[i].2);
        let Some(mut me) = all[i].1.filter(|_| d.len() >= 3) else {
            continue;
        };
        let sure = [f.period.as_ref().map(|p| &p.1), f.title.as_ref()]
            .into_iter()
            .flatten()
            .any(|w| w.y.is_some())
            || f.ctx.book_year.is_some();
        if !sure {
            // the year that puts the sheet among its sisters
            let to: Vec<i32> = (0..all.len())
                .filter(|j| all[*j].0 == all[i].0 && flats[*j].sheet != f.sheet)
                .filter_map(|j| all[j].1.map(index))
                .collect();
            let far = |y: i32| to.iter().map(|t| (index((y, me.1)) - t).abs()).min();
            let best = [me.0 - 1, me.0 + 1]
                .into_iter()
                .filter(|y| far(*y).is_some_and(|n| n <= 2))
                .min_by_key(|y| far(*y));
            if let (Some(y), Some(7..)) = (best, far(me.0)) {
                me.0 = y;
            }
        }
        let first = d[0];
        // one month, or a run that spills over its end: 1 April and 30 days more
        let one = d.iter().all(|x| (0..31).contains(&(*x - first).num_days()));
        if !one || first.day() != 1 || (first.year(), first.month()) == me {
            continue;
        }
        let copied = all.iter().enumerate().any(|(j, o)| {
            flats[j].sheet != f.sheet
                && o.1 == Some((first.year(), first.month()))
                && o.2.contains(&first)
        });
        // the sisters keep to their own months, so this one should
        let agree = all.iter().enumerate().any(|(j, o)| {
            flats[j].sheet != f.sheet
                && o.0 == all[i].0
                && o.1
                    .zip(o.2.first())
                    .is_some_and(|(k, x)| (x.year(), x.month()) == k && x.day() == 1)
        });
        let titled = f.title.as_ref().is_some_and(|t| t.m == Some(me.1));
        if first.month() != me.1 && !copied && !titled && !agree {
            continue;
        }
        let g = Grid::new(book, &book.sheets[f.sheet]);
        let empty = |b: &cross::Block| {
            b.cols.iter().flatten().all(|c| {
                f.table
                    .body
                    .iter()
                    .all(|l| g.class_at(l.r, f.table.cols[*c].c) == Class::Blank)
            })
        };
        let Some(c) = &f.cross else { continue };
        let mut new = c.days.clone();
        let mut good = true;
        new.retain_mut(|b| {
            let to = b.key.as_date().and_then(|x| {
                let nth = (x - first).num_days() as u32;
                NaiveDate::from_ymd_opt(me.0, me.1, nth + 1)
            });
            match to {
                Some(x) => {
                    b.was = b.was.or(b.key.as_date());
                    b.key = Value::Date(x);
                }
                None => good &= empty(b),
            }
            to.is_some()
        });
        if !good {
            continue;
        }
        let words = |y: i32, m: u32| format!("{m:02}/{y}");
        let note = format!(
            "{}: the days over the list say {}; read as {}, as the sheet and its neighbours say.",
            book.sheets[f.sheet].name,
            words(first.year(), first.month()),
            words(me.0, me.1)
        );
        let f = &mut flats[i];
        f.notes.push(note);
        if f.ctx.y.is_some() {
            f.ctx.y = Some(me.0);
        }
        if let Some(c) = &mut f.cross {
            c.days = new;
        }
    }
}

fn item(g: &Grid, r: u32, c: u32) -> Item {
    // cells merged down a list belong to every row they span
    match g.at(r, c) {
        Some((x, own)) => {
            let own_c = if own == r {
                c
            } else {
                g.area(r, c).map_or(c, |m| m[1])
            };
            let formula = x
                .formula
                .as_ref()
                .filter(|_| own == r)
                .map(|f| f.to_string());
            Item {
                value: x.value.clone(),
                at: Some((own, own_c)),
                formula,
                style: x.style,
            }
        }
        None => match g.sheet.get(r, c) {
            Some(x) => Item {
                value: Value::Null,
                at: Some((r, c)),
                formula: x.formula.as_ref().map(|f| f.to_string()),
                style: x.style,
            },
            None => Item {
                at: Some((r, c)),
                ..Default::default()
            },
        },
    }
}

fn straighten(g: &Grid, f: &mut Flat) {
    let t = &f.table;
    let name = |c: &detect::Col| {
        let h = heading(c);
        if h.is_empty() {
            format!("Column {}", formula::letters(c.c))
        } else {
            h
        }
    };
    let sections = t.body.iter().any(|l| l.section.is_some());
    let mut fields: Vec<Heading> = vec![];
    let mut rows = vec![];
    let mut keys = vec![];
    match &f.cross {
        None => {
            fields.extend(t.cols.iter().map(|c| Heading {
                name: name(c),
                c: c.c,
                derived: false,
                role: false,
            }));
            for l in &t.body {
                rows.push(t.cols.iter().map(|c| item(g, l.r, c.c)).collect::<Vec<_>>());
                keys.push((l.r, None));
            }
            f.once = fill_down(t, &mut rows, &[]);
        }
        Some(x) => {
            fields.extend(x.entity.iter().map(|i| Heading {
                name: name(&t.cols[*i]),
                c: t.cols[*i].c,
                derived: false,
                role: false,
            }));
            let first = x
                .days
                .iter()
                .flat_map(|b| b.cols.iter().flatten())
                .min()
                .map_or(0, |i| t.cols[*i].c);
            fields.push(Heading {
                name: x.name.into(),
                c: first,
                derived: true,
                role: false,
            });
            for (j, m) in x.measures.iter().enumerate() {
                let c = x
                    .days
                    .iter()
                    .find_map(|b| b.cols[j])
                    .map_or(first, |i| t.cols[i].c);
                fields.push(Heading {
                    name: m.clone(),
                    c,
                    derived: false,
                    role: false,
                });
            }
            for l in &t.body {
                let entity: Vec<Item> = x
                    .entity
                    .iter()
                    .map(|i| item(g, l.r, t.cols[*i].c))
                    .collect();
                for (di, b) in x.days.iter().enumerate() {
                    let cells: Vec<Item> = b
                        .cols
                        .iter()
                        .map(|c| c.map_or(Item::default(), |i| item(g, l.r, t.cols[i].c)))
                        .collect();
                    // nothing entered: blank, or only formulas that give nothing
                    if cells.iter().all(|i| {
                        i.value.is_blank() || (i.formula.is_some() && i.value.as_f64() == Some(0.0))
                    }) {
                        continue;
                    }
                    let mut row = entity.clone();
                    row.push(Item {
                        value: b.key.clone(),
                        ..Default::default()
                    });
                    row.extend(cells);
                    rows.push(row);
                    keys.push((l.r, Some(di)));
                }
            }
        }
    }
    if sections {
        let mut lines: Vec<Option<Value>> = vec![];
        let mut of: Vec<usize> = vec![];
        for (i, l) in t.body.iter().enumerate() {
            if i == 0 || l.section != t.body[i - 1].section {
                lines.push(l.section.clone());
            }
            of.push(lines.len() - 1);
        }
        let ctx = vec![&f.ctx; lines.len()];
        let at = vec![g.sheet.name.clone(); lines.len()];
        let said = blocks::read(&lines, &ctx, &vec![0; lines.len()], &at);
        for (l, k) in t.body.iter().zip(&of) {
            f.marks.insert(l.r, said.values[*k].clone());
        }
        for (j, name) in said.names.iter().enumerate() {
            f.said.push(fields.len());
            fields.push(Heading {
                name: name.clone(),
                c: 0,
                derived: true,
                role: false,
            });
            for (row, k) in rows.iter_mut().zip(&keys) {
                row.push(Item {
                    value: f.marks[&k.0][j].clone(),
                    ..Default::default()
                });
            }
        }
        f.notes.extend(said.notes);
    }
    // two columns under one name
    for i in 1..fields.len() {
        let n = (0..i)
            .filter(|j| text::norm(&fields[*j].name) == text::norm(&fields[i].name))
            .count();
        if n > 0 {
            fields[i].name = format!("{} ({})", fields[i].name, n + 1);
        }
    }
    f.fields = fields;
    f.rows = rows;
    f.keys = keys;
}
/// A date written only on the first line of its group holds for the lines below it.
fn fill_down(t: &Table, rows: &mut [Vec<Item>], known: &[usize]) -> Vec<u32> {
    let mut out = vec![];
    if rows.len() < 4 && known.is_empty() {
        return out;
    }
    for j in 0..t.cols.len().min(3) {
        let is_date = |i: &Item| class(&i.value) == Class::Date;
        let full = rows.iter().filter(|r| !r[j].value.is_blank()).count();
        let dates: Vec<NaiveDate> = rows
            .iter()
            .filter(|r| is_date(&r[j]))
            .filter_map(|r| day_of(&r[j].value))
            .collect();
        // some write the day again now and then, or have a sheet with a few rows only
        let again = dates.windows(2).filter(|w| w[1] == w[0]).count();
        let free = rows.len() - full;
        let sure = full * 10 <= rows.len() * 7 && dates.len() >= 2 && again * 4 <= dates.len()
            || again == 0 && free >= 3 && free * 10 >= rows.len();
        if full != dates.len()
            || full == rows.len()
            || !(sure || known.contains(&j))
            || !is_date(&rows[0][j])
            || !dates.windows(2).all(|w| w[1] >= w[0])
        {
            continue;
        }
        let mut now = rows[0][j].clone();
        for r in rows.iter_mut() {
            if r[j].value.is_blank() {
                r[j] = now.clone();
            } else {
                now = r[j].clone();
            }
        }
        out.push(t.cols[j].c);
    }
    out
}
fn day_of(v: &Value) -> Option<NaiveDate> {
    match v {
        Value::Text(t) => text::full_date(t, false).and_then(|v| v.as_date()),
        v => v.as_date(),
    }
}

/// Puts lists together and gives every column one type.
fn family(books: &[Book], mut parts: Vec<Flat>) -> Family {
    let many_books = parts.iter().any(|p| p.book != parts[0].book);
    let last = parts.len() - 1;
    let book = &books[parts[last].book];
    let same_sheet = parts
        .iter()
        .all(|p| p.sheet == parts[0].sheet && p.book == parts[0].book);
    let on: Vec<&str> = book.sheets.iter().map(|s| s.name.as_str()).collect();
    add_period(&mut parts, many_books, &on);

    // fields in the order of the first list, later ones slipped in behind their neighbour
    let mut names: Vec<String> = parts[0].fields.iter().map(|h| h.name.clone()).collect();
    let mut from: Vec<Heading> = parts[0].fields.clone();
    let mut maps: Vec<Vec<usize>> = vec![(0..names.len()).collect()];
    // headings that took the place of another one, and the field they belong to
    let mut other: Vec<(String, usize)> = vec![];
    let all: Vec<&Flat> = parts.iter().collect();
    for (n, p) in parts.iter().enumerate().skip(1) {
        let changed = renamed(&all, &parts[n - 1], p);
        let new: Vec<String> = p.fields.iter().map(|h| h.name.clone()).collect();
        let to = align(&names, &new);
        let mut map: Vec<usize> = vec![];
        for (i, t) in to.iter().enumerate() {
            let known = other
                .iter()
                .find(|x| x.0 == text::norm(&new[i]) && !p.fields[i].derived)
                .map(|x| x.1);
            let old = changed
                .iter()
                .find(|x| x.0 == i)
                .and_then(|x| maps[n - 1].get(x.1).copied())
                .or(known)
                .filter(|k| !to.contains(&Some(*k)) && !map.contains(k));
            if let (None, Some(k)) = (t, old) {
                other.push((text::norm(&new[i]), k));
            }
            let k = match t.or(old).as_ref() {
                Some(k)
                    if from[*k].derived == p.fields[i].derived
                        || from[*k].role && p.fields[i].role =>
                {
                    *k
                }
                _ => {
                    names.push(new[i].clone());
                    from.push(p.fields[i].clone());
                    names.len() - 1
                }
            };
            map.push(k);
        }
        maps.push(map);
    }
    // a column that came later stands behind the column it follows in its own list
    let w = names.len();
    let mut order: Vec<usize> = (0..parts[0].fields.len()).collect();
    let mut joined: Vec<usize> = other.iter().map(|o| o.1).collect();
    for (p, m) in parts.iter().zip(&maps).skip(1) {
        for (i, k) in m.iter().enumerate() {
            if !order.contains(k) {
                let after = if p.fields[i].derived {
                    None
                } else {
                    m[..i]
                        .iter()
                        .rev()
                        .find_map(|b| order.iter().position(|o| o == b))
                };
                match after {
                    Some(at) => order.insert(at + 1, *k),
                    None if i == 0 => order.insert(0, *k),
                    None => order.push(*k),
                }
            }
        }
    }
    let mut back = vec![0; w];
    for (new, old) in order.iter().enumerate() {
        back[*old] = new;
    }
    for m in maps.iter_mut().chain([&mut joined]) {
        for k in m.iter_mut() {
            *k = back[*k];
        }
    }
    let when = |i: &usize| {
        let c = &parts[*i].ctx;
        let y = c.m.and_then(|m| c.year_of(m)).or(c.y);
        (y, c.m, c.d.or(c.week), *i)
    };
    let latest = (0..parts.len()).max_by_key(when).unwrap_or(0);
    // the way most lists write a heading
    let mut said: Vec<Vec<(String, usize)>> = vec![vec![]; w];
    let mut heads = vec![Heading::default(); w];
    for (p, m) in parts.iter().zip(&maps) {
        for (h, k) in p.fields.iter().zip(m) {
            match said[*k].iter_mut().find(|s| s.0 == h.name) {
                Some(s) => s.1 += 1,
                None => said[*k].push((h.name.clone(), 1)),
            }
            if heads[*k].name.is_empty() || heads[*k].derived && !h.derived {
                heads[*k] = h.clone();
            }
        }
    }
    for (h, s) in heads.iter_mut().zip(&said) {
        let most = s.iter().map(|x| x.1).max().unwrap_or(0);
        if let Some(x) = s.iter().find(|x| x.1 == most) {
            h.name = x.0.clone();
        }
    }
    // a heading that was replaced: the newest one holds
    for (k, h) in heads
        .iter_mut()
        .enumerate()
        .filter(|(k, _)| joined.contains(k))
    {
        let newest = std::iter::once(latest)
            .chain((0..parts.len()).rev())
            .find_map(|p| Some((p, maps[p].iter().position(|x| *x == k)?)));
        if let Some((p, i)) = newest {
            h.name = parts[p].fields[i].name.clone();
        }
    }
    let also: Vec<Vec<String>> = heads
        .iter()
        .zip(&said)
        .map(|(h, s)| {
            let mut v: Vec<String> = vec![];
            for (x, _) in s {
                if !v
                    .iter()
                    .chain([&h.name])
                    .any(|y| text::norm(y) == text::norm(x))
                {
                    v.push(x.clone());
                }
            }
            v
        })
        .collect();
    let named: Vec<usize> = {
        let mut v: Vec<usize> = parts
            .iter()
            .zip(&maps)
            .flat_map(|(p, m)| p.said.iter().map(|i| m[*i]).collect::<Vec<_>>())
            .collect();
        v.sort_unstable();
        v.dedup();
        v
    };
    let measured: Vec<usize> = parts
        .iter()
        .zip(&maps)
        .flat_map(|(p, m)| {
            let n = p.cross.as_ref().map_or(0, |c| c.entity.len());
            (n + 1..p.fields.len())
                .filter(|i| p.cross.is_some() && !p.fields[*i].derived)
                .map(|i| m[i])
                .collect::<Vec<_>>()
        })
        .collect();

    let total: usize = parts.iter().map(|p| p.rows.len()).sum();
    let mut columns: Vec<Vec<Item>> = vec![Vec::with_capacity(total); w];
    let mut home: Vec<usize> = Vec::with_capacity(total);
    for (pi, (p, m)) in parts.iter_mut().zip(&maps).enumerate() {
        for row in std::mem::take(&mut p.rows) {
            for (i, k) in row.into_iter().zip(m) {
                columns[*k].push(i);
            }
            home.push(pi);
            for c in &mut columns {
                if c.len() < home.len() {
                    c.push(Item::default());
                }
            }
        }
    }
    let mut fields = vec![];
    // where the notes on dates belong: to the day the reader worked out
    let noted = heads
        .iter()
        .position(|h| h.derived && h.name.ends_with("Date"))
        .or(heads.iter().position(|h| h.derived || h.role));
    for (k, (h, col)) in heads.iter().zip(columns.iter_mut()).enumerate() {
        let percent_text = give_type(h, col, |i| &parts[home[i]].ctx);
        let mut f = field(books, &parts, &home, h, col, percent_text);
        f.also = also[k].clone();
        if noted == Some(k) {
            f.notes = parts.iter().flat_map(|p| p.notes.clone()).collect();
        }
        // marks for the value above
        let mut marks: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (p, m) in parts.iter().zip(&maps) {
            let sheet = &books[p.book].sheets[p.sheet];
            let own = |i: &usize| m[*i] == k && !p.fields[*i].derived;
            let Some(c) = (0..p.fields.len()).find(own).map(|i| p.fields[i].c) else {
                continue;
            };
            for l in &p.table.body {
                if let Some(mark) = sheet.marks.get(&(l.r, c)) {
                    let on = marks.entry(mark.clone()).or_default();
                    if on.last() != Some(&sheet.name) {
                        on.push(sheet.name.clone());
                    }
                }
            }
        }
        f.notes.extend(crate::ditto::note(&marks));
        fields.push(f);
    }
    let where_ = |p: &Flat| {
        if many_books {
            format!(
                "[{}]{}",
                books[p.book].name, books[p.book].sheets[p.sheet].name
            )
        } else {
            books[p.book].sheets[p.sheet].name.clone()
        }
    };
    let places: Vec<String> = parts.iter().map(where_).collect();
    let mut rows: Vec<Record> = (0..total)
        .map(|_| Record {
            cells: Vec::with_capacity(w),
        })
        .collect();
    for (h, col) in heads.iter().zip(columns) {
        for (i, x) in col.into_iter().enumerate() {
            let at = match x.at {
                Some((r, c)) if !h.derived => format!("{}!{}", places[home[i]], formula::a1(r, c)),
                _ => String::new(),
            };
            rows[i].cells.push(Cell {
                value: x.value,
                at,
                formula: x.formula.is_some(),
            });
        }
    }
    let first = &parts[0];
    let houses = !same_sheet && !many_books && parts.iter().all(|p| p.period.is_none());
    let per_period = !same_sheet
        || (first.period.is_some()
            && parts[latest].cross.is_none()
            && heads.iter().any(|h| h.derived));
    let layout = match &parts[latest].cross {
        Some(_) => Layout::Cross {
            measures: (0..w)
                .filter(|k| measured.contains(k))
                .map(|k| heads[k].name.clone())
                .collect(),
        },
        None if per_period => Layout::SheetPerPeriod,
        None => Layout::List,
    };
    let sheet = match &first.period {
        Some((p, w)) if !same_sheet || first.period.is_some() => {
            let k = match p {
                Period::Day => "day sheets",
                Period::Month => "month sheets",
                Period::Week => "week sheets",
                Period::Year => "year sheets",
            };
            if w.rest.is_empty() {
                k.to_string()
            } else {
                format!("{} {k}", w.rest)
            }
        }
        _ if houses => "sheets".to_string(),
        _ => books[first.book].sheets[first.sheet].name.clone(),
    };
    let region = Region {
        id: format!("{} / {sheet}", stem(&book.name)),
        workbook: book.name.clone(),
        layout,
        fields,
        rows,
    };
    Family {
        region,
        said: named,
        parts: parts.into_iter().zip(maps).collect(),
    }
}

/// Adds the period of the sheet, file or title as a field of its own.
fn add_period(parts: &mut [Flat], many_books: bool, names: &[&str]) {
    let taken = |parts: &[Flat], n: &str| {
        parts.iter().any(|p| {
            p.fields
                .iter()
                .any(|h| text::norm(&h.name) == text::norm(n))
        })
    };
    let push = |parts: &mut [Flat], name: &str, v: Vec<Value>| {
        let name = if taken(parts, name) {
            format!("Sheet {}", name.to_lowercase())
        } else {
            name.to_string()
        };
        for (p, v) in parts.iter_mut().zip(v) {
            p.fields.push(Heading {
                name: name.clone(),
                c: 0,
                derived: true,
                role: false,
            });
            for r in &mut p.rows {
                r.push(Item {
                    value: v.clone(),
                    ..Default::default()
                });
            }
        }
    };
    let crossed = parts
        .iter()
        .any(|p| p.cross.as_ref().is_some_and(|c| c.name != "Group"));
    let day = |c: &Ctx| c.day().map(Value::Date).unwrap_or_default();
    let month = |c: &Ctx| {
        c.m.and_then(|m| NaiveDate::from_ymd_opt(c.year_of(m)?, m, 1))
            .map(Value::Date)
            .unwrap_or_default()
    };
    let has_dates = parts.iter().any(|p| {
        let n = p.rows.len();
        n > 0
            && (0..p.fields.len()).any(|j| {
                p.rows
                    .iter()
                    .filter(|r| day_of(&r[j].value).is_some())
                    .count()
                    * 10
                    >= n * 7
            })
    });
    // blocks below one another, each under a line of its own
    let mut on: BTreeMap<(usize, usize), Vec<usize>> = BTreeMap::new();
    for (i, p) in parts.iter().enumerate() {
        on.entry((p.book, p.sheet)).or_default().push(i);
    }
    let cut = on.values().any(|v| v.len() > 1);
    if crossed {
        // the days are there already; a section below another needs its name
    } else if let Some(p) = parts[0].period.as_ref().map(|p| p.0) {
        match p {
            Period::Day => {
                let v = parts.iter().map(|p| day(&p.ctx)).collect();
                push(parts, "Date", v);
            }
            Period::Month => {
                let v = parts.iter().map(|p| month(&p.ctx)).collect();
                push(parts, "Month", v);
            }
            Period::Week => {
                let v = parts
                    .iter()
                    .map(
                        |p| match (p.ctx.day(), p.period.as_ref().and_then(|x| x.1.week)) {
                            (Some(d), _) => Value::Date(d),
                            (None, Some(w)) if p.ctx.m.is_none() => p
                                .ctx
                                .y
                                .and_then(|y| cross::week_start(y, w))
                                .map(Value::Date)
                                .unwrap_or(Value::Int(w as i64)),
                            (None, w) => w.map_or(Value::Null, |w| Value::Int(w as i64)),
                        },
                    )
                    .collect();
                push(parts, "Week", v);
            }
            Period::Year => {
                let v = parts
                    .iter()
                    .map(|p| {
                        p.period
                            .as_ref()
                            .and_then(|x| x.1.y)
                            .map_or(Value::Null, |y| Value::Int(y as i64))
                    })
                    .collect();
                push(parts, "Year", v);
            }
        }
        if p != Period::Day
            && parts
                .iter()
                .all(|p| p.title.as_ref().is_some_and(|t| t.full().is_some()))
            && !has_dates
            && !cut
        {
            let v = parts
                .iter()
                .map(|p| {
                    p.title
                        .as_ref()
                        .and_then(|t| t.full())
                        .map_or(Value::Null, Value::Date)
                })
                .collect();
            push(parts, "Date", v);
        }
    } else if on.len() > 1 && !many_books {
        let v = parts.iter().map(|p| Value::text(names[p.sheet])).collect();
        push(parts, "Sheet", v);
    } else if parts
        .iter()
        .all(|p| p.title.as_ref().is_some_and(|t| t.full().is_some()))
        && (!has_dates || parts.len() > 1)
        && !cut
    {
        let v = parts
            .iter()
            .map(|p| {
                p.title
                    .as_ref()
                    .and_then(|t| t.full())
                    .map_or(Value::Null, Value::Date)
            })
            .collect();
        push(parts, "Date", v);
    } else if many_books && !has_dates {
        let v = parts
            .iter()
            .map(|p| {
                if p.ctx.d.is_some() {
                    day(&p.ctx)
                } else {
                    month(&p.ctx)
                }
            })
            .collect();
        push(parts, "Month", v);
    }
    let named = |p: &Flat| p.cross.as_ref().is_some_and(|c| c.name == "Group");
    let one = |v: &Vec<usize>| v.len() == 1 || v.iter().all(|i| named(&parts[*i]));
    if !cut || on.values().all(one) {
        return;
    }
    // a day or a name in the line over each block
    let ctx: Vec<Ctx> = parts
        .iter()
        .map(|p| Ctx {
            m: p.ctx.m.filter(|_| p.period.is_some()),
            d: None,
            ..p.ctx.clone()
        })
        .collect();
    let ctx: Vec<&Ctx> = ctx.iter().collect();
    let sheets: Vec<usize> = parts
        .iter()
        .map(|p| on.keys().position(|k| *k == (p.book, p.sheet)).unwrap_or(0))
        .collect();
    let at = vec![String::new(); parts.len()];
    let line = |f: &dyn Fn(&Flat, &Ctx) -> Option<String>| -> Vec<Option<Value>> {
        parts
            .iter()
            .zip(&ctx)
            .map(|(p, c)| f(p, c).map(Value::text))
            .collect()
    };
    let near = blocks::read(
        &line(&|p, _| p.table.titles.first().cloned()),
        &ctx,
        &sheets,
        &at,
    );
    let mut lists: Vec<(String, Vec<Value>)> = vec![];
    let mut notes = near.notes;
    let timed = |n: &str| matches!(n, "Date" | "Month" | "From" | "To");
    if !crossed && !near.names.iter().any(|n| timed(n)) {
        // the day in a line further up
        let far = blocks::read(
            &line(&|p, c| {
                let day = |t: &&String| {
                    let m = blocks::mark(&Value::text(t), c);
                    m.day.is_some() || m.span.is_some()
                };
                p.table.titles.iter().find(day).cloned()
            }),
            &ctx,
            &sheets,
            &at,
        );
        for (j, n) in far.names.iter().enumerate().filter(|n| timed(n.1)) {
            let v: Vec<Value> = far.values.iter().map(|v| v[j].clone()).collect();
            if n != "Month" && v.iter().any(|x| *x != v[0]) {
                notes = far.notes.clone();
                lists.push((n.clone(), v));
            }
        }
    }
    for (j, n) in near.names.iter().enumerate() {
        let v: Vec<Value> = near.values.iter().map(|v| v[j].clone()).collect();
        if timed(n) {
            let mut d: Vec<String> = v.iter().map(cross::show).collect();
            d.sort();
            d.dedup();
            if !crossed && d.len() > 1 {
                lists.push((n.clone(), v));
            }
            continue;
        }
        // names that differ from block to block; the same title over each page says nothing
        let day = lists.iter().any(|l| timed(&l.0));
        let (mut all, mut new) = (0, 0);
        for own in on.values().filter(|o| o.len() > 1) {
            let mut x: Vec<String> = own.iter().map(|i| cross::show(&v[*i])).collect();
            all += x.len();
            x.sort();
            x.dedup();
            new += if x.len() > 1 { x.len() } else { 0 };
        }
        if new * 10 >= all * 7 || day && new > 0 {
            lists.push((n.clone(), v));
        }
    }
    for (name, v) in lists {
        push(parts, &name, v.clone());
        for (p, v) in parts.iter_mut().zip(v) {
            p.said.push(p.fields.len() - 1);
            p.over.push(v);
        }
    }
    if let Some(p) = parts.first_mut() {
        p.notes.extend(notes);
    }
}

/// Turns texts into numbers or dates when the whole column says so. Returns true when texts carried a percent sign.
fn give_type<'a>(h: &Heading, col: &mut [Item], ctx: impl Fn(usize) -> &'a Ctx) -> bool {
    let (mut nums, mut dates, mut text_num, mut text_date, mut words, mut codes) =
        (0, 0, 0, 0, 0, 0);
    let (mut dmy, mut mdy) = (0, 0);
    let mut old = 0;
    let mut nothing = 0;
    for x in col.iter() {
        match &x.value {
            Value::Null => {}
            Value::Int(_) | Value::Num(_) => nums += 1,
            Value::Date(d) => {
                dates += 1;
                old += (d.year() < 1940) as usize;
            }
            Value::DateTime(d) => {
                dates += 1;
                old += (d.year() < 1940) as usize;
            }
            Value::Bool(_) => words += 1,
            Value::Text(t) if text::nothing(t) => nothing += 1,
            Value::Text(t) if text::zero_code(t) => codes += 1,
            Value::Text(t) => {
                if text::number(t).is_some() {
                    text_num += 1;
                } else if text::full_date(t, false).is_some() {
                    text_date += 1;
                    match text::order_proof(t) {
                        Some(true) => mdy += 1,
                        Some(false) => dmy += 1,
                        None => {}
                    }
                } else {
                    words += 1;
                }
            }
        }
    }
    let _ = nothing;
    let all = nums + dates + text_num + text_date + words + codes;
    if all == 0 {
        return false;
    }
    let says_date = {
        let low = h.name.to_lowercase();
        low.split(|c: char| !c.is_alphanumeric())
            .any(|w| matches!(w, "date" | "dt" | "day" | "dated" | "tarikh" | "on"))
    };
    let mut percent = false;
    let trim = |v: &mut Value| {
        if let Value::Text(t) = v {
            if t.trim().len() != t.len() {
                *v = Value::text(t.trim());
            }
        }
    };
    let is_num =
        (words == 0 && codes == 0 && text_date == 0 && dates <= old && nums + text_num > 0)
            || (nums >= 20 && nums * 10 >= all * 9 && codes == 0);
    let is_date = dates + text_date > 0 && (dates - old + text_date) * 10 >= all * 8;
    if is_num && !(old > 0 && old * 2 > all) {
        for x in col.iter_mut() {
            let new = match &x.value {
                Value::Text(t) if text::nothing(t) => Some(Value::Null),
                Value::Text(t) => text::number(t)
                    .filter(|_| !text::zero_code(t))
                    .map(|(n, p)| {
                        percent |= p;
                        if n.fract() == 0.0 && n.abs() < 9e15 && !t.contains('.') {
                            Value::Int(n as i64)
                        } else {
                            Value::Num(n)
                        }
                    }),
                // a number shown as a day of 1900 or so
                Value::Date(d) if d.year() < 1940 => {
                    Some(Value::Int((*d - NaiveDate::default()).num_days() + 25569))
                }
                _ => None,
            };
            if let Some(v) = new {
                x.value = v;
            }
            trim(&mut x.value);
        }
        // a bare day number on a month sheet
        let days = says_date
            && col
                .iter()
                .all(|x| x.value == Value::Null || matches!(x.value, Value::Int(1..=31)));
        if days
            && col.iter().enumerate().all(|(i, x)| {
                x.value == Value::Null || ctx(i).m.is_some_and(|m| ctx(i).year_of(m).is_some())
            })
        {
            let to = |i: usize, d: i64| {
                let c = ctx(i);
                NaiveDate::from_ymd_opt(c.year_of(c.m?)?, c.m?, d as u32)
            };
            let good = col.iter().enumerate().all(|(i, x)| {
                if let Value::Int(d) = x.value {
                    to(i, d).is_some()
                } else {
                    true
                }
            });
            if good {
                for (i, x) in col.iter_mut().enumerate() {
                    if let Value::Int(d) = x.value {
                        x.value = to(i, d).map_or(Value::Null, Value::Date);
                    }
                }
            }
        }
        return percent;
    }
    if is_date {
        let us = mdy > dmy;
        for x in col.iter_mut() {
            match &x.value {
                Value::Text(t) if text::nothing(t) => x.value = Value::Null,
                Value::Text(t) => {
                    if let Some(v) = text::full_date(t, us) {
                        x.value = v;
                    }
                }
                Value::Int(n) if (30_000..60_000).contains(n) => {
                    if let Some(d) = crate::serial(*n as f64, false) {
                        x.value = Value::Date(d.date());
                    }
                }
                _ => {}
            }
            trim(&mut x.value);
        }
        return false;
    }
    // dates without a year: `14/07`, `14 Jul`
    if says_date && words + text_date > 0 && nums == 0 {
        let read = |i: usize, v: &Value| -> Option<Option<Value>> {
            match v {
                Value::Text(t) if text::nothing(t) => Some(None),
                Value::Text(t) => {
                    let w = readings(t).into_iter().find(|w| {
                        w.rest.is_empty() && !w.us && !w.span && w.d.is_some() && w.m.is_some()
                    })?;
                    let y = w.y.or_else(|| ctx(i).year_of(w.m?))?;
                    Some(Some(Value::Date(NaiveDate::from_ymd_opt(y, w.m?, w.d?)?)))
                }
                Value::Null => Some(None),
                v => Some(v.as_date().map(Value::Date)),
            }
        };
        let got: Vec<Option<Option<Value>>> = col
            .iter()
            .enumerate()
            .map(|(i, x)| read(i, &x.value))
            .collect();
        let good = got.iter().filter(|g| matches!(g, Some(Some(_)))).count();
        if good * 10 >= all * 9 {
            for (x, g) in col.iter_mut().zip(got) {
                if let Some(v) = g {
                    x.value = v.unwrap_or_default();
                }
            }
            return false;
        }
    }
    for x in col.iter_mut() {
        trim(&mut x.value);
    }
    false
}

fn field(
    books: &[Book],
    parts: &[Flat],
    home: &[usize],
    h: &Heading,
    col: &[Item],
    percent_text: bool,
) -> Field {
    let mut formats: Vec<((u8, bool), usize)> = vec![];
    let mut forms: HashMap<String, usize> = HashMap::new();
    let mut full = 0;
    for (i, x) in col.iter().enumerate() {
        if let Some(f) = &x.formula {
            if let Some((r, c)) = x.at {
                *forms.entry(formula::relative(f, r, c)).or_default() += 1;
            }
        }
        if x.value == Value::Null && x.formula.is_none() {
            continue;
        }
        full += 1;
        if x.value.as_f64().is_some() {
            let st = books[parts[home[i]].book]
                .styles
                .get(x.style as usize)
                .map_or(Format::General, |s| s.format);
            if let Format::Number { decimals, percent } = st {
                match formats.iter_mut().find(|f| f.0 == (decimals, percent)) {
                    Some(f) => f.1 += 1,
                    None => formats.push(((decimals, percent), 1)),
                }
            }
        }
    }
    let shown = formats
        .iter()
        .max_by_key(|f| f.1)
        .filter(|f| f.1 * 2 >= full.max(1))
        .map(|f| f.0);
    let mut most: Vec<(String, usize)> = forms.into_iter().collect();
    most.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let formula = most
        .first()
        .map(|(f, n)| (f.clone(), *n as f64 / full.max(1) as f64))
        .filter(|f| f.1 >= 0.2);
    Field {
        heading: h.name.clone(),
        letter: if h.derived && h.c == 0 {
            String::new()
        } else {
            formula::letters(h.c)
        },
        decimals: shown.map(|s| s.0),
        percent: percent_text || shown.is_some_and(|s| s.1),
        formula: formula.filter(|_| !h.derived),
        derived: h.derived,
        ..Default::default()
    }
}
