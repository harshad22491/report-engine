//! Lists with a total after each month, week or fortnight: where each of those parts begins and ends.
use super::*;
use chrono::Duration;

/// The stretch of time that every total of a list adds up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Span {
    Month,
    Day,
    Half,
    Ten,
    /// First day of the week, from Monday.
    Week(u32),
    Quarter,
    /// First month of the year.
    Year(u32),
}
impl Span {
    /// The first day of the stretch that `d` lies in.
    pub fn start(self, d: NaiveDate) -> NaiveDate {
        let day = |n: u32| d.with_day(n).unwrap_or(d);
        let month = |back: u32| {
            let n = d.year() * 12 + d.month0() as i32 - back as i32;
            NaiveDate::from_ymd_opt(n.div_euclid(12), n.rem_euclid(12) as u32 + 1, 1).unwrap_or(d)
        };
        match self {
            Span::Month => day(1),
            Span::Day => d,
            Span::Half => day(if d.day() < 16 { 1 } else { 16 }),
            Span::Ten => day(match d.day() {
                1..=10 => 1,
                11..=20 => 11,
                _ => 21,
            }),
            Span::Week(w) => {
                let back = (d.weekday().num_days_from_monday() + 7 - w) % 7;
                d - Duration::days(back as i64)
            }
            Span::Quarter => month(d.month0() % 3),
            Span::Year(m) => month((d.month() + 12 - m) % 12),
        }
    }
    /// How a text names it.
    pub fn period(self) -> Period {
        match self {
            Span::Day => Period::Day,
            Span::Week(_) => Period::Week,
            Span::Year(_) => Period::Year,
            _ => Period::Month,
        }
    }
}
/// A part of a list with its own total.
#[derive(Clone, Debug)]
pub(crate) struct Stretch {
    pub start: NaiveDate,
    pub body: Vec<crate::detect::Line>,
    /// Whether a total follows it.
    pub closed: bool,
}

