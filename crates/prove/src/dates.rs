//! How a SELECT must write the columns that hold dates in a form the database does not read as a date.
use crate::filed;
use crate::hint;
use chrono::{Datelike, NaiveDate};
use find::cell::{show, text_date};
use model::{Database, Kind, Value};
use source::Dialect;
use std::collections::{HashMap, HashSet};

/// (table, column) and the expression that gives its day as `2026-06-01`.
pub type Dates = HashMap<(String, String), String>;

/// The ways a day may be kept, likeliest first. The first is what everybody writes.
fn ways(c: &str) -> Vec<String> {
    let cut = |a, n| format!("substr({c}, {a}, {n})");
    let by = |y: &str, m: &str, d: &str| format!("({y} || '-' || {m} || '-' || {d})");
    let month = |a| {
        format!("printf('%02d', (instr('janfebmaraprmayjunjulaugsepoctnovdec', lower(substr({c}, {a}, 3))) + 2) / 3)")
    };
    vec![
        format!("date({c})"),
        by(&cut(1, 4), &cut(5, 2), &cut(7, 2)),
        by(&cut(1, 4), &cut(6, 2), &cut(9, 2)),
        // a year counted from 1900: 1260601
        by(
            &format!("({c} / 10000 + 1900)"),
            &format!("printf('%02d', {c} / 100 % 100)"),
            &format!("printf('%02d', {c} % 100)"),
        ),
        by(&cut(7, 4), &cut(4, 2), &cut(1, 2)),
        by(&cut(7, 4), &cut(1, 2), &cut(4, 2)),
        by(&format!("'20' || {}", cut(7, 2)), &cut(4, 2), &cut(1, 2)),
        by(&format!("'20' || {}", cut(7, 2)), &cut(1, 2), &cut(4, 2)),
        by(&cut(8, 4), &month(4), &cut(1, 2)),
        by(&format!("'20' || {}", cut(8, 2)), &month(4), &cut(1, 2)),
        format!("date({c}, 'unixepoch')"),
        format!("date({c} / 1000, 'unixepoch')"),
        // days counted as Excel does
        format!("date({c} + 2415018.5)"),
    ]
}
/// Is it a day, and one of our time?
fn day(v: &Value) -> Option<NaiveDate> {
    let d = NaiveDate::parse_from_str(show(v).get(..10)?, "%Y-%m-%d").ok()?;
    (1950..2100).contains(&d.year()).then_some(d)
}
/// The columns of dates for which `date(x)` gives nothing or another day. Each expression was tried in the
/// database on up to 400 values.
pub fn columns(s: &mut dyn source::Source, db: &Database) -> Dates {
    let mut out = HashMap::new();
    let dialect = s.dialect();
    let sqlite = dialect == Dialect::Sqlite;
    for t in &db.tables {
        for c in &t.columns {
            let full = || c.cells.iter().filter(|v| !v.is_blank());
            let read = matches!(c.kind, Kind::Date | Kind::DateTime);
            let n = full().count();
            // the day first or the month first? Whichever gives more dates; equal is not known
            let us = |v: &&Value| match v {
                Value::Text(t) => text_date(t, true),
                _ => filed::as_date(v),
            };
            let (a, b): (Vec<_>, Vec<_>) = (
                full().filter_map(filed::as_date).collect(),
                full().filter_map(|v| us(&v)).collect(),
            );
            if a.len() == b.len() && a != b {
                continue;
            }
            let v = if b.len() > a.len() { b } else { a };
            let dated = v.len();
            let known: HashSet<NaiveDate> = v.into_iter().collect();
            if n == 0 || dated * 100 < n * 95 || !read && known.len() < 3 {
                continue;
            }
            let name = hint::name(dialect, &c.name);
            let e = match sqlite {
                true => tried(s, &hint::table(Dialect::Sqlite, &t.name), &name, &known),
                false => digits(dialect, &name, full()),
            };
            if let Some(e) = e {
                out.insert((t.name.clone(), c.name.clone()), e);
            }
        }
    }
    out
}
fn tried(
    s: &mut dyn source::Source,
    from: &str,
    c: &str,
    known: &HashSet<NaiveDate>,
) -> Option<String> {
    let any = NaiveDate::from_ymd_opt(2000, 1, 1)?;
    let list: Vec<String> = (ways(c).iter().enumerate())
        .map(|(i, e)| format!("'d' || {e} AS e{i}"))
        .collect();
    let q = format!(
        "SELECT {} FROM (SELECT DISTINCT {c} FROM {from} WHERE {c} IS NOT NULL AND trim({c}) NOT IN ('', '0') LIMIT 400) x",
        list.join(", ")
    );
    let r = s.select(&q, any, any).ok()?;
    let n = r.table.rows;
    let right = |i: usize| {
        let cells = r.table.columns.get(i).map_or(&[][..], |c| &c.cells);
        let d = cells.iter().filter_map(|v| {
            let t = show(v);
            day(&Value::text(t.strip_prefix('d')?))
        });
        d.filter(|d| known.contains(d)).count()
    };
    let best = (0..list.len()).find(|i| n > 0 && right(*i) * 100 >= n * 95)?;
    (best > 0).then(|| ways(c).swap_remove(best))
}
/// Other databases have real dates; `20260601` in a text or a number is what remains.
fn digits<'a>(d: Dialect, c: &str, mut cells: impl Iterator<Item = &'a Value>) -> Option<String> {
    let eight = |v: &Value| {
        let t = show(v);
        !matches!(v, Value::Date(_) | Value::DateTime(_))
            && t.trim().len() == 8
            && t.trim().bytes().all(|b| b.is_ascii_digit())
    };
    if !cells.all(eight) {
        return None;
    }
    Some(match d {
        Dialect::SqlServer => format!("TRY_CONVERT(date, CONVERT(varchar(8), {c}), 112)"),
        Dialect::Postgres => format!("to_date({c}::text, 'YYYYMMDD')"),
        _ => format!("STR_TO_DATE({c}, '%Y%m%d')"),
    })
}
