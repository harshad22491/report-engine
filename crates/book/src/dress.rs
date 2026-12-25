//! What stands around the rows after they are in: counts and totals typed by hand, texts and titles that name a period.
//!
//! What a text is for, the workbook itself says: `13 bills` under 13 rows counts them, `TOTAL FOR 02/06` in the block of
//! that day names it. What cannot be worked out for the new rows is taken away and told.
use crate::calc::Touched;
use crate::detect::{tables, Grid};
use crate::grid::{CellX, SheetX};
use crate::join::{Family, Period};
use crate::pack::Pack;
use crate::text::{month_word, readings};
use crate::write::{find, rename, title_for};
use crate::xml::{escape, Kind, Scan};
use crate::{formula, Book, Sheet};
use chrono::{Datelike, NaiveDate};
use model::{Region, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// A sheet that was made from the one of another period.
#[derive(Clone, Debug)]
pub(crate) struct Copied {
    pub part: String,
    pub from: String,
    pub old: NaiveDate,
    pub new: NaiveDate,
    pub kind: Period,
}
/// Records without a total or another line between them.
#[derive(Debug)]
struct Run {
    rows: Vec<u32>,
    /// First and last column of the list.
    ends: (u32, u32),
    /// The day the line over the block says.
    day: Option<NaiveDate>,
}
enum Edit {
    Text(String),
    Number(f64),
    /// The first and last record, for a column whose results are not known here.
    Sum(u32, u32),
    Clear,
}

/// Runs of the list by sheet number.
fn runs(book: &Book, family: &Family) -> BTreeMap<usize, Vec<Run>> {
    let mut out: BTreeMap<usize, Vec<Run>> = BTreeMap::new();
    for (f, _) in family.parts.iter().filter(|p| p.0.cross.is_none()) {
        let Some(ends) = crate::write::ends(&f.table) else {
            continue;
        };
        let sheet = &book.sheets[f.sheet];
        let list = out.entry(f.sheet).or_default();
        let mut last: Option<(u32, Option<&Vec<Value>>)> = None;
        for l in &f.table.body {
            let marks = f.marks.get(&l.r);
            let on = last.is_some_and(|(r, m)| {
                m == marks
                    && !(r + 1..l.r).any(|q| {
                        f.table.totals.contains(&q) || crate::write::used(sheet, q, ends.0, ends.1)
                    })
            });
            last = Some((l.r, marks));
            if on {
                if let Some(r) = list.last_mut() {
                    r.rows.push(l.r);
                }
                continue;
            }
            let mut days = marks.into_iter().flatten().chain(&f.over);
            list.push(Run {
                rows: vec![l.r],
                ends,
                day: days.find_map(|v| v.as_date()),
            });
        }
    }
    for list in out.values_mut() {
        list.sort_by_key(|r| r.rows[0]);
    }
    out
}
/// The rows under each run up to the next one.
fn feet(list: &[Run]) -> Vec<std::ops::Range<u32>> {
    list.iter()
        .map(|r| {
            let end = r.rows[r.rows.len() - 1] + 1;
            let next = list
                .iter()
                .filter(|q| q.rows[0] >= end && q.ends.0 <= r.ends.1 && q.ends.1 >= r.ends.0)
                .map(|q| q.rows[0])
                .min();
            end..next.unwrap_or(u32::MAX).min(end + 10)
        })
        .collect()
}
/// Digits, months and days of the week as signs: what stays the same from one period to the next.
fn shape(t: &str) -> String {
    let mut out = String::new();
    let mut word = String::new();
    let close = |word: &mut String, out: &mut String| {
        let w = word.to_lowercase();
        if (1..=12).any(|m| month_word(&w, m, m, true).is_some()) {
            out.push('@');
        } else if crate::text::weekday(&w).is_some() {
            out.push('%');
        } else {
            out.push_str(&w);
        }
        word.clear();
    };
    for c in t.chars() {
        if c.is_alphabetic() {
            word.push(c);
            continue;
        }
        close(&mut word, &mut out);
        if !c.is_ascii_digit() {
            out.push(c);
        } else if !out.ends_with('#') {
            out.push('#');
        }
    }
    close(&mut word, &mut out);
    out
}
/// The one number of a text such as `13 bills` or `Bills: 13`, and where it stands.
fn number_in(t: &str) -> Option<(i64, std::ops::Range<usize>)> {
    let digit = |c: char| c.is_ascii_digit();
    let a = t.find(digit)?;
    let b = t[a..].find(|c| !digit(c)).map_or(t.len(), |n| a + n);
    let glued = |c: Option<char>| {
        c.is_some_and(|c| c.is_alphanumeric() || matches!(c, '%' | '/' | '.' | ',' | '-'))
    };
    let sharp = |c: Option<char>, d: Option<char>| {
        glued(c) && (c.is_some_and(|c| c.is_alphabetic() || c == '%') || d.is_some_and(digit))
    };
    let mut after = t[b..].chars();
    if t[b..].contains(digit)
        || b - a > 6
        || !t.contains(|c: char| c.is_alphabetic())
        || t[..a].ends_with(|c: char| c.is_alphabetic())
        || sharp(after.next(), after.next())
    {
        return None;
    }
    Some((t[a..b].parse().ok()?, a..b))
}
fn typed(sheet: &Sheet) -> impl Iterator<Item = (u32, u32, &Value)> {
    sheet.rows.iter().flat_map(|r| {
        r.cells
            .iter()
            .filter(|x| x.formula.is_none() && !x.value.is_blank())
            .map(move |x| (r.r, x.c, &x.value))
    })
}
fn sum(sheet: &Sheet, rows: &[u32], c: u32) -> f64 {
    let v = rows.iter().filter_map(|r| sheet.get(*r, c));
    v.filter(|x| matches!(x.value, Value::Int(_) | Value::Num(_)))
        .filter_map(|x| x.value.as_f64())
        .sum()
}
fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= 0.006 + b.abs() * 1e-9
}
/// A date a text says, in the year of `like` when it has none.
fn date_in(t: &str, like: NaiveDate) -> Option<NaiveDate> {
    readings(t)
        .iter()
        .find_map(|w| NaiveDate::from_ymd_opt(w.y.unwrap_or(like.year()), w.m?, w.d?))
}

