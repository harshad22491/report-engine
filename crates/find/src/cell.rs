//! What counts as "the same value": normalised keys and the comparison of a book cell with a computed one.
use chrono::{Datelike, NaiveDate, Timelike};
use model::Value;

pub type Key = u64;
pub const BLANK: Key = 0;

pub fn mix(a: u64, b: u64) -> u64 {
    let mut h = (a ^ b.wrapping_mul(0x9E37_79B9_7F4A_7C15)).wrapping_add(0x632B_E59B_D9B4_E019);
    h ^= h >> 32;
    h = h.wrapping_mul(0xE703_7ED1_A0B4_28DB);
    h ^= h >> 29;
    h = h.wrapping_mul(0x8EBC_6AF0_9C88_C6E3);
    (h ^ (h >> 32)).max(1)
}

/// A hasher for keys that are already well mixed.
#[derive(Default, Clone, Copy)]
pub struct Pass(u64);
impl std::hash::Hasher for Pass {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, b: &[u8]) {
        for x in b {
            self.0 = mix(self.0, *x as u64);
        }
    }
    fn write_u64(&mut self, x: u64) {
        self.0 = mix(self.0, x);
    }
    fn write_u32(&mut self, x: u32) {
        self.write_u64(x as u64)
    }
    fn write_usize(&mut self, x: usize) {
        self.write_u64(x as u64)
    }
    fn write_u8(&mut self, x: u8) {
        self.write_u64(x as u64)
    }
}
pub type Build = std::hash::BuildHasherDefault<Pass>;
pub type Map<K, V> = std::collections::HashMap<K, V, Build>;
pub type Set<K> = std::collections::HashSet<K, Build>;

pub fn num_key(x: f64) -> Key {
    if !x.is_finite() {
        return BLANK;
    }
    let r = x.round();
    if (x - r).abs() < 1e-7 && r.abs() < 9e15 {
        mix(1, r as i64 as u64)
    } else {
        mix(2, (x * 1e4).round() as i64 as u64)
    }
}
pub fn date_key(d: NaiveDate) -> Key {
    mix(3, d.num_days_from_ce() as u64)
}

/// Text that is written like a plain number: `12`, `0012`, `-3.50`.
pub fn text_number(s: &str) -> Option<f64> {
    let s = s.trim();
    let b = s.as_bytes();
    // zeros in front do not count: keys of eighteen places are common
    let zeros = b.iter().take_while(|c| **c == b'0').count();
    if b.is_empty() || b.len() - zeros > 15 || b.len() > 40 {
        return None;
    }
    let mut dot = false;
    let mut digit = false;
    for (i, c) in b.iter().enumerate() {
        match c {
            b'0'..=b'9' => digit = true,
            b'-' if i == 0 => {}
            b'.' if !dot => dot = true,
            _ => return None,
        }
    }
    if digit {
        s.parse().ok()
    } else {
        None
    }
}

pub fn text_key(s: &str) -> Key {
    let t = s.trim();
    if t.is_empty() {
        return BLANK;
    }
    if let Some(n) = text_number(t) {
        return num_key(n);
    }
    let mut h = 4u64;
    let mut acc = 0u64;
    let mut n = 0;
    let mut space = false;
    let mut push = |c: u32| {
        acc = (acc << 8) ^ c as u64;
        n += 1;
        if n == 7 {
            h = mix(h, acc);
            acc = 0;
            n = 0;
        }
    };
    for c in t.chars() {
        if c.is_whitespace() || c == '\u{a0}' {
            space = true;
            continue;
        }
        if space {
            push(' ' as u32);
            space = false;
        }
        if c.is_ascii() {
            push(c.to_ascii_uppercase() as u32);
        } else {
            c.to_uppercase().for_each(|c| push(c as u32));
        }
    }
    mix(h, acc ^ ((n as u64) << 60))
}

