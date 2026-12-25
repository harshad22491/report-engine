//! When a cell says the value that was meant, whichever way the people of this workbook write it.
use crate::read::{Cell, V};
use chrono::{Datelike, NaiveDate, NaiveDateTime, NaiveTime, Timelike};
use model::Value;

const MONTHS: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];
/// 1 to 12 for a month's name or a short form of three letters or more.
pub fn month_word(w: &str) -> Option<u32> {
    let w = w.to_lowercase();
    if w == "sept" {
        return Some(9);
    }
    (w.len() >= 3)
        .then(|| MONTHS.iter().position(|m| m.starts_with(&w)))
        .flatten()
        .map(|i| i as u32 + 1)
}
pub fn words(t: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut last = 0;
    for c in t.chars() {
        let kind = if c.is_ascii_digit() {
            1
        } else if c.is_alphabetic() {
            2
        } else {
            0
        };
        if kind > 0 {
            if kind != last {
                out.push(String::new());
            }
            out.last_mut().expect("just pushed").push(c);
        }
        last = kind;
    }
    out
}
fn full_year(w: &str) -> Option<i32> {
    let n: i32 = w.parse().ok()?;
    match w.len() {
        2 => Some(2000 + n),
        4 if (1900..2200).contains(&n) => Some(n),
        _ => None,
    }
}
/// Every date a text can be read as. `03/04/26` gives two.
pub fn dates_in(t: &str) -> Vec<NaiveDate> {
    let w: Vec<String> = words(t)
        .into_iter()
        .filter(|w| !matches!(w.to_lowercase().as_str(), "st" | "nd" | "rd" | "th" | "of"))
        .collect();
    let num = |s: &str| s.parse::<u32>().ok().filter(|_| s.len() <= 2);
    let month = |s: &str| num(s).filter(|m| *m <= 12).or_else(|| month_word(s));
    let mut out = vec![];
    for x in w.windows(3) {
        let mut add = |y: Option<i32>, m: Option<u32>, d: Option<u32>| {
            if let (Some(y), Some(m), Some(d)) = (y, m, d) {
                out.extend(NaiveDate::from_ymd_opt(y, m, d));
            }
        };
        add(full_year(&x[2]), month(&x[1]), num(&x[0]));
        add(full_year(&x[2]), month(&x[0]), num(&x[1]));
        if x[0].len() == 4 {
            add(full_year(&x[0]), month(&x[1]), num(&x[2]));
        }
    }
    out
}
pub fn serial(t: NaiveDateTime) -> f64 {
    let zero = NaiveDate::from_ymd_opt(1899, 12, 30).expect("a real date");
    (t.date() - zero).num_days() as f64 + t.num_seconds_from_midnight() as f64 / 86400.0
}
pub fn day_serial(d: NaiveDate) -> f64 {
    serial(d.and_time(NaiveTime::MIN))
}
pub fn close(a: f64, b: f64) -> bool {
    // Excel keeps 15 digits, so a bill number of 12 must be right to the last
    (a - b).abs() <= 1e-6_f64.max(a.abs() * 1e-14)
}
fn squeeze(t: &str) -> String {
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}
fn number(t: &str) -> Option<f64> {
    let t = t.trim();
    if let Some(p) = t.strip_suffix('%') {
        return Some(number(p)? / 100.0);
    }
    t.replace(',', "").parse().ok()
}
/// `7:05`, `07:05:00`, `7.05 pm` as a part of the day.
fn clock(t: &str) -> Option<f64> {
    let w = words(t);
    let n = |i: usize| w.get(i).and_then(|x| x.parse::<f64>().ok());
    let half = w.last()?.to_lowercase();
    let (h, m) = (n(0)?, n(1)?);
    let s = n(2).unwrap_or(0.0);
    let later = match half.as_str() {
        "pm" if h < 12.0 => 12.0,
        "am" if h == 12.0 => -12.0,
        _ => 0.0,
    };
    (h < 24.0 && m < 60.0 && w.len() <= 4).then_some((h + later) / 24.0 + m / 1440.0 + s / 86400.0)
}
pub fn same(want: &Value, cell: &V) -> bool {
    match (want, cell) {
        (Value::Null, c) => c.blank(),
        (Value::Text(t), c) if t.trim().is_empty() => c.blank(),
        (Value::Bool(b), V::Bool(c)) => b == c,
        (Value::Bool(b), V::Num(n)) => close(*b as u8 as f64, *n),
        (Value::Int(_) | Value::Num(_), V::Num(n)) => close(want.as_f64().unwrap_or(f64::NAN), *n),
        (Value::Int(_) | Value::Num(_), V::Text(t)) => {
            number(t).is_some_and(|n| close(want.as_f64().unwrap_or(f64::NAN), n))
        }
        (Value::Text(t), V::Text(c)) => {
            squeeze(t) == squeeze(c)
                || matches!((clock(t), clock(c)), (Some(a), Some(b)) if (a - b).abs() < 1e-5)
        }
        (Value::Text(t), V::Num(n)) => {
            number(t).is_some_and(|x| close(x, *n))
                || clock(t).is_some_and(|x| (x - n.fract()).abs() < 1e-5)
                || dates_in(t).iter().any(|d| close(day_serial(*d), *n))
        }
        (Value::Date(d), V::Num(n)) => close(day_serial(*d), *n),
        (Value::Date(d), V::Text(t)) => dates_in(t).contains(d) || short_date(t, *d),
        // Many lists show only the day, or only the clock, of a moment.
        (Value::DateTime(t), V::Num(n)) => {
            (serial(*t) - n).abs() < 2e-5 || close(day_serial(t.date()), *n)
        }
        (Value::DateTime(t), V::Text(c)) => {
            dates_in(c).contains(&t.date()) || short_date(c, t.date())
        }
        _ => false,
    }
}
/// `3 Apr`, `03/04`: a date without its year.
fn short_date(t: &str, d: NaiveDate) -> bool {
    let w = words(t);
    let num = |s: &str| s.parse::<u32>().ok();
    let month = |s: &str| num(s).or_else(|| month_word(s));
    w.len() == 2
        && ((num(&w[0]) == Some(d.day()) && month(&w[1]) == Some(d.month()))
            || (month_word(&w[0]) == Some(d.month()) && num(&w[1]) == Some(d.day())))
}
/// A heading or title over the lines says this value: a date, a day of the month, a name.
pub fn says(cell: &Cell, want: &Value) -> bool {
    if same(want, &cell.v) {
        return true;
    }
    match (want.as_date(), &cell.v) {
        (Some(d), V::Num(n)) => *n == d.day() as f64,
        (Some(d), V::Text(t)) => {
            let days = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];
            let start = |x: &str| x.to_lowercase().chars().take(3).collect::<String>();
            let nth = |x: &str| matches!(x, "st" | "nd" | "rd" | "th" | "of");
            let own = |x: &String| !nth(&x.to_lowercase()) && !days.contains(&start(x).as_str());
            let w: Vec<String> = words(t).into_iter().filter(own).collect();
            let part = |x: &String| x.parse::<u32>().is_ok() || month_word(x).is_some();
            let one = w.iter().filter(|x| part(x)).count() == 1 && w.len() <= 2;
            one && w.iter().any(|x| x.parse() == Ok(d.day())) || short_date(&w.join(" "), d)
        }
        (None, V::Text(t)) => {
            matches!(want, Value::Text(x) if squeeze(x).to_lowercase() == squeeze(t).to_lowercase())
        }
        _ => false,
    }
}
/// The same, where the heading may name the measure as well: `01/05 LOADS`.
/// `by_day`: the headings came from another month's sheet, and only the day of the month is right.
pub fn says_for(cell: &Cell, want: &Value, measure: &str, by_day: bool) -> bool {
    if says(cell, want) {
        return true;
    }
    if let (true, Some(d), V::Num(n)) = (by_day, want.as_date(), &cell.v) {
        let zero = NaiveDate::from_ymd_opt(1899, 12, 30).expect("a real date");
        let of = |n: f64| zero.checked_add_signed(chrono::Duration::days(n as i64));
        return (20000.0..80000.0).contains(n) && of(*n).is_some_and(|x| x.day() == d.day());
    }
    let V::Text(t) = &cell.v else { return false };
    let (t, m) = (squeeze(t).to_lowercase(), squeeze(measure).to_lowercase());
    let rest = t.strip_suffix(&m).or_else(|| t.strip_prefix(&m));
    let edge = |c: char| c.is_whitespace() || "-:/()".contains(c);
    rest.filter(|r| !m.is_empty() && !r.trim_matches(edge).is_empty())
        .is_some_and(|r| {
            let v = V::Text(r.trim_matches(edge).to_string());
            says(
                &Cell {
                    v,
                    ..Cell::default()
                },
                want,
            )
        })
}
/// The marks people write for “the same as above”.
pub fn ditto(v: &V) -> bool {
    let V::Text(t) = v else { return false };
    let t = t
        .trim()
        .trim_matches(|c| c == '-' || c == '.')
        .to_lowercase();
    matches!(t.as_str(), "\"" | "''" | "”" | "“" | "〃" | "do" | "ditto")
}
/// What people write for “the same as above”, as it is compared.
pub fn mark(v: &V) -> Option<String> {
    let V::Text(t) = v else { return None };
    Some(t.trim().to_lowercase()).filter(|t| !t.is_empty())
}
/// The value in words, for a message.
pub fn show(v: &Value) -> String {
    match v {
        Value::Null => "nothing".into(),
        Value::Bool(b) => if *b { "TRUE" } else { "FALSE" }.into(),
        Value::Int(i) => i.to_string(),
        Value::Num(n) => plain(*n),
        Value::Text(t) => format!("“{}”", squeeze(t)),
        Value::Date(d) => d.format("%-d %b %Y").to_string(),
        Value::DateTime(t) => t.format("%-d %b %Y %H:%M").to_string(),
    }
}
pub fn plain(n: f64) -> String {
    let s = format!("{n:.6}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}
pub fn show_cell(c: &Cell) -> String {
    if let (Some(f), true) = (&c.f, c.v.blank()) {
        return format!("the formula ={f}");
    }
    match &c.v {
        V::None => "nothing".into(),
        V::Num(n) => plain(*n),
        V::Text(t) if t.trim().is_empty() => "nothing".into(),
        V::Text(t) => format!("“{}”", squeeze(t)),
        V::Bool(b) => if *b { "TRUE" } else { "FALSE" }.into(),
        V::Error(e) => e.clone(),
    }
}
