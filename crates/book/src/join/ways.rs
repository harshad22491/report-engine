//! The same report laid out in other ways: days across on one sheet, names across on the next, a plain
//! list on the third; and one sheet for each house or branch.
use super::*;

/// Numbers of the lists that belong together whatever their layout, by list. Gives the day and the name of
/// such lists the same heading everywhere.
pub(super) fn kin(flats: &mut [Flat]) -> Vec<Option<usize>> {
    let mut of: Vec<usize> = (0..flats.len()).collect();
    let mut roles: Vec<Option<(usize, usize)>> = vec![None; flats.len()];
    for i in 0..flats.len() {
        for j in i + 1..flats.len() {
            let (a, b) = (&flats[i], &flats[j]);
            if !near(a, b) || of[i] == of[j] && roles[i].is_some() && roles[j].is_some() {
                continue;
            }
            let hit = if way(a) == way(b) {
                blocks_of_one(a, b).then_some(None)
            } else {
                one_report(a, b).map(Some)
            };
            let Some(hit) = hit else { continue };
            if let Some((x, y)) = hit {
                roles[i] = roles[i].or(Some(x));
                roles[j] = roles[j].or(Some(y));
            }
            let (from, to) = (of[j], of[i]);
            of.iter_mut().filter(|k| **k == from).for_each(|k| *k = to);
        }
    }
    // a new month's list with a name or two so far, laid out like one of them
    for i in 0..flats.len() {
        let alone = |i: usize| flats.iter().filter(|f| f.sheet == flats[i].sheet).count() == 1;
        if roles[i].is_some() || !alone(i) {
            continue;
        }
        let like = |j: &usize| {
            let (a, b) = (&flats[*j], &flats[i]);
            roles[*j].is_some()
                && alone(*j)
                && near(a, b)
                && way(a) == way(b)
                && heads(a) == heads(b)
        };
        let hits: Vec<usize> = (0..flats.len()).filter(like).collect();
        let groups: BTreeSet<usize> = hits.iter().map(|j| of[*j]).collect();
        if groups.len() == 1 {
            let (from, to) = (of[i], of[hits[0]]);
            of.iter_mut().filter(|k| **k == from).for_each(|k| *k = to);
        }
    }
    let many = |i: usize| of.iter().filter(|k| **k == of[i]).count() > 1;
    for i in 0..flats.len() {
        // the whole group once, at its first list
        if of[..i].contains(&of[i]) || !many(i) {
            continue;
        }
        let group: Vec<usize> = (0..flats.len()).filter(|j| of[*j] == of[i]).collect();
        let mixed = group.iter().any(|j| way(&flats[*j]) != way(&flats[i]));
        if !mixed {
            continue;
        }
        // lists laid out like one whose day and name are known
        for j in &group {
            if roles[*j].is_none() {
                let like = |k: &&usize| way(&flats[**k]) == way(&flats[*j]) && roles[**k].is_some();
                roles[*j] = group.iter().find(like).and_then(|k| roles[*k]);
            }
        }
        for part in [0, 1] {
            let at = |j: usize| roles[j].map(|r| if part == 0 { r.0 } else { r.1 });
            let own = |j: &&usize| at(**j).is_some_and(|k| !flats[**j].fields[k].derived);
            // the newest list that has a column for it says its name
            let Some(name) = group
                .iter()
                .rfind(own)
                .and_then(|j| Some(flats[*j].fields[at(*j)?].name.clone()))
            else {
                continue;
            };
            for j in &group {
                if let Some(k) = at(*j).filter(|k| *k < flats[*j].fields.len()) {
                    flats[*j].fields[k].role = true;
                    if flats[*j].fields[k].derived {
                        flats[*j].fields[k].name = name.clone();
                    }
                }
            }
        }
    }
    (0..flats.len()).map(|i| many(i).then(|| of[i])).collect()
}
/// How a list is laid out: 0 lines, 1 days across, 2 names across, 3 months across.
fn way(f: &Flat) -> u8 {
    match &f.cross {
        None => 0,
        Some(c) if c.months => 3,
        Some(c) if c.name == "Group" => 2,
        Some(_) => 1,
    }
}
/// On one sheet, or on the sheets of a run of months.
fn near(a: &Flat, b: &Flat) -> bool {
    if a.book != b.book {
        return false;
    }
    a.sheet == b.sheet
        || match (&a.period, &b.period) {
            (Some(x), Some(y)) => x.0 == y.0 && a.rest == b.rest,
            _ => false,
        }
}
fn heads(f: &Flat) -> Vec<String> {
    let own = f.fields.iter().filter(|h| !h.derived);
    own.map(|h| text::norm(&h.name)).collect()
}
/// Names across twice: the same measures for other names on the same sheet, or on another one.
fn blocks_of_one(a: &Flat, b: &Flat) -> bool {
    let (Some(x), Some(y)) = (&a.cross, &b.cross) else {
        return false;
    };
    let keys = |c: &Cross| -> BTreeSet<String> {
        c.days
            .iter()
            .map(|d| text::norm(&cross::show(&d.key)))
            .collect()
    };
    x.name == "Group"
        && y.name == "Group"
        && heads(a) == heads(b)
        && (a.sheet != b.sheet || keys(x).is_disjoint(&keys(y)))
}
/// The day's and the name's field of each list, when both hold the same report.
fn one_report(a: &Flat, b: &Flat) -> Option<((usize, usize), (usize, usize))> {
    if a.sheet == b.sheet || [way(a), way(b)].contains(&3) {
        return None;
    }
    let (x, y) = (day(a)?, day(b)?);
    let mut best: Option<(usize, usize, usize)> = None;
    for i in names(a) {
        let p = said(a, i);
        for j in names(b) {
            let q = said(b, j);
            let both = p.intersection(&q).count();
            if both >= 2 && both * 2 >= p.len().min(q.len()) && best.is_none_or(|b| both > b.0) {
                best = Some((both, i, j));
            }
        }
    }
    let (_, i, j) = best?;
    let measures = |f: &Flat, day: usize, name: usize| -> Vec<String> {
        let first = f.cross.as_ref().map_or(0, |c| c.entity.len() + 1);
        (first..f.fields.len())
            .filter(|k| *k != day && *k != name && !f.fields[*k].derived)
            .map(|k| f.fields[k].name.clone())
            .collect()
    };
    let (p, q) = (measures(a, x, i), measures(b, y, j));
    let hits = align(&p, &q).iter().flatten().count();
    (hits >= 1 && hits * 10 >= p.len().min(q.len()) * 7).then_some(((x, i), (y, j)))
}
/// The field that holds the day of every line.
fn day(f: &Flat) -> Option<usize> {
    if let Some(c) = f.cross.as_ref().filter(|c| c.name != "Group") {
        return Some(c.entity.len());
    }
    let n = f.rows.len();
    let dated = |j: &usize| !f.fields[*j].derived && n > 0 && dates(f, *j).len() * 10 >= n * 7;
    (0..f.fields.len()).find(dated)
}
/// The dates of a column, those typed as text too.
fn dates(f: &Flat, j: usize) -> Vec<NaiveDate> {
    let texts = f.rows.iter().filter_map(|r| match &r[j].value {
        Value::Text(t) => Some(t),
        _ => None,
    });
    let us = texts.filter_map(|t| text::order_proof(t)).next() == Some(true);
    let day = |r: &Vec<Item>| match &r[j].value {
        Value::Text(t) => text::full_date(t, us)?.as_date(),
        v => day_of(v),
    };
    f.rows.iter().filter_map(day).collect()
}
/// Fields that can say whose line it is.
fn names(f: &Flat) -> Vec<usize> {
    match &f.cross {
        Some(c) if c.name == "Group" => vec![c.entity.len()],
        Some(c) => (0..c.entity.len()).collect(),
        None => (0..f.fields.len())
            .filter(|j| !f.fields[*j].derived)
            .collect(),
    }
}
fn said(f: &Flat, j: usize) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for r in &f.rows {
        if let (Class::Text, Value::Text(t)) = (class(&r[j].value), &r[j].value) {
            out.insert(text::norm(t));
        }
    }
    out
}

