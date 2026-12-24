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
}
#[derive(Clone, Debug)]
pub(crate) struct Block {
    pub day: NaiveDate,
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
                    let n = c
                        .days
                        .iter()
                        .map(|b| b.cols.iter().flatten().count())
                        .sum::<usize>();
                    if best.as_ref().is_none_or(|b| n > b.0) {
                        best = Some((n, c));
                    }
                }
            }
        }
    }
    best.map(|b| b.1)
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
    if !months && near > 31 * (n as i64 + 2) {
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
            day: *d,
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
        let Some(b) = blocks.iter_mut().find(|b| b.day == *d) else {
            continue;
        };
        if b.cols[j].is_none() {
            b.cols[j] = Some(*i);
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
    })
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
