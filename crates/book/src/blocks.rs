//! What the line over a block says of the rows under it, and dates that must run one after another.
use crate::cross::{show, Ctx};
use crate::text::{self, readings};
use chrono::{Datelike, Duration, NaiveDate};
use model::Value;

/// `Route 7  Date: 01/07/2026`: a day (or month) and a name.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Mark {
    pub day: Option<NaiveDate>,
    pub month: Option<NaiveDate>,
    /// `01/08/2026 to 10/08/2026`
    pub span: Option<(NaiveDate, NaiveDate)>,
    /// What stands before the colon in `Party: X`.
    pub word: Option<String>,
    /// The text without its date, or the value behind the colon.
    pub name: String,
}
/// Fields that the lines over the blocks fill, and their values for each block.
#[derive(Clone, Debug, Default)]
pub(crate) struct Said {
    pub names: Vec<String>,
    pub values: Vec<Vec<Value>>,
    pub notes: Vec<String>,
}

const DATE_WORDS: [&str; 9] = [
    "date", "dt", "dated", "day", "on", "of", "for", "the", "month",
];

pub(crate) fn mark(v: &Value, ctx: &Ctx) -> Mark {
    if let Some(d) = v.as_date() {
        return Mark {
            day: Some(d),
            ..Default::default()
        };
    }
    let Value::Text(t) = v else {
        return Mark {
            name: show(v),
            ..Default::default()
        };
    };
    let all = readings(t);
    if all.iter().any(|w| w.span) {
        if let Some(i) = between(t, ctx) {
            let (a, b) = (
                mark(&Value::text(&t[..i]), ctx),
                mark(&Value::text(&t[i..]), ctx),
            );
            return Mark {
                span: a.day.zip(b.day),
                name: a.name,
                ..Default::default()
            };
        }
    }
    let little = |r: &str| {
        r.split(' ')
            .all(|w| w.is_empty() || DATE_WORDS.contains(&w))
    };
    let fits: Vec<_> = all
        .iter()
        .filter(|w| w.d.is_some() && w.m.is_some() && !w.span)
        // `Party 3/4` is no date
        .filter(|w| w.y.is_some() || little(&w.rest) || w.m == ctx.m)
        .collect();
    let day = fits
        .iter()
        .find(|w| ctx.m.is_some() && w.m == ctx.m)
        .or(fits.first());
    if let Some(w) = day {
        let d =
            w.m.zip(w.d)
                .and_then(|(m, d)| NaiveDate::from_ymd_opt(w.y.or(ctx.year_of(m))?, m, d));
        if d.is_some() {
            return Mark {
                day: d,
                name: left(t, &w.rest),
                ..Default::default()
            };
        }
    }
    let month = all.iter().find_map(|w| {
        (w.d.is_none() && !w.span && w.week.is_none() && little(&w.rest)).then_some(())?;
        NaiveDate::from_ymd_opt(w.y.or(ctx.year_of(w.m?))?, w.m?, 1)
    });
    let (word, name) = match t.split_once(':') {
        Some((a, b))
            if (2..=24).contains(&a.trim().len())
                && a.chars()
                    .all(|c| c.is_alphabetic() || matches!(c, ' ' | '.' | '/'))
                && !b.trim().trim_start_matches('-').is_empty() =>
        {
            (
                Some(a.trim().to_string()),
                b.trim().trim_start_matches('-').trim().to_string(),
            )
        }
        _ => (None, t.trim().trim_end_matches(':').trim().to_string()),
    };
    Mark {
        month,
        word,
        name,
        ..Default::default()
    }
}
/// Where the first of two dates in a text ends.
pub(crate) fn between(t: &str, ctx: &Ctx) -> Option<usize> {
    t.char_indices()
        .filter(|c| c.1 == ' ')
        .map(|c| c.0)
        .find(|i| {
            let one = |s: &str| {
                let r = readings(s);
                !r.iter().any(|w| w.span) && r.iter().any(|w| w.y.is_some() && w.d.is_some())
            };
            let (a, b) = t.split_at(*i);
            one(a)
                && one(b)
                && mark(&Value::text(a), ctx)
                    .day
                    .zip(mark(&Value::text(b), ctx).day)
                    .is_some_and(|(a, b)| a <= b)
        })
}
/// The words around a date as they are written, without `date` and the like.
fn left(full: &str, rest: &str) -> String {
    let mut want = rest.split(' ').peekable();
    let mut got: Vec<&str> = vec![];
    for w in full.split(|c: char| !c.is_alphanumeric()) {
        if want.peek().is_some_and(|x| *x == w.to_lowercase()) {
            want.next();
            got.push(w);
        }
    }
    let small = |w: &&str| w.is_empty() || DATE_WORDS.contains(&w.to_lowercase().as_str());
    while got.last().is_some_and(small) {
        got.pop();
    }
    let from = got.iter().position(|w| !small(w)).unwrap_or(got.len());
    got[from..].join(" ")
}