/// What the texts and numbers around the records mean, as the workbook had them before.
#[derive(Default)]
struct Habits {
    /// Shape of a text under a run: how often its number is the number of rows, how often it stands there.
    counts: HashMap<String, (usize, usize)>,
    /// The same for the day of the block.
    days: HashMap<String, (usize, usize)>,
    /// Numbers typed under a column that are its sum.
    sums: Vec<(u32, f64)>,
    /// Shape to its texts, sheet by sheet.
    texts: HashMap<String, BTreeMap<usize, Vec<String>>>,
    /// Numbers typed under the records: column to sheet to numbers.
    feet: HashMap<u32, BTreeMap<usize, Vec<f64>>>,
}
fn usual(x: Option<&(usize, usize)>) -> bool {
    x.is_some_and(|(hit, all)| *hit > 0 && hit * 10 >= all * 9)
}
impl Habits {
    fn learn(book: &Book, family: &Family) -> Self {
        let mut h = Habits::default();
        let all = runs(book, family);
        for (i, list) in &all {
            let sheet = &book.sheets[*i];
            let feet = feet(list);
            for (r, c, v) in typed(sheet) {
                if let Value::Text(t) = v {
                    let of = h.texts.entry(shape(t)).or_default();
                    of.entry(*i).or_default().push(t.to_string());
                }
                for (run, foot) in list.iter().zip(&feet) {
                    if !foot.contains(&r) {
                        continue;
                    }
                    match v {
                        Value::Text(t) => {
                            if let Some((n, _)) = number_in(t) {
                                let of = h.counts.entry(shape(t)).or_default();
                                of.0 += usize::from(n == run.rows.len() as i64);
                                of.1 += 1;
                            }
                            if let Some(day) = run.day {
                                let of = h.days.entry(shape(t)).or_default();
                                of.0 += usize::from(date_in(t, day) == Some(day));
                                of.1 += 1;
                            }
                        }
                        Value::Int(_) | Value::Num(_) if (run.ends.0..=run.ends.1).contains(&c) => {
                            let n = v.as_f64().unwrap_or(0.0);
                            if near(n, sum(sheet, &run.rows, c)) {
                                h.sums.push((c, n));
                            }
                            let of = h.feet.entry(c).or_default();
                            of.entry(*i).or_default().push(n);
                        }
                        _ => {}
                    }
                }
            }
        }
        h
    }
    /// What a text that belongs to one sheet says on the next: another number when they go up one by one.
    fn next(&self, t: &str, from: usize) -> Option<Edit> {
        let of = self.texts.get(&shape(t))?;
        let one: Vec<(&usize, &String)> = of
            .iter()
            .filter(|(_, v)| v.len() == 1)
            .map(|(i, v)| (i, &v[0]))
            .collect();
        let own = of.get(&from)?;
        if !t.contains(|c: char| c.is_ascii_digit())
            || own.len() != 1
            || one.len() < 2
            || one.iter().any(|(i, x)| **i != from && *x == t)
        {
            return None;
        }
        let numbers: Vec<i64> = one
            .iter()
            .filter_map(|(_, x)| Some(number_in(x)?.0))
            .collect();
        let (n, at) = number_in(t)?;
        let up = numbers.len() == one.len() && numbers.windows(2).all(|w| w[1] == w[0] + 1);
        if up && numbers.last() == Some(&n) {
            return Some(Edit::Text(format!(
                "{}{:0w$}{}",
                &t[..at.start],
                n + 1,
                &t[at.end..],
                w = at.len()
            )));
        }
        Some(Edit::Clear)
    }
}

