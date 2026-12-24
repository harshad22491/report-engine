//! What the rule language means by "blank", "the same", "before" and "as a number".
//! Everything that evaluates or writes rules (`eval`, `sql`) follows this file and nothing else.
//!
//! * **Blank** is Null, or text of nothing but spaces. Tabs and line ends are visible characters.
//! * **Text** from a column, a group, a fold or a Coalesce loses the spaces at its end. Two texts are the same when they differ only
//!   in upper and lower case or in spaces at the end. Order is by the characters of the lower-case text.
//! * **Numbers** are the same when they agree to six decimals. Rounding takes halves away from zero, as
//!   Excel does, and sees 1.005 as the 1.005 a person reads, not as the binary number a little below it.
//! * **Text beside a number**: the text is read as a number (`0012` is 12); text that is no number
//!   is blank there, so it equals no number.
//! * **Dates**: a date beside a date with a time compares by the day. Text is read as a date when it
//!   looks like `2026-07-31` (anything may follow a space or T), `20260731` or `31/07/2026` (also with `-` or `.`);
//!   the whole number 20260731 is that day too.
//! * **Logic has two values.** Eq: two blanks are the same, a blank is not the same as anything else.
//!   Ne is exactly the opposite of Eq. Lt, Le, Gt, Ge are false when a side is blank.
//!   In a join or a fold a blank key matches nothing.
//! * **Arithmetic** with a blank gives blank. `Concat` reads a blank as nothing. A date moved by more
//!   than `MOST_DAYS` is blank.
//! * **Order** puts blanks first. Rows that tie stand in primary key order, or as stored without a key.
//! * **Folds** skip blanks: Sum, Min, Max, Avg over nothing give blank, Count gives 0. First and Last
//!   take the first and last row, blank or not. `Count` of a constant counts rows.
use chrono::{Datelike, NaiveDate, NaiveDateTime, Timelike};
pub use model::Clock;
use model::{Kind, Value};
use std::borrow::Cow;
use std::cmp::Ordering;

/// The type an expression has before any row is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Ty {
    /// Always blank.
    Null,
    Bool,
    Int,
    Num,
    Text,
    Date,
    DateTime,
}
impl Ty {
    pub fn is_number(self) -> bool {
        matches!(self, Ty::Bool | Ty::Int | Ty::Num)
    }
    pub fn is_date(self) -> bool {
        matches!(self, Ty::Date | Ty::DateTime)
    }
    pub fn of_kind(k: Kind) -> Ty {
        match k {
            Kind::Bool => Ty::Bool,
            Kind::Int => Ty::Int,
            Kind::Num => Ty::Num,
            Kind::Text => Ty::Text,
            Kind::Date => Ty::Date,
            Kind::DateTime => Ty::DateTime,
        }
    }
    pub fn of(v: &Value) -> Ty {
        match v {
            Value::Null => Ty::Null,
            Value::Bool(_) => Ty::Bool,
            Value::Int(_) => Ty::Int,
            Value::Num(_) => Ty::Num,
            Value::Text(_) => Ty::Text,
            Value::Date(_) => Ty::Date,
            Value::DateTime(_) => Ty::DateTime,
        }
    }
    /// The type that holds values of both: the branches of a Case, the parts of a Coalesce.
    pub fn both(self, o: Ty) -> Ty {
        use Ty::*;
        match (self, o) {
            (a, b) if a == b => a,
            (Null, x) | (x, Null) => x,
            (a, b) if a.is_number() && b.is_number() => {
                if a == Num || b == Num {
                    Num
                } else {
                    Int
                }
            }
            (a, b) if a.is_date() && b.is_date() => DateTime,
            _ => Text,
        }
    }
    /// The type two sides are read as when they are compared.
    pub fn compared(self, o: Ty) -> Ty {
        use Ty::*;
        match (self, o) {
            (Null, Null) => Text,
            (Null, x) | (x, Null) => x.compared(x),
            (DateTime, DateTime) => DateTime,
            (a, b) if a.is_date() || b.is_date() => Date,
            (Text, Text) => Text,
            _ => Num,
        }
    }
}

