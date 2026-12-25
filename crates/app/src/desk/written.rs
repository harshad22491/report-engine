//! Where the rows of a report come from: a rule the finder made, or one SELECT somebody wrote and
//! `prove` checked against the old workbooks. Both are asked through `rows`, and only here.
use super::doubt::Found;
use super::proof::Habit;
use super::{Engine, Made, When};
use chrono::{Datelike, Days, Months, NaiveDate};
use find::cell::{clean, text_date};
use model::*;
use serde_json::{json, Value as Json};
use std::collections::BTreeMap;
use std::sync::Arc;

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
/// The one result column of the written SELECT that an expression stands for: itself, or in other words,
/// also only from some day on. None for anything else.
fn heading(e: &Expr) -> Option<&str> {
    fn read<'e>(e: &'e Expr, out: &mut Vec<&'e str>) -> bool {
        match e {
            Expr::Col { alias, column } if alias == WrittenSql::ALIAS => {
                out.push(column);
                true
            }
            Expr::Map { of, otherwise, .. } => {
                read(of, out) && otherwise.as_ref().is_none_or(|o| read(o, out))
            }
            Expr::Case { when, otherwise } => {
                let known = |w: &'e (Pred, Expr)| from_day(&w.0).is_some() && read(&w.1, out);
                when.iter().all(known) && read(otherwise, out)
            }
            _ => false,
        }
    }
    let mut all = vec![];
    let fine = read(e, &mut all) && all.iter().all(|h| *h == all[0]);
    fine.then(|| all[0])
}
/// `report date >= a day`, the only question a table of words asks.
fn from_day(p: &Pred) -> Option<NaiveDate> {
    match p {
        Pred::Cmp {
            left,
            op: Op::Ge,
            right,
        } => match (&**left, &**right) {
            (Expr::ReportDate, Expr::Const(Value::Date(d))) => Some(*d),
            _ => None,
        },
        _ => None,
    }
}
/// What the workbook gets for the value `v` of the SELECT. A row that says no day is one of the newest.
fn worded(e: &Expr, v: &Value, day: Option<NaiveDate>) -> Value {
    match e {
        Expr::Map {
            of,
            pairs,
            otherwise,
        } => {
            let k = find::cell::key(&worded(of, v, day));
            match pairs.iter().find(|p| find::cell::key(&p.0) == k) {
                Some(p) => p.1.clone(),
                None => (otherwise.as_ref()).map_or(Value::Null, |o| worded(o, v, day)),
            }
        }
        Expr::Case { when, otherwise } => {
            let now = |p: &Pred| from_day(p).is_some_and(|from| day.is_none_or(|d| d >= from));
            let e = when
                .iter()
                .find(|w| now(&w.0))
                .map_or(&**otherwise, |w| &w.1);
            worded(e, v, day)
        }
        _ => v.clone(),
    }
}
/// The expression reads the same result column under its newer heading.
pub fn renamed(e: &mut Expr, to: &str) {
    match e {
        Expr::Col { alias, column } if alias == WrittenSql::ALIAS => *column = to.into(),
        Expr::Map { of, otherwise, .. } => {
            renamed(of, to);
            otherwise.iter_mut().for_each(|o| renamed(o, to));
        }
        Expr::Case { when, otherwise } => {
            when.iter_mut().for_each(|w| renamed(&mut w.1, to));
            renamed(otherwise, to);
        }
        _ => {}
    }
}
/// The rule of a column, with its table of words, for the people who accept it.
pub fn in_words(sql: &WrittenSql, e: &Expr) -> Option<String> {
    fn table(e: &Expr, from: Option<NaiveDate>, out: &mut String) {
        match e {
            Expr::Map {
                pairs, otherwise, ..
            } => {
                *out += &match from {
                    Some(d) => format!("\nIn these words from {} on:", d.format("%d/%m/%Y")),
                    None => "\nIn these words:".into(),
                };
                for (a, b) in pairs {
                    *out += &format!("\n  {} -> {}", find::cell::show(a), find::cell::show(b));
                }
                *out += match otherwise {
                    Some(_) => "\n  every other value stays as it is",
                    None => "\n  every other value is left blank",
                };
            }
            Expr::Case { when, .. } => {
                for (p, e) in when {
                    table(e, from_day(p), out);
                }
                *out += "\nBefore that: as the SELECT gives it";
            }
            _ => {}
        }
    }
    let named = heading(e)?;
    let column = &sql.columns.iter().find(|c| c.0 == named)?.1;
    let mut out = format!("Column \"{column}\" of the SELECT");
    table(e, None, &mut out);
    Some(out)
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
                cells: (at.iter().zip(exprs))
                    .map(|(i, e)| worded(e, &m.cells[*i], day.or(one)))
                    .collect(),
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
pub fn fit(v: Value, habit: &Habit) -> Value {
    if let Some(width) = habit.code {
        // `42` of the database is `0042` in the workbook, and its rows are found by that.
        let digits = match &v {
            Value::Int(i) if *i >= 0 => i.to_string(),
            Value::Num(n) if *n >= 0.0 && n.fract() == 0.0 && *n < 9e15 => format!("{n:.0}"),
            Value::Text(t) if t.bytes().all(|b| b.is_ascii_digit()) => t.to_string(),
            _ => String::new(),
        };
        if !digits.is_empty() && digits.len() <= width {
            return Value::text(format!("{digits:0>width$}"));
        }
    }
    let Value::Text(t) = &v else { return v };
    match habit.kind {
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
/// Has the SELECT an order of its own? One inside brackets orders something else.
fn ordered(sql: &str) -> bool {
    let (mut depth, mut quote, mut plain) = (0, None, String::new());
    for c in sql.chars() {
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"' | '`') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => depth -= 1,
            (None, _) if depth == 0 => plain.push(c.to_ascii_lowercase()),
            _ => {}
        }
    }
    let words: Vec<&str> = plain.split_whitespace().collect();
    words.windows(2).any(|w| w == ["order", "by"])
}
/// A SELECT without an order gives its rows as the database happens to find them. Then they follow the column by
/// which staff kept the old list, and what tells rows apart after it. `at`: the cell of each field.
pub fn in_order(
    made: &mut [Made],
    sql: &WrittenSql,
    habits: &[Habit],
    at: &[Option<usize>],
    keys: usize,
) {
    if ordered(&sql.text) {
        return;
    }
    let by = (0..habits.len()).filter(|f| at[*f].is_some() && habits[*f].rising > 0);
    let by = by.max_by_key(|f| habits[*f].rising).and_then(|f| at[f]);
    let order: Vec<usize> = by.into_iter().chain(0..keys).collect();
    made.sort_by(|a, b| {
        let one = |i: &usize| find::cell::cmp(&a.cells[*i], &b.cells[*i]);
        (order.iter().map(one)).fold(std::cmp::Ordering::Equal, |x, y| x.then(y))
    });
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
/// The definitions as they fit the lists that are read here now. A heading may have a newer name; a list that is
/// gone or a rule without its column means that they were proven with other files or another version.
pub fn to_lists(
    found: Vec<Found>,
    lists: &BTreeMap<String, Arc<Region>>,
) -> Result<Vec<Found>, String> {
    let again = "Were they proven with other files, or with another version of the engine? Then run `engine prove` again and load its new file.";
    let mut out = vec![];
    for mut all in found {
        let f = &mut all.finding;
        let Some(list) = lists.get(&f.region) else {
            // Nothing was found for it, so nothing is lost.
            if f.sql.is_none() && f.rowset.is_none() {
                continue;
            }
            return Err(format!(
                "The list “{}” is not in the Excel files here. {again}",
                f.region
            ));
        };
        let mut taken: Vec<&str> = vec![];
        for x in &mut f.fields {
            let now = (list.fields.iter().find(|y| y.heading == x.heading))
                .or_else(|| list.fields.iter().find(|y| y.also.contains(&x.heading)));
            let ruled = matches!(x.source, Source::Rule(_) | Source::RuleThenTyped(_));
            match now {
                Some(y) if !taken.contains(&y.heading.as_str()) => {
                    taken.push(&y.heading);
                    if y.heading != x.heading {
                        for d in &mut all.doubts {
                            let own = d.heading.iter_mut().chain([&mut d.by]);
                            own.filter(|h| **h == x.heading)
                                .for_each(|h| h.clone_from(&y.heading));
                        }
                        if let Some(s) = &mut f.sql {
                            let columns = s.columns.iter_mut().map(|c| &mut c.0);
                            for h in columns.chain(&mut s.key).filter(|h| **h == x.heading) {
                                h.clone_from(&y.heading);
                            }
                            if let Source::Rule(e)
                            | Source::RuleThenTyped(e)
                            | Source::Unsure { best: Some(e), .. } = &mut x.source
                            {
                                renamed(e, &y.heading);
                            }
                        }
                        x.heading.clone_from(&y.heading);
                    }
                }
                _ if ruled => {
                    return Err(format!(
                        "The list “{}” has no column “{}” of its own now. {again}",
                        f.region, x.heading
                    ))
                }
                _ => {}
            }
        }
        out.push(all);
    }
    if out.is_empty() {
        return Err(format!(
            "Nothing in this file belongs to the Excel files here. {again}"
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::super::proof::habits;
    use super::*;
    fn column(cells: &[Value]) -> Habit {
        let rows = cells.iter().map(|v| Record {
            cells: vec![Cell {
                value: v.clone(),
                ..Cell::default()
            }],
        });
        let region = Region {
            fields: vec![Field::default()],
            rows: rows.collect(),
            ..Region::default()
        };
        habits(&region).remove(0)
    }
    fn texts(all: &[&str]) -> Habit {
        column(&all.iter().map(Value::text).collect::<Vec<_>>())
    }
    #[test]
    fn rows_without_an_order_stand_as_in_the_old_list() {
        let old: Vec<Value> = (0..30).map(Value::Int).collect();
        let habits = [column(&[Value::Int(5)]), column(&old)];
        let row = |a: i64, b: i64| Made {
            day: None,
            cells: vec![Value::Int(a), Value::Int(a), Value::Int(b)],
        };
        let sql = |text: &str| WrittenSql {
            text: text.into(),
            ..WrittenSql::default()
        };
        let sorted = |text: &str| {
            let mut m = vec![row(1, 30), row(2, 9), row(3, 100)];
            in_order(&mut m, &sql(text), &habits, &[Some(1), Some(2)], 1);
            m.iter()
                .map(|m| m.cells[2].as_f64().unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            sorted("SELECT (SELECT x FROM t ORDER BY 1)"),
            [9.0, 30.0, 100.0]
        );
        assert_eq!(sorted("SELECT a FROM t\nORDER  BY a"), [30.0, 9.0, 100.0]);
    }
    #[test]
    fn codes_keep_their_zeros() {
        let h = texts(&["0101", "0127", "0999", "1200"]);
        assert_eq!(fit(Value::Int(42), &h), Value::text("0042"));
        assert_eq!(fit(Value::Num(42.0), &h), Value::text("0042"));
        assert_eq!(fit(Value::text("42"), &h), Value::text("0042"));
        assert_eq!(fit(Value::Int(12345), &h), Value::Int(12345));
        assert_eq!(fit(Value::text("A7"), &h), Value::text("A7"));
        // no one length, no zeros, or numbers: nothing is added
        for h in [
            texts(&["01", "002", "0003"]),
            texts(&["1010", "1270"]),
            column(&[Value::Int(1), Value::Int(20)]),
        ] {
            assert_eq!(fit(Value::Int(42), &h), Value::Int(42));
        }
    }
}