/// Puts right what stands around the new rows. Returns the workbook and what was taken away, in words.
pub(crate) fn dress(
    before: &[u8],
    after: Vec<u8>,
    region: &Region,
    touched: &mut Touched,
) -> Result<(Vec<u8>, Vec<String>), String> {
    let was = [crate::read(&region.workbook, before)];
    let now = [crate::read(&region.workbook, &after)];
    let (Some(old), Some(new)) = (find(&was, region), find(&now, region)) else {
        return Ok((after, vec![]));
    };
    let habits = Habits::learn(&was[0], &old);
    let mut pack = Pack::open(&after)?;
    let head = crate::xlsx::head(&mut pack.zip)?;
    let lists = runs(&now[0], &new);
    let mut told = vec![];
    for (i, sheet) in now[0].sheets.iter().enumerate() {
        let Some(part) = head.sheets.iter().find(|s| s.0 == sheet.name).map(|s| &s.1) else {
            continue;
        };
        let copied = touched.copied.iter().find(|c| c.part == *part).cloned();
        let cells = touched.cells.get(part).cloned().unwrap_or_default();
        if copied.is_none() && cells.is_empty() {
            continue;
        }
        let empty = vec![];
        let list = lists.get(&i).unwrap_or(&empty);
        let feet = feet(list);
        let from = copied.as_ref().and_then(|c| {
            let n = was[0].sheets.iter().position(|s| s.name == c.from)?;
            Some((c, n))
        });
        // records of every list
        let taken: BTreeSet<u32> = new
            .parts
            .iter()
            .filter(|p| p.0.sheet == i)
            .flat_map(|p| p.0.table.body.iter().map(|l| l.r))
            .collect();
        let top = from.as_ref().map_or(0, |(_, n)| {
            let all = tables(&Grid::new(&was[0], &was[0].sheets[*n]));
            all.iter()
                .filter_map(|t| t.head)
                .map(|h| h.0)
                .min()
                .unwrap_or(0)
        });
        let used: BTreeSet<(u32, u32)> = sheet
            .rows
            .iter()
            .flat_map(|r| &r.cells)
            .filter_map(|x| x.formula.as_ref())
            .flat_map(|f| {
                let one = formula::parts(f).into_iter().filter_map(|p| match p {
                    formula::Part::Ref("", a, None) => Some((a.row?.0, a.col?.0)),
                    _ => None,
                });
                one.collect::<Vec<_>>()
            })
            .collect();
        let mut edits: Vec<(u32, u32, Edit)> = vec![];
        for (r, c, v) in typed(sheet) {
            // the block this cell stands under, when it got new rows
            let run = list.iter().zip(&feet).find(|(q, f)| {
                f.contains(&r)
                    && (from.is_some() || q.rows.iter().any(|r| cells.keys().any(|k| k.0 == *r)))
            });
            let run = run.map(|x| x.0).filter(|_| !taken.contains(&r));
            let fresh = from.is_some() || cells.contains_key(&(r, c));
            match v {
                Value::Text(t) => {
                    let key = shape(t);
                    if let (Some(q), Some((n, at))) = (run, number_in(t)) {
                        if usual(habits.counts.get(&key)) {
                            if n != q.rows.len() as i64 {
                                let t =
                                    format!("{}{}{}", &t[..at.start], q.rows.len(), &t[at.end..]);
                                edits.push((r, c, Edit::Text(t)));
                            }
                            continue;
                        }
                    }
                    if let Some(day) = run.and_then(|q| q.day).filter(|_| fresh) {
                        if usual(habits.days.get(&key)) {
                            let said = date_in(t, day).filter(|d| *d != day);
                            if let Some(t) =
                                said.and_then(|d| rename(t, d, day, Period::Day, false))
                            {
                                edits.push((r, c, Edit::Text(t)));
                            }
                            continue;
                        }
                    }
                    let Some((copy, source)) = from.filter(|_| !taken.contains(&r)) else {
                        continue;
                    };
                    let source_has = habits.texts.get(&key).is_some_and(|of| {
                        of.get(&source)
                            .is_some_and(|v| v.iter().any(|x| **x == **t))
                            && !of
                                .iter()
                                .any(|(i, v)| *i != source && v.iter().any(|x| **x == **t))
                    });
                    if !source_has {
                        continue;
                    }
                    let period = title_for(v, copy.old, copy.new, copy.kind, false);
                    if let Some(Value::Text(t)) = period {
                        edits.push((r, c, Edit::Text(t.to_string())));
                    } else if date_in(t, copy.new).is_none() {
                        if let Some(e) = habits.next(t, source) {
                            edits.push((r, c, e));
                        }
                    }
                }
                Value::Int(_) | Value::Num(_) => {
                    let n = v.as_f64().unwrap_or(0.0);
                    if let Some(q) = run.filter(|q| (q.ends.0..=q.ends.1).contains(&c)) {
                        if habits.sums.iter().any(|x| x.0 == c && x.1 == n) {
                            let open = |r: &&u32| {
                                let x = sheet.get(**r, c);
                                x.is_some_and(|x| x.formula.is_some() && x.value.is_blank())
                            };
                            if q.rows.iter().any(|r| open(&r)) {
                                let (a, b) = (q.rows.iter().min(), q.rows.iter().max());
                                let ends = a.zip(b).map(|(a, b)| Edit::Sum(*a, *b));
                                edits.extend(ends.map(|e| (r, c, e)));
                                continue;
                            }
                            let s = (sum(sheet, &q.rows, c) * 1e6).round() / 1e6;
                            if !near(s, n) {
                                edits.push((r, c, Edit::Number(s)));
                            }
                            continue;
                        }
                        let of = habits.feet.get(&c).filter(|_| fresh && n != 0.0);
                        let Some(of) = of else { continue };
                        let places = of.values().filter(|v| v.contains(&n)).count();
                        let one = of.len() == 1 && of.values().all(|v| v.len() == 1);
                        if places == 1 && !(one && used.contains(&(r, c))) {
                            edits.push((r, c, Edit::Clear));
                        }
                    } else if let Some((_, source)) = from.filter(|_| r >= top && run.is_some()) {
                        // beside the list: a note, or the total of another one
                        let at = |i: usize| {
                            let mut all = typed(&was[0].sheets[i]);
                            all.any(|x| x.1 == c && x.2.as_f64() == Some(n))
                        };
                        let mut sisters = old.parts.iter().map(|p| p.0.sheet);
                        let own = at(source) && !sisters.any(|i| i != source && at(i));
                        if own && !used.contains(&(r, c)) {
                            edits.push((r, c, Edit::Clear));
                        }
                    } else if let Some((_, source)) = from.filter(|_| r < top) {
                        // a number over the list that is another one on every sheet
                        let all: Vec<f64> = old
                            .parts
                            .iter()
                            .map(|p| p.0.sheet)
                            .collect::<BTreeSet<_>>()
                            .into_iter()
                            .filter_map(|i| was[0].sheets[i].get(r, c))
                            .filter(|x| x.formula.is_none())
                            .filter_map(|x| x.value.as_f64())
                            .collect();
                        let own = was[0].sheets[source].get(r, c);
                        if own.is_some_and(|x| x.value.as_f64() == Some(n))
                            && all.len() >= 2
                            && all.iter().filter(|x| **x == n).count() == 1
                        {
                            edits.push((r, c, Edit::Clear));
                        }
                    }
                }
                _ => {}
            }
        }
        if edits.is_empty() {
            continue;
        }
        let Some(mut s) = pack.get(part).and_then(|x| SheetX::parse(&x)) else {
            continue;
        };
        s.touched = cells;
        for (r, c, e) in edits {
            let style = s.cell(r, c).and_then(|x| x.style()).unwrap_or(0);
            let attrs = crate::write::style_attr(style);
            let x = match e {
                Edit::Text(t) => CellX {
                    attrs: attrs + " t=\"inlineStr\"",
                    inner: format!("<is><t xml:space=\"preserve\">{}</t></is>", escape(&t)),
                },
                Edit::Number(n) => CellX {
                    attrs,
                    inner: format!("<v>{n}</v>"),
                },
                Edit::Sum(a, b) => crate::write::sum_of(c, (a, b), style),
                Edit::Clear => {
                    let what = sheet.get(r, c).map(|x| crate::cross::show(&x.value));
                    told.push(format!(
                        "{}, {}: \"{}\" belonged to other rows and could not be worked out for the new ones, so the cell was left blank.",
                        sheet.name,
                        formula::a1(r, c),
                        what.unwrap_or_default()
                    ));
                    CellX {
                        attrs,
                        inner: String::new(),
                    }
                }
            };
            s.put(r, c, x);
        }
        pack.set(part, s.text());
        touched.cells.insert(part.clone(), s.touched);
    }
    let old = crate::xlsx::head(&mut Pack::open(before)?.zip)?.xml;
    print_areas(&mut pack, &head, &old, &was[0], &now[0], touched);
    Ok((pack.save()?, told))
}

