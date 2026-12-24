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
    number_lines(f, &mut rows);
    Ok(rows)
}
/// 1, 2, 3 down the lines, where the report counts them.
pub fn number_lines(f: &Finding, rows: &mut [eval::Row]) {
    for (i, c) in f.fields.iter().enumerate() {
        if let Source::RunningNumber { restart } = &c.source {
            let by = restart
                .as_ref()
                .and_then(|r| f.fields.iter().position(|x| x.heading == *r));
            let (mut k, mut last) = (0, None);
            for r in rows.iter_mut() {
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
}
/// A line of a report as people type it: some headings with values.
pub type Typed = serde_json::Map<String, serde_json::Value>;

pub fn read(v: &serde_json::Value) -> Value {
    match v {
        serde_json::Value::String(s) => match s.parse::<NaiveDate>() {
            Ok(d) => Value::Date(d),
            Err(_) => Value::text(s),
        },
        serde_json::Value::Number(n) => match n.as_i64() {
            Some(i) => Value::Int(i),
            None => Value::Num(n.as_f64().unwrap_or_default()),
        },
        serde_json::Value::Bool(b) => Value::Bool(*b),
        _ => Value::Null,
    }
}
fn folds(e: &Expr) -> bool {
    match e {
        Expr::Agg { .. } => true,
        Expr::Call { args, .. } => args.iter().any(folds),
        Expr::Case { when, otherwise } => when.iter().any(|w| folds(&w.1)) || folds(otherwise),
        Expr::Map { of, otherwise, .. } => {
            folds(of) || otherwise.as_ref().is_some_and(|o| folds(o))
        }
        _ => false,
    }
}
/// The lines whose rows people choose: the typed columns tell which row is meant, the rules fill the others.
/// What was typed stays as typed. A line whose row is not there, or not told apart, says so under "problem".
pub fn chosen(
    db: &Database,
    f: &Finding,
    typed: &[Typed],
    day: NaiveDate,
) -> Result<serde_json::Value, String> {
    let rule = f
        .rowset
        .as_ref()
        .ok_or("nobody knows yet which rows this report has")?;
    if !rule.group_by.is_empty() {
        return Err(
            "the lines of this report are totals; only lines that are one row can be chosen".into(),
        );
    }
    let same = |a: &str, b: &str| a.trim().eq_ignore_ascii_case(b.trim());
    let given = |t: &Typed, h: &str| -> Option<Value> {
        let v = t.iter().find(|x| same(x.0, h)).map(|x| read(x.1))?;
        (!v.is_blank()).then_some(v)
    };
    let rules: Vec<Option<Expr>> = f.fields.iter().map(|x| expr(&x.source)).collect();
    // columns that can tell which row is meant
    let plain: Vec<usize> = (0..rules.len())
        .filter(|i| {
            let e = rules[*i].as_ref();
            e.is_some_and(|e| !matches!(e, Expr::ReportDate | Expr::Const(_)) && !folds(e))
                && typed
                    .iter()
                    .any(|t| given(t, &f.fields[*i].heading).is_some())
        })
        .collect();
    if plain.is_empty() {
        return Err(
            "none of the given columns comes from the database, so no row can be found".into(),
        );
    }
    let date_of = |t: &Typed| {
        given(t, "report date")
            .or_else(|| {
                let i = rules.iter().position(|r| *r == Some(Expr::ReportDate))?;
                given(t, &f.fields[i].heading)
            })
            .and_then(|v| v.as_date())
            .unwrap_or(day)
    };
    let ctx = eval::Ctx::new(db);
    let table = db.tables.iter().position(|t| t.name == rule.table);
    let n = ctx.rows_of(table.ok_or(format!("no table {}", rule.table))?);
    let all = ctx.row_set_of(rule, (0..n as u32).collect(), vec![day; n])?;
    let mut at: Vec<std::collections::HashMap<u64, Vec<u32>>> = vec![];
    for i in &plain {
        let mut m: std::collections::HashMap<u64, Vec<u32>> = Default::default();
        for (r, v) in all.values(rules[*i].as_ref().unwrap())?.iter().enumerate() {
            if let eval::Base::Row(r) = all.base(r) {
                m.entry(find::cell::key(v)).or_default().push(r);
            }
        }
        at.push(m);
    }
    let mut rows: Vec<(usize, u32)> = vec![];
    let mut problem: Vec<Option<String>> = vec![None; typed.len()];
    for (ti, t) in typed.iter().enumerate() {
        let mut hit: Option<Vec<u32>> = None;
        for (m, i) in at.iter().zip(&plain) {
            let Some(v) = given(t, &f.fields[*i].heading) else {
                continue;
            };
            let r = m.get(&find::cell::key(&v)).cloned().unwrap_or_default();
            hit = Some(match hit {
                None => r,
                Some(h) => h
                    .into_iter()
                    .filter(|x| r.binary_search(x).is_ok())
                    .collect(),
            });
        }
        match hit.as_deref() {
            None => problem[ti] = Some("nothing given tells which row is meant".into()),
            Some([]) => problem[ti] = Some("no such row in the database".into()),
            Some([r]) => rows.push((ti, *r)),
            Some(r) => problem[ti] = Some(format!("{} rows match; give one more column", r.len())),
        }
    }
    let set = ctx.row_set_of(
        rule,
        rows.iter().map(|r| r.1).collect(),
        rows.iter().map(|r| date_of(&typed[r.0])).collect(),
    )?;
    let mut place = std::collections::HashMap::new();
    for i in 0..set.len() {
        if let eval::Base::Row(r) = set.base(i) {
            place.insert((r, set.date(i)), i);
        }
    }
    let values: Vec<Option<Vec<Value>>> = rules
        .iter()
        .map(|e| e.as_ref().map(|e| set.values(e)).transpose())
        .collect::<Result<_, _>>()?;
    let mut line: Vec<Option<usize>> = vec![None; typed.len()];
    for (ti, r) in rows {
        line[ti] = place.get(&(r, date_of(&typed[ti]))).copied();
    }
    let out = typed.iter().enumerate().map(|(ti, t)| {
        let mut o = serde_json::Map::new();
        o.insert("report date".into(), date_of(t).to_string().into());
        for (fi, x) in f.fields.iter().enumerate() {
            let own = t
                .iter()
                .find(|k| same(k.0, &x.heading))
                .map(|k| k.1.clone());
            let own = own.filter(|v| !v.is_null());
            let made = line[ti].and_then(|l| values[fi].as_ref().map(|v| value(&v[l])));
            o.insert(
                x.heading.clone(),
                own.or(made).unwrap_or(serde_json::Value::Null),
            );
        }
        if let Some(p) = &problem[ti] {
            o.insert("problem".into(), p.clone().into());
        }
        serde_json::Value::Object(o)
    });
    Ok(out.collect::<Vec<_>>().into())
}
/// Tables and columns the rules of a finding speak of: nothing else has to be read to run it.
pub fn needs(
    f: &Finding,
) -> (
    std::collections::BTreeSet<String>,
    std::collections::BTreeSet<String>,
) {
    let (mut tables, mut columns) = Default::default();
    fn walk(
        v: &serde_json::Value,
        tables: &mut std::collections::BTreeSet<String>,
        columns: &mut std::collections::BTreeSet<String>,
    ) {
        match v {
            serde_json::Value::Array(a) => a.iter().for_each(|v| walk(v, tables, columns)),
            serde_json::Value::Object(o) => {
                for (k, v) in o {
                    match (k.as_str(), v) {
                        ("table", serde_json::Value::String(t)) => {
                            tables.insert(t.clone());
                        }
                        ("column", serde_json::Value::String(c)) => {
                            columns.insert(c.clone());
                        }
                        // pairs of a column name and something else
                        ("on" | "pick", serde_json::Value::Array(a)) => {
                            for p in a {
                                if let Some(c) = p.get(0).and_then(|c| c.as_str()) {
                                    columns.insert(c.into());
                                }
                                walk(p, tables, columns)
                            }
                        }
                        _ => walk(v, tables, columns),
                    }
                }
            }
            _ => {}
        }
    }
    walk(
        &serde_json::to_value(&f.rowset).unwrap_or_default(),
        &mut tables,
        &mut columns,
    );
    for x in &f.fields {
        if let Some(e) = expr(&x.source) {
            walk(
                &serde_json::to_value(e).unwrap_or_default(),
                &mut tables,
                &mut columns,
            );
        }
    }
    (tables, columns)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn col(alias: &str, column: &str) -> Expr {
        Expr::Col {
            alias: alias.into(),
            column: column.into(),
        }
    }
    fn column(name: &str, kind: Kind, cells: Vec<Value>) -> Column {
        Column {
            name: name.into(),
            kind,
            cells,
            ..Default::default()
        }
    }
    #[test]
    fn lines_people_choose_are_filled_from_their_rows() {
        let n = 40;
        let loans = Table {
            name: "loans".into(),
            rows: n,
            columns: vec![
                column(
                    "id",
                    Kind::Int,
                    (0..n).map(|i| Value::Int(100 + i as i64)).collect(),
                ),
                column(
                    "shelf",
                    Kind::Text,
                    (0..n).map(|i| Value::text(format!("S{}", i % 7))).collect(),
                ),
                column(
                    "pages",
                    Kind::Int,
                    (0..n).map(|i| Value::Int(i as i64 * 3)).collect(),
                ),
            ],
        };
        let db = Database {
            tables: vec![loans],
            ..Default::default()
        };
        let field = |h: &str, s: Source| FieldFinding {
            heading: h.into(),
            source: s,
            confidence: 1.0,
            score: Score::default(),
            explain: String::new(),
        };
        let f = Finding {
            rowset: Some(RowRule {
                table: "loans".into(),
                joins: vec![],
                filter: Pred::True,
                day: None,
                group_by: vec![],
                having: Pred::True,
                order_by: vec![],
            }),
            fields: vec![
                field("Loan", Source::Rule(col("row", "id"))),
                field("Shelf", Source::Rule(col("row", "shelf"))),
                field("Pages", Source::Rule(col("row", "pages"))),
                field("Note", Source::Typed { why: String::new() }),
            ],
            ..Default::default()
        };
        let line = |s: &str| serde_json::from_str::<Typed>(s).unwrap();
        let day = NaiveDate::from_ymd_opt(2026, 3, 4).unwrap();
        let typed = [
            line(r#"{"Loan": 105, "Note": "kept"}"#),
            line(r#"{"Loan": 999}"#),
            line(r#"{"Shelf": "S2"}"#),
            line(r#"{"Loan": "112", "Pages": 5}"#),
        ];
        let out = chosen(&db, &f, &typed[..3], day).unwrap();
        assert_eq!(out[0]["Pages"], 15);
        assert_eq!(out[0]["Shelf"], "S5");
        assert_eq!(out[0]["Note"], "kept");
        assert!(out[1]["problem"].as_str().unwrap().contains("no such row"));
        assert!(out[2]["problem"].as_str().unwrap().contains("rows match"));
        // a value that contradicts the key is not papered over
        assert!(chosen(&db, &f, &typed[3..], day).unwrap()[0]["problem"].is_string());
        let (tables, columns) = needs(&f);
        assert!(tables.contains("loans") && columns.contains("pages"));
    }
}
