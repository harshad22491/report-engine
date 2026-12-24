//! A finding put to work: its rows and values for any dates.
use chrono::{Datelike, NaiveDate};
use model::*;

/// The rule a field is filled with, if it is filled from the database.
pub fn expr(s: &Source) -> Option<Expr> {
    match s {
        Source::Rule(e) | Source::RuleThenTyped(e) => Some(e.clone()),
        Source::Constant(v) => Some(Expr::Const(v.clone())),
        _ => None,
    }
}
/// `dates`: only these report dates.
pub fn rows(
    db: &Database,
    f: &Finding,
    period: Period,
    dates: Option<Vec<NaiveDate>>,
) -> Result<Vec<eval::Row>, String> {
    let rule = f
        .rowset
        .as_ref()
        .ok_or("nobody knows yet which rows this report has")?;
    let fields: Vec<Expr> = f
        .fields
        .iter()
        .map(|f| expr(&f.source).unwrap_or(Expr::Const(Value::Null)))
        .collect();
    let mut opts = eval::Opts {
        dates,
        ..Default::default()
    };
    if opts.dates.is_none()
        && rule
            .day
            .as_ref()
            .is_some_and(|d| d.window == Window::SameMonth)
    {
        opts.dates = Some(
            period
                .from
                .iter_days()
                .take_while(|d| *d <= period.to)
                .filter(|d| d.day() == 1)
                .collect(),
        );
    }
    let mut rows = eval::rows(db, rule, &fields, period, &opts)?;
    for (i, c) in f.fields.iter().enumerate() {
        if let Source::RunningNumber { restart } = &c.source {
            let by = restart
                .as_ref()
                .and_then(|r| f.fields.iter().position(|x| x.heading == *r));
            let (mut k, mut last) = (0, None);
            for r in &mut rows {
                let now = match (restart, by) {
                    (None, _) => None,
                    (Some(_), Some(b)) if !matches!(r.values[b], Value::Null) => {
                        Some(format!("{:?}", r.values[b]))
                    }
                    _ => Some(format!("{}-{}", r.date.year(), r.date.month())),
                };
                k = if now == last { k + 1 } else { 1 };
                last = now;
                r.values[i] = Value::Int(k);
            }
        }
    }
    Ok(rows)
}
pub fn value(v: &Value) -> serde_json::Value {
    match v {
        Value::Null => serde_json::Value::Null,
        Value::Bool(b) => (*b).into(),
        Value::Int(i) => (*i).into(),
        Value::Num(x) => (*x).into(),
        Value::Text(t) => t.trim().into(),
        Value::Date(d) => d.to_string().into(),
        Value::DateTime(d) => d.format("%Y-%m-%dT%H:%M:%S").to_string().into(),
    }
}
pub fn json(f: &Finding, rows: &[eval::Row]) -> serde_json::Value {
    rows.iter()
        .map(|r| {
            let mut o = serde_json::Map::new();
            o.insert("report date".into(), r.date.to_string().into());
            for (c, v) in f.fields.iter().zip(&r.values) {
                o.insert(c.heading.clone(), value(v));
            }
            serde_json::Value::Object(o)
        })
        .collect::<Vec<_>>()
        .into()
}