/// The last row with something in it.
fn bottom(s: &Sheet) -> u32 {
    let full = |r: &&crate::Row| {
        let mut c = r.cells.iter();
        c.any(|x| !x.value.is_blank() || x.formula.is_some())
    };
    s.rows.iter().rev().find(full).map_or(0, |r| r.r)
}
/// The names of all sheets in their order.
fn order(x: &str) -> Vec<String> {
    Scan::new(x)
        .filter(|t| t.name == "sheet" && t.kind != Kind::Close)
        .map(|t| t.attr("name").unwrap_or_default().into_owned())
        .collect()
}
/// Print areas of one piece: sheet, the text in front, the area, and where it stands.
fn areas(x: &str) -> Vec<(String, String, [u32; 4], (usize, usize))> {
    let names = order(x);
    let mut out = vec![];
    let mut scan = Scan::new(x);
    while let Some(t) = scan.next() {
        let own = t.name == "definedName"
            && t.kind == Kind::Open
            && t.attr("name").is_some_and(|n| n.ends_with("Print_Area"));
        let Some(k) = t.num("localSheetId").filter(|_| own) else {
            continue;
        };
        let from = scan.at;
        let text = scan.text().into_owned();
        let one = text.rsplit_once('!').filter(|a| !a.0.contains(','));
        if let (Some(n), Some((front, area))) = (names.get(k as usize), one) {
            if let Some(m) = formula::parse_range(area) {
                out.push((n.clone(), front.to_string(), m, (from, scan.at)));
            }
        }
    }
    out
}
/// A print area that held the whole sheet holds it again, with the new rows.
fn print_areas(
    pack: &mut Pack,
    head: &crate::xlsx::Head,
    old: &str,
    was: &Book,
    now: &Book,
    touched: &Touched,
) {
    let Some(x) = pack.get(&head.part) else {
        return;
    };
    let old = areas(old);
    let mut out = String::new();
    let mut last = 0;
    for (name, front, m, at) in areas(&x) {
        let Some(part) = head.sheets.iter().find(|s| s.0 == name).map(|s| &s.1) else {
            continue;
        };
        let source = match touched.copied.iter().find(|c| c.part == *part) {
            Some(c) => &c.from,
            None if touched.cells.contains_key(part) => &name,
            None => continue,
        };
        let end = |b: &Book, n: &str| b.sheets.iter().find(|s| s.name == n).map(bottom);
        let (Some(before), Some(after)) = (end(was, source), end(now, &name)) else {
            continue;
        };
        let whole = old.iter().any(|a| a.0 == *source && a.2[2] >= before);
        if !whole || m[2] >= after {
            continue;
        }
        out.push_str(&x[last..at.0]);
        let (a, b) = (formula::letters(m[1]), formula::letters(m[3]));
        let area = format!("{front}!${a}${}:${b}${}", m[0] + 1, after + 1);
        out.push_str(&escape(&area));
        last = at.1;
    }
    if last > 0 {
        out.push_str(&x[last..]);
        pack.set(&head.part, out);
    }
}
