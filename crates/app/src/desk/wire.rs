//! Values as the screens see them: plain JSON, with dates marked so they are never taken for text.
use chrono::{NaiveDate, NaiveDateTime};
use model::{Kind, Value};
use serde_json::{json, Value as Json};

pub fn to_json(v: &Value) -> Json {
    match v {
        Value::Null => Json::Null,
        Value::Bool(b) => json!(b),
        Value::Int(i) => json!(i),
        Value::Num(n) => json!(n),
        Value::Text(t) => json!(&**t),
        Value::Date(d) => json!({ "d": d.to_string() }),
        Value::DateTime(t) => json!({ "t": t.format("%Y-%m-%dT%H:%M:%S").to_string() }),
    }
}
pub fn from_json(j: &Json) -> Option<Value> {
    Some(match j {
        Json::Null => Value::Null,
        Json::Bool(b) => Value::Bool(*b),
        Json::Number(n) => match n.as_i64() {
            Some(i) => Value::Int(i),
            None => Value::Num(n.as_f64()?),
        },
        Json::String(s) => Value::text(s),
        Json::Object(o) => {
            if let Some(d) = o.get("d").and_then(Json::as_str) {
                Value::Date(d.parse().ok()?)
            } else {
                Value::DateTime(o.get("t")?.as_str()?.parse().ok()?)
            }
        }
        Json::Array(_) => return None,
    })
}

/// How people write dates here. The first is the default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum DateStyle {
    #[default]
    #[serde(rename = "dd/mm/yyyy")]
    DayFirst,
    #[serde(rename = "mm/dd/yyyy")]
    MonthFirst,
    #[serde(rename = "yyyy-mm-dd")]
    Iso,
}
impl DateStyle {
    pub fn show(self, d: NaiveDate) -> String {
        let f = match self {
            DateStyle::DayFirst => "%d/%m/%Y",
            DateStyle::MonthFirst => "%m/%d/%Y",
            DateStyle::Iso => "%Y-%m-%d",
        };
        d.format(f).to_string()
    }
    pub fn read(self, s: &str) -> Option<NaiveDate> {
        let p: Vec<&str> = s
            .trim()
            .split(['/', '-', '.', ' '])
            .filter(|x| !x.is_empty())
            .collect();
        let [a, b, c] = p[..] else { return None };
        if a.len() == 4 {
            return NaiveDate::from_ymd_opt(a.parse().ok()?, month(b)?, c.parse().ok()?);
        }
        let (d, m) = match self {
            DateStyle::MonthFirst if b.chars().all(|x| x.is_ascii_digit()) => (b, a),
            _ => (a, b),
        };
        let y: i32 = c.parse().ok()?;
        let y = if c.len() <= 2 { 2000 + y } else { y };
        NaiveDate::from_ymd_opt(y, month(m)?, d.parse().ok()?)
    }
}
fn month(s: &str) -> Option<u32> {
    if let Ok(n) = s.parse() {
        return Some(n);
    }
    let names = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let s = s.to_lowercase();
    let i = names.iter().position(|m| s.starts_with(m))?;
    Some(i as u32 + 1)
}

/// For sentences: `12.5`, `31/07/2026`, `blank`.
pub fn say(v: &Value, style: DateStyle) -> String {
    match v {
        v if v.is_blank() => "blank".into(),
        Value::Null => "blank".into(),
        Value::Bool(b) => if *b { "yes" } else { "no" }.into(),
        Value::Int(i) => i.to_string(),
        Value::Num(n) => {
            let s = format!("{n:.6}");
            s.trim_end_matches('0').trim_end_matches('.').into()
        }
        Value::Text(t) => t.trim().into(),
        Value::Date(d) => style.show(*d),
        Value::DateTime(t) => format!("{} {}", style.show(t.date()), t.format("%H:%M")),
    }
}

