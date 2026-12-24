//! Declared types -> `Kind`, and text -> values.
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use model::{Column, Kind, Value};
use std::collections::HashMap;
use std::sync::Arc;

/// `decimal(18,3)` -> Num, `CHAR(10)` -> Text, `datetime2(7)` -> DateTime. None when the type says nothing.
pub fn kind_of(declared: &str) -> Option<Kind> {
    let low = declared.trim().to_ascii_lowercase();
    if low.ends_with(']') {
        return Some(Kind::Text); // PostgreSQL's `integer[]`
    }
    let (head, args) = match low.split_once('(') {
        Some((h, rest)) => (h.trim(), rest.split(')').next().unwrap_or("")),
        None => (low.as_str(), ""),
    };
    let word = head.split_whitespace().next().unwrap_or("");
    let scale = args
        .split_once(',')
        .and_then(|(_, s)| s.trim().parse::<i32>().ok());
    Some(match word {
        "" => return None,
        "bit" if args.is_empty() || args.trim() == "1" => Kind::Bool,
        "bit" | "varbit" => Kind::Text,
        "bool" | "boolean" | "yesno" | "logical" => Kind::Bool,
        "int" | "integer" | "bigint" | "smallint" | "tinyint" | "mediumint" | "int2" | "int4"
        | "int8" | "serial" | "bigserial" | "smallserial" | "year" | "autonumber" | "counter"
        | "long" | "byte" => Kind::Int,
        "decimal" | "numeric" | "dec" | "number" => match (args.is_empty(), scale) {
            (false, None | Some(0)) => Kind::Int,
            _ => Kind::Num,
        },
        "money" | "smallmoney" | "float" | "real" | "double" | "currency" | "float4" | "float8"
        | "single" => Kind::Num,
        "date" => Kind::Date,
        "datetime" | "datetime2" | "smalldatetime" | "datetimeoffset" | "timestamptz" => {
            Kind::DateTime
        }
        // SQL Server's old `timestamp` is a row counter; its reader maps it before coming here.
        "timestamp" => Kind::DateTime,
        w if w.contains("char") || w.contains("text") || w.contains("clob") => Kind::Text,
        "string" | "memo" | "uuid" | "uniqueidentifier" | "xml" | "json" | "jsonb" | "enum"
        | "set" | "time" | "timetz" | "interval" | "name" | "citext" | "inet" | "blob"
        | "binary" | "varbinary" | "image" | "bytea" | "rowversion" | "sql_variant"
        | "hierarchyid" | "geography" | "geometry" | "tinyblob" | "mediumblob" | "longblob" => {
            Kind::Text
        }
        w if w.contains("int") => Kind::Int,
        w if w.contains("double") || w.contains("floa") || w.contains("real") => Kind::Num,
        _ => return None,
    })
}

/// ISO text only: `2026-07-01`, `2026-07-01 10:30:00.000`, `2026-07-01T10:30`, also `20260701`.
pub fn iso(s: &str) -> Option<NaiveDateTime> {
    let s = s.trim();
    let b = s.as_bytes();
    if b.len() == 8 && b.iter().all(u8::is_ascii_digit) {
        return ymd(&s[..4], &s[4..6], &s[6..8])?.and_hms_opt(0, 0, 0);
    }
    if b.len() < 10 || !s.is_ascii() || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let day = ymd(&s[..4], &s[5..7], &s[8..10])?;
    if b.len() == 10 {
        return day.and_hms_opt(0, 0, 0);
    }
    if b[10] != b' ' && b[10] != b'T' {
        return None;
    }
    Some(day.and_time(clock(s[11..].trim())?))
}
fn ymd(y: &str, m: &str, d: &str) -> Option<NaiveDate> {
    NaiveDate::from_ymd_opt(y.parse().ok()?, m.parse().ok()?, d.parse().ok()?)
}
/// `10:30`, `10:30:05`, `10:30:05.123`, `10:30 PM`, with or without a zone after it (which is dropped).
fn clock(s: &str) -> Option<NaiveTime> {
    let up = s.to_ascii_uppercase();
    let (body, pm) = match (up.strip_suffix("AM"), up.strip_suffix("PM")) {
        (Some(b), _) => (b.trim().to_string(), Some(false)),
        (_, Some(b)) => (b.trim().to_string(), Some(true)),
        _ => (up, None),
    };
    let body = body
        .split(['+', 'Z', '-'])
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    let mut p = body.split(':');
    let mut h: u32 = p.next()?.trim().parse().ok()?;
    let m: u32 = p.next()?.trim().parse().ok()?;
    let (sec, nano) = match p.next() {
        None => (0, 0),
        Some(x) => {
            let (a, f) = x.split_once('.').unwrap_or((x, ""));
            let mut f: String = f.chars().take(9).collect();
            while f.len() < 9 {
                f.push('0');
            }
            (a.trim().parse().ok()?, f.parse().ok()?)
        }
    };
    if p.next().is_some() {
        return None;
    }
    match pm {
        Some(true) if h < 12 => h += 12,
        Some(false) if h == 12 => h = 0,
        _ => {}
    }
    NaiveTime::from_hms_nano_opt(h, m, sec, nano)
}

