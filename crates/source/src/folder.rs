//! A folder of CSV and Excel exports (or one such file), laid out as tables in an in-memory SQLite.
//! One table per CSV file; one per filled sheet of a workbook, named after the file, or `file sheet`
//! when it has several.
use crate::convert::{iso, loose, number, Order};
use crate::reader::Reader;
use crate::sqlite::{self, Sqlite};
use crate::{Dialect, Error, Result};
use calamine::{Data, Reader as _};
use chrono::NaiveDateTime;
use model::{Kind, Value};
use rusqlite::Connection;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// A table before its columns have a kind.
#[derive(Default)]
pub(crate) struct Raw {
    pub name: String,
    pub columns: Vec<String>,
    /// What is known about them; the others are told from what stands in them.
    pub kinds: Vec<Option<Kind>>,
    pub rows: Vec<Vec<Value>>,
}
impl Raw {
    fn kind(&self, c: usize) -> Option<Kind> {
        self.kinds.get(c).copied().flatten()
    }
}

pub fn open(path: &Path) -> Result<Reader<Sqlite>> {
    let mut files = Vec::new();
    if path.is_dir() {
        walk(path, 0, &mut files)?;
        files.sort();
    } else {
        files.push(path.to_path_buf());
    }
    let mut raws = Vec::new();
    let mut tally = None;
    for f in &files {
        let stem = f.file_stem().unwrap_or_default().to_string_lossy();
        let stem = stem.trim();
        let ext = f
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        let one = match ext.as_str() {
            "csv" | "tsv" | "txt" | "tab" => vec![text_file(f, stem)?],
            "xlsx" | "xlsm" | "xls" | "xlsb" | "ods" => workbook(f, stem)?,
            "xml" => {
                let text = decode(&std::fs::read(f).map_err(|e| shut(f, e))?);
                let head: String = text.chars().take(4000).collect();
                if crate::tally::looks_like(&head) {
                    if tally.is_none() {
                        tally = Some(crate::tally::Kept::nowhere()?);
                    }
                    if let Some(t) = &mut tally {
                        t.file(&text).map_err(|e| shut(f, e))?;
                    }
                }
                vec![]
            }
            _ => vec![],
        };
        raws.extend(one.into_iter().filter(|r| !r.columns.is_empty()));
    }
    if let Some(t) = tally.filter(|t| !t.is_empty().unwrap_or(true)) {
        raws.extend(t.tables()?);
    }
    if raws.is_empty() {
        return Err(Error::Open(format!(
            "no CSV or Excel tables in {}",
            path.display()
        )));
    }
    let label = format!(
        "{} tables from {}",
        raws.len(),
        path.file_name().unwrap_or_default().to_string_lossy()
    );
    sqlite::finish(lay_out(raws)?, label)
}

fn walk(dir: &Path, deep: usize, out: &mut Vec<PathBuf>) -> Result<()> {
    let list = std::fs::read_dir(dir)
        .map_err(|e| Error::Open(format!("{}: {}", dir.display(), e.kind())))?;
    for e in list.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name.starts_with("~$") {
            continue;
        }
        if p.is_dir() {
            if deep < 3 {
                walk(&p, deep + 1, out)?;
            }
        } else {
            out.push(p);
        }
    }
    Ok(())
}
fn shut(p: &Path, e: impl std::fmt::Display) -> Error {
    Error::Open(format!(
        "{}: {e}",
        p.file_name().unwrap_or_default().to_string_lossy()
    ))
}

/// UTF-8 with or without mark, UTF-16, else the Windows code page.
pub(crate) fn decode(b: &[u8]) -> String {
    if let Some((enc, skip)) = encoding_rs::Encoding::for_bom(b) {
        return enc.decode_without_bom_handling(&b[skip..]).0.into_owned();
    }
    let zeros = b.iter().take(2000).filter(|x| **x == 0).count();
    if zeros > 200 {
        let enc = if b.first() == Some(&0) {
            encoding_rs::UTF_16BE
        } else {
            encoding_rs::UTF_16LE
        };
        return enc.decode_without_bom_handling(b).0.into_owned();
    }
    match std::str::from_utf8(b) {
        Ok(s) => s.to_string(),
        Err(_) => encoding_rs::WINDOWS_1252
            .decode_without_bom_handling(b)
            .0
            .into_owned(),
    }
}