/// Dates with a time count as their day: the time is compared later, by `agree`.
pub fn key(v: &Value) -> Key {
    match v {
        Value::Null => BLANK,
        Value::Bool(b) => num_key(*b as u8 as f64),
        Value::Int(i) => mix(1, *i as u64),
        Value::Num(x) => num_key(*x),
        Value::Text(t) => text_key(t),
        Value::Date(d) => date_key(*d),
        Value::DateTime(t) => date_key(t.date()),
    }
}

pub fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Text(t) => text_number(t),
        v => v.as_f64(),
    }
}

pub fn pow10(d: u8) -> f64 {
    10f64.powi(d as i32)
}
pub fn round(x: f64, d: u8) -> f64 {
    let p = pow10(d);
    let s = x.abs() * p;
    // 1.005 is stored a hair below: what people call a half goes up
    ((s + 0.5 + s * 1e-12 + 1e-9).floor() / p).copysign(x)
}
/// Decimals needed to write `x`, at most 6.
pub fn decimals(x: f64) -> u8 {
    (0..6)
        .find(|d| (x - (x * pow10(*d)).round() / pow10(*d)).abs() < 1e-7 * (1.0 + x.abs() * 1e-6))
        .unwrap_or(6)
}
pub fn near(y: f64, x: f64, dec: u8) -> bool {
    (y - x).abs() <= 0.5 / pow10(dec) * 1.0001 + x.abs() * 1e-11
}

/// Does the book's cell say the same as the computed value? `dec`: decimals the column is written with.
pub fn agree(y: &Value, x: &Value, dec: u8) -> bool {
    if y.is_blank() || x.is_blank() {
        return y.is_blank() && x.is_blank();
    }
    if let (Some(d), Some(e)) = (y.as_date(), x.as_date()) {
        if d != e {
            return false;
        }
        return match (y, x) {
            (Value::DateTime(a), Value::DateTime(b)) => {
                a.time().num_seconds_from_midnight() == 0
                    || (a.signed_duration_since(*b)).num_seconds().abs() < 60
            }
            (Value::DateTime(a), _) => a.time().num_seconds_from_midnight() == 0,
            _ => true,
        };
    }
    match (number(y), number(x)) {
        (Some(a), Some(b)) => near(a, b, dec),
        (None, None) => key(y) == key(x),
        _ => false,
    }
}

const NOTHING: [&str; 14] = [
    "-", "--", "---", "NIL", "N/A", "NA", "N.A.", "N.A", "NONE", "NULL", "#N/A", "_", ".", "—",
];
/// A book cell without what only the eye needs: `-` and `NIL` are blanks, `1,240.50` is a number.
pub fn clean(v: &Value) -> Value {
    let Value::Text(t) = v else { return v.clone() };
    let s = t.trim();
    if s.is_empty() || NOTHING.iter().any(|n| s.eq_ignore_ascii_case(n)) {
        return Value::Null;
    }
    if s.contains(',')
        && s.bytes()
            .all(|c| c.is_ascii_digit() || c == b',' || c == b'.' || c == b'-')
    {
        if let Some(n) = text_number(&s.replace(',', "")) {
            return Value::Num(n);
        }
    }
    v.clone()
}

/// Dates typed as text: `5/7/26`, `05-07-2026`, `5 Jul 2026`, `2026-07-05`. Day before month unless `month_first`.
pub fn text_date(s: &str, month_first: bool) -> Option<NaiveDate> {
    let s = s.trim();
    let s = s
        .split_once(' ')
        .filter(|(a, b)| a.len() >= 8 && b.contains(':'))
        .map_or(s, |x| x.0);
    let p: Vec<&str> = s
        .split(|c: char| matches!(c, '/' | '-' | '.' | ' ' | ','))
        .filter(|x| !x.is_empty())
        .collect();
    if p.len() != 3 {
        return None;
    }
    let month = |t: &str| {
        let t = t.to_ascii_lowercase();
        [
            "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
        ]
        .iter()
        .position(|m| t.starts_with(m))
        .map(|i| i as u32 + 1)
    };
    let year = |t: &str| {
        t.parse::<i32>()
            .ok()
            .filter(|_| t.len() == 2 || t.len() == 4)
            .map(|y| if y < 100 { y + 2000 } else { y })
    };
    if p[0].len() == 4 {
        return NaiveDate::from_ymd_opt(
            year(p[0])?,
            p[1].parse().ok().or_else(|| month(p[1]))?,
            p[2].parse().ok()?,
        );
    }
    let (d, m) = match (p[0].parse::<u32>(), p[1].parse::<u32>()) {
        (Ok(a), Ok(b)) => {
            if month_first {
                (b, a)
            } else {
                (a, b)
            }
        }
        (Ok(a), Err(_)) => (a, month(p[1])?),
        (Err(_), Ok(b)) => (b, month(p[0])?),
        _ => return None,
    };
    NaiveDate::from_ymd_opt(year(p[2])?, m, d)
}

