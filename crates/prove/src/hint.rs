//! How the database really keeps a value, where a SELECT found nothing or shows a yes or no.
use crate::values::Values;
use chrono::NaiveDate;
use find::cell::{clean, key, show, BLANK};
use model::Value;
use source::Dialect;
use std::collections::HashMap;

fn any() -> NaiveDate {
    NaiveDate::from_ymd_opt(2000, 1, 1).unwrap()
}
pub fn weekday(w: chrono::Weekday) -> &'static str {
    [
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
        "Sunday",
    ][w.num_days_from_monday() as usize]
}
pub fn name(d: Dialect, n: &str) -> String {
    match d {
        Dialect::SqlServer => format!("[{}]", n.replace(']', "]]")),
        Dialect::MySql => format!("`{}`", n.replace('`', "``")),
        _ => format!("\"{}\"", n.replace('"', "\"\"")),
    }
}
/// `dbo.Orders` in the quotes of the database.
pub fn table(d: Dialect, t: &str) -> String {
    match d {
        Dialect::Sqlite => name(d, t),
        _ => t
            .split('.')
            .map(|p| name(d, p))
            .collect::<Vec<_>>()
            .join("."),
    }
}
/// What stands for true and for false in these yes-or-no columns of `from`, as a statement must write it.
/// Only SQLite keeps them in whatever form a program chose.
pub fn yes_no(
    s: &mut dyn source::Source,
    from: &str,
    column: &str,
    dates: (NaiveDate, NaiveDate),
) -> HashMap<bool, String> {
    let mut out = HashMap::new();
    match s.dialect() {
        Dialect::Postgres => {
            out.insert(true, "true".into());
            out.insert(false, "false".into());
        }
        Dialect::Sqlite => {
            let c = name(Dialect::Sqlite, column);
            let q = format!("SELECT DISTINCT quote({c}) q FROM {from}");
            let Ok(r) = s.select(&q, dates.0, dates.1) else {
                return out;
            };
            for v in r.table.columns.iter().flat_map(|c| &c.cells) {
                let t = show(v);
                let yes = match t.trim_matches('\'').to_lowercase().as_str() {
                    "1" | "t" | "true" => true,
                    "0" | "f" | "false" => false,
                    _ => continue,
                };
                let e = out.entry(yes).or_insert_with(|| t.clone());
                if *e != t && !e.split(" or ").any(|x| x == t) {
                    *e = format!("{e} or {t}");
                }
            }
        }
        _ => {}
    }
    out
}

