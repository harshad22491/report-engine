//! Do the misses, or the lines too many and too few, belong to a few values: two workers, one branch, three
//! documents? Slips of the hand lie anywhere; what gathers under a few values from some day on has a reason
//! that somebody at the client knows.
use chrono::NaiveDate;
use find::cell::{Key, BLANK};
use std::collections::{BTreeMap, HashMap};

/// One heading and what each thing has under it.
pub struct Group {
    pub field: usize,
    pub key: bool,
    pub of: Vec<Key>,
}
/// One value under which the wrong ones gather.
#[derive(Clone, Debug)]
pub struct One {
    pub key: Key,
    pub wrong: usize,
    /// First day of the stretch where most are wrong.
    pub from: NaiveDate,
    pub to: NaiveDate,
    /// Right ones before that stretch: the value was fine, then something changed.
    pub before: usize,
    /// The value itself is new: nothing at all has it in the first weeks.
    pub new: bool,
    /// No sign that it ended.
    pub still: bool,
}
#[derive(Clone, Debug)]
pub struct Few {
    pub field: usize,
    pub values: Vec<One>,
    /// How many different values there are.
    pub of: usize,
    /// Each value lives for a short part of the time only: documents, not codes.
    pub papers: bool,
}
impl Few {
    pub fn from(&self) -> NaiveDate {
        self.values.iter().map(|v| v.from).min().unwrap_or_default()
    }
    pub fn has(&self, k: &Key) -> bool {
        self.values.iter().any(|v| v.key == *k)
    }
}
/// Beyond this the wrong ones do not gather by chance, whatever was tried.
const SURE: f64 = 1e-3;
/// More values than this under a heading that is no key are no groups.
const SHORT: usize = 60;