/// Lists that stand once on the sheet of each house, shift or branch; by list, the number of its group.
pub(super) fn houses(book: &Book, flats: &[Flat]) -> Vec<Option<usize>> {
    let mut groups: Vec<Vec<usize>> = vec![];
    // a sheet whose title says its day is a sheet for a day
    let dated = |f: &Flat| f.title.as_ref().is_some_and(|t| t.full().is_some());
    let own = |f: &Flat| f.period.is_none() && !dated(f);
    for (i, f) in flats.iter().enumerate().filter(|(_, f)| own(f)) {
        let mine = heads(f);
        let same = |g: &Vec<usize>| {
            let first = &flats[g[0]];
            let theirs = heads(first);
            let most = mine.len().max(theirs.len());
            let mut hits = align(&theirs, &mine).iter().flatten().count();
            if hits < most {
                hits += renamed(&[first, f], first, f).len();
            }
            way(first) == way(f) && mine.len() >= 3 && hits * 10 >= most * 9
        };
        match groups.iter_mut().find(|g| same(g)) {
            Some(g) => g.push(i),
            None => groups.push(vec![i]),
        }
    }
    let mut out = vec![None; flats.len()];
    for (n, g) in groups.iter().enumerate() {
        let on: BTreeSet<usize> = g.iter().map(|i| flats[*i].sheet).collect();
        // two may be two reports with the same headings
        let kinds = on.iter().any(|s| kind(&book.sheets[*s].name));
        if on.len() >= 3 && !kinds {
            for i in g {
                out[*i] = Some(n);
            }
        }
    }
    out
}
/// Names that say what is written down, not where: `Sales`, `Issue`.
fn kind(name: &str) -> bool {
    const KINDS: [&str; 26] = [
        "sale",
        "purchase",
        "issue",
        "receipt",
        "receiv",
        "return",
        "inward",
        "outward",
        "payment",
        "expense",
        "income",
        "stock",
        "production",
        "dispatch",
        "despatch",
        "order",
        "invoice",
        "credit",
        "debit",
        "cash",
        "bank",
        "reject",
        "loss",
        "scrap",
        "plan",
        "actual",
    ];
    let low = name.to_lowercase();
    low.split(|c: char| !c.is_alphanumeric())
        .any(|w| matches!(w, "in" | "out") || KINDS.iter().any(|k| w.starts_with(k)))
}