/// Texts and numbers a statement compares a column with: after `=`, or in the list of an `IN`.
fn compared(sql: &str) -> Vec<Value> {
    #[derive(PartialEq, Clone)]
    enum T {
        Word(String),
        Sign(char),
        Text(String),
        Number(String),
    }
    let (c, mut i, mut t) = (sql.chars().collect::<Vec<_>>(), 0, vec![]);
    while i < c.len() {
        let from = i;
        if c[i] == '\'' || c[i] == '"' || c[i] == '`' {
            let (q, mut s) = (c[i], String::new());
            i += 1;
            while i < c.len() {
                if c[i] == q {
                    if c.get(i + 1) != Some(&q) {
                        break;
                    }
                    i += 1;
                }
                s.push(c[i]);
                i += 1;
            }
            i += 1;
            t.push(if q == '\'' { T::Text(s) } else { T::Word(s) });
        } else if c[i].is_alphanumeric() || c[i] == '_' {
            let digit = c[i].is_ascii_digit();
            while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_' || digit && c[i] == '.') {
                i += 1;
            }
            let s: String = c[from..i].iter().collect();
            t.push(if digit { T::Number(s) } else { T::Word(s) });
        } else {
            if !c[i].is_whitespace() {
                t.push(T::Sign(c[i]));
            }
            i += 1;
        }
    }
    let mut out = vec![];
    let mut list = false;
    for i in 0..t.len() {
        if t[i] == T::Sign('(') {
            list = i > 0 && matches!(&t[i - 1], T::Word(w) if w.eq_ignore_ascii_case("in"));
        } else if t[i] == T::Sign(')') {
            list = false;
        }
        let v = match &t[i] {
            T::Text(s) if !s.trim().is_empty() => match s.parse::<NaiveDate>() {
                Ok(d) => Value::Date(d),
                Err(_) => Value::text(s),
            },
            T::Number(s) => clean(&Value::text(s)),
            _ => continue,
        };
        let equal = i > 1
            && t[i - 1] == T::Sign('=')
            && !matches!(
                t[i - 2],
                T::Sign('<' | '>' | '!') | T::Number(_) | T::Text(_)
            );
        if (equal || list) && !out.contains(&v) {
            out.push(v);
        }
    }
    out
}
fn words(sql: &str) -> Vec<String> {
    sql.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$' || c == '#'))
        .map(str::to_lowercase)
        .collect()
}
/// `raw` stands in the database and means what `asked` says: why do they not compare as equal?
fn unlike(asked: &Value, raw: &Value, kind: &str) -> Option<&'static str> {
    let text = kind == "text";
    let a = match asked {
        Value::Text(t) => t.to_string(),
        v => show(v),
    };
    let r = match raw {
        Value::Text(t) => t.to_string(),
        v => show(v),
    };
    Some(match raw {
        Value::DateTime(_) if a.trim().len() == 10 => "with a time: compare its date alone",
        _ if a == r => return None,
        _ if a.trim() == r.trim() => "with spaces around it: compare the trimmed text",
        _ if a.trim().to_lowercase() == r.trim().to_lowercase() => "in other capital letters",
        _ if text && r.trim().starts_with(a.trim()) && asked.as_date().is_some() => {
            "with a time: compare its date alone"
        }
        _ if text && find::cell::text_number(r.trim()).is_some() => {
            "as a text with other digits, such as leading zeros: compare it as a number"
        }
        _ => "in another form",
    })
}
/// Why a statement gave nothing: how the values it asks for stand in the columns it names. `shown`: the
/// statement as it was typed, with made-up words; nothing of the real one is told.
pub fn nothing_found(
    s: &mut dyn source::Source,
    values: &Values,
    real: &str,
    shown: &str,
) -> Vec<String> {
    let (real_v, shown_v) = (compared(real), compared(shown));
    if real_v.is_empty() || real_v.len() != shown_v.len() {
        return vec![];
    }
    let named = words(real);
    let has = |n: &str| named.contains(&n.to_lowercase());
    let d = s.dialect();
    let mut out = vec![];
    let mut fine = 0;
    for (v, told) in real_v.iter().zip(&shown_v).take(6) {
        let told = show(told);
        let k = key(v);
        // yes and no are not in the index as they are written
        let yes_no = ["t", "f", "true", "false"].contains(&told.to_lowercase().as_str());
        if k == BLANK || yes_no {
            continue;
        }
        let mut here: Vec<(&str, &str)> = values
            .find(&[k])
            .into_iter()
            .map(|h| (h.0.table.as_str(), h.0.column.as_str()))
            .filter(|(t, c)| has(c) && has(t.rsplit('.').next().unwrap_or(t)))
            .collect();
        here.truncate(3);
        if here.is_empty() && v.as_date().is_some() {
            out.push(format!(
                "No column named here holds {told} alone. Days can be kept with a time: compare the date only."
            ));
            continue;
        }
        if here.is_empty() {
            out.push(format!(
                "\"{told}\" is in none of the columns named here (`engine where \"{told}\"` looks everywhere)."
            ));
            continue;
        }
        let mut odd = vec![];
        for (t, c) in &here {
            match stands(s, d, t, c, v) {
                Some(Some(how)) => odd.push(format!("{t}.{c} keeps \"{told}\" {how}.")),
                Some(None) => {
                    odd.clear();
                    fine += 1;
                    break;
                }
                None => {}
            }
        }
        out.append(&mut odd);
    }
    if out.is_empty() && fine > 0 {
        out.push(
            "The values asked for are there as written: it is their combination, a join or the dates (which may have a time in them)."
                .into(),
        );
    }
    out
}
/// Some(None): exactly as asked. None: not found out.
fn stands(
    s: &mut dyn source::Source,
    d: Dialect,
    t: &str,
    c: &str,
    v: &Value,
) -> Option<Option<&'static str>> {
    let (col, from) = (name(d, c), table(d, t));
    let text = match d {
        Dialect::MySql => format!("CAST({col} AS CHAR)"),
        Dialect::SqlServer => format!("CAST({col} AS nvarchar(400))"),
        _ => format!("CAST({col} AS TEXT)"),
    };
    let like = show(v).trim().to_uppercase().replace('\'', "''");
    let kind = match d {
        Dialect::Sqlite => format!("typeof({col})"),
        _ => "'?'".into(),
    };
    *s.limits() = source::Limits {
        rows: 200,
        bytes: 1 << 20,
        seconds: 10,
        lock_seconds: 5,
    };
    let q = format!(
        "SELECT DISTINCT {text} v, {kind} k FROM {from} WHERE UPPER({text}) LIKE '%{like}%'"
    );
    let r = s.select(&q, any(), any()).ok()?.table;
    let k = key(v);
    let mut why = None;
    for i in 0..r.rows {
        let raw = &r.columns[0].cells[i];
        if key(&clean(raw)) != k {
            continue;
        }
        match unlike(v, raw, &show(&r.columns[1].cells[i]).replace('?', "text")) {
            None => return Some(None),
            how => why = why.or(how),
        }
    }
    why.map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn what_is_compared() {
        let v = compared("SELECT strftime('%Y', d) FROM t WHERE a = 'x''y' AND 1=1 AND b IN (3, 'k') AND n >= 7 AND c='0101'");
        let v: Vec<String> = v.iter().map(show).collect();
        assert_eq!(v, ["x'y", "3", "k", "0101"]);
    }
    #[test]
    fn why_nothing_came() {
        let db = std::env::temp_dir().join(format!("hint-{}.sqlite", std::process::id()));
        let _ = std::fs::remove_file(&db);
        let c = rusqlite::Connection::open(&db).unwrap();
        c.execute_batch("CREATE TABLE a (code TEXT, unit TEXT, dt TEXT, on_ BOOLEAN, free); INSERT INTO a VALUES ('0101', 'Box  ', '2026-03-04 10:00:00', 't', 5), ('0102', 'Bag  ', '2026-03-05 00:00:00', 'f', 6)").unwrap();
        let place = db.to_string_lossy().to_string();
        let data = crate::values::read(&place, &[]).unwrap().0;
        let v = Values::new(&data);
        let mut s = source::open(&place).unwrap();
        let mut ask = |w: &str| {
            let q = format!("SELECT * FROM a WHERE {w}");
            nothing_found(s.as_mut(), &v, &q, &q).join(" ")
        };
        assert!(ask("code = 101").contains("leading zeros"));
        assert!(ask("unit = 'Box'").contains("spaces"));
        assert!(ask("unit = 'BAG'").contains("a.unit keeps \"BAG\""));
        assert!(ask("dt = '2026-03-05'").contains("time"));
        assert!(ask("code = '0999'").contains("none of the columns"));
        assert!(ask("code = '0101' AND on_ = 'f'").contains("as written"));
        let y = yes_no(s.as_mut(), "a", "on_", (any(), any()));
        assert_eq!((y[&true].as_str(), y[&false].as_str()), ("'t'", "'f'"));
        let _ = std::fs::remove_file(&db);
    }
}
