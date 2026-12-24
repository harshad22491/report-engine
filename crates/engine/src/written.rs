//! Reports whose SELECT somebody wrote and `prove` checked: asked through the guard, as the app does.
use crate::run::{expr, number_lines, value, Typed};
use chrono::NaiveDate;
use find::cell::{clean, key, text_date, BLANK};
use model::*;

/// The rows for the dates, as the SELECT gives them; columns that are not from it stay empty.
pub fn rows(place: &str, f: &Finding, period: Period) -> Result<Vec<eval::Row>, String> {
    let q = f.sql.as_ref().ok_or("this report has no SELECT")?;
    let mut s = source::open(place).map_err(|e| e.to_string())?;
    let got = s
        .select(&q.text, period.from, period.to)
        .map_err(|e| e.to_string())?;
    if let Some(why) = got.cut {
        return Err(format!(
            "the answer was cut at the limit of {why}; ask for fewer days"
        ));
    }
    let t = got.table;
    let find = |name: &str| {
        let c = t.columns.iter().find(|c| c.name == name);
        c.ok_or_else(|| format!("the SELECT gives no column {name}"))
    };
    let day = q.day.as_deref().map(find).transpose()?;
    enum From<'a> {
        Column(&'a Column),
        Fixed(Value),
    }
    let mut from = vec![];
    for x in &f.fields {
        from.push(match expr(&x.source) {
            Some(Expr::Const(v)) => From::Fixed(v),
            Some(Expr::Col { alias, column }) if alias == WrittenSql::ALIAS => {
                let c = q.columns.iter().find(|c| c.0 == column);
                let c = c.ok_or_else(|| format!("{}: not in the SELECT", x.heading))?;
                From::Column(find(&c.1)?)
            }
            Some(_) => {
                return Err(format!(
                    "{}: its rule belongs to other rows than the SELECT",
                    x.heading
                ))
            }
            None => From::Fixed(Value::Null),
        });
    }
    let mut out = vec![];
    for i in 0..t.rows {
        let date = match day {
            None => period.to,
            Some(c) => as_day(&c.cells[i]).ok_or("a row of the SELECT has no report date")?,
        };
        out.push(eval::Row {
            date,
            base: eval::Base::Row(i as u32),
            values: from
                .iter()
                .map(|x| match x {
                    From::Column(c) => clean(&c.cells[i]),
                    From::Fixed(v) => v.clone(),
                })
                .collect(),
        });
    }
    number_lines(f, &mut out);
    Ok(out)
}
fn as_day(v: &Value) -> Option<NaiveDate> {
    v.as_date().or_else(|| match v {
        Value::Text(t) => text_date(t, false),
        _ => None,
    })
}
/// The lines whose rows people choose: found by the key among the rows of the period. What was typed stays.
pub fn chosen(
    place: &str,
    f: &Finding,
    typed: &[Typed],
    period: Period,
) -> Result<serde_json::Value, String> {
    let made = rows(place, f, period)?;
    let q = f.sql.as_ref().ok_or("this report has no SELECT")?;
    let at: Vec<usize> = (0..f.fields.len())
        .filter(|i| q.key.contains(&f.fields[*i].heading))
        .collect();
    let same = |a: &str, b: &str| a.trim().eq_ignore_ascii_case(b.trim());
    let given = |t: &Typed, i: usize| {
        let v = t.iter().find(|x| same(x.0, &f.fields[i].heading));
        v.map(|x| x.1.clone()).filter(|v| !v.is_null())
    };
    let out = typed.iter().map(|t| {
        // every part of the key that was given must agree, and one must be given
        let want: Vec<(usize, find::cell::Key)> = at
            .iter()
            .filter_map(|i| Some((*i, key(&crate::run::read(&given(t, *i)?)))))
            .filter(|k| k.1 != BLANK)
            .collect();
        let hit: Vec<&eval::Row> = made
            .iter()
            .filter(|r| !want.is_empty() && want.iter().all(|(i, k)| key(&r.values[*i]) == *k))
            .collect();
        let mut o = serde_json::Map::new();
        if let [one] = hit[..] {
            o.insert("report date".into(), one.date.to_string().into());
        }
        for (i, x) in f.fields.iter().enumerate() {
            let own = match hit[..] {
                [one] => given(t, i).or_else(|| Some(value(&one.values[i]))),
                _ => given(t, i),
            };
            o.insert(x.heading.clone(), own.unwrap_or(serde_json::Value::Null));
        }
        let problem = match (want.is_empty(), hit.len()) {
            (true, _) => Some("nothing given tells which row is meant".to_string()),
            (_, 0) => Some("no such row in the database for these dates".to_string()),
            (_, 1) => None,
            (_, n) => Some(format!("{n} rows match; give one more column")),
        };
        if let Some(p) = problem {
            o.insert("problem".into(), p.into());
        }
        serde_json::Value::Object(o)
    });
    Ok(out.collect::<Vec<_>>().into())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn day(d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 3, d).unwrap()
    }
    #[test]
    fn a_written_select_is_run_through_the_guard() {
        let db = std::env::temp_dir().join(format!("written-{}.sqlite", std::process::id()));
        let _ = std::fs::remove_file(&db);
        let c = rusqlite::Connection::open(&db).unwrap();
        c.execute_batch("CREATE TABLE loan (id INTEGER, dt TEXT, pages INTEGER)")
            .unwrap();
        for i in 1..=20 {
            let v = (100 + i, day(i).to_string(), i * 3);
            c.execute("INSERT INTO loan VALUES (?1, ?2, ?3)", v)
                .unwrap();
        }
        let col = |h: &str| {
            Source::Rule(Expr::Col {
                alias: WrittenSql::ALIAS.into(),
                column: h.into(),
            })
        };
        let field = |h: &str, source| FieldFinding {
            heading: h.into(),
            source,
            confidence: 1.0,
            score: Score::default(),
            explain: String::new(),
        };
        let mut f = Finding {
            fields: vec![
                field("SR", Source::RunningNumber { restart: None }),
                field("DATE", col("DATE")),
                field("LOAN", col("LOAN")),
                field("PAGES", col("PAGES")),
                field("KIND", Source::Constant(Value::text("book"))),
                field("NOTE", Source::Typed { why: String::new() }),
            ],
            sql: Some(WrittenSql {
                text: "SELECT dt \"DATE\", id \"LOAN\", pages p FROM loan WHERE dt BETWEEN :from AND :to ORDER BY id".into(),
                day: Some("DATE".into()),
                key: vec!["LOAN".into()],
                columns: [("DATE", "DATE"), ("LOAN", "LOAN"), ("PAGES", "p")]
                    .map(|(a, b)| (a.to_string(), b.to_string()))
                    .to_vec(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let place = db.to_string_lossy().to_string();
        let period = Period {
            from: day(4),
            to: day(6),
        };
        let r = rows(&place, &f, period).unwrap();
        assert_eq!(r.len(), 3);
        assert_eq!(r[2].date, day(6));
        assert_eq!(value(&r[2].values[0]), 3);
        assert_eq!(value(&r[2].values[3]), 18);
        assert_eq!(value(&r[2].values[4]), "book");
        assert!(r[2].values[5].is_blank());
        let line = |s: &str| serde_json::from_str::<Typed>(s).unwrap();
        let typed = [
            line(r#"{"LOAN": "105", "NOTE": "mine"}"#),
            line(r#"{"LOAN": 101}"#),
            line(r#"{"NOTE": "x"}"#),
        ];
        let out = chosen(&place, &f, &typed, period).unwrap();
        assert_eq!(
            (&out[0]["PAGES"], &out[0]["NOTE"]),
            (&15.into(), &"mine".into())
        );
        assert!(out[1]["problem"].is_string() && out[2]["problem"].is_string());
        f.sql.as_mut().unwrap().text = "DELETE FROM loan".into();
        assert!(rows(&place, &f, period).is_err());
        let _ = std::fs::remove_file(&db);
    }
}
