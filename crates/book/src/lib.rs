//! Workbooks: find every list staff keep in them, straighten it out (`regions`), and put values back (`write`).
//! Bytes in, bytes out; no files, no clock, so it runs in a browser too.
mod blocks;
mod calc;
mod cross;
mod detect;
mod ditto;
mod dress;
mod formula;
mod grid;
mod join;
mod legacy;
mod pack;
mod text;
mod write;
mod xlsx;
mod xml;
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use model::{Region, Value};
use std::collections::HashMap;
pub use write::{write, write_with_notes, Options};

/// A workbook as read. `problem` says in plain words why nothing (or not everything) could be read.
#[derive(Clone, Debug, Default)]
pub struct Book {
    pub name: String,
    pub sheets: Vec<Sheet>,
    pub problem: Option<String>,
    pub(crate) styles: Vec<Style>,
    /// Year the file was last saved in, the last resort for dates without a year.
    pub(crate) saved: Option<i32>,
}
#[derive(Clone, Debug, Default)]
pub struct Sheet {
    pub name: String,
    pub hidden: bool,
    pub(crate) rows: Vec<Row>,
    pub(crate) index: HashMap<u32, usize>,
    /// 0-based inclusive row, column, row, column.
    pub(crate) merges: Vec<[u32; 4]>,
    /// Heading rows Excel itself knows: tables and filters. Range and whether the last row is a total.
    pub(crate) known: Vec<([u32; 4], bool)>,
    /// Cells that hold a mark for "the same as above": their value is the one above, the mark is here.
    pub(crate) marks: HashMap<(u32, u32), String>,
}
#[derive(Clone, Debug, Default)]
pub(crate) struct Row {
    pub r: u32,
    pub cells: Vec<Raw>,
}
#[derive(Clone, Debug, Default)]
pub(crate) struct Raw {
    pub c: u32,
    pub value: Value,
    /// Without `=`, with shared and array formulas written out for this cell.
    pub formula: Option<Box<str>>,
    pub style: u32,
}
#[derive(Clone, Debug, Default)]
pub(crate) struct Style {
    pub format: Format,
    pub bold: bool,
    pub fill: u32,
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Format {
    #[default]
    General,
    Date,
    DateTime,
    Time,
    Number {
        decimals: u8,
        percent: bool,
    },
    Text,
}
impl Sheet {
    pub(crate) fn get(&self, r: u32, c: u32) -> Option<&Raw> {
        let row = &self.rows[*self.index.get(&r)?];
        row.cells
            .binary_search_by_key(&c, |x| x.c)
            .ok()
            .map(|i| &row.cells[i])
    }
    pub(crate) fn finish(&mut self) {
        self.rows.retain(|r| !r.cells.is_empty());
        self.rows.sort_by_key(|r| r.r);
        for r in &mut self.rows {
            r.cells.sort_by_key(|c| c.c);
        }
        self.index = self
            .rows
            .iter()
            .enumerate()
            .map(|(i, r)| (r.r, i))
            .collect();
    }
}

/// Reads a workbook (.xlsx, .xlsm, .xls, .xlsb). Never fails: see `Book::problem`.
pub fn read(name: &str, bytes: &[u8]) -> Book {
    let got = if bytes.starts_with(b"PK") && !xlsx::is_binary(bytes) {
        xlsx::read(bytes)
    } else {
        legacy::read(name, bytes)
    };
    let mut book = got.unwrap_or_else(|e| Book {
        problem: Some(e),
        ..Default::default()
    });
    ditto::resolve(&mut book);
    book.name = name.rsplit(['/', '\\']).next().unwrap_or(name).to_string();
    book
}
/// Every logical table in the workbooks, straightened out.
pub fn regions(books: &[Book]) -> Vec<Region> {
    join::regions(books)
}

/// An Excel day number as a date with time.
pub(crate) fn serial(n: f64, from1904: bool) -> Option<NaiveDateTime> {
    if !(0.0..2_958_466.0).contains(&n) {
        return None;
    }
    let mut day = n.floor() as i64;
    let mut secs = ((n - n.floor()) * 86400.0).round() as i64;
    if secs >= 86400 {
        secs -= 86400;
        day += 1;
    }
    let base = if from1904 {
        NaiveDate::from_ymd_opt(1904, 1, 1)?
    } else if day < 60 {
        NaiveDate::from_ymd_opt(1899, 12, 31)?
    } else {
        NaiveDate::from_ymd_opt(1899, 12, 30)?
    };
    let time = NaiveTime::from_num_seconds_from_midnight_opt(secs as u32, 0)?;
    Some(
        base.checked_add_signed(chrono::Duration::days(day))?
            .and_time(time),
    )
}
/// A stored number as the value its format shows.
pub(crate) fn typed(n: f64, format: Format, from1904: bool) -> Value {
    let plain = || {
        if n.fract() == 0.0 && n.abs() < 9e15 {
            Value::Int(n as i64)
        } else {
            Value::Num(n)
        }
    };
    match format {
        Format::Date | Format::DateTime => match serial(n, from1904) {
            Some(_) if n == 0.0 && !from1904 => Value::Null,
            Some(t) if t.time() == NaiveTime::MIN => Value::Date(t.date()),
            Some(t) => Value::DateTime(t),
            None => plain(),
        },
        Format::Time if (0.0..1.0).contains(&n) => {
            let s = (n * 86400.0).round() as i64;
            let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
            Value::text(if s == 0 {
                format!("{h:02}:{m:02}")
            } else {
                format!("{h:02}:{m:02}:{s:02}")
            })
        }
        _ => plain(),
    }
}