/// Text without the spaces at its end.
pub fn rtrim(s: &str) -> &str {
    s.trim_end_matches(' ')
}
pub fn blank_text(s: &str) -> bool {
    s.bytes().all(|b| b == b' ')
}
pub fn blank(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::Text(t) => blank_text(t),
        _ => false,
    }
}
/// The form two texts are compared in.
pub fn fold(s: &str) -> Cow<'_, str> {
    let s = rtrim(s);
    if s.bytes().all(|b| b.is_ascii() && !b.is_ascii_uppercase()) {
        Cow::Borrowed(s)
    } else if s.is_ascii() {
        Cow::Owned(s.to_ascii_lowercase())
    } else {
        Cow::Owned(s.to_lowercase())
    }
}
/// The form two numbers are compared in: millionths, whole.
pub fn num_key(x: f64) -> f64 {
    let m = x.abs() * 1e6;
    let r = if m < 1e15 { (m + 0.501).floor() } else { m };
    if x < 0.0 && r != 0.0 {
        -r
    } else {
        r
    }
}
/// Halves away from zero, as read in ten decimals.
pub fn round(x: f64, decimals: i32) -> f64 {
    let p = 10f64.powi(decimals.abs());
    let a = x.abs() + 1e-9;
    let r = if decimals >= 0 {
        let whole = a * p;
        if whole >= 1e15 {
            return x;
        }
        (whole + 0.5).floor() / p
    } else {
        (a / p + 0.5).floor() * p
    };
    if x < 0.0 && r != 0.0 {
        -r
    } else {
        r
    }
}
/// Digits with at most one point and one sign in front, read to six decimals.
pub fn parse_num(s: &str) -> Option<f64> {
    let t = s.trim_matches(' ');
    let u = t.strip_prefix(['+', '-']).unwrap_or(t);
    let (mut digits, mut dots) = (0, 0);
    for b in u.bytes() {
        match b {
            b'0'..=b'9' => digits += 1,
            b'.' => dots += 1,
            _ => return None,
        }
    }
    if digits == 0 || dots > 1 || u.split('.').next().unwrap_or("").len() > 22 {
        return None;
    }
    let x: f64 = t.parse().ok()?;
    Some(if x.abs() < 1e9 { num_key(x) / 1e6 } else { x })
}
/// As a person writes it: up to six decimals, no zeros at the end, and never more than the 15 digits
/// a stored number is sure of.
pub fn num_text(x: f64) -> String {
    let k = num_key(x) / 1e6;
    if k == k.trunc() && k.abs() < 1e15 {
        return format!("{}", k as i64);
    }
    let whole = k.abs().log10().max(0.0) as usize + 1;
    let s = format!("{k:.*}", 15usize.saturating_sub(whole).min(6));
    if !s.contains('.') {
        return s;
    }
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}
pub fn parse_date(s: &str) -> Option<NaiveDate> {
    let b = s.trim_matches(' ').as_bytes();
    let n = |r: std::ops::Range<usize>| -> Option<u32> {
        b[r].iter().try_fold(0u32, |a, c| {
            c.is_ascii_digit().then(|| a * 10 + (c - b'0') as u32)
        })
    };
    let sep = |c: u8| matches!(c, b'/' | b'-' | b'.');
    let (y, m, d) = if b.len() == 8 {
        (n(0..4)?, n(4..6)?, n(6..8)?)
    } else if b.len() >= 10 && b[4] == b'-' && b[7] == b'-' {
        if b.len() > 10 && !matches!(b[10], b' ' | b'T' | b't') {
            return None;
        }
        (n(0..4)?, n(5..7)?, n(8..10)?)
    } else if b.len() == 10 && sep(b[2]) && b[5] == b[2] {
        (n(6..10)?, n(3..5)?, n(0..2)?)
    } else {
        return None;
    };
    (1000..=2999).contains(&y).then_some(())?;
    NaiveDate::from_ymd_opt(y as i32, m, d)
}
/// 20260731 as a day.
pub fn number_date(x: f64) -> Option<NaiveDate> {
    if x != x.trunc() || !(10000101.0..=29991231.0).contains(&x) {
        return None;
    }
    let n = x as u32;
    NaiveDate::from_ymd_opt((n / 10000) as i32, n / 100 % 100, n % 100)
}
pub const MOST_DAYS: f64 = 100_000.0;
pub const MONTHS: &str = "JanFebMarAprMayJunJulAugSepOctNovDec";
pub fn month_name(m: u32) -> &'static str {
    let i = (m as usize - 1) * 3;
    &MONTHS[i..i + 3]
}