/// `k` or more of `n`, each with the chance `p`: exact.
pub fn tail(k: usize, n: usize, p: f64) -> f64 {
    if k == 0 {
        return 1.0;
    }
    let mut ln = 0.0;
    for i in 0..k {
        ln += ((n - i) as f64 / (i + 1) as f64).ln() + p.ln();
    }
    let mut term = (ln + (n - k) as f64 * (1.0 - p).ln()).exp();
    let mut sum = 0.0;
    for i in k..=n {
        sum += term;
        term *= (n - i) as f64 / (i + 1) as f64 * p / (1.0 - p);
        if term < sum * 1e-9 {
            break;
        }
    }
    sum.min(1.0)
}
/// The stretch of days where wrong ones outweigh the right ones most: from, to, wrong and right ones in it.
fn stretch(days: &BTreeMap<NaiveDate, (i64, i64)>) -> Option<(NaiveDate, NaiveDate, i64, i64)> {
    let mut best: Option<(i64, NaiveDate, NaiveDate, i64, i64)> = None;
    let mut now: Option<(i64, NaiveDate, i64, i64)> = None;
    for (d, (bad, good)) in days {
        let v = match now {
            Some((s, a, b, g)) if s > 0 => (s + bad - good, a, b + bad, g + good),
            _ => (bad - good, *d, *bad, *good),
        };
        now = Some(v);
        if best.is_none_or(|b| v.0 > b.0) {
            best = Some((v.0, v.1, *d, v.2, v.3));
        }
    }
    best.map(|b| (b.1, b.2, b.3, b.4))
}
/// From some day on far more are wrong than before it and than elsewhere (`p`), though not most: the day.
fn risen(days: &BTreeMap<NaiveDate, (i64, i64)>, p: f64, tried: usize) -> Option<NaiveDate> {
    let sum =
        |r: &mut dyn Iterator<Item = &(i64, i64)>| r.fold((0, 0), |s, c| (s.0 + c.0, s.1 + c.1));
    let starts: Vec<NaiveDate> = days.iter().filter(|d| d.1 .0 > 0).map(|d| *d.0).collect();
    let mut best: Option<(f64, NaiveDate)> = None;
    for a in &starts {
        let (b0, g0) = sum(&mut days.range(..*a).map(|d| d.1));
        let (b1, g1) = sum(&mut days.range(*a..).map(|d| d.1));
        if b1 < 3 || b1 * 6 < b1 + g1 || b0 + g0 < 10 || b0 * 4 > b1 {
            continue;
        }
        let own = (b0 as f64 + 1.0) / ((b0 + g0) as f64 + 2.0);
        let q = tail(b1 as usize, (b1 + g1) as usize, own.max(p));
        if q * ((tried * starts.len()) as f64) < SURE && best.is_none_or(|b| q < b.0) {
            best = Some((q, *a));
        }
    }
    best.map(|b| b.1)
}
/// `days` per value. Since `cut` most of the few wrong ones are with some of the values, which had hardly any
/// before: too few for each by itself, but not together.
fn together(
    values: &HashMap<Key, BTreeMap<NaiveDate, (i64, i64)>>,
    cut: NaiveDate,
    groups: usize,
) -> Vec<Key> {
    let sum = |d: &BTreeMap<NaiveDate, (i64, i64)>, new: bool| {
        let r = d.iter().filter(|x| (*x.0 >= cut) == new);
        r.fold((0, 0), |s, c| (s.0 + c.1 .0, s.1 + c.1 .0 + c.1 .1))
    };
    let mut v: Vec<(Key, (i64, i64), (i64, i64))> = values
        .iter()
        .map(|(k, d)| (*k, sum(d, true), sum(d, false)))
        .filter(|v| v.1 .1 > 0)
        .collect();
    let (all, of) = v.iter().fold((0, 0), |s, x| (s.0 + x.1 .0, s.1 + x.1 .1));
    v.sort_by_key(|x| (-x.1 .0, x.0));
    let most = 4.min(v.len() / 6);
    let (mut hits, mut n, mut ways) = (0, 0, 1.0);
    let mut old = (0, 0);
    let mut best: Option<(f64, usize)> = None;
    for j in 0..most {
        let (_, new, was) = v[j];
        if new.0 < 2 {
            break;
        }
        (hits, n) = (hits + new.0, n + new.1);
        old = (old.0 + was.0, old.1 + was.1);
        ways *= (v.len() - j) as f64 / (j + 1) as f64;
        // hardly any before, or not there before
        let less = old.1 == 0 || old.1 >= 10 && old.0 * n * 4 <= hits * old.1;
        if hits < 5 || hits * 10 < all * 6 || !less {
            continue;
        }
        let p =
            ways * (most * groups) as f64 * tail(hits as usize, all as usize, n as f64 / of as f64);
        if p < SURE && best.is_none_or(|b| p < b.0) {
            best = Some((p, j + 1));
        }
    }
    let n = best.map_or(0, |b| b.1);
    v[..n].iter().map(|v| v.0).collect()
}
/// The heading whose few values have most of what is wrong. `day`: things without one are left out.
/// `cut`: the first of the dates kept aside.
pub fn whose(
    groups: &[Group],
    bad: &[bool],
    day: &[Option<NaiveDate>],
    cut: Option<NaiveDate>,
) -> Option<Few> {
    let there: Vec<usize> = (0..bad.len()).filter(|i| day[*i].is_some()).collect();
    let all = there.iter().filter(|i| bad[**i]).count();
    if all < 3 {
        return None;
    }
    let first = there.iter().filter_map(|i| day[*i]).min()?;
    let last = there.iter().filter_map(|i| day[*i]).max()?;
    let span = (last - first).num_days();
    let mut of: Vec<(usize, HashMap<Key, (usize, usize)>)> = vec![];
    for (g, x) in groups.iter().enumerate() {
        let mut c: HashMap<Key, (usize, usize)> = HashMap::new();
        for i in there.iter().filter(|i| x.of[**i] != BLANK) {
            let e = c.entry(x.of[*i]).or_default();
            e.0 += bad[*i] as usize;
            e.1 += 1;
        }
        if c.len() >= 3 && (x.key || c.len() <= SHORT) {
            of.push((g, c));
        }
    }
    let of_groups = of.len();
    let tried: usize = of.iter().map(|x| x.1.len()).sum();
    let mut out: Option<(usize, Few)> = None;
    for (g, count) in &of {
        let x = &groups[*g];
        // a word of another column must say it more clearly than the key
        let tried = if x.key { tried } else { tried * 100 };
        let (mut hits, mut n) = (all, there.len());
        let mut left: Vec<(Key, usize, usize)> = count
            .iter()
            .filter(|c| c.1 .0 >= 3)
            .map(|(k, c)| (*k, c.0, c.1))
            .collect();
        // the densest first, each against all that is left
        left.sort_by(|a, b| {
            (b.1 * a.2)
                .cmp(&(a.1 * b.2))
                .then((b.1, a.0).cmp(&(a.1, b.0)))
        });
        let mut values = vec![];
        let mut by: HashMap<Key, BTreeMap<NaiveDate, (i64, i64)>> = HashMap::new();
        for i in there.iter().filter(|i| x.of[**i] != BLANK) {
            let days = by.entry(x.of[*i]).or_default();
            let e = days.entry(day[*i].unwrap_or(first)).or_default();
            if bad[*i] {
                e.0 += 1
            } else {
                e.1 += 1
            }
        }
        for (k, wrong, of) in left {
            let rest = (hits - wrong) as f64 + 1.0;
            let p = rest / ((n - of) as f64 + 2.0);
            if p >= 1.0 || tail(wrong, of, p) * tried as f64 >= SURE {
                continue;
            }
            let days = &by[&k];
            let good = |r: &mut dyn Iterator<Item = &(i64, i64)>| r.map(|c| c.1).sum::<i64>();
            // here and there is a careless hand; one paper on one day was forgotten
            let most = stretch(days).filter(|(from, to, b, g)| {
                let on = days.range(from..=to).filter(|d| d.1 .0 > 0).count();
                *b >= 3 && on >= 3 && g <= b && b * 2 >= wrong as i64
            });
            let (from, to, few) = match most {
                Some((from, to, ..)) => (from, to, 3),
                None => match risen(days, p, tried) {
                    Some(from) => {
                        let to = *days.iter().rfind(|d| d.1 .0 > 0).map_or(&from, |d| d.0);
                        let g = good(&mut days.range(from..=to).map(|d| d.1));
                        (from, to, 3 + 2 * g / wrong as i64)
                    }
                    None => continue,
                },
            };
            let before = good(&mut days.range(..from).map(|d| d.1)) as usize;
            let after = good(&mut days.iter().filter(|d| *d.0 > to).map(|d| d.1));
            let new = |d: &BTreeMap<NaiveDate, (i64, i64)>| {
                let own = d.keys().next().map_or(0, |d| (*d - first).num_days());
                own > (span / 10).max(14)
            };
            hits -= wrong;
            n -= of;
            values.push(One {
                key: k,
                wrong,
                from,
                to,
                before,
                new: new(days),
                still: after < few && (last - to).num_days() <= (span / 10).max(14),
            });
        }
        if let (true, Some(c)) = (values.is_empty(), cut) {
            for k in together(&by, c, if x.key { of_groups } else { of_groups * 100 }) {
                let d = &by[&k];
                let mut on = d.range(c..).filter(|d| d.1 .0 > 0).map(|d| *d.0);
                let Some(from) = on.next() else { continue };
                values.push(One {
                    key: k,
                    wrong: d.range(c..).map(|d| d.1 .0).sum::<i64>() as usize,
                    from,
                    to: on.next_back().unwrap_or(from),
                    before: d.range(..from).map(|d| d.1 .1).sum::<i64>() as usize,
                    new: false,
                    still: true,
                });
            }
        }
        if values.is_empty() {
            continue;
        }
        values.sort_by_key(|v| (std::cmp::Reverse(v.wrong), v.from, v.key));
        let covered: usize = values.iter().map(|v| v.wrong).sum();
        let mut long: Vec<i64> = {
            let mut ends: HashMap<Key, (NaiveDate, NaiveDate)> = HashMap::new();
            for i in there.iter().filter(|i| x.of[**i] != BLANK) {
                let d = day[*i].unwrap_or(first);
                let e = ends.entry(x.of[*i]).or_insert((d, d));
                *e = (e.0.min(d), e.1.max(d));
            }
            ends.values().map(|e| (e.1 - e.0).num_days()).collect()
        };
        long.sort_unstable();
        let few = Few {
            field: x.field,
            papers: long.len() >= 40 && long[long.len() / 2] * 2 < span,
            of: count.len(),
            values,
        };
        // the most of it, by the fewest values, a key first
        let better = out.as_ref().is_none_or(|(c, o)| {
            let own = groups.iter().any(|g| g.field == o.field && g.key);
            let (a, b) = (covered, *c);
            match a.max(b) * 9 > a.min(b) * 10 {
                true => a > b,
                false => {
                    // three documents that share a word are three documents
                    let n = |f: &Few, key: bool| f.values.len() + if key { 0 } else { 3 };
                    (n(&few, x.key), std::cmp::Reverse(a)) < (n(o, own), std::cmp::Reverse(b))
                }
            }
        });
        if better {
            out = Some((covered, few));
        }
    }
    out.map(|o| o.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use find::cell::key;
    use model::Value;
    fn day(i: usize) -> Option<NaiveDate> {
        NaiveDate::from_ymd_opt(2026, 4, 1).map(|d| d + chrono::Days::new(i as u64))
    }
    /// 100 days with 20 codes each; `wrong` says which are.
    fn of(wrong: impl Fn(usize, usize) -> bool) -> Option<Few> {
        let all: Vec<(usize, usize)> = (0..100)
            .flat_map(|d| (0..20).map(move |c| (d, c)))
            .collect();
        let g = Group {
            field: 0,
            key: true,
            of: all.iter().map(|x| key(&Value::Int(x.1 as i64))).collect(),
        };
        let bad: Vec<bool> = all.iter().map(|x| wrong(x.0, x.1)).collect();
        let days: Vec<_> = all.iter().map(|x| day(x.0)).collect();
        whose(&[g], &bad, &days, day(80))
    }
    #[test]
    fn two_codes_from_some_day_on() {
        let slip = |d: usize, c: usize| (d * 20 + c) % 97 == 0;
        let f = of(|d, c| slip(d, c) || d >= 85 && (c == 3 || c == 7) && d % 4 != 0).unwrap();
        assert_eq!(f.values.len(), 2);
        assert!(f.values.iter().all(|v| v.still && v.before >= 80));
        assert_eq!(Some(f.from()), day(85));
        assert!(!f.papers);
        // over again since: told, no question for the days to come
        let f = of(|d, c| slip(d, c) || (30..40).contains(&d) && c == 3).unwrap();
        assert!(!f.values[0].still);
        // slips anywhere, a careless hand, one bad day
        assert!(of(slip).is_none());
        assert!(of(|d, c| slip(d, c) || c == 3 && d % 9 == 0).is_none());
        assert!(of(|d, _| d == 50).is_none());
        // now and then, but only since some day
        let f = of(|d, c| slip(d, c) || d >= 80 && c == 3 && d % 3 == 0).unwrap();
        assert!(f.values[0].still && f.from() >= day(80).unwrap());
    }
    #[test]
    fn together_though_few() {
        let f = |c: usize| {
            of(move |d, k| {
                (d * 20 + k) % 401 == 0 || d >= c && (k == 3 && d % 5 == 0 || k == 8 && d % 6 == 0)
            })
        };
        assert_eq!(f(80).unwrap().values.len(), 2);
        // the same two all the time
        assert!(f(0).is_none());
    }
    #[test]
    fn exact() {
        assert!((tail(2, 3, 0.5) - 0.5).abs() < 1e-9);
        assert!((tail(1, 10, 0.1) - (1.0 - 0.9f64.powi(10))).abs() < 1e-9);
        assert!(tail(40, 50, 0.01) < 1e-60);
    }
}
