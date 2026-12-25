//! Lists with days (or months) across: which column belongs to which day and measure.
use crate::detect::{Class, Col, Grid, Table};
use crate::text::{self, readings, When};
use chrono::{Datelike, Duration, NaiveDate};
use model::Value;

/// What is known about the time a list covers, from names and titles around it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Ctx {
    pub y: Option<i32>,
    pub m: Option<u32>,
    pub d: Option<u32>,
    pub week: Option<u32>,
    pub span: bool,
    /// April of this year to March of the next.
    pub book_year: Option<i32>,
}
impl Ctx {
    pub fn day(&self) -> Option<NaiveDate> {
        NaiveDate::from_ymd_opt(self.year_of(self.m?)?, self.m?, self.d?)
    }
    pub fn year_of(&self, m: u32) -> Option<i32> {
        self.y
            .map(|y| match self.m {
                // December on a January sheet belongs to the year before, and the other way round
                Some(1) if m == 12 => y - 1,
                Some(12) if m == 1 => y + 1,
                _ => y,
            })
            .or(self.book_year.map(|y| if m >= 4 { y } else { y + 1 }))
    }
}
#[derive(Clone, Debug)]
pub(crate) struct Cross {
    /// Columns (index into `Table::cols`) that describe the entity.
    pub entity: Vec<usize>,
    pub measures: Vec<String>,
    pub days: Vec<Block>,
    pub months: bool,
    /// What stands across: `Date`, `Month`, or `Group` for anything else.
    pub name: &'static str,
    /// Days that were written wrong over the list, in words.
    pub notes: Vec<String>,
}
#[derive(Clone, Debug)]
pub(crate) struct Block {
    pub key: Value,
    /// The day the heading itself says, when that was wrong.
    pub was: Option<NaiveDate>,
    /// One per measure.
    pub cols: Vec<Option<usize>>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum How {
    Full,
    DayMonth,
    MonthYear,
    Day,
    Month,
}
fn fits(w: &When, how: How) -> bool {
    let k = (w.y.is_some(), w.m.is_some(), w.d.is_some());
    !w.span
        && w.week.is_none()
        && match how {
            How::Full => k == (true, true, true),
            How::DayMonth => k == (false, true, true),
            How::MonthYear => k == (true, true, false),
            How::Month => k == (false, true, false),
            How::Day => k == (false, false, true),
        }
}
/// One heading cell read one way.
fn read(v: &Value, how: How, us: bool) -> Option<When> {
    match v {
        Value::Date(_) | Value::DateTime(_) => {
            let d = v.as_date()?;
            (how == How::Full).then(|| When {
                y: Some(d.year()),
                m: Some(d.month()),
                d: Some(d.day()),
                ..Default::default()
            })
        }
        Value::Int(i @ 1..=31) => (how == How::Day).then_some(When {
            d: Some(*i as u32),
            ..Default::default()
        }),
        Value::Text(t) => {
            let r = readings(t);
            let of: Vec<&When> = r.iter().filter(|w| fits(w, how)).collect();
            of.iter()
                .find(|w| w.us == us)
                .or(of.first())
                .map(|w| (*w).clone())
        }
        _ => None,
    }
}

pub(crate) fn find(g: &Grid, t: &Table, ctx: &Ctx) -> Option<Cross> {
    let depth = t.cols.first()?.levels.len();
    let mut best: Option<(usize, Cross)> = None;
    for k in 0..depth {
        for how in [
            How::Full,
            How::DayMonth,
            How::MonthYear,
            How::Day,
            How::Month,
        ] {
            for us in [false, true] {
                if let Some(c) = try_level(g, t, ctx, k, how, us) {
                    // `01/02` over a sheet for February is no 2nd of January
                    let own = |b: &&Block| {
                        b.key
                            .as_date()
                            .is_some_and(|d| ctx.m.is_none_or(|m| m == d.month()))
                    };
                    let good = !us || c.days.iter().filter(own).count() * 10 >= c.days.len() * 9;
                    let n = c
                        .days
                        .iter()
                        .map(|b| b.cols.iter().flatten().count())
                        .sum::<usize>()
                        * 1000
                        + c.days.len();
                    if good && best.as_ref().is_none_or(|b| n > b.0) {
                        best = Some((n, c));
                    }
                }
            }
        }
    }
    best.map(|b| b.1).or_else(|| groups(t))
}

fn try_level(g: &Grid, t: &Table, ctx: &Ctx, k: usize, how: How, us: bool) -> Option<Cross> {
    let mut hits: Vec<(usize, When)> = t
        .cols
        .iter()
        .enumerate()
        .filter_map(|(i, c)| read(&c.levels[k], how, us).map(|w| (i, w)))
        .collect();
    if hits.len() < 2 {
        return None;
    }
    // a month written over the days
    let over = |c: &Col| {
        c.levels
            .iter()
            .enumerate()
            .filter(|(j, _)| *j != k)
            .find_map(|(_, v)| match v {
                Value::Text(s) => readings(s)
                    .into_iter()
                    .find(|w| w.m.is_some() && w.d.is_none() && !w.span),
                Value::Date(d) => Some(When {
                    y: Some(d.year()),
                    m: Some(d.month()),
                    ..Default::default()
                }),
                _ => None,
            })
    };
    let months = matches!(how, How::Month | How::MonthYear);
    let weekdays = (0..t.cols[0].levels.len()).any(|j| {
        j != k
            && hits
                .iter()
                .filter(|(i, _)| is_weekday(&t.cols[*i].levels[j]))
                .count()
                * 2
                > hits.len()
    });
    let mut days: Vec<(usize, NaiveDate, String)> = vec![];
    // days that start late in one month and go on into the next: 26 .. 25
    let raw: Vec<u32> = hits.iter().filter_map(|h| h.1.d).collect();
    let wraps = how == How::Day
        && raw.windows(2).filter(|w| w[1] + 15 < w[0]).count() == 1
        && raw[0] > raw[raw.len() - 1]
        && raw[0] > 15;
    let mut wrapped = false;
    let mut last = (0u32, 0i32);
    let mut above = false;
    for (n, (i, w)) in hits.iter_mut().enumerate() {
        let up = if how == How::Day {
            over(&t.cols[*i])
        } else {
            None
        };
        above |= up.is_some();
        let mut m = w.m.or(up.as_ref().and_then(|u| u.m)).or(ctx.m)?;
        let mut y =
            w.y.or(up.as_ref().and_then(|u| u.y))
                .or_else(|| ctx.year_of(m));
        if wraps && up.is_none() {
            wrapped |= n > 0 && raw[n] + 15 < raw[n - 1];
            if !wrapped {
                y = y.map(|y| if m == 1 { y - 1 } else { y });
                m = if m == 1 { 12 } else { m - 1 };
            }
        }
        let mut y = y?;
        // a run of months over New Year
        if w.y.is_none() && ctx.book_year.is_none() && last.0 > 9 && m < 4 && last.1 == y {
            y += 1;
        }
        last = (m, y);
        let Some(d) = NaiveDate::from_ymd_opt(y, m, w.d.unwrap_or(1)) else {
            continue;
        };
        days.push((*i, d, w.rest.clone()));
    }
    let (notes, wrong) = if months {
        (vec![], vec![])
    } else {
        right(g, t, ctx, k, &mut days)
    };
    let mut distinct: Vec<NaiveDate> = days.iter().map(|d| d.1).collect();
    distinct.dedup();
    let steps = distinct.windows(2).filter(|w| w[1] > w[0]).count();
    if distinct.len() < 2 || steps * 10 < (distinct.len() - 1) * 8 {
        return None;
    }
    distinct.sort_unstable();
    distinct.dedup();
    let n = distinct.len();
    let near = (distinct[n - 1] - distinct[0]).num_days();
    // `Apr-26 May-26 Jun-26` is not the 26th of each month
    let count = |f: fn(&NaiveDate) -> u32| {
        distinct
            .iter()
            .map(f)
            .collect::<std::collections::BTreeSet<_>>()
            .len()
    };
    if how == How::DayMonth && count(|d| d.day()) < 3 && count(|d| d.month()) * 2 > n {
        return None;
    }
    // the first of every month is a month, not a day
    let months = months
        || (n >= 3 && distinct.iter().all(|d| d.day() == 1))
        || (n == 2 && how == How::Full && distinct.iter().all(|d| d.day() == 1) && near <= 31);
    let ok = match how {
        How::Full | How::DayMonth => n >= 3 || months || near <= 4,
        How::MonthYear => n >= 2,
        How::Month => n >= 3 && distinct.windows(2).all(|w| (w[1] - w[0]).num_days() <= 31),
        How::Day => {
            let first = raw.iter().min().copied().unwrap_or(9);
            let most = raw.iter().max().copied().unwrap_or(0);
            n >= 3
                && (first == 1 || most >= 28 || weekdays || above)
                && (n >= 5 || above || weekdays || ctx.m.is_some())
        }
    };
    if !ok {
        return None;
    }
    // many dates far apart in time are not days of one list
    if near > 31 * (n as i64 + 2) {
        return None;
    }
    // what the column measures: every other heading over it
    let first = days[0].0;
    let names: Vec<(usize, NaiveDate, String)> = days
        .iter()
        .map(|(i, d, rest)| {
            let mut parts: Vec<String> = vec![];
            for (j, v) in t.cols[*i].levels.iter().enumerate() {
                if j == k || v.is_blank() || is_weekday(v) {
                    continue;
                }
                let s = show(v);
                let is_time = matches!(v, Value::Date(_))
                    || readings(&s)
                        .iter()
                        .any(|w| w.m.is_some() && w.rest.is_empty());
                if !is_time && !parts.iter().any(|p| text::norm(p) == text::norm(&s)) {
                    parts.push(s);
                }
            }
            if !rest.is_empty() {
                parts.push(original(&show(&t.cols[*i].levels[k]), rest));
            }
            (*i, *d, parts.join(" / "))
        })
        .collect();
    let mut measures: Vec<(String, usize)> = vec![];
    for (_, _, m) in &names {
        match measures
            .iter_mut()
            .find(|x| text::norm(&x.0) == text::norm(m) || text::alike(&x.0, m) > 0.85)
        {
            Some(x) => x.1 += 1,
            None => measures.push((m.clone(), 1)),
        }
    }
    // a heading that stands under one day only is a total at the end
    if n >= 3 {
        let most = measures.iter().map(|m| m.1).max().unwrap_or(1);
        measures.retain(|m| m.1 * 10 > most * 3 || most <= 1);
    }
    // the same first words over every column say nothing
    let mut list: Vec<String> = measures.into_iter().map(|m| m.0).collect();
    let keys = list.clone();
    if list.len() > 1 {
        while let Some(p) = list[0].split_once(" / ").map(|p| p.0.to_string() + " / ") {
            if !list.iter().all(|m| m.starts_with(&p)) {
                break;
            }
            for m in &mut list {
                *m = m[p.len()..].to_string();
            }
        }
    }
    if list.len() > 40 {
        return None;
    }
    let mut blocks: Vec<Block> = distinct
        .iter()
        .map(|d| Block {
            key: Value::Date(*d),
            was: None,
            cols: vec![None; list.len()],
        })
        .collect();
    let mut used = vec![];
    for (i, d, m) in &names {
        let Some(j) = keys
            .iter()
            .position(|x| text::norm(x) == text::norm(m) || text::alike(x, m) > 0.85)
        else {
            continue;
        };
        let Some(b) = blocks.iter_mut().find(|b| b.key == Value::Date(*d)) else {
            continue;
        };
        if b.cols[j].is_none() {
            b.cols[j] = Some(*i);
            b.was = b.was.or(wrong.iter().find(|w| w.0 == *i).map(|w| w.1));
            used.push(*i);
        }
    }
    for m in &mut list {
        if m.is_empty() {
            *m = if value_is_text(g, t, &used) {
                "Status".into()
            } else {
                "Value".into()
            };
        }
    }
    let entity: Vec<usize> = (0..t.cols.len())
        .filter(|i| !used.contains(i))
        .filter(|i| {
            let c = &t.cols[*i];
            let name = heading(c);
            let sums = t
                .body
                .iter()
                .filter(|l| g.sheet.get(l.r, c.c).is_some_and(|x| x.formula.is_some()))
                .count()
                * 2
                > t.body.len();
            let after = *i > first;
            !(after
                && (sums
                    || text::total(&name) > 0
                    || name.is_empty()
                    || names.iter().any(|n| n.0 == *i)))
        })
        .collect();
    if entity.is_empty() {
        return None;
    }
    Some(Cross {
        entity,
        measures: list,
        days: blocks,
        months,
        name: if months { "Month" } else { "Date" },
        notes,
    })
}
/// Puts days right that cannot stand between their neighbours. Returns what was changed, in words.
fn right(
    g: &Grid,
    t: &Table,
    ctx: &Ctx,
    k: usize,
    days: &mut Vec<(usize, NaiveDate, String)>,
) -> (Vec<String>, Vec<(usize, NaiveDate)>) {
    let mut notes = vec![];
    let mut wrong = vec![];
    let at = |i: usize| {
        let c = &t.cols[i];
        let r = t.head.and_then(|h| {
            (h.0..=h.1).find(|r| {
                g.at(*r, c.c)
                    .is_some_and(|x| show(&x.0.value) == show(&c.levels[k]))
            })
        });
        let name = &g.sheet.name;
        match r {
            Some(r) => format!("{name}!{}", crate::formula::a1(r, c.c)),
            None => format!("{name}, column {}", crate::formula::letters(c.c)),
        }
    };
    // columns that stand under one day
    let runs = |days: &[(usize, NaiveDate, String)]| {
        let mut v: Vec<(usize, usize)> = vec![];
        for (i, d) in days.iter().enumerate() {
            match v.last_mut() {
                Some(r) if days[r.0].1 == d.1 && days[i - 1].0 + 1 == d.0 => r.1 = i + 1,
                _ => v.push((i, i + 1)),
            }
        }
        v
    };
    let now = runs(days);
    let mut d: Vec<NaiveDate> = now.iter().map(|r| days[r.0].1).collect();
    for (i, was) in crate::blocks::settle(&mut d, ctx) {
        let (a, b) = now[i];
        for x in &mut days[a..b] {
            x.1 = d[i];
            wrong.push((x.0, was));
        }
        notes.push(crate::blocks::note(&at(days[a].0), was, d[i]));
    }
    let now = runs(days);
    let mut widths: Vec<usize> = now.iter().map(|r| r.1 - r.0).collect();
    widths.sort_unstable();
    let width = widths.get(widths.len() / 2).copied().unwrap_or(1);
    if now.len() < 4 {
        return (notes, wrong);
    }
    let mut more = vec![];
    for i in 0..now.len() - 1 {
        let ((a, b), (c, _)) = (now[i], now[i + 1]);
        let (one, two) = (days[a].1, days[c].1);
        if (two - one).num_days() != 2 {
            continue;
        }
        let day = one + Duration::days(1);
        if b - a == width * 2 {
            // the same day twice
            for x in &mut days[a + width..b] {
                x.1 = day;
                wrong.push((x.0, one));
            }
            notes.push(crate::blocks::note(&at(days[a + width].0), one, day));
        } else if days[c].0 - days[b - 1].0 == width + 1 {
            // a heading that is no day at all
            let first = days[b - 1].0 + 1;
            let v = &t.cols[first].levels[k];
            if v.is_blank() || is_weekday(v) || text::total(&show(v)) > 0 {
                continue;
            }
            more.extend((first..days[c].0).map(|i| (i, day, String::new())));
            notes.push(format!(
                "{} is no day; read as {}, between its neighbours.",
                at(first),
                day.format("%d/%m/%Y")
            ));
        }
    }
    days.extend(more);
    days.sort_by_key(|d| d.0);
    (notes, wrong)
}
/// Wards, shops or machines side by side, each with the same measures under it.
fn groups(t: &Table) -> Option<Cross> {
    let depth = t.cols.first()?.levels.len();
    if depth < 2 {
        return None;
    }
    let mut runs: Vec<(String, Vec<usize>)> = vec![];
    for (i, c) in t.cols.iter().enumerate() {
        let (top, sub) = (show(&c.levels[depth - 2]), show(&c.levels[depth - 1]));
        if top.is_empty() || sub.is_empty() || top == sub {
            continue;
        }
        match runs.last_mut() {
            Some(r) if r.0 == top && r.1.last() == Some(&(i - 1)) => r.1.push(i),
            _ => runs.push((top, vec![i])),
        }
    }
    let under = |r: &(String, Vec<usize>)| {
        r.1.iter()
            .map(|i| text::norm(&show(&t.cols[*i].levels[depth - 1])))
            .collect::<Vec<_>>()
    };
    let main = runs
        .iter()
        .map(under)
        .max_by_key(|u| runs.iter().filter(|r| under(r) == *u).count())?;
    runs.retain(|r| under(r) == main);
    // kinds of movement are measures of one thing, not things
    let movement = |s: &str| {
        s.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .any(|w| {
                [
                    "issue", "rece", "recd", "rcvd", "open", "clos", "balance", "inward",
                    "outward", "produc", "reject", "loss", "return", "purchase", "sale", "total",
                    "despatch", "dispatch", "plan", "actual", "target", "stock", "consum",
                    "transfer", "order", "ship", "credit", "debit",
                ]
                .iter()
                .any(|m| w.starts_with(m))
                    || matches!(w, "in" | "out" | "cr" | "dr" | "op" | "cl" | "bal" | "rec")
            })
    };
    let mut names: Vec<String> = runs.iter().map(|r| text::norm(&r.0)).collect();
    names.sort();
    names.dedup();
    if main.len() < 2
        || runs.len() < 3
        || names.len() != runs.len()
        || runs.iter().any(|r| movement(&r.0))
    {
        return None;
    }
    let first = runs[0].1[0];
    let used: Vec<usize> = runs.iter().flat_map(|r| r.1.clone()).collect();
    let entity: Vec<usize> = (0..first).collect();
    // what stands behind the groups belongs to the whole line; keep it only when it could be typed
    let behind = (0..t.cols.len())
        .filter(|i| *i > first && !used.contains(i))
        .count();
    if entity.is_empty() || entity.len() > 3 || behind > runs.len() {
        return None;
    }
    let measures = runs[0]
        .1
        .iter()
        .map(|i| show(&t.cols[*i].levels[depth - 1]))
        .collect();
    let days = runs
        .iter()
        .map(|r| Block {
            key: Value::text(&r.0),
            was: None,
            cols: r.1.iter().map(|i| Some(*i)).collect(),
        })
        .collect();
    Some(Cross {
        entity,
        measures,
        days,
        months: false,
        name: "Group",
        notes: vec![],
    })
}
/// What the lists with names across of one workbook have in common.
pub(crate) struct Names {
    entity: Vec<String>,
    measures: Vec<String>,
}
impl Names {
    pub fn of(t: &Table, c: &Cross) -> Option<Self> {
        let norm = |i: &usize| text::norm(&heading(&t.cols[*i]));
        (c.name == "Group").then(|| Names {
            entity: c.entity.iter().map(norm).collect(),
            measures: c.measures.iter().map(|m| text::norm(m)).collect(),
        })
    }
}
/// A block for one or two names that stands alone, below or beside those of `like`.
pub(crate) fn alone(t: &Table, like: &Names) -> Option<Cross> {
    let n = like.entity.len();
    let w = like.measures.len();
    let head = |i: usize| text::norm(&heading(&t.cols[i]));
    if t.cols.len() < n + w || (0..n).any(|i| head(i) != like.entity[i]) {
        return None;
    }
    let rest: Vec<usize> = (n..t.cols.len()).collect();
    let cross = |days: Vec<Block>, measures: Vec<String>| Cross {
        entity: (0..n).collect(),
        measures,
        days,
        months: false,
        name: "Group",
        notes: vec![],
    };
    let block = |name: &str, cols: &[usize]| Block {
        key: Value::text(name),
        was: None,
        cols: cols.iter().map(|i| Some(*i)).collect(),
    };
    let short = |s: &str| {
        s.chars().any(|c| c.is_alphabetic())
            && s.split_whitespace().count() < 5
            && text::total(s) == 0
    };
    // the name in a line over the block
    if rest.len() == w && rest.iter().zip(&like.measures).all(|(i, m)| head(*i) == *m) {
        let name = t.titles.first().filter(|s| short(s))?;
        let words = rest.iter().map(|i| heading(&t.cols[*i])).collect();
        return Some(cross(vec![block(name, &rest)], words));
    }
    // the name in the headings
    if rest.len() % w != 0 {
        return None;
    }
    let depth = t.cols[0].levels.len();
    let under = |i: usize| show(&t.cols[i].levels[depth - 1]);
    let over = |i: usize| (0..depth - 1).rev().map(move |k| &t.cols[i].levels[k]);
    let name = |i: usize| over(i).map(show).find(|s| !s.is_empty());
    let mut days = vec![];
    for cols in rest.chunks(w) {
        let who = name(cols[0]).filter(|s| short(s))?;
        let good = cols
            .iter()
            .zip(&like.measures)
            .all(|(i, m)| text::norm(&under(*i)) == *m && name(*i).is_none_or(|x| x == who));
        if !good {
            return None;
        }
        days.push(block(&who, cols));
    }
    Some(cross(days, rest[..w].iter().map(|i| under(*i)).collect()))
}
fn value_is_text(g: &Grid, t: &Table, cols: &[usize]) -> bool {
    let mut n = [0usize; 4];
    for l in t.body.iter().take(300) {
        for c in cols.iter().take(40) {
            n[g.class_at(l.r, t.cols[*c].c) as usize] += 1;
        }
    }
    n[Class::Text as usize] > n[Class::Num as usize]
}
fn is_weekday(v: &Value) -> bool {
    match v {
        Value::Text(t) => {
            text::weekday(t).is_some()
                || matches!(
                    t.trim(),
                    "M" | "T" | "W" | "F" | "S" | "Th" | "Tu" | "Su" | "Sa" | "We" | "Mo" | "Fr"
                )
        }
        _ => false,
    }
}
/// The words of `rest` as they are written in the heading.
fn original(full: &str, rest: &str) -> String {
    let want: Vec<&str> = rest.split(' ').collect();
    let got: Vec<&str> = full
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| want.contains(&w.to_lowercase().as_str()))
        .collect();
    if got.is_empty() {
        rest.to_string()
    } else {
        got.join(" ")
    }
}
pub(crate) fn show(v: &Value) -> String {
    match v {
        Value::Text(t) => t.split_whitespace().collect::<Vec<_>>().join(" "),
        Value::Int(i) => i.to_string(),
        Value::Num(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Date(_) | Value::DateTime(_) => v
            .as_date()
            .map_or(String::new(), |d| d.format("%d/%m/%Y").to_string()),
        Value::Null => String::new(),
    }
}
/// The heading as people read it.
pub(crate) fn heading(c: &Col) -> String {
    let mut parts: Vec<String> = vec![];
    for v in &c.levels {
        let s = show(v);
        if !s.is_empty() && parts.last() != Some(&s) {
            parts.push(s);
        }
    }
    parts.join(" / ")
}
/// Monday of a numbered week.
pub(crate) fn week_start(y: i32, w: u32) -> Option<NaiveDate> {
    NaiveDate::from_isoywd_opt(y, w, chrono::Weekday::Mon).or_else(|| {
        NaiveDate::from_ymd_opt(y, 1, 1)?.checked_add_signed(Duration::weeks(w as i64 - 1))
    })
}