/// What a person typed, as a value of the column's kind. The error is for that person.
pub fn typed(s: &str, kind: Kind, percent: bool, style: DateStyle) -> Result<Value, String> {
    let s = s.trim();
    if s.is_empty() {
        return Ok(Value::Null);
    }
    match kind {
        Kind::Text => Ok(Value::text(s)),
        Kind::Bool => match s.to_lowercase().as_str() {
            "yes" | "y" | "true" | "1" => Ok(Value::Bool(true)),
            "no" | "n" | "false" | "0" => Ok(Value::Bool(false)),
            _ => Err(format!("“{s}” should be yes or no.")),
        },
        Kind::Date => style.read(s).map(Value::Date).ok_or_else(|| {
            let day = NaiveDate::from_ymd_opt(2026, 7, 31).unwrap_or_default();
            format!("“{s}” is not a date. Write it like {}.", style.show(day))
        }),
        Kind::DateTime => {
            let bad = || format!("“{s}” is not a date and time.");
            let (d, t) = s.split_once(' ').unwrap_or((s, "00:00"));
            let d = style.read(d).ok_or_else(bad)?;
            let t = chrono::NaiveTime::parse_from_str(t.trim(), "%H:%M")
                .or_else(|_| chrono::NaiveTime::parse_from_str(t.trim(), "%H:%M:%S"))
                .map_err(|_| bad())?;
            Ok(Value::DateTime(NaiveDateTime::new(d, t)))
        }
        Kind::Int | Kind::Num => {
            let bad = || format!("“{s}” is not a number.");
            let (body, sign) = match s.strip_suffix('%') {
                Some(b) => (b.trim(), true),
                None => (s, false),
            };
            let clean = plain_number(body).ok_or_else(bad)?;
            let n: f64 = clean.parse().map_err(|_| bad())?;
            if !n.is_finite() {
                return Err(bad());
            }
            // As Excel does in a column shown in percent: 5 and 5% are the same.
            if sign || percent {
                let digits = clean.split('.').nth(1).map_or(0, str::len) as i32 + 2;
                let p = 10f64.powi(digits);
                return Ok(Value::Num((n / 100.0 * p).round() / p));
            }
            match clean.parse::<i64>() {
                Ok(i) => Ok(Value::Int(i)),
                Err(_) => Ok(Value::Num(n)),
            }
        }
    }
}
/// `1,25,000.50` and `1,250.5` are numbers; `1,5` is a slip and is refused rather than read as 15.
fn plain_number(s: &str) -> Option<String> {
    let digits = s.trim_start_matches(['-', '+']);
    let ok = !digits.is_empty()
        && s.len() - digits.len() <= 1
        && digits
            .chars()
            .all(|c| c.is_ascii_digit() || c == '.' || c == ',')
        && digits.chars().any(|c| c.is_ascii_digit());
    if !ok {
        return None;
    }
    let whole = digits.split('.').next()?;
    let groups: Vec<&str> = whole.split(',').collect();
    if groups.len() > 1 {
        let last = groups.len() - 1;
        let fits = groups.iter().enumerate().all(|(i, g)| match i {
            0 => (1..=3).contains(&g.len()),
            i if i == last => g.len() == 3,
            _ => g.len() == 2 || g.len() == 3,
        });
        if !fits {
            return None;
        }
    }
    if digits.split_once('.').is_some_and(|(_, f)| f.contains(',')) {
        return None;
    }
    Some(s.trim_start_matches('+').replace(',', ""))
}

