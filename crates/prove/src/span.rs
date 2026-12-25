//! The dates a list really covers, whatever single dates in it were mistyped.
use chrono::{Datelike, Days, Months, NaiveDate};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug)]
pub struct Span {
    /// First and last date without the odd ones.
    pub from: NaiveDate,
    pub to: NaiveDate,
    /// Per line: its date lies far from those of the lines around it, or alone at the far end.
    pub odd: Vec<bool>,
    /// Per line: its date; of an odd line, and one without a date, that of the line above.
    pub near: Vec<Option<NaiveDate>>,
}

fn middle(v: &mut [i64]) -> i64 {
    v.sort_unstable();
    v.get(v.len() / 2).copied().unwrap_or(0)
}

/// The dates of a list. Where every sheet is a month, a date well outside the month is a slip.
pub fn span_of(reg: &find::reg::Reg) -> Option<Span> {
    let mut d = reg.d.clone();
    let mut slip = vec![];
    if reg.day.is_some_and(|f| !reg.f[f].derived) {
        let mut sheets: BTreeMap<&str, Vec<(usize, NaiveDate)>> = BTreeMap::new();
        for (l, d) in reg.d.iter().enumerate() {
            if let Some(d) = d {
                sheets.entry(reg.sheet(l)).or_default().push((l, *d));
            }
        }
        sheets.retain(|_, v| v.len() >= 5);
        let month = |v: &Vec<(usize, NaiveDate)>| {
            let mut n: BTreeMap<NaiveDate, usize> = BTreeMap::new();
            v.iter()
                .filter_map(|x| x.1.with_day(1))
                .for_each(|m| *n.entry(m).or_default() += 1);
            let (m, k) = n.into_iter().max_by_key(|x| x.1)?;
            (k * 10 >= v.len() * 9).then_some(m)
        };
        let of: Vec<(NaiveDate, &Vec<(usize, NaiveDate)>)> = sheets
            .values()
            .filter_map(|v| Some((month(v)?, v)))
            .collect();
        let kinds: BTreeSet<NaiveDate> = of.iter().map(|x| x.0).collect();
        if kinds.len() >= 2 && kinds.len() == sheets.len() {
            for (m, v) in of {
                let end = m + Months::new(1);
                // days close by may be right: the last sheet is written on, a night is booked the day after
                let near = Days::new(10);
                slip.extend(
                    v.iter()
                        .filter(|x| x.1 + near < m || x.1 >= end + near)
                        .map(|x| x.0),
                );
            }
        }
    }
    slip.iter().for_each(|l| d[*l] = None);
    let mut s = span(&d)?;
    slip.iter().for_each(|l| s.odd[*l] = true);
    Some(s)
}
/// `d`: the report date of each line, in the order of the workbook.
pub fn span(d: &[Option<NaiveDate>]) -> Option<Span> {
    let zero = NaiveDate::from_ymd_opt(2000, 1, 1).unwrap();
    let v: Vec<(usize, i64)> = d
        .iter()
        .enumerate()
        .filter_map(|(l, d)| Some((l, ((*d)? - zero).num_days())))
        .collect();
    if v.is_empty() {
        return None;
    }
    let n = v.len();
    let mut odd = vec![false; d.len()];
    if n >= 8 {
        for i in 0..n {
            let a = i.saturating_sub(5).min(n.saturating_sub(11));
            let mut w: Vec<i64> = (a..(a + 11).min(n))
                .filter(|j| *j != i)
                .map(|j| v[j].1)
                .collect();
            let m = middle(&mut w);
            let mut far: Vec<i64> = w.iter().map(|x| (x - m).abs()).collect();
            let spread = middle(&mut far);
            // the first lines of a new month at the end are no mistake
            let begins =
                i + 3 >= n && v[..i].iter().all(|x| x.1 <= v[i].1) && v[i].1 - v[i - 1].1 <= 45;
            odd[v[i].0] = (v[i].1 - m).abs() > (8 * spread).max(20) && !begins;
        }
        // lists in no order of dates: a few lines alone at the far end
        loop {
            let mut s: Vec<(i64, usize)> =
                v.iter().filter(|x| !odd[x.0]).map(|x| (x.1, x.0)).collect();
            s.sort_unstable();
            let mut gaps: Vec<i64> = s
                .windows(2)
                .map(|w| w[1].0 - w[0].0)
                .filter(|g| *g > 0)
                .collect();
            let wide = (4 * middle(&mut gaps)).max(45);
            let few = (s.len() / 100).max(1);
            let low = (1..=few.min(s.len().saturating_sub(1)))
                .rev()
                .find(|k| s[*k].0 - s[*k - 1].0 > wide);
            let high = (1..=few.min(s.len().saturating_sub(1)))
                .rev()
                .find(|k| s[s.len() - *k].0 - s[s.len() - *k - 1].0 > wide);
            if low.is_none() && high.is_none() {
                break;
            }
            s[..low.unwrap_or(0)].iter().for_each(|x| odd[x.1] = true);
            s[s.len() - high.unwrap_or(0)..]
                .iter()
                .for_each(|x| odd[x.1] = true);
        }
    }
    let day = |x: i64| match x >= 0 {
        true => zero + Days::new(x as u64),
        false => zero - Days::new(x.unsigned_abs()),
    };
    let good = || v.iter().filter(|x| !odd[x.0]).map(|x| x.1);
    let (from, to) = (day(good().min()?), day(good().max()?));
    let first = v.iter().find(|x| !odd[x.0]).map(|x| day(x.1));
    let mut last = first;
    let near = (0..d.len())
        .map(|l| {
            if !odd[l] {
                last = d[l].or(last);
            }
            last
        })
        .collect();
    Some(Span {
        from,
        to,
        odd,
        near,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn day(i: u64) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 4, 1).unwrap() + Days::new(i)
    }
    fn list(per: usize, days: u64) -> Vec<Option<NaiveDate>> {
        (0..days).flat_map(|d| vec![Some(day(d)); per]).collect()
    }
    #[test]
    fn odd_dates_do_not_stretch_it() {
        for per in [1, 3, 8] {
            let mut d = list(per, 90);
            d[10] = Some(day(10 / per as u64 + 365));
            d[40] = Some(day(40 / per as u64 + 61));
            d[41] = d[40].map(|x| x - Days::new(365 * 2));
            let s = span(&d).unwrap();
            assert_eq!((s.from, s.to), (day(0), day(89)), "{per}");
            let odd: Vec<usize> = (0..d.len()).filter(|i| s.odd[*i]).collect();
            assert_eq!(odd, [10, 40, 41], "{per}");
            assert!(s.near[40].unwrap() <= day(41));
        }
    }
    #[test]
    fn honest_lists_have_none() {
        // one line a month, eight a month, a new month begun, a month left out, no order at all
        let month = |m: u32| NaiveDate::from_ymd_opt(2026, m, 1);
        let a: Vec<_> = (1..=10).map(month).collect();
        let b: Vec<_> = (1..=9).flat_map(|m| vec![month(m); 8]).collect();
        let mut c = b.clone();
        c.push(month(10));
        let mut e = list(4, 30);
        e.extend((62..90).flat_map(|d| vec![Some(day(d)); 4]));
        let f: Vec<_> = (0..200).map(|i| Some(day(i * 37 % 91))).collect();
        for (k, d) in [a, b, c, e, f].iter().enumerate() {
            let s = span(d).unwrap();
            assert!(!s.odd.contains(&true), "{k}: {:?}", s.odd);
        }
    }
    #[test]
    fn far_ends_of_a_list_in_no_order() {
        let mut d: Vec<_> = (0..300).map(|i| Some(day(i * 37 % 91))).collect();
        d[100] = Some(day(900));
        let s = span(&d).unwrap();
        assert_eq!(s.to, day(90));
        assert!(s.odd[100]);
    }
}
