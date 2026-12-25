//! Which days a workbook covers. A few mistyped dates after its last day, or one line in a month nobody
//! wrote, do not make it cover those days: a day counts by how many lines the workbook usually has and
//! by how many the SELECT gives for it.
use chrono::{Datelike, Days, NaiveDate};
use std::collections::BTreeMap;

/// One day: rows of the SELECT, those among them that are in the workbook, lines of the workbook that
/// say this day, and those among them that no row of another day belongs to.
#[derive(Clone, Copy, Debug, Default)]
pub struct Count {
    pub made: usize,
    pub both: usize,
    pub said: usize,
    pub sure: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Why {
    Before,
    After,
    Gap,
    Part,
}
#[derive(Clone, Debug)]
struct Left {
    from: NaiveDate,
    to: NaiveDate,
    why: Why,
    sum: Count,
    /// Lines there would usually be.
    usual: f64,
}
#[derive(Clone, Debug, Default)]
pub struct Cover {
    left: Vec<Left>,
    /// First and last day covered.
    ends: Option<(NaiveDate, NaiveDate)>,
    /// So few of the days kept aside are covered that they prove nothing.
    pub nothing_kept: bool,
}

/// How likely `k` or fewer are where `e` are usual.
fn as_few(k: usize, e: f64) -> f64 {
    let mut t = (-e).exp();
    let mut s = t;
    for i in 1..=k {
        t *= e / i as f64;
        s += t;
    }
    s
}
/// Three days with lines of their own: the workbook goes on, by another rule.
const GOES_ON: usize = 3;

impl Cover {
    pub fn new(days: &BTreeMap<NaiveDate, Count>, monthly: bool, cut: Option<NaiveDate>) -> Cover {
        let mut out = Cover::default();
        let d: Vec<(NaiveDate, Count)> = days.iter().map(|x| (*x.0, *x.1)).collect();
        let own = |c: &Count| c.both > 0 || c.sure > 0;
        let (Some(a), Some(z)) = (
            d.iter().position(|x| own(&x.1)),
            d.iter().rposition(|x| own(&x.1)),
        ) else {
            return out;
        };
        let busy: Vec<usize> = (a..=z).filter(|i| d[*i].1.made > 0).collect();
        // of the rows of the SELECT, how many the workbook has; and how many lines on such a day
        let sum = |v: &[usize], f: &dyn Fn(&Count) -> usize| v.iter().map(|i| f(&d[*i].1)).sum();
        let (made, both): (usize, usize) = (sum(&busy, &|c| c.made), sum(&busy, &|c| c.both));
        let share = both as f64 / made.max(1) as f64;
        let kind = |i: usize| match monthly {
            true => 0,
            false => d[i].0.weekday().num_days_from_monday() as usize,
        };
        let mut usual = [(0.0, 0.0, 0.0); 7];
        for i in &busy {
            let u = &mut usual[kind(*i)];
            u.0 += d[*i].1.both as f64;
            u.1 += d[*i].1.made as f64;
            u.2 += 1.0;
        }
        let lines = |i: usize| usual[kind(i)].0 / f64::max(usual[kind(i)].2, 1.0);
        let rows = |i: usize| usual[kind(i)].1 / f64::max(usual[kind(i)].2, 1.0);
        // lines to be expected on a day, by the workbook's habit and by the SELECT, whichever is less
        let expect = |i: usize| lines(i).min(share * d[i].1.made as f64);
        let thin = |i: usize| d[i].1.both as f64 <= 0.25 * expect(i);
        let left = |v: &[usize], from, to, why| Left {
            from,
            to,
            why,
            sum: Count {
                made: sum(v, &|c| c.made),
                both: sum(v, &|c| c.both),
                said: sum(v, &|c| c.said),
                sure: sum(v, &|c| c.sure),
            },
            usual: v.iter().map(|i| expect(*i)).sum(),
        };
        let few = |v: &[usize], chance: f64| {
            let l = left(v, d[0].0, d[0].0, Why::Gap);
            let on = v.iter().filter(|i| d[**i].1.both > 0).count();
            on < GOES_ON
                && l.sum.both as f64 <= 0.1 * l.usual
                && as_few(l.sum.both, l.usual) < chance
        };

        // both ends
        // a few lines on each of many days up to the end are a workbook that goes on
        let runs = |v: &mut dyn Iterator<Item = &usize>| {
            v.take_while(|i| thin(**i))
                .filter(|i| d[**i].1.both > 0)
                .count()
                >= GOES_ON
        };
        let (on_start, on_end) = (runs(&mut busy.iter()), runs(&mut busy.iter().rev()));
        let last = (1..if on_end { 0 } else { busy.len() })
            .find(|k| thin(busy[*k]) && few(&busy[*k..], 1e-3))
            .unwrap_or(busy.len());
        let first = (0..if on_start { 0 } else { last.saturating_sub(1) })
            .rev()
            .find(|k| thin(busy[*k]) && few(&busy[..=*k], 1e-3))
            .map_or(0, |k| k + 1);
        let core = &busy[first..last];
        let (from, to) = match (core.first(), core.last()) {
            (Some(x), Some(y)) => (*x, *y),
            _ => (a, z),
        };
        let has = |v: &[usize]| v.iter().any(|i| d[*i].1.made > 0);
        let before: Vec<usize> = (0..from).collect();
        if has(&before) {
            let (x, y) = (d[0].0, d[from].0 - Days::new(1));
            out.left.push(left(&before, x, y, Why::Before));
        }
        out.ends = Some((d[from].0, d[to].0));

        // gaps
        let mut pause: Vec<i64> = (from..=to)
            .filter(|i| d[*i].1.said > 0)
            .collect::<Vec<_>>()
            .windows(2)
            .map(|w| (d[w[1]].0 - d[w[0]].0).num_days())
            .collect();
        pause.sort_unstable();
        let pause = pause.get(pause.len().saturating_sub(1) * 9 / 10).copied();
        let pause = pause.unwrap_or(1);
        let mut short: Vec<Vec<usize>> = vec![];
        let mut k = 0;
        while k < core.len() {
            let n = core[k..].iter().take_while(|i| thin(**i)).count();
            if n == 0 {
                k += 1;
                continue;
            }
            let v = &core[k..k + n];
            let x = if k > 0 { d[core[k - 1]].0 } else { d[v[0]].0 };
            let y = core.get(k + n).map_or(d[v[n - 1]].0, |i| d[*i].0);
            k += n;
            let long = (y - x).num_days();
            let gap = if monthly {
                long > 59
            } else {
                n >= 5 && long > 7.max(3 * pause)
            };
            if gap && few(v, 1e-4) {
                let (x, y) = (x + Days::new(1), y - Days::new(1));
                out.left.push(left(v, x, y, Why::Gap));
            } else if !monthly
                && n < 5
                && v.iter().all(|i| {
                    lines(*i) >= 5.0
                        && d[*i].1.both as f64 <= 0.1 * lines(*i)
                        && (d[*i].1.made as f64) < 3.0 * rows(*i)
                        && as_few(d[*i].1.both, expect(*i)) < 1e-3
                })
            {
                short.push(v.to_vec());
            }
        }
        // single days of a busy workbook: forgotten when they are few and no kind of day
        let single: Vec<usize> = short.iter().flatten().copied().collect();
        let same = |n: usize, f: &dyn Fn(NaiveDate) -> u32| {
            single.len() >= n && single.iter().all(|i| f(d[*i].0) == f(d[single[0]].0))
        };
        if single.len() <= (core.len() / 20).max(1)
            && !same(2, &|x| x.day())
            && !same(3, &|x| x.weekday().num_days_from_monday())
        {
            for v in &short {
                let (x, y) = (d[v[0]].0, d[v[v.len() - 1]].0);
                out.left.push(left(v, x, y, Why::Gap));
            }
        }

        // the first or the last day was not written whole
        for (i, on) in [(from, on_start), (to, on_end)] {
            let c = d[i].1;
            let whole = c.both as f64 >= 0.8 * expect(i);
            if !whole && !on && !out.skips(d[i].0) && from != to {
                out.left.push(left(&[i], d[i].0, d[i].0, Why::Part));
            }
        }
        let after: Vec<usize> = (to + 1..d.len()).collect();
        if has(&after) {
            let (x, y) = (d[to].0 + Days::new(1), d[d.len() - 1].0);
            out.left.push(left(&after, x, y, Why::After));
        }
        out.left.sort_by_key(|l| l.from);

        if let Some(cut) = cut {
            let kept = |i: &&usize| d[**i].0 >= cut;
            let good = core
                .iter()
                .filter(kept)
                .filter(|i| d[**i].1.both > 0 && !out.skips(d[**i].0))
                .count();
            // months are few; a day more or less says little
            let gone = after.iter().filter(kept).count() + busy[last..].iter().filter(kept).count();
            let half = out.left.iter().any(|l| l.why == Why::Part && l.to >= cut);
            out.nothing_kept =
                good == 0 && (gone > 0 || half) || good < 3 && gone > 2 * good && !monthly;
        }
        out
    }
    pub fn skips(&self, d: NaiveDate) -> bool {
        self.left.iter().any(|l| d >= l.from && d <= l.to)
    }
    /// First and last day covered, single days left out or not.
    pub fn ends(&self) -> Option<(NaiveDate, NaiveDate)> {
        self.ends
    }
    /// Which days were left out and why, one line each.
    pub fn told(&self, monthly: bool) -> Vec<String> {
        let lines = |n: usize| match n {
            0 => "no line".to_string(),
            1 => "1 line".into(),
            n => format!("{n} lines"),
        };
        let mut out = vec![];
        for l in self.left.iter().filter(|l| l.sum.made > l.sum.both) {
            let c = l.sum;
            let when = match (l.from == l.to, monthly) {
                (_, true)
                    if l.from.format("%Y-%m").to_string() == l.to.format("%Y-%m").to_string() =>
                {
                    l.from.format("%Y-%m").to_string()
                }
                (_, true) => format!("{} to {}", l.from.format("%Y-%m"), l.to.format("%Y-%m")),
                (true, _) => l.from.to_string(),
                _ => format!("{} to {}", l.from, l.to),
            };
            let typed = c.said.saturating_sub(c.sure);
            let place = match l.why {
                Why::Before => "earlier date",
                Why::After => "later date",
                _ => "date there",
            };
            let slips = match typed {
                0 => String::new(),
                1 => format!("; its one {place} is mistyped"),
                n => format!(
                    "; its {n} {} are mistyped",
                    place.replacen("date", "dates", 1)
                ),
            };
            let there = match c.both {
                0 => String::new(),
                n => format!(
                    " ({} there, where about {:.0} are usual)",
                    lines(n),
                    l.usual
                ),
            };
            let (a, z) = self.ends.unwrap_or((l.from, l.to));
            let why = match l.why {
                Why::Before => format!("the workbook begins on {a}{there}{slips}"),
                Why::After => format!("the workbook ends on {z}{there}{slips}"),
                Why::Gap => format!(
                    "the workbook has {} there, where about {:.0} are usual{slips}",
                    lines(c.both),
                    l.usual
                ),
                Why::Part => format!("only partly written, {} of {}", c.both, c.made),
            };
            out.push(format!("{when}, {} rows: {why}", c.made - c.both));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn day(i: u64) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 4, 1).unwrap() + Days::new(i)
    }
    /// 90 days; `f`: rows of the SELECT, and how many of them are in the workbook.
    fn book(f: impl Fn(u64) -> (usize, usize)) -> BTreeMap<NaiveDate, Count> {
        (0..90)
            .map(|i| {
                let (made, both) = f(i);
                let c = Count {
                    made,
                    both,
                    said: both,
                    sure: both,
                };
                (day(i), c)
            })
            .collect()
    }
    fn skipped(b: &BTreeMap<NaiveDate, Count>) -> Vec<u64> {
        let c = Cover::new(b, false, Some(day(68)));
        assert!(!c.nothing_kept);
        (0..90).filter(|i| c.skips(day(*i))).collect()
    }
    #[test]
    fn few_lines_after_the_end_do_not_cover_a_day() {
        let mut b = book(|i| if i < 84 { (50, 49) } else { (50, 0) });
        for i in [84, 86, 89] {
            // typed wrong: their rows are those of earlier days
            b.get_mut(&day(i)).unwrap().said = 2;
        }
        assert_eq!(skipped(&b), (84..90).collect::<Vec<_>>());
        let t = Cover::new(&b, false, None).told(false);
        assert!(
            t[0].contains("ends on 2026-06-23; its 6 later dates are mistyped"),
            "{t:?}"
        );
        // really of that day, but two of fifty
        let c = b.get_mut(&day(86)).unwrap();
        (c.both, c.sure) = (2, 2);
        assert_eq!(skipped(&b), (84..90).collect::<Vec<_>>());
        // the same at the start and in the middle
        let b = book(|i| match i {
            0..=4 => (50, (i == 2) as usize),
            40..=50 => (50, (i == 45) as usize * 2),
            _ => (50, 50),
        });
        assert_eq!(skipped(&b), (0..5).chain(40..51).collect::<Vec<_>>());
    }
    #[test]
    fn a_book_that_goes_on_by_another_rule_covers_its_days() {
        // two lines of fifty a day from some day on; ten times the rows from some day on
        let b = book(|i| if i < 75 { (50, 50) } else { (50, 2) });
        assert_eq!(skipped(&b), Vec::<u64>::new());
        let b = book(|i| if i < 75 { (5, 5) } else { (60, 5) });
        assert_eq!(skipped(&b), Vec::<u64>::new());
    }
    #[test]
    fn sparse_books_do_not_hide_wrong_rows() {
        // the rule gives twice or five times the lines, which come and go: 0 to 3 a day
        for (more, salt) in (1..5).flat_map(|m| (0..20).map(move |s| (m, s))) {
            let b = book(|i| {
                let h = |k: u64| (i * 7919 + k * 104729 + salt * 15485863) % 997 % 4;
                let both = h(1).saturating_sub(1) as usize;
                (
                    both + (0..more).map(|k| h(k + 2) as usize).sum::<usize>(),
                    both,
                )
            });
            let n: usize = skipped(&b).iter().map(|i| b[&day(*i)].made).sum();
            let all: usize = b.values().map(|c| c.made).sum();
            assert!(n * 20 <= all, "{more} {salt}: {n} of {all}");
        }
    }
    #[test]
    fn single_days() {
        let b = book(|i| (40, if i == 33 { 0 } else { 40 }));
        assert_eq!(skipped(&b), [33]);
        // every Sunday, or every first of the month: a rule
        let b = book(|i| (40, if i % 7 == 4 { 0 } else { 40 }));
        assert_eq!(skipped(&b), Vec::<u64>::new());
        let b = book(|i| (40, if day(i).day() == 1 { 0 } else { 40 }));
        assert!(skipped(&b).len() <= 1);
    }
}
