//! Which date a book is filed by: the one whose lines lie in the month of their sheet, or that never goes back.
use crate::ties::{Items, Side};
use chrono::{Datelike, NaiveDate};
use find::cell::{number, text_date};
use find::reg::{Is, Reg};
use model::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

type Dates = [Option<NaiveDate>];

/// The month of each sheet by these dates, when every sheet is one month and no two the same.
fn months<'a>(reg: &'a Reg, d: &Dates) -> Option<BTreeMap<&'a str, NaiveDate>> {
    let mut n: BTreeMap<&str, BTreeMap<NaiveDate, usize>> = BTreeMap::new();
    for (l, d) in d.iter().enumerate() {
        if let Some(m) = d.and_then(|d| d.with_day(1)) {
            *n.entry(reg.sheet(l)).or_default().entry(m).or_default() += 1;
        }
    }
    n.retain(|_, v| v.values().sum::<usize>() >= 5);
    let of: BTreeMap<&str, NaiveDate> = n
        .iter()
        .filter_map(|(s, v)| Some((*s, *v.iter().max_by_key(|x| x.1)?.0)))
        .collect();
    let kinds: BTreeSet<&NaiveDate> = of.values().collect();
    (kinds.len() >= 2 && kinds.len() == of.len()).then_some(of)
}
/// Lines whose date lies in the month of their sheet, and all lines with a date on such a sheet.
fn inside(reg: &Reg, d: &Dates, of: &BTreeMap<&str, NaiveDate>) -> (usize, usize) {
    let (mut a, mut n) = (0, 0);
    for (l, d) in d.iter().enumerate() {
        if let (Some(d), Some(m)) = (d, of.get(reg.sheet(l))) {
            n += 1;
            a += (d.with_day(1) == Some(*m)) as usize;
        }
    }
    (a, n)
}
/// Steps down a sheet that do not go back, and all steps.
fn rising(reg: &Reg, d: &Dates) -> (usize, usize) {
    let (mut up, mut n) = (0, 0);
    let mut last: Option<(&str, NaiveDate)> = None;
    for (l, d) in d.iter().enumerate() {
        let Some(d) = *d else { continue };
        let s = reg.sheet(l);
        if let Some((_, e)) = last.filter(|x| x.0 == s) {
            n += 1;
            up += (d >= e) as usize;
        }
        last = Some((s, d));
    }
    (up, n)
}
/// The dates of a column; where it is written once for several lines, the one above.
fn dates(reg: &Reg, f: usize) -> Vec<Option<NaiveDate>> {
    let mut out: Vec<Option<NaiveDate>> = reg.f[f].y.iter().map(|v| v.as_date()).collect();
    for l in 1..out.len() {
        if reg.f[f].y[l].is_blank() && reg.sheet(l) == reg.sheet(l - 1) {
            out[l] = out[l - 1];
        }
    }
    out
}
/// The date columns of the list itself, those with a date for nearly every line.
fn own_dates<'a>(reg: &'a Reg) -> impl Iterator<Item = (usize, Vec<Option<NaiveDate>>)> + 'a {
    let own = (0..reg.f.len()).filter(|f| reg.f[*f].is == Is::Date && !reg.f[*f].derived);
    own.map(|f| (f, dates(reg, f)))
        .filter(|(_, d)| d.iter().flatten().count() * 10 >= d.len() * 9)
}
pub struct Better {
    pub field: usize,
    /// Lines in the month of their sheet by that date, by the one in use, and all.
    pub inside: (usize, usize),
    pub of: usize,
}
/// Another date of the list by which the sheets are months, when the one in use does not fit them.
pub fn by_sheets(reg: &Reg, d: &Dates) -> Option<Better> {
    let mut best: Option<Better> = None;
    for (f, y) in own_dates(reg) {
        let Some(of) = months(reg, &y) else { continue };
        let ((a, n), (b, m)) = (inside(reg, &y, &of), inside(reg, d, &of));
        let (off, out) = (n - a, m - b);
        if a * 100 >= n * 97
            && m * 10 >= n * 9
            && out >= 5
            && out * 100 >= m * 3
            && out >= off * 4
            && best.as_ref().is_none_or(|x| a > x.inside.0)
        {
            best = Some(Better {
                field: f,
                inside: (a, b),
                of: n.max(m),
            });
        }
    }
    best
}
/// The date column a list goes by: the reader's choice, unless another fits the sheets or the order
/// of the lines clearly better.
pub fn choose(reg: &Reg) -> Option<usize> {
    let day = reg.day?;
    if reg.f[day].derived {
        return Some(day);
    }
    if let Some(b) = by_sheets(reg, &reg.d) {
        return Some(b.field);
    }
    let (up, n) = rising(reg, &reg.d);
    if n < 20 || up * 100 >= n * 85 {
        return Some(day);
    }
    let all = own_dates(reg).filter(|f| f.0 != day).filter_map(|(f, d)| {
        let (up, n) = rising(reg, &d);
        (n >= 20 && up * 100 >= n * 97).then_some((up as f64 / n as f64, f))
    });
    all.max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)))
        .map_or(Some(day), |x| Some(x.1))
}