/// Whether a list goes on under a remark, with its headings written again: later days, the same columns.
pub(super) fn goes_on(first: &Flat, f: &Flat) -> bool {
    let columns = |f: &Flat| f.table.cols.iter().map(|c| c.c).collect::<Vec<_>>();
    if way(first) != 0 || way(f) != 0 || columns(first) != columns(f) || f.table.cols.len() < 4 {
        return false;
    }
    let names = |f: &Flat| f.fields.iter().map(|h| h.name.clone()).collect::<Vec<_>>();
    let (a, b) = (names(first), names(f));
    let hits = align(&a, &b).iter().flatten().count();
    let hits = if hits < b.len() {
        hits + renamed(&[first, f], first, f).len()
    } else {
        hits
    };
    let span = |f: &Flat| {
        let j = day(f)?;
        let mut d = dates(f, j);
        d.sort_unstable();
        // one or two typed wrong do not count
        let few = d.len() / 20;
        Some((j, *d.get(few)?, *d.get(d.len() - 1 - few)?))
    };
    let (Some(x), Some(y)) = (span(first), span(f)) else {
        return false;
    };
    // a block under the line of its own day
    let title = |f: &Flat| f.title.as_ref().and_then(|t| Some((t.m?, t.d?)));
    let one_day = |f: &Flat, s: (usize, NaiveDate, NaiveDate)| {
        s.1 == s.2 && title(f) == Some((s.1.month(), s.1.day()))
    };
    if title(first).is_some() && title(f).is_some() || one_day(first, x) || one_day(f, y) {
        return false;
    }
    hits * 10 >= b.len() * 8 && x.0 == y.0 && x.2 <= y.1 && x.1 < y.1
}