fn text_file(p: &Path, stem: &str) -> Result<Raw> {
    let text = decode(&std::fs::read(p).map_err(|e| shut(p, e))?);
    // the separator that cuts the first lines into the same number (>1) of pieces
    let head: String = text.split_inclusive('\n').take(30).collect();
    let mut best = (0, b',');
    for d in [b',', b';', b'\t', b'|'] {
        let mut r = csv::ReaderBuilder::new()
            .delimiter(d)
            .has_headers(false)
            .flexible(true)
            .from_reader(head.as_bytes());
        let widths: Vec<usize> = r.records().flatten().map(|x| x.len()).collect();
        let Some(w) = widths.iter().copied().max().filter(|w| *w > 1) else {
            continue;
        };
        let score = widths.iter().filter(|x| **x == w).count() * 100 / widths.len() * 10 + w.min(9);
        if score > best.0 {
            best = (score, d);
        }
    }
    let mut r = csv::ReaderBuilder::new()
        .delimiter(best.1)
        .has_headers(false)
        .flexible(true)
        .from_reader(text.as_bytes());
    let mut rows = Vec::new();
    for rec in r.records() {
        let rec = rec.map_err(|e| shut(p, e))?;
        rows.push(
            rec.iter()
                .map(|c| {
                    if c.trim().is_empty() {
                        Value::Null
                    } else {
                        Value::text(c)
                    }
                })
                .collect::<Vec<_>>(),
        );
    }
    Ok(headed(stem.to_string(), rows, best.1 == b';'))
}

fn workbook(p: &Path, stem: &str) -> Result<Vec<Raw>> {
    let mut wb = calamine::open_workbook_auto(p).map_err(|e| shut(p, e))?;
    let mut out = Vec::new();
    for sheet in wb.sheet_names() {
        let Ok(range) = wb.worksheet_range(&sheet) else {
            continue;
        };
        let rows: Vec<Vec<Value>> = range
            .rows()
            .map(|r| {
                r.iter()
                    .map(|c| match c {
                        Data::Int(i) => Value::Int(*i),
                        Data::Float(f) if f.fract() == 0.0 && f.abs() < 9e15 => {
                            Value::Int(*f as i64)
                        }
                        Data::Float(f) => Value::Num(*f),
                        Data::Bool(b) => Value::Bool(*b),
                        Data::DateTime(d) if d.is_datetime() => {
                            d.as_datetime().map_or(Value::Null, Value::DateTime)
                        }
                        Data::DateTime(d) => Value::Num(d.as_f64()),
                        Data::DateTimeIso(s) => iso(s).map_or(Value::text(s), Value::DateTime),
                        Data::String(s) if !s.trim().is_empty() => Value::text(s),
                        Data::DurationIso(s) => Value::text(s),
                        _ => Value::Null,
                    })
                    .collect()
            })
            .collect();
        let raw = headed(sheet.trim().to_string(), rows, false);
        if !raw.columns.is_empty() && !raw.rows.is_empty() {
            out.push(raw);
        }
    }
    let many = out.len() > 1;
    for r in &mut out {
        r.name = if many {
            format!("{stem} {}", r.name)
        } else {
            stem.to_string()
        };
    }
    Ok(out)
}