/// As a person would write it in a text cell.
pub fn show(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Bool(b) => if *b { "1" } else { "0" }.into(),
        Value::Int(i) => i.to_string(),
        Value::Num(x) => {
            if (x - x.round()).abs() < 1e-9 && x.abs() < 1e15 {
                format!("{}", x.round() as i64)
            } else {
                let s = format!("{:.6}", x);
                s.trim_end_matches('0').trim_end_matches('.').to_string()
            }
        }
        Value::Text(t) => t.trim().to_string(),
        Value::Date(d) => d.format("%Y-%m-%d").to_string(),
        // a rule that needs text of a moment gets its day, here and wherever rules are run
        Value::DateTime(t) => t.date().format("%Y-%m-%d").to_string(),
    }
}

/// Order of values as a database would sort them; blanks first.
pub fn cmp(a: &Value, b: &Value) -> std::cmp::Ordering {
    use std::cmp::Ordering::*;
    match (a.is_blank(), b.is_blank()) {
        (true, true) => return Equal,
        (true, _) => return Less,
        (_, true) => return Greater,
        _ => {}
    }
    let time = |v: &Value| match v {
        Value::DateTime(t) => Some(*t),
        Value::Date(d) => d.and_hms_opt(0, 0, 0),
        _ => None,
    };
    if let (Some(x), Some(y)) = (time(a), time(b)) {
        return x.cmp(&y);
    }
    // Each kind stands apart: "10", "9A" and "9" compared two by two, now as numbers and now as
    // text, have no order at all, and a sort may stop the program on that.
    let kind = |v: &Value| match (time(v), number(v)) {
        (Some(_), _) => 1,
        (_, Some(_)) => 0,
        _ => 2,
    };
    match (kind(a), kind(b)) {
        (0, 0) => {}
        (2, 2) => return show(a).to_uppercase().cmp(&show(b).to_uppercase()),
        (x, y) => return x.cmp(&y),
    }
    let (x, y) = (number(a).unwrap_or(0.0), number(b).unwrap_or(0.0));
    x.partial_cmp(&y).unwrap_or_else(|| x.total_cmp(&y))
}

#[cfg(test)]
mod order {
    use super::*;

    #[test]
    fn mixed_values_have_one_order() {
        let day = chrono::NaiveDate::from_ymd_opt(2026, 1, 2).unwrap();
        let mut all: Vec<Value> = [
            "9",
            "10",
            "9A",
            "10B",
            "1",
            "100",
            "A",
            "-5",
            "0.5",
            "",
            "2026-01-02",
        ]
        .iter()
        .map(|t| Value::text(*t))
        .collect();
        all.extend([Value::Null, Value::Int(7), Value::Date(day)]);
        all.push(Value::DateTime(day.and_hms_opt(3, 4, 5).unwrap()));
        for a in &all {
            for b in &all {
                assert_eq!(cmp(a, b), cmp(b, a).reverse(), "{a:?} {b:?}");
                for c in &all {
                    if cmp(a, b).is_le() && cmp(b, c).is_le() {
                        assert!(cmp(a, c).is_le(), "{a:?} {b:?} {c:?}");
                    }
                }
            }
        }
    }
}