/// Which way round a column writes its dates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Dmy,
    Mdy,
    Ymd,
}
/// A date as people or exports write it. `order` decides `03/04/2026`; month names decide themselves.
pub fn loose(s: &str, order: Order) -> Option<NaiveDateTime> {
    let s = s.trim();
    if s.len() < 6 || s.len() > 40 || !s.is_ascii() {
        return None;
    }
    if s.as_bytes().get(4) == Some(&b'-') {
        return iso(s);
    }
    let (d, rest) = match s.find([' ', 'T']) {
        // `01 Jul 2026 10:00`: the date itself has spaces
        Some(i) if s[..i].contains(['/', '-', '.']) => (&s[..i], s[i + 1..].trim()),
        Some(_) => {
            let mut it = s.splitn(4, [' ', ',']).filter(|x| !x.is_empty());
            let (a, b, c) = (it.next()?, it.next()?, it.next()?);
            let end = c.as_ptr() as usize - s.as_ptr() as usize + c.len();
            let day = by_parts(a, b, c, order)?;
            let rest = s[end..].trim();
            return Some(day.and_time(if rest.is_empty() {
                NaiveTime::MIN
            } else {
                clock(rest)?
            }));
        }
        None => (s, ""),
    };
    let mut it = d.split(['/', '-', '.']);
    let (a, b, c) = (it.next()?, it.next()?, it.next()?);
    if it.next().is_some() {
        return None;
    }
    let day = by_parts(a, b, c, order)?;
    Some(day.and_time(if rest.is_empty() {
        NaiveTime::MIN
    } else {
        clock(rest)?
    }))
}
fn by_parts(a: &str, b: &str, c: &str, order: Order) -> Option<NaiveDate> {
    let month = |x: &str| -> Option<u32> {
        const M: [&str; 12] = [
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
        let x = x.to_ascii_lowercase();
        if x.len() < 3 {
            return None;
        }
        M.iter()
            .position(|m| m.starts_with(&x) || (x == "sept" && *m == "september"))
            .map(|i| i as u32 + 1)
    };
    let num = |x: &str| -> Option<u32> {
        (x.len() <= 4 && !x.is_empty() && x.bytes().all(|b| b.is_ascii_digit()))
            .then(|| x.parse().ok())?
    };
    let year = |x: &str| -> Option<i32> {
        let n = num(x)? as i32;
        match x.len() {
            4 => Some(n),
            2 => Some(if n < 70 { 2000 + n } else { 1900 + n }),
            _ => None,
        }
    };
    if let Some(m) = month(b) {
        return NaiveDate::from_ymd_opt(year(c)?, m, num(a)?);
    }
    if let Some(m) = month(a) {
        return NaiveDate::from_ymd_opt(year(c)?, m, num(b)?);
    }
    if a.len() == 4 {
        return NaiveDate::from_ymd_opt(year(a)?, num(b)?, num(c)?);
    }
    match order {
        Order::Dmy => NaiveDate::from_ymd_opt(year(c)?, num(b)?, num(a)?),
        Order::Mdy => NaiveDate::from_ymd_opt(year(c)?, num(a)?, num(b)?),
        Order::Ymd => NaiveDate::from_ymd_opt(year(a)?, num(b)?, num(c)?),
    }
}

/// `1,234.50`, `12,34,567`, `(5.00)`, `-3`, `5.00-`, also `1.234,50` with `comma`. Not codes such as `007`.
pub fn number(s: &str, comma: bool) -> Option<Value> {
    let s = s.trim();
    let (s, neg) = if let Some(x) = s.strip_prefix('(').and_then(|x| x.strip_suffix(')')) {
        (x, true)
    } else if let Some(x) = s.strip_prefix('-').or_else(|| s.strip_suffix('-')) {
        (x.trim(), true)
    } else {
        (s, false)
    };
    let (group, point) = if comma { ('.', ',') } else { (',', '.') };
    let (whole, frac) = match s.split_once(point) {
        Some((w, f)) => (w, Some(f)),
        None => (s, None),
    };
    let mut parts = whole.split(group);
    let first = parts.next()?;
    let mut digits = first.to_string();
    let rest: Vec<&str> = parts.collect();
    if !rest.is_empty() {
        // thousands, or lakhs: the last group has three, the ones before two or three
        if first.is_empty()
            || first.len() > 3
            || rest.last()?.len() != 3
            || rest.iter().any(|g| g.len() != 3 && g.len() != 2)
        {
            return None;
        }
        rest.iter().for_each(|g| digits.push_str(g));
    }
    let (body, exp) = match frac {
        Some(f) => match f.split_once(['E', 'e']) {
            Some((f, e)) => (f, Some(e)),
            None => (f, None),
        },
        None => ("", None),
    };
    let ok = |x: &str| x.bytes().all(|b| b.is_ascii_digit());
    if !ok(&digits) || !ok(body) || (digits.is_empty() && body.is_empty()) || digits.len() > 15 {
        return None;
    }
    if digits.len() > 1 && digits.starts_with('0') {
        return None;
    }
    if let Some(e) = exp {
        e.parse::<i32>().ok()?;
    }
    if frac.is_none() {
        let n: i64 = digits.parse().ok()?;
        return Some(Value::Int(if neg { -n } else { n }));
    }
    let n: f64 = format!(
        "{}.{}{}",
        if digits.is_empty() { "0" } else { &digits },
        if body.is_empty() { "0" } else { body },
        exp.map(|e| format!("e{e}")).unwrap_or_default()
    )
    .parse()
    .ok()?;
    Some(Value::Num(if neg { -n } else { n }))
}

/// A decimal kept as whole number and scale, to the nearest f64.
pub fn decimal(n: i128, scale: u32) -> f64 {
    if n.unsigned_abs() < 1 << 53 && scale <= 22 {
        n as f64 / 10f64.powi(scale as i32)
    } else {
        let s = format!(
            "{}{:0>w$}",
            if n < 0 { "-" } else { "" },
            n.unsigned_abs(),
            w = scale as usize + 1
        );
        let cut = s.len() - scale as usize;
        format!("{}.{}", &s[..cut], &s[cut..])
            .parse()
            .unwrap_or(f64::NAN)
    }
}

/// Fills one `Column`: repeated texts are stored once, and values take the column's kind.
pub struct Filler {
    pub column: Column,
    seen: HashMap<Arc<str>, ()>,
    /// No declared type: settle the kind from the values at the end.
    open: bool,
    pub bytes: usize,
}
const CELL: usize = std::mem::size_of::<Value>();
impl Filler {
    pub fn new(name: &str, declared: &str, kind: Option<Kind>, primary_key: bool) -> Filler {
        Filler {
            column: Column {
                name: name.into(),
                kind: kind.unwrap_or_default(),
                declared: declared.into(),
                primary_key,
                cells: Vec::new(),
            },
            seen: HashMap::new(),
            open: kind.is_none(),
            bytes: 0,
        }
    }
    pub fn text(&mut self, s: &str) {
        let v = if self.open {
            self.keep(s)
        } else {
            match self.column.kind {
                Kind::Text => self.keep(s),
                k => fit_text(s, k).unwrap_or_else(|| self.keep(s)),
            }
        };
        self.put(v);
    }
    fn keep(&mut self, s: &str) -> Value {
        if let Some((k, _)) = self.seen.get_key_value(s) {
            return Value::Text(k.clone());
        }
        let a: Arc<str> = Arc::from(s);
        self.bytes += s.len() + 16;
        // a column of all different texts gains nothing from the index
        if self.seen.len() < 200_000 {
            self.bytes += 24;
            self.seen.insert(a.clone(), ());
        }
        Value::Text(a)
    }
    pub fn int(&mut self, n: i64) {
        let v = match self.column.kind {
            _ if self.open => Value::Int(n),
            Kind::Bool if n == 0 || n == 1 => Value::Bool(n == 1),
            Kind::Num => Value::Num(n as f64),
            Kind::Text => return self.text(&n.to_string()),
            _ => Value::Int(n),
        };
        self.put(v);
    }
    pub fn num(&mut self, n: f64) {
        let v = match self.column.kind {
            _ if !n.is_finite() => Value::Null,
            Kind::Int if n.fract() == 0.0 && n.abs() < 9e15 => Value::Int(n as i64),
            Kind::Text if !self.open => return self.text(&n.to_string()),
            _ => Value::Num(n),
        };
        self.put(v);
    }
    pub fn value(&mut self, v: Value) {
        match v {
            Value::Text(t) => self.text(&t),
            Value::Int(n) => self.int(n),
            Value::Num(n) => self.num(n),
            Value::DateTime(t) if self.column.kind == Kind::Date && !self.open => {
                self.put(Value::Date(t.date()))
            }
            Value::Date(d) if self.column.kind == Kind::DateTime && !self.open => {
                self.put(Value::DateTime(d.and_time(NaiveTime::MIN)))
            }
            v => self.put(v),
        }
    }
    pub fn put(&mut self, v: Value) {
        self.bytes += CELL;
        self.column.cells.push(v);
    }
    pub fn done(mut self) -> Column {
        self.column.cells.shrink_to_fit();
        if self.open {
            settle(&mut self.column);
        }
        self.column
    }
}
fn fit_text(s: &str, kind: Kind) -> Option<Value> {
    let t = s.trim();
    if t.is_empty() && kind != Kind::Text {
        return Some(Value::Null);
    }
    match kind {
        Kind::Date | Kind::DateTime => {
            if t.starts_with("0000-00-00") {
                return Some(Value::Null);
            }
            let d = iso(t).or_else(|| loose(t, Order::Dmy))?;
            Some(if kind == Kind::Date {
                Value::Date(d.date())
            } else {
                Value::DateTime(d)
            })
        }
        Kind::Int | Kind::Num => {
            // the column says number, so leading zeros do not matter here
            let n: f64 = t
                .parse()
                .ok()
                .or_else(|| number(t, false).and_then(|v| v.as_f64()))?;
            (n.is_finite()).then(|| {
                if kind == Kind::Int {
                    if let Ok(i) = t.parse::<i64>() {
                        Value::Int(i)
                    } else if n.fract() == 0.0 && n.abs() < 9e15 {
                        Value::Int(n as i64)
                    } else {
                        Value::Num(n)
                    }
                } else {
                    Value::Num(n)
                }
            })
        }
        Kind::Bool => match t.to_ascii_lowercase().as_str() {
            "1" | "true" | "t" => Some(Value::Bool(true)),
            "0" | "false" | "f" => Some(Value::Bool(false)),
            _ => None,
        },
        Kind::Text => None,
    }
}
/// The kind of a computed column, from its values. ISO date text becomes a date.
fn settle(c: &mut Column) {
    let (mut int, mut num, mut text, mut date, mut time, mut other, mut dated) =
        (0, 0, 0, 0, 0, 0, true);
    let mut midnight = true;
    for v in &c.cells {
        match v {
            Value::Null => {}
            Value::Int(_) => int += 1,
            Value::Num(_) => num += 1,
            Value::Text(t) => {
                text += 1;
                if dated {
                    match (t.len() >= 10).then(|| iso(t)).flatten() {
                        Some(_) => midnight &= t.trim().len() == 10,
                        None => dated = false,
                    }
                }
            }
            Value::Date(_) => date += 1,
            Value::DateTime(_) => time += 1,
            Value::Bool(_) => other += 1,
        }
    }
    let all = int + num + text + date + time + other;
    if text > 0 && text == all && dated {
        c.kind = if midnight { Kind::Date } else { Kind::DateTime };
        for v in &mut c.cells {
            if let Value::Text(t) = v {
                if let Some(d) = iso(t) {
                    *v = if midnight {
                        Value::Date(d.date())
                    } else {
                        Value::DateTime(d)
                    };
                }
            }
        }
        return;
    }
    c.kind = if all == 0 {
        c.kind
    } else if text > 0 {
        Kind::Text
    } else if time > 0 {
        Kind::DateTime
    } else if date > 0 {
        Kind::Date
    } else if num > 0 {
        for v in &mut c.cells {
            if let Value::Int(i) = v {
                *v = Value::Num(*i as f64)
            }
        }
        Kind::Num
    } else if int > 0 {
        Kind::Int
    } else {
        Kind::Bool
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn kinds() {
        for (d, k) in [
            ("DATETIME", Kind::DateTime),
            ("DECIMAL(18,3)", Kind::Num),
            ("DECIMAL(9)", Kind::Int),
            ("numeric(18,0)", Kind::Int),
            ("numeric", Kind::Num),
            ("CHAR(10)", Kind::Text),
            ("nvarchar(max)", Kind::Text),
            ("double precision", Kind::Num),
            ("character varying(20)", Kind::Text),
            ("timestamp without time zone", Kind::DateTime),
            ("bit", Kind::Bool),
            ("bigint unsigned", Kind::Int),
            ("time(7)", Kind::Text),
        ] {
            assert_eq!(kind_of(d), Some(k), "{d}");
        }
        assert_eq!(kind_of(""), None);
    }
    #[test]
    fn dates() {
        let d = |s: &str, o| loose(s, o).map(|d| d.format("%F %T").to_string());
        assert_eq!(d("03/04/2026", Order::Dmy).unwrap(), "2026-04-03 00:00:00");
        assert_eq!(
            d("03/04/26 5:07 PM", Order::Mdy).unwrap(),
            "2026-03-04 17:07:00"
        );
        assert_eq!(d("3-Apr-26", Order::Mdy).unwrap(), "2026-04-03 00:00:00");
        assert_eq!(
            d("01 Jul 2026 10:00", Order::Dmy).unwrap(),
            "2026-07-01 10:00:00"
        );
        assert_eq!(
            d("July 5, 2026", Order::Dmy).unwrap(),
            "2026-07-05 00:00:00"
        );
        assert_eq!(d("12.5.7.8", Order::Dmy), None);
        assert_eq!(d("31/02/2026", Order::Dmy), None);
        assert_eq!(
            iso("2026-07-01 10:30:00.123").unwrap().to_string(),
            "2026-07-01 10:30:00.123"
        );
        assert!(iso("2026-13-01").is_none());
    }
    #[test]
    fn numbers() {
        assert_eq!(number("12,34,567.50", false), Some(Value::Num(1234567.5)));
        assert_eq!(number("1.234,50", true), Some(Value::Num(1234.5)));
        assert_eq!(number("(5)", false), Some(Value::Int(-5)));
        assert_eq!(number("007", false), None);
        assert_eq!(number("0.5", false), Some(Value::Num(0.5)));
        assert_eq!(number("1,2", false), None);
        assert_eq!(number("-", false), None);
        assert_eq!(number("1-2", false), None);
        assert_eq!(decimal(-123456, 3), -123.456);
        assert_eq!(decimal(-5, 3), -0.005);
        assert_eq!(
            decimal(123456789012345678901234567890, 10),
            12345678901234567890.123456789
        );
    }
}