/// Finds the heading row (exports often have a title above it) and cuts the rest into rows.
fn headed(name: String, mut rows: Vec<Vec<Value>>, comma: bool) -> Raw {
    let filled = |r: &[Value]| r.iter().filter(|c| !c.is_blank()).count();
    let width = rows.iter().take(60).map(|r| filled(r)).max().unwrap_or(0);
    let at = rows.iter().take(25).position(|r| {
        let texts = r.iter().filter(|c| matches!(c, Value::Text(t) if number(t, comma).is_none() && loose(t, Order::Dmy).is_none())).count();
        let n = filled(r);
        n > 0 && n * 10 >= width * 6 && texts * 10 >= n * 8
    });
    let Some(at) = at else {
        return Raw {
            name,
            ..Raw::default()
        };
    };
    let head = rows[at].clone();
    let body: Vec<Vec<Value>> = rows.split_off(at + 1);
    let wide = body
        .iter()
        .map(|r| r.iter().rposition(|c| !c.is_blank()).map_or(0, |i| i + 1))
        .max()
        .unwrap_or(0)
        .max(
            head.iter()
                .rposition(|c| !c.is_blank())
                .map_or(0, |i| i + 1),
        );
    let mut seen = HashSet::new();
    let mut columns = Vec::new();
    for i in 0..wide {
        let base = match head.get(i) {
            Some(v) if !v.is_blank() => show(v).split_whitespace().collect::<Vec<_>>().join(" "),
            _ => format!("column {}", i + 1),
        };
        let mut n = base.clone();
        let mut k = 2;
        while !seen.insert(n.to_lowercase()) {
            n = format!("{base} {k}");
            k += 1;
        }
        columns.push(n);
    }
    let rows: Vec<Vec<Value>> = body
        .into_iter()
        .filter(|r| r.iter().any(|c| !c.is_blank()))
        .map(|mut r| {
            r.resize(wide, Value::Null);
            r
        })
        .collect();
    let mut raw = Raw {
        name,
        columns,
        rows,
        ..Raw::default()
    };
    if comma {
        // `1.234,50` everywhere: settle these columns here
        for c in 0..raw.columns.len() {
            let texts = raw.rows.iter().filter(|r| !r[c].is_blank());
            let all = texts
                .clone()
                .all(|r| matches!(&r[c], Value::Text(t) if number(t, true).is_some()));
            let point = texts
                .clone()
                .any(|r| matches!(&r[c], Value::Text(t) if t.contains(',')));
            if all && point {
                for r in &mut raw.rows {
                    if let Value::Text(t) = &r[c] {
                        r[c] = number(t, true).unwrap_or_default();
                    }
                }
            }
        }
    }
    raw
}
fn show(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string(),
        Value::Int(i) => i.to_string(),
        Value::Num(n) => n.to_string(),
        Value::Text(t) => t.trim().to_string(),
        Value::Date(d) => d.to_string(),
        Value::DateTime(t) => {
            if t.time() == chrono::NaiveTime::MIN {
                t.date().to_string()
            } else {
                t.to_string()
            }
        }
    }
}