/// What a line names: the word before the colon, or its first word: `Route` of `Route 7`.
pub(crate) fn sort_of(line: &str) -> Option<String> {
    let m = mark(&Value::text(line), &Ctx::default());
    if m.day.is_some() || m.month.is_some() || m.span.is_some() {
        return Some("day".into());
    }
    if let Some(w) = m.word {
        return Some(text::norm(&w));
    }
    let (a, b) = line.trim().split_once(' ')?;
    let number = b.trim().trim_start_matches(['-', '#', ' ']);
    (number.len() <= 6 && number.starts_with(|c: char| c.is_ascii_digit()) && !page(line))
        .then(|| text::norm(a))
}
fn page(s: &str) -> bool {
    let first = s.trim().split(|c: char| !c.is_alphabetic()).next();
    first.is_some_and(|w| {
        matches!(
            w.to_lowercase().as_str(),
            "page" | "pg" | "contd" | "continued"
        )
    })
}

/// Reads the lines over the blocks of one list together. `sheet` tells the lines of one sheet from
/// those of another, `at` where each stands.
pub(crate) fn read(lines: &[Option<Value>], ctx: &[&Ctx], sheet: &[usize], at: &[String]) -> Said {
    let marks: Vec<Option<Mark>> = lines
        .iter()
        .zip(ctx)
        .map(|(l, c)| l.as_ref().filter(|v| !v.is_blank()).map(|v| mark(v, c)))
        .collect();
    let some: Vec<&Mark> = marks.iter().flatten().collect();
    let mut out = Said {
        values: vec![vec![]; lines.len()],
        ..Default::default()
    };
    if some.is_empty() {
        return out;
    }
    let share =
        |f: &dyn Fn(&Mark) -> bool| some.iter().filter(|m| f(m)).count() * 5 >= some.len() * 4;
    let days = share(&|m| m.day.is_some());
    let spans = !days && share(&|m| m.span.is_some());
    let months = !days && !spans && share(&|m| m.month.is_some());
    if days {
        let mut d: Vec<Option<NaiveDate>> = marks
            .iter()
            .map(|m| m.as_ref().and_then(|m| m.day))
            .collect();
        // each sheet runs through its own days
        let mut a = 0;
        while a < d.len() {
            let b = (a..d.len())
                .find(|i| sheet[*i] != sheet[a])
                .unwrap_or(d.len());
            let full: Vec<usize> = (a..b).filter(|i| d[*i].is_some()).collect();
            let mut run: Vec<NaiveDate> = full.iter().filter_map(|i| d[*i]).collect();
            for (k, was) in settle(&mut run, ctx[a]) {
                let i = full[k];
                d[i] = Some(run[k]);
                out.notes.push(note(&at[i], was, run[k]));
            }
            a = b;
        }
        out.names.push("Date".into());
        for (v, d) in out.values.iter_mut().zip(d) {
            v.push(d.map_or(Value::Null, Value::Date));
        }
    } else if spans {
        out.names = vec!["From".into(), "To".into()];
        for (v, m) in out.values.iter_mut().zip(&marks) {
            let s = m.as_ref().and_then(|m| m.span);
            v.push(s.map_or(Value::Null, |s| Value::Date(s.0)));
            v.push(s.map_or(Value::Null, |s| Value::Date(s.1)));
        }
    } else if months {
        out.names.push("Month".into());
        for (v, m) in out.values.iter_mut().zip(&marks) {
            let m = m.as_ref().and_then(|m| m.month);
            v.push(m.map_or(Value::Null, Value::Date));
        }
    }
    let mut names: Vec<&str> = some.iter().map(|m| m.name.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    let digits = |s: &str| s.chars().filter(|c| c.is_ascii_digit()).collect::<String>();
    let other = |a: &str, b: &str| digits(a) != digits(b) || text::alike(a, b) < 0.8;
    if some.iter().filter(|m| page(&m.name)).count() * 2 > some.len() {
        return out;
    }
    // the same words over every date say nothing
    if months || (days || spans) && !names.iter().any(|n| !n.is_empty() && other(n, names[0])) {
        return out;
    }
    let word = some[0].word.clone().filter(|w| {
        some.iter().all(|m| {
            m.word
                .as_ref()
                .is_some_and(|x| text::norm(x) == text::norm(w))
        })
    });
    let whole = word.is_none() && !days && !spans;
    out.names.push(word.unwrap_or("Section".into()));
    for ((v, m), l) in out.values.iter_mut().zip(&marks).zip(lines) {
        v.push(match (m, l) {
            (Some(_), Some(l)) if whole => l.clone(),
            (Some(m), _) if !m.name.is_empty() => Value::text(&m.name),
            _ => Value::Null,
        });
    }
    out
}
pub(crate) fn note(at: &str, was: NaiveDate, now: NaiveDate) -> String {
    format!(
        "{at} says {}, which does not fit its neighbours; read as {}.",
        was.format("%d/%m/%Y"),
        now.format("%d/%m/%Y")
    )
}

/// Dates that must run upwards. Day and month that changed places are put right when that fits the
/// period of the list; a single date out of line is a typing mistake. Returns what was changed and its old date.
pub(crate) fn settle(d: &mut [NaiveDate], ctx: &Ctx) -> Vec<(usize, NaiveDate)> {
    let was = d.to_vec();
    let up = |d: &[NaiveDate]| d.windows(2).all(|w| w[1] >= w[0]);
    let mine = |d: NaiveDate| {
        ctx.m == Some(d.month()) && ctx.year_of(d.month()).is_none_or(|y| y == d.year())
    };
    let swap = |d: NaiveDate| NaiveDate::from_ymd_opt(d.year(), d.day(), d.month());
    if d.len() >= 2 && ctx.m.is_some() {
        let new: Vec<NaiveDate> = d
            .iter()
            .map(|x| match swap(*x) {
                Some(s) if !mine(*x) && mine(s) => s,
                _ => *x,
            })
            .collect();
        let hits = |d: &[NaiveDate]| d.iter().filter(|x| mine(**x)).count();
        if new != d && up(&new) && hits(&new) * 5 >= d.len() * 4 && (hits(d) == 0 || !up(d)) {
            d.copy_from_slice(&new);
        }
    }
    let n = d.len();
    if n >= 4 {
        let keep = longest(d);
        let mut bad: Vec<usize> = (0..n).filter(|i| !keep.contains(i)).collect();
        // the first or the last one can stand far away and still be in order
        let mut steps: Vec<i64> = keep
            .windows(2)
            .map(|w| (d[w[1]] - d[w[0]]).num_days())
            .collect();
        steps.sort_unstable();
        let usual = steps.get(steps.len() * 3 / 4).copied().unwrap_or(1).max(1);
        if bad.is_empty() {
            for (i, j) in [(0, 1), (n - 1, n - 2)] {
                if (d[i] - d[j]).num_days().abs() > (usual * 6).max(20) {
                    bad.push(i);
                }
            }
        }
        if bad.len() <= (n / 10).max(1) {
            for i in bad.clone() {
                let lo = (0..i).rev().find(|k| !bad.contains(k)).map(|k| d[k]);
                let hi = (i + 1..n).find(|k| !bad.contains(k)).map(|k| d[k]);
                let lo2 = lo.unwrap_or_else(|| hi.unwrap_or(d[i]) - Duration::days(usual + 1));
                let hi2 = hi.unwrap_or_else(|| lo.unwrap_or(d[i]) + Duration::days(usual + 1));
                let near = |x: &NaiveDate| *x > lo2 && *x < hi2;
                let mut can: Vec<NaiveDate> = vec![];
                if (hi2 - lo2).num_days() == 2 {
                    can.push(lo2 + Duration::days(1));
                }
                for o in [lo, hi].into_iter().flatten() {
                    can.extend(NaiveDate::from_ymd_opt(o.year(), o.month(), d[i].day()));
                    can.extend(NaiveDate::from_ymd_opt(o.year(), d[i].month(), d[i].day()));
                }
                can.extend(swap(d[i]));
                if let Some(x) = can.into_iter().find(near) {
                    d[i] = x;
                }
            }
        }
    }
    (0..n)
        .filter(|i| d[*i] != was[*i])
        .map(|i| (i, was[i]))
        .collect()
}
/// Positions of the longest run upwards.
fn longest(d: &[NaiveDate]) -> Vec<usize> {
    let mut best: Vec<(usize, usize)> = vec![];
    for i in 0..d.len() {
        let b = (0..i)
            .filter(|j| d[*j] <= d[i])
            .max_by_key(|j| best[*j].0)
            .map_or((1, i), |j| (best[j].0 + 1, j));
        best.push(b);
    }
    let mut at = (0..d.len()).max_by_key(|i| best[*i].0).unwrap_or(0);
    let mut out = vec![at];
    while best.get(at).is_some_and(|b| b.1 != at) {
        at = best[at].1;
        out.push(at);
    }
    out.reverse();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }
    #[test]
    fn one_day_typed_wrong_is_put_right() {
        let mut days: Vec<_> = (1..=9).map(|i| d(2026, 5, i)).collect();
        days[4] = d(2010, 9, 8);
        let said = settle(&mut days, &Ctx::default());
        assert_eq!(days[4], d(2026, 5, 5));
        assert_eq!(said, vec![(4, d(2010, 9, 8))]);
    }
    #[test]
    fn days_in_order_stay() {
        let mut days = vec![d(2026, 5, 1), d(2026, 5, 9), d(2026, 6, 2)];
        assert!(settle(&mut days, &Ctx::default()).is_empty());
    }
    #[test]
    fn a_line_from_one_day_to_another() {
        let m = mark(
            &Value::text("Bill 01/08/2026 to 10/08/2026"),
            &Ctx::default(),
        );
        assert_eq!(m.span, Some((d(2026, 8, 1), d(2026, 8, 10))));
        assert_eq!(m.day, None);
    }
}
