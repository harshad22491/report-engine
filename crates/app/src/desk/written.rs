//! Where the rows of a report come from: a rule the finder made, or one SELECT somebody wrote and
//! `prove` checked against the old workbooks. Both are asked through `rows`, and only here.
use super::{Engine, Made, When};
use chrono::{Datelike, Days, Months, NaiveDate};
use find::cell::{clean, text_date};
use model::*;
use serde_json::{json, Value as Json};

#[derive(Clone, Debug)]
pub enum Basis {
    Rule(RowRule),
    Written {
        sql: WrittenSql,
        /// One entry per month: every date of the old file is the first of a month.
        monthly: bool,
    },
}
impl Basis {
    pub fn rule(&self) -> Option<&RowRule> {
        match self {
            Basis::Rule(r) => Some(r),
            _ => None,
        }
    }
    pub fn written(&self) -> Option<&WrittenSql> {
        match self {
            Basis::Written { sql, .. } => Some(sql),
            _ => None,
        }
    }
    /// People choose the rows, and the database is only asked about the ones they chose.
    pub fn by_people(&self) -> bool {
        self.written().is_some_and(|w| w.rows_by_people)
    }
}
pub fn monthly<'a>(mut days: impl Iterator<Item = &'a NaiveDate>) -> bool {
    let first = days.next().map(|d| d.day());
    first == Some(1) && days.all(|d| d.day() == 1)
}
/// The result column of the written SELECT that an expression stands for.
fn heading(e: &Expr) -> Option<&str> {
    match e {
        Expr::Col { alias, column } if alias == WrittenSql::ALIAS => Some(column),
        _ => None,
    }
}
/// Can this rule be read on these rows? A result column of a SELECT means nothing to a rule, and the reverse.
pub fn fits(basis: &Basis, e: &Expr) -> bool {
    match basis {
        Basis::Rule(_) => {
            let mut names = vec![];
            super::decide::aliases(e, &mut names);
            !names.iter().any(|n| n == WrittenSql::ALIAS)
        }
        Basis::Written { sql, .. } => {
            heading(e).is_some_and(|h| sql.columns.iter().any(|c| c.0 == h))
        }
    }
}
pub fn rows(
    engine: &mut dyn Engine,
    basis: &Basis,
    exprs: &[Expr],
    when: &When,
) -> Result<Vec<Made>, String> {
    if exprs.iter().any(|e| !fits(basis, e)) {
        return Err("A rule and the rows it is for do not belong together.".into());
    }
    let (sql, monthly) = match basis {
        Basis::Rule(rule) => return engine.rows(rule, exprs, when),
        Basis::Written { sql, monthly } => (sql, *monthly),
    };
    let (Some(from), Some(to)) = (when.dates.first(), when.dates.last()) else {
        return Ok(vec![]);
    };
    let (mut from, mut to) = (*from, *to);
    if monthly {
        from = from.with_day(1).unwrap_or(from);
        to = to.with_day(1).unwrap_or(to) + Months::new(1) - Days::new(1);
    }
    let at: Vec<usize> = exprs
        .iter()
        .filter_map(|e| {
            sql.columns
                .iter()
                .position(|c| Some(c.0.as_str()) == heading(e))
        })
        .collect();
    let made = engine.written(sql, from, to)?;
    let one = (when.dates.len() == 1).then_some(when.dates[0]);
    Ok(made
        .into_iter()
        .filter_map(|m| {
            let day = m.day.map(|d| match monthly {
                true => d.with_day(1).unwrap_or(d),
                false => d,
            });
            // A row says itself which date it is for.
            day.is_none_or(|d| when.dates.contains(&d)).then(|| Made {
                day: day.or(one),
                cells: at.iter().map(|i| m.cells[*i].clone()).collect(),
            })
        })
        .collect())
}
/// The answer of the database, with the cells in the order of `sql.columns`.
pub fn made(sql: &WrittenSql, t: &Table) -> Result<Vec<Made>, String> {
    let find = |name: &String| {
        t.columns
            .iter()
            .find(|c| &c.name == name)
            .ok_or_else(|| format!("The SELECT no longer gives the column {name}."))
    };
    let day = sql.day.as_ref().map(find).transpose()?;
    let columns: Vec<_> = sql
        .columns
        .iter()
        .map(|c| find(&c.1))
        .collect::<Result<_, _>>()?;
    (0..t.rows)
        .map(|i| {
            let day = match day {
                None => None,
                Some(c) => {
                    Some(as_day(&c.cells[i]).ok_or("A row of the SELECT has no report date.")?)
                }
            };
            Ok(Made {
                day,
                cells: columns.iter().map(|c| clean(&c.cells[i])).collect(),
            })
        })
        .collect()
}
fn as_day(v: &Value) -> Option<NaiveDate> {
    v.as_date().or_else(|| match v {
        Value::Text(t) => text_date(t, false),
        _ => None,
    })
}
/// A SELECT may write a date or a number as text. The workbook gets what the column holds.
pub fn fit(v: Value, kind: Kind) -> Value {
    let Value::Text(t) = &v else { return v };
    match kind {
        Kind::Date => text_date(t, false).map_or(v, Value::Date),
        Kind::Int | Kind::Num => match find::cell::number(&v) {
            Some(n) if n.fract() == 0.0 && n.abs() < 9e15 && !t.trim().starts_with('0') => {
                Value::Int(n as i64)
            }
            Some(n) if !t.trim().starts_with('0') || t.contains('.') => Value::Num(n),
            _ => v,
        },
        _ => v,
    }
}
/// What tells a row apart, written so that `12`, `12.0` and `"12"` are the same. None while a part is blank.
pub fn row_key(cells: &[Value]) -> Option<String> {
    let cells: Vec<Value> = cells.iter().map(clean).collect();
    if cells.is_empty() || cells.iter().any(Value::is_blank) {
        return None;
    }
    let parts: Vec<Json> = cells
        .iter()
        .map(|v| json!(format!("{:?}", find::cell::key(v))))
        .collect();
    Some(json!(parts).to_string())
}
/// The key headings as columns to ask for.
pub fn key(sql: &WrittenSql) -> Vec<Expr> {
    let named = |k: &&String| sql.columns.iter().any(|c| &&c.0 == k);
    let col = |k: &String| Expr::Col {
        alias: WrittenSql::ALIAS.into(),
        column: k.clone(),
    };
    sql.key.iter().filter(named).map(col).collect()
}
/// In words, for the Proof screen.
pub fn explain(sql: &WrittenSql) -> String {
    let key = sql.key.join(", ");
    if sql.rows_by_people {
        format!("People decide which rows there are. For a row they add, one SELECT written for this report looks the other columns up by {key}.")
    } else {
        format!("One SELECT written for this report gives the rows. A row is known by {key}. The SELECT was checked against the old workbook.")
    }
}