pub(crate) const NO_DAY: i32 = i32::MIN;
pub(crate) const NO_TIME: i64 = i64::MIN;
pub(crate) fn day_no(d: NaiveDate) -> i32 {
    d.num_days_from_ce()
}
pub(crate) fn no_day(n: i32) -> Option<NaiveDate> {
    if n == NO_DAY {
        None
    } else {
        NaiveDate::from_num_days_from_ce_opt(n)
    }
}
const US_DAY: i64 = 86_400_000_000;
pub(crate) fn time_no(t: NaiveDateTime) -> i64 {
    day_no(t.date()) as i64 * US_DAY
        + t.num_seconds_from_midnight() as i64 * 1_000_000
        + (t.nanosecond() as i64 / 1000).min(999_999)
}
pub(crate) fn no_time(n: i64) -> Option<NaiveDateTime> {
    if n == NO_TIME {
        return None;
    }
    let d = NaiveDate::from_num_days_from_ce_opt(n.div_euclid(US_DAY) as i32)?;
    let us = n.rem_euclid(US_DAY);
    d.and_hms_micro_opt(
        (us / 3_600_000_000) as u32,
        (us / 60_000_000 % 60) as u32,
        (us / 1_000_000 % 60) as u32,
        (us % 1_000_000) as u32,
    )
}
pub(crate) fn time_day(n: i64) -> i32 {
    if n == NO_TIME {
        NO_DAY
    } else {
        n.div_euclid(US_DAY) as i32
    }
}
pub(crate) fn day_time(n: i32) -> i64 {
    if n == NO_DAY {
        NO_TIME
    } else {
        n as i64 * US_DAY
    }
}

/// A value read as another type. Blank when it cannot be.
pub fn cast(v: &Value, to: Ty) -> Value {
    if blank(v) {
        return Value::Null;
    }
    let number = |v: &Value| match v {
        Value::Text(t) => parse_num(t),
        _ => v.as_f64(),
    };
    let day = |v: &Value| match v {
        Value::Text(t) => parse_date(t),
        Value::Int(_) | Value::Num(_) => number_date(v.as_f64().unwrap()),
        _ => v.as_date(),
    };
    match to {
        Ty::Null => Value::Null,
        Ty::Bool => number(v).map_or(Value::Null, |x| Value::Bool(num_key(x) != 0.0)),
        Ty::Int => number(v).map_or(Value::Null, |x| Value::Int(round(x, 0) as i64)),
        Ty::Num => number(v).map_or(Value::Null, Value::Num),
        Ty::Text => match v {
            Value::Text(_) => v.clone(),
            Value::Date(_) | Value::DateTime(_) => {
                Value::text(v.as_date().unwrap().format("%Y-%m-%d").to_string())
            }
            _ => Value::text(num_text(v.as_f64().unwrap())),
        },
        Ty::Date => day(v).map_or(Value::Null, Value::Date),
        Ty::DateTime => match v {
            Value::DateTime(_) => v.clone(),
            _ => day(v).map_or(Value::Null, |d| {
                Value::DateTime(d.and_hms_opt(0, 0, 0).unwrap())
            }),
        },
    }
}
/// How two values stand to each other; blanks first. None: they cannot be compared.
pub fn compare(a: &Value, b: &Value) -> Option<Ordering> {
    match (blank(a), blank(b)) {
        (true, true) => return Some(Ordering::Equal),
        (true, false) => return Some(Ordering::Less),
        (false, true) => return Some(Ordering::Greater),
        _ => {}
    }
    let ty = Ty::of(a).compared(Ty::of(b));
    match (cast(a, ty), cast(b, ty)) {
        (Value::Null, _) | (_, Value::Null) => None,
        (Value::Text(x), Value::Text(y)) => Some(fold(&x).cmp(&fold(&y))),
        (Value::Date(x), Value::Date(y)) => Some(x.cmp(&y)),
        (Value::DateTime(x), Value::DateTime(y)) => Some(time_no(x).cmp(&time_no(y))),
        (x, y) => num_key(x.as_f64()?).partial_cmp(&num_key(y.as_f64()?)),
    }
}
/// The meaning of Eq: also right for a workbook cell beside a database value.
pub fn same(a: &Value, b: &Value) -> bool {
    compare(a, b) == Some(Ordering::Equal)
}
/// As `same`, but a number may have been typed with only the decimals the column shows,
/// and text may have spaces in front.
pub fn same_shown(book: &Value, db: &Value, decimals: Option<u8>) -> bool {
    if same(book, db) {
        return true;
    }
    if let (Value::Text(a), Value::Text(b)) = (book, db) {
        return fold(a.trim()) == fold(b.trim());
    }
    match (decimals, cast(book, Ty::Num), cast(db, Ty::Num)) {
        (Some(d), Value::Num(a), Value::Num(b)) => {
            num_key(round(a, d as i32)) == num_key(round(b, d as i32))
        }
        _ => false,
    }
}