/// Do a workbook cell and a database value say the same thing to a person?
/// Text ignores case and outer spaces; numbers follow the decimals the column shows.
pub fn same(book: &Value, db: &Value, decimals: Option<u8>) -> bool {
    if book.is_blank() || db.is_blank() {
        let empty = |v: &Value| v.is_blank() || v.as_f64() == Some(0.0) || dash(v);
        return empty(book) && empty(db);
    }
    if let (Some(a), Some(b)) = (number(book), number(db)) {
        let shown = decimals.map_or(1e-6, |d| 0.5 * 10f64.powi(-(d as i32)));
        return (a - b).abs() <= shown.max(a.abs() * 1e-9) + 1e-9;
    }
    match (book.as_date(), db.as_date()) {
        (Some(a), Some(b)) => a == b,
        (Some(a), None) | (None, Some(a)) => {
            let t = if book.as_date().is_some() { db } else { book };
            matches!(t, Value::Text(t) if DateStyle::DayFirst.read(t) == Some(a))
        }
        _ => {
            let t = |v: &Value| say(v, DateStyle::Iso).to_lowercase();
            let squeeze = |s: String| s.split_whitespace().collect::<Vec<_>>().join(" ");
            squeeze(t(book)) == squeeze(t(db))
        }
    }
}
fn dash(v: &Value) -> bool {
    matches!(v, Value::Text(t) if matches!(t.trim().to_lowercase().as_str(), "-" | "--" | "nil" | "n/a" | "na"))
}
fn number(v: &Value) -> Option<f64> {
    match v {
        // Text with a leading zero is a code, not a number.
        Value::Text(t) => {
            let t = t.trim();
            if t.len() > 1 && t.starts_with('0') && !t.starts_with("0.") {
                return None;
            }
            plain_number(t)?.parse().ok()
        }
        v => v.as_f64(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn day(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }
    #[test]
    fn json_round_trip() {
        for v in [
            Value::Null,
            Value::Bool(true),
            Value::Int(-7),
            Value::Num(1.25),
            Value::text("2026-07-01"),
            Value::Date(day("2026-07-01")),
            Value::DateTime("2026-07-01T10:20:30".parse().unwrap()),
        ] {
            assert_eq!(from_json(&to_json(&v)), Some(v));
        }
    }
    #[test]
    fn typed_values() {
        let s = DateStyle::DayFirst;
        let t = |x: &str, k| typed(x, k, false, s);
        assert_eq!(t("1,25,000.50", Kind::Num), Ok(Value::Num(125000.5)));
        assert_eq!(t(" 12 ", Kind::Num), Ok(Value::Int(12)));
        for bad in [
            "1,5", "abc", "1.2.3", "--4", "1e9", "NaN", "inf", "1.5,000", ",",
        ] {
            assert!(t(bad, Kind::Num).is_err(), "{bad}");
        }
        assert_eq!(t("5/8/26", Kind::Date), Ok(Value::Date(day("2026-08-05"))));
        assert_eq!(
            t("5-Aug-2026", Kind::Date),
            Ok(Value::Date(day("2026-08-05")))
        );
        assert_eq!(
            t("2026-08-05", Kind::Date),
            Ok(Value::Date(day("2026-08-05")))
        );
        assert!(t("31/02/2026", Kind::Date)
            .unwrap_err()
            .contains("31/07/2026"));
        assert_eq!(
            DateStyle::MonthFirst.read("8/5/2026"),
            Some(day("2026-08-05"))
        );
        assert_eq!(typed("5", Kind::Num, true, s), Ok(Value::Num(0.05)));
        assert_eq!(typed("5.25%", Kind::Num, false, s), Ok(Value::Num(0.0525)));
    }
    #[test]
    fn sameness() {
        let n = Value::Num;
        let t = |s: &str| Value::text(s);
        assert!(same(&n(1.23), &n(1.2349), Some(2)));
        assert!(!same(&n(1.23), &n(1.2449), Some(2)));
        assert!(same(&t(" Ravi  Kumar"), &t("RAVI KUMAR "), None));
        assert!(same(&t("-"), &Value::Null, None));
        assert!(same(&t("12"), &Value::Int(12), None));
        assert!(!same(&t("0012"), &Value::Int(12), None));
        assert!(!same(&n(5.0), &Value::Null, None));
        assert!(same(
            &t("05.08.2026"),
            &Value::Date(day("2026-08-05")),
            None
        ));
    }
}