/// The records between two totals, with the day of each.
fn cuts(f: &Flat, sheet: &crate::Sheet, j: usize) -> Vec<(Vec<usize>, Vec<Option<NaiveDate>>)> {
    let value = |r: u32| sheet.get(r, f.fields[j].c).map(|x| &x.value);
    let us = f.table.body.iter().find_map(|l| match value(l.r)? {
        Value::Text(t) => text::order_proof(t),
        _ => None,
    });
    let own = |i: usize| match value(f.table.body[i].r)? {
        Value::Text(t) => text::full_date(t, us == Some(true))?.as_date(),
        v => v.as_date(),
    };
    // a day that is written once holds for the rows below it
    let mut days: Vec<Option<NaiveDate>> = (0..f.table.body.len()).map(own).collect();
    if days.iter().flatten().count() * 4 >= days.len() {
        for i in 1..days.len() {
            if value(f.table.body[i].r).is_none_or(|v| v.is_blank()) {
                days[i] = days[i - 1];
            }
        }
    }
    let body = &f.table.body;
    let mut out: Vec<(Vec<usize>, Vec<Option<NaiveDate>>)> = vec![];
    for i in 0..body.len() {
        let cut = i > 0
            && f.table
                .totals
                .iter()
                .any(|t| *t > body[i - 1].r && *t < body[i].r);
        if i == 0 || cut {
            out.push((vec![], vec![]));
        }
        if let Some(l) = out.last_mut() {
            l.0.push(i);
            l.1.push(days[i]);
        }
    }
    out
}
/// The stretch most of the days lie in; `None` when more than a few lie elsewhere.
fn most(s: Span, days: &[Option<NaiveDate>]) -> Option<NaiveDate> {
    let mut n: BTreeMap<NaiveDate, usize> = BTreeMap::new();
    for d in days.iter().flatten() {
        *n.entry(s.start(*d)).or_default() += 1;
    }
    let all: usize = n.values().sum();
    let (d, k) = n.into_iter().max_by_key(|x| x.1)?;
    (k == all || k * 20 >= all * 19 || all >= 5 && k + 1 == all).then_some(d)
}
fn usable(f: &Flat) -> bool {
    f.cross.is_none() && f.said.is_empty()
}
/// What the totals of a list add up, and the field with the day: every part lies in one stretch, and no two in the same.
/// Every stretch that would do, the likeliest first; `None` when the list has several totals that follow no calendar.
pub(crate) fn all(f: &Flat, on: &crate::Sheet) -> Option<Vec<(Span, usize)>> {
    if !usable(f) || f.table.totals.is_empty() || f.table.body.is_empty() {
        return Some(vec![]);
    }
    // the sheet is a stretch of its own
    let sheet = f.period.as_ref().map(|p| p.0);
    let inside = |s: &Span| match sheet {
        Some(Period::Day) => false,
        Some(Period::Week) => *s == Span::Day,
        Some(Period::Month) => !matches!(s, Span::Month | Span::Quarter | Span::Year(_)),
        Some(Period::Year) => !matches!(s, Span::Year(_)),
        None => true,
    };
    let mut kinds = vec![Span::Month, Span::Day, Span::Half, Span::Ten];
    kinds.extend([0, 6, 5, 4, 3, 2, 1].map(Span::Week));
    kinds.push(Span::Quarter);
    kinds.extend([1, 4, 7, 10].map(Span::Year));
    kinds.retain(inside);
    let n = f.table.body.len();
    let mut several = false;
    for j in (0..f.fields.len()).filter(|j| !f.fields[*j].derived) {
        let parts = cuts(f, on, j);
        let dated = parts.iter().flat_map(|p| &p.1).flatten().count();
        if dated * 10 < n * 7 {
            continue;
        }
        if parts.len() < 2 {
            // one part so far: its total says what it is
            let days = &parts[0].1;
            let said = |s: &&Span| {
                let to = f.table.totals.iter();
                let texts = to
                    .filter_map(|r| on.index.get(r))
                    .flat_map(|k| &on.rows[*k].cells);
                most(**s, days).is_some_and(|d| {
                    let mut t = texts.filter_map(|x| match &x.value {
                        Value::Text(t) => Some(t),
                        _ => None,
                    });
                    t.any(|t| names(**s, t, d))
                })
            };
            return Some(
                kinds
                    .iter()
                    .find(said)
                    .map(|s| (*s, j))
                    .into_iter()
                    .collect(),
            );
        }
        let fits = |s: &&Span| {
            let on: Option<Vec<NaiveDate>> = parts.iter().map(|p| most(**s, &p.1)).collect();
            let single = |p: &(Vec<usize>, Vec<Option<NaiveDate>>)| {
                let d: BTreeSet<_> = p.1.iter().flatten().collect();
                d.len() == 1
            };
            // a week that begins on a day of its own takes more to believe
            let odd = matches!(s, Span::Week(1..=5)) && parts.len() < 4;
            !odd && on.is_some_and(|d| d.windows(2).all(|w| w[0] < w[1]))
                && (**s != Span::Day || parts.iter().all(single))
        };
        let fit: Vec<(Span, usize)> = kinds.iter().filter(fits).map(|s| (*s, j)).collect();
        if !fit.is_empty() {
            return Some(fit);
        }
        several = true;
    }
    (!several).then(Vec::new)
}
/// `June total`, `Month total`.
fn names(s: Span, t: &str, d: NaiveDate) -> bool {
    const MONTH: [&str; 10] = [
        "month", "monthly", "mahina", "mahine", "masik", "mois", "mensual", "mensal", "monat",
        "bulan",
    ];
    const WEEK: [&str; 8] = [
        "week", "weekly", "hafta", "saptahik", "semana", "semaine", "woche", "minggu",
    ];
    let low = t.to_lowercase();
    let has = |l: &[&str]| {
        low.split(|c: char| !c.is_alphanumeric())
            .any(|w| l.contains(&w))
    };
    match s {
        Span::Month => {
            has(&MONTH)
                || low
                    .split(|c: char| !c.is_alphabetic())
                    .any(|w| text::month_word(w, d.month(), d.month(), false).is_some())
        }
        Span::Week(0) => has(&WEEK),
        Span::Half => has(&["fortnight", "fortnightly"]),
        _ => false,
    }
}
/// The parts of a list, from the top, for a stretch and a field known from it or its sister sheets.
pub(crate) fn stretches(f: &Flat, on: &crate::Sheet, s: Span, j: usize) -> Option<Vec<Stretch>> {
    if !usable(f) || j >= f.fields.len() {
        return None;
    }
    let parts = cuts(f, on, j);
    let count = parts.len();
    let mut out: Vec<Stretch> = vec![];
    for (k, (rows, days)) in parts.into_iter().enumerate() {
        let start = most(s, &days)?;
        let body: Vec<_> = rows.iter().map(|i| f.table.body[*i].clone()).collect();
        let end = body.last()?.r;
        let closed = k + 1 < count || f.table.totals.iter().any(|t| *t > end);
        out.push(Stretch {
            start,
            body,
            closed,
        });
    }
    out.windows(2)
        .all(|w| w[0].start < w[1].start)
        .then_some(out)
}