/// How a column's texts can be read.
#[derive(Clone, Copy)]
enum As {
    Keep(Kind),
    Dates(Order, bool),
    Numbers(bool),
}
fn kind_of_column(rows: &[Vec<Value>], c: usize, order: Order) -> As {
    let (mut n, mut texts, mut ints, mut nums, mut dates, mut times, mut bools) =
        (0usize, 0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
    let (mut numeric, mut dated, mut whole, mut midnight) = (true, true, true, true);
    for r in rows {
        match &r[c] {
            Value::Null => continue,
            Value::Int(_) => ints += 1,
            Value::Num(_) => nums += 1,
            Value::Bool(_) => bools += 1,
            Value::Date(_) => dates += 1,
            Value::DateTime(t) => {
                times += 1;
                midnight &= t.time() == chrono::NaiveTime::MIN;
            }
            Value::Text(t) => {
                texts += 1;
                numeric = numeric
                    && match number(t, false) {
                        Some(Value::Int(_)) => true,
                        Some(_) => {
                            whole = false;
                            true
                        }
                        None => false,
                    };
                dated = dated
                    && match loose(t, order) {
                        Some(d) => {
                            midnight &= d.time() == chrono::NaiveTime::MIN;
                            true
                        }
                        None => false,
                    };
            }
        }
        n += 1;
    }
    let day = dates + times;
    if n == 0 {
        As::Keep(Kind::Text)
    } else if day == n {
        As::Keep(if midnight { Kind::Date } else { Kind::DateTime })
    } else if texts > 0 && dated && texts + day == n {
        As::Dates(order, !midnight)
    } else if texts > 0 && numeric && texts + ints + nums == n {
        As::Numbers(whole && nums == 0)
    } else if bools == n {
        As::Keep(Kind::Bool)
    } else if ints + nums == n {
        As::Keep(if nums > 0 { Kind::Num } else { Kind::Int })
    } else {
        As::Keep(Kind::Text)
    }
}
/// Day first or month first, by the texts that leave no doubt; None when all of them could be both.
fn order_of(rows: &[Vec<Value>], c: usize) -> Option<Order> {
    let (mut d, mut m) = (false, false);
    for r in rows {
        if let Value::Text(t) = &r[c] {
            let a = loose(t, Order::Dmy).is_some();
            let b = loose(t, Order::Mdy).is_some();
            if !a && !b {
                return None;
            }
            d |= a && !b;
            m |= b && !a;
        }
    }
    match (d, m) {
        (true, false) => Some(Order::Dmy),
        (false, true) => Some(Order::Mdy),
        _ => None,
    }
}

/// Put raw tables into an in-memory database with declared types.
pub(crate) fn lay_out(raws: Vec<Raw>) -> Result<Connection> {
    let con = Connection::open_in_memory().map_err(|e| Error::Open(e.to_string()))?;
    lay_out_in(con, raws)
}
pub(crate) fn lay_out_in(mut con: Connection, raws: Vec<Raw>) -> Result<Connection> {
    let fail = |e: rusqlite::Error| Error::Open(e.to_string());
    // one export program writes all its dates the same way: a column in doubt follows the others
    let mut votes = (0, 0);
    for r in &raws {
        for c in (0..r.columns.len()).filter(|c| r.kind(*c).is_none()) {
            match order_of(&r.rows, c) {
                Some(Order::Mdy) => votes.1 += 1,
                Some(_) => votes.0 += 1,
                None => {}
            }
        }
    }
    let usual = if votes.1 > votes.0 {
        Order::Mdy
    } else {
        Order::Dmy
    };
    let mut names: HashSet<String> = HashSet::new();
    let tx = con.transaction().map_err(fail)?;
    for raw in raws {
        let mut name = raw.name.clone();
        let mut k = 2;
        while !names.insert(name.to_lowercase()) || name.to_lowercase().starts_with("sqlite_") {
            name = format!("{} {k}", raw.name);
            k += 1;
        }
        let kinds: Vec<As> = (0..raw.columns.len())
            .map(|c| match raw.kind(c) {
                Some(k) => As::Keep(k),
                None => kind_of_column(&raw.rows, c, order_of(&raw.rows, c).unwrap_or(usual)),
            })
            .collect();
        let q = |n: &str| crate::reader::name(Dialect::Sqlite, n);
        let mut defs = Vec::new();
        for (c, a) in raw.columns.iter().zip(&kinds) {
            let t = match a {
                As::Keep(Kind::Bool) => "BOOLEAN",
                As::Keep(Kind::Int) | As::Numbers(true) => "BIGINT",
                As::Keep(Kind::Num) | As::Numbers(false) => "DOUBLE",
                As::Keep(Kind::Date) | As::Dates(_, false) => "DATE",
                As::Keep(Kind::DateTime) | As::Dates(_, true) => "DATETIME",
                As::Keep(Kind::Text) => "TEXT",
            };
            defs.push(format!("{} {t}", q(c)?));
        }
        tx.execute_batch(&format!("CREATE TABLE {} ({})", q(&name)?, defs.join(", ")))
            .map_err(fail)?;
        let marks = vec!["?"; raw.columns.len()].join(",");
        let mut st = tx
            .prepare(&format!("INSERT INTO {} VALUES ({marks})", q(&name)?))
            .map_err(fail)?;
        for r in &raw.rows {
            for (i, (v, a)) in r.iter().zip(&kinds).enumerate() {
                st.raw_bind_parameter(i + 1, cell(v, *a)).map_err(fail)?;
            }
            st.raw_execute().map_err(fail)?;
        }
    }
    tx.commit().map_err(fail)?;
    Ok(con)
}
fn cell(v: &Value, a: As) -> rusqlite::types::Value {
    use rusqlite::types::Value as S;
    let stamp = |d: NaiveDateTime, time: bool| {
        S::Text(if time {
            d.format("%Y-%m-%d %H:%M:%S%.f").to_string()
        } else {
            d.date().to_string()
        })
    };
    match (v, a) {
        (Value::Null, _) => S::Null,
        (Value::Text(t), As::Dates(o, time)) => loose(t, o).map_or(S::Null, |d| stamp(d, time)),
        (Value::Text(t), As::Numbers(_)) => match number(t, false) {
            Some(Value::Int(i)) => S::Integer(i),
            Some(Value::Num(n)) => S::Real(n),
            _ => S::Null,
        },
        (Value::DateTime(d), As::Keep(Kind::DateTime) | As::Dates(_, true)) => stamp(*d, true),
        (Value::DateTime(d), As::Keep(Kind::Date) | As::Dates(_, false)) => stamp(*d, false),
        (Value::Date(d), As::Keep(Kind::DateTime) | As::Dates(_, true)) => {
            stamp(d.and_time(chrono::NaiveTime::MIN), true)
        }
        (Value::Date(d), _) => S::Text(d.to_string()),
        (Value::Bool(b), As::Keep(Kind::Bool)) => S::Integer(*b as i64),
        (Value::Int(i), As::Keep(Kind::Int | Kind::Num) | As::Numbers(_)) => S::Integer(*i),
        (Value::Num(n), As::Keep(Kind::Int | Kind::Num) | As::Numbers(_)) => S::Real(*n),
        (Value::Text(t), _) => S::Text(t.to_string()),
        (v, _) => S::Text(show(v)),
    }
}