/// A date, also as numbers like 20260405 or 1260405 write it.
pub fn as_date(v: &Value) -> Option<NaiveDate> {
    if let Some(d) = v.as_date() {
        return Some(d);
    }
    let n = match v {
        Value::Text(t) if t.trim().len() >= 8 && !t.trim().bytes().all(|b| b.is_ascii_digit()) => {
            return text_date(t, false)
        }
        v => number(v).filter(|x| x.fract() == 0.0)? as i64,
    };
    let y = match n {
        19_000_101..=21_001_231 => n / 10_000,
        1_000_101..=1_391_231 => 1900 + n / 10_000,
        _ => return None,
    };
    NaiveDate::from_ymd_opt(y as i32, (n / 100 % 100) as u32, (n % 100) as u32)
}
/// Days from an end of the period that count as its edge.
const EDGE: i64 = 7;
/// Rows the workbook lacks at the ends of its period, all of them beyond every found row by another
/// date: the book is filed by that one. Its name.
pub fn other_date(r: &Items, sides: &[Side]) -> Option<String> {
    let n = r.bad.len();
    let days = r.day.iter().flatten();
    let (from, to) = (*days.clone().min()?, *days.max()?);
    let near =
        |i: usize, end: NaiveDate| r.day[i].is_some_and(|d| (d - end).num_days().abs() <= EDGE);
    let mut best: Option<(f64, String)> = None;
    let mut look = |name: String, v: Vec<Option<NaiveDate>>| {
        let good = || (0..n).filter(|i| !r.bad[*i]);
        let own = (0..n)
            .filter(|i| v[*i].is_some() && v[*i] == r.day[*i])
            .count();
        let known: Vec<NaiveDate> = good().filter_map(|i| v[i]).collect();
        if own * 100 >= n * 98 || known.len() < 10 || known.len() * 20 < good().count() * 19 {
            return;
        }
        let (lo, hi) = (*known.iter().min().unwrap(), *known.iter().max().unwrap());
        let (mut p, mut all) = (1.0, 0);
        for (end, low) in [(from, true), (to, false)] {
            let bad: Vec<usize> = (0..n).filter(|i| r.bad[*i] && near(*i, end)).collect();
            let g = good().filter(|i| near(*i, end)).count();
            let beyond = |i: &&usize| v[**i].is_some_and(|d| if low { d < lo } else { d > hi });
            let k = bad.iter().filter(beyond).count();
            let of =
                |n: usize, k: usize| (0..k).fold(1.0, |w, i| w * (n - i) as f64 / (i + 1) as f64);
            p *= of(bad.len(), k) / of(k + g, k);
            all += k;
        }
        let bad = r.bad.iter().filter(|b| **b).count();
        if all >= 3 && all * 2 >= bad && p < 1e-3 && best.as_ref().is_none_or(|b| p < b.0) {
            best = Some((p, name));
        }
    };
    for (c, name) in r.names.iter().enumerate() {
        look(
            name.clone(),
            r.cells.iter().map(|x| as_date(x[c])).collect(),
        );
    }
    for s in sides.iter().filter(|s| !s.many) {
        for (c, name) in s.columns.iter().enumerate() {
            let v = s.rows.iter().map(|x| as_date(x.first()?.get(c)?));
            look(format!("{}.{name}", s.name), v.collect());
        }
    }
    best.map(|b| b.1)
}

/// The rows (of `which`) for which another date of the same row is the one `said`, and not the column's own.
pub fn other_dates(
    r: &Items,
    sides: &[Side],
    which: &[(bool, usize)],
    said: &HashMap<usize, NaiveDate>,
) -> HashSet<usize> {
    let mut out = HashSet::new();
    for (i, (_, row)) in which.iter().enumerate() {
        let Some(d) = said.get(row) else { continue };
        let own = r.cells[i].iter().any(|v| as_date(v) == Some(*d));
        let beside = |s: &Side| {
            let first = (!s.many).then(|| s.rows[i].first()).flatten();
            first.is_some_and(|x| x.iter().any(|v| as_date(v) == Some(*d)))
        };
        if own || sides.iter().any(beside) {
            out.insert(*row);
        }
    }
    out
}

#[derive(Debug, PartialEq)]
pub enum Ends {
    Sure,
    Likely,
    No,
}
/// Do wrong lines gather at the ends of the period? `k` of `n` wrong ones and `g` of `of` right ones stand there.
pub fn at_ends(k: usize, n: usize, g: usize, of: usize) -> Ends {
    // a short period is all ends
    if k < 3 || of < 20 || g * 4 > of {
        return Ends::No;
    }
    let p = crate::ties::chance(k, n, g, of, 1);
    if k >= 5 && k * 10 >= n * 7 && p < 1e-6 {
        Ends::Sure
    } else if k * 10 >= n * 6 && p < 1e-3 {
        Ends::Likely
    } else {
        Ends::No
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wrong_lines_at_the_ends() {
        assert_eq!(at_ends(8, 9, 30, 900), Ends::Sure);
        assert_eq!(at_ends(4, 5, 30, 900), Ends::Likely);
        // spread over the period, or a period of a few days
        assert_eq!(at_ends(2, 20, 30, 900), Ends::No);
        assert_eq!(at_ends(8, 9, 300, 900), Ends::No);
    }
}
