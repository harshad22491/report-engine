//! Microsoft Access files (.mdb and .accdb, Access 97 to 2019), read without any driver. The file is
//! opened for reading only, and its tables are laid out in an in-memory SQLite with the kinds, keys and
//! links they were given in Access.
use crate::reader::{name, Reader};
use crate::sqlite::{self, Sqlite};
use crate::{Dialect, Error, Result};
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use jetdb::{ColumnType, FileError, ObjectType, PageReader, TableDef, TableRows, Value};
use rusqlite::types::Value as S;
use rusqlite::Connection;
use std::collections::HashMap;
use std::path::Path;

pub(crate) fn is_one(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("mdb") || e.eq_ignore_ascii_case("accdb"))
}

pub(crate) fn open(path: &Path, password: &str) -> Result<Reader<Sqlite>> {
    let file = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();
    let shut = |e: FileError| match e {
        FileError::PasswordRequired => Error::Login(format!("{file} has a password")),
        FileError::InvalidPassword => Error::Login(format!("this is not the password of {file}")),
        e => Error::Open(format!("{file}: {e}")),
    };
    let mut r = if password.is_empty() {
        PageReader::open(path)
    } else {
        PageReader::open_with_password(path, Some(password))
    }
    .map_err(shut)?;
    let catalog = jetdb::read_catalog(&mut r).map_err(shut)?;
    let mut links = jetdb::read_relationships(&mut r).map_err(shut)?;
    let mut tables: Vec<TableDef> = Vec::new();
    for e in &catalog {
        if e.object_type == ObjectType::Table
            && !e.is_system_or_hidden()
            && !e.name.starts_with("MSys")
            && !e.name.starts_with('~')
        {
            tables.push(jetdb::read_table_def(&mut r, &e.name, e.table_page).map_err(shut)?);
        }
    }
    let linked: Vec<&str> = catalog
        .iter()
        .filter(|e| {
            matches!(
                e.object_type,
                ObjectType::LinkedTable | ObjectType::LinkedOdbcTable
            )
        })
        .map(|e| e.name.as_str())
        .collect();
    if tables.is_empty() {
        return Err(Error::Open(if linked.is_empty() {
            format!("{file} has no tables")
        } else {
            format!("{file} only points at {} tables that live in another file or database: open that one", linked.len())
        }));
    }

    let fail = |e: rusqlite::Error| Error::Open(format!("{file}: {e}"));
    let mut con = Connection::open_in_memory().map_err(fail)?;
    // the links are for reading; a row that breaks one must not be lost
    con.pragma_update(None, "foreign_keys", false)
        .map_err(fail)?;
    links.retain(|l| {
        !l.columns.is_empty()
            && tables
                .iter()
                .any(|t| t.name.eq_ignore_ascii_case(&l.to_table))
    });
    let tx = con.transaction().map_err(fail)?;
    let mut lost = 0;
    for t in &tables {
        lost += table(&tx, &mut r, t, &links, &shut, &fail)?;
    }
    tx.commit().map_err(fail)?;
    let mut label = format!("{} tables from {file}", tables.len());
    if !linked.is_empty() {
        label += &format!(
            "; {} linked tables live in another file and are not here",
            linked.len()
        );
    }
    if lost > 0 {
        label += &format!("; {lost} rows could not be read: the file is damaged");
    }
    sqlite::finish(con, label)
}

/// One table with its rows. Returns how many rows could not be read.
fn table(
    con: &Connection,
    r: &mut PageReader,
    t: &TableDef,
    links: &[jetdb::Relationship],
    shut: &impl Fn(FileError) -> Error,
    fail: &impl Fn(rusqlite::Error) -> Error,
) -> Result<usize> {
    let q = |n: &str| name(Dialect::Sqlite, n);
    let results = jetdb::calculated_column_types(r, t);
    // as people see them in Access; attachments and lists of values are tables of their own there
    let mut show: Vec<usize> = (0..t.columns.len())
        .filter(|c| !t.columns[*c].is_hidden() && t.columns[*c].col_type != ColumnType::ComplexType)
        .collect();
    show.sort_by_key(|c| t.columns[*c].display_index);
    if show.is_empty() {
        return Ok(0);
    }
    // Access has one kind for dates with and without a time: look which it is
    let mut timed = vec![false; t.columns.len()];
    let dates: Vec<usize> = show
        .iter()
        .copied()
        .filter(|c| kind(t, *c, &results) == ColumnType::Timestamp)
        .collect();
    if !dates.is_empty() {
        let mut rows = TableRows::new(t, &results).with_columns(&dates);
        while let Some(row) = rows.next_row(r).map_err(shut)? {
            for c in &dates {
                if let Value::Timestamp(x) = &row.values[*c] {
                    timed[*c] |= moment(*x).is_some_and(|m| m.time() != NaiveTime::MIN);
                }
            }
        }
    }
    let mut defs = Vec::new();
    for c in &show {
        let col = &t.columns[*c];
        let k = match kind(t, *c, &results) {
            ColumnType::Boolean => "BOOLEAN",
            ColumnType::Byte | ColumnType::Int | ColumnType::Long | ColumnType::BigInt => "BIGINT",
            ColumnType::Numeric if col.scale == 0 && (1..=18).contains(&col.precision) => "BIGINT",
            ColumnType::Money | ColumnType::Numeric | ColumnType::Float | ColumnType::Double => {
                "DOUBLE"
            }
            ColumnType::Timestamp if !timed[*c] => "DATE",
            ColumnType::Timestamp | ColumnType::DateTimeExtended => "DATETIME",
            _ => "TEXT",
        };
        defs.push(format!("{} {k}", q(&col.name)?));
    }
    let list = |cols: &mut dyn Iterator<Item = &str>| -> Result<String> {
        Ok(cols.map(q).collect::<Result<Vec<_>>>()?.join(", "))
    };
    let named = |i: &jetdb::IndexDef| -> Vec<String> {
        let of = |n: u16| {
            t.columns
                .iter()
                .find(|c| c.col_num == n)
                .map(|c| c.name.clone())
        };
        i.columns.iter().filter_map(|c| of(c.col_num)).collect()
    };
    let primary = t
        .indexes
        .iter()
        .find(|i| i.index_type == jetdb::index_type::PRIMARY);
    if let Some(cols) = primary.map(&named).filter(|c| !c.is_empty()) {
        defs.push(format!(
            "PRIMARY KEY ({})",
            list(&mut cols.iter().map(|c| c.as_str()))?
        ));
    }
    for l in links
        .iter()
        .filter(|l| l.from_table.eq_ignore_ascii_case(&t.name))
    {
        defs.push(format!(
            "FOREIGN KEY ({}) REFERENCES {} ({})",
            list(&mut l.columns.iter().map(|c| c.from_column.as_str()))?,
            q(&l.to_table)?,
            list(&mut l.columns.iter().map(|c| c.to_column.as_str()))?
        ));
    }
    con.execute_batch(&format!(
        "CREATE TABLE {} ({})",
        q(&t.name)?,
        defs.join(", ")
    ))
    .map_err(fail)?;
    let marks = vec!["?"; show.len()].join(",");
    let mut st = con
        .prepare(&format!("INSERT INTO {} VALUES ({marks})", q(&t.name)?))
        .map_err(fail)?;
    let mut rows = TableRows::new(t, &results).with_columns(&show);
    let mut read = 0;
    while let Some(row) = rows.next_row(r).map_err(shut)? {
        read += 1;
        for (i, c) in show.iter().enumerate() {
            st.raw_bind_parameter(i + 1, cell(&row.values[*c], timed[*c]))
                .map_err(fail)?;
        }
        st.raw_execute().map_err(fail)?;
    }
    // the table keeps its own count: rows on a page that is no longer found are missed too
    Ok(rows
        .skipped_rows()
        .max((t.num_rows as usize).saturating_sub(read)))
}
/// A calculated column counts as what it calculates.
fn kind(t: &TableDef, c: usize, results: &HashMap<String, ColumnType>) -> ColumnType {
    let col = &t.columns[c];
    if col.is_calculated {
        if let Some(k) = results.get(&col.name) {
            return *k;
        }
    }
    col.col_type
}
/// Days since 30 December 1899, to the second.
fn moment(x: f64) -> Option<NaiveDateTime> {
    if !(-657_435.0..2_958_466.0).contains(&x) {
        return None;
    }
    let (y, mo, d, h, mi, s) = jetdb::timestamp::timestamp_to_parts(x);
    NaiveDate::from_ymd_opt(y, mo, d)?.and_hms_opt(h, mi, s)
}
fn cell(v: &Value, timed: bool) -> S {
    let number = |s: &str| match s.parse::<i64>() {
        Ok(i) => S::Integer(i),
        Err(_) => s.parse().map_or(S::Null, S::Real),
    };
    match v {
        Value::Null => S::Null,
        Value::Bool(b) => S::Integer(*b as i64),
        Value::Byte(i) => S::Integer(*i as i64),
        Value::Int(i) => S::Integer(*i as i64),
        Value::Long(i) => S::Integer(*i as i64),
        Value::BigInt(i) => S::Integer(*i),
        // 0.1 stays 0.1
        Value::Float(f) => f.to_string().parse().map_or(S::Null, S::Real),
        Value::Double(f) => S::Real(*f),
        Value::Money(s) | Value::Numeric(s) => number(s),
        Value::Timestamp(x) => match moment(*x) {
            Some(m) if timed => S::Text(m.format("%Y-%m-%d %H:%M:%S").to_string()),
            Some(m) => S::Text(m.date().to_string()),
            None => S::Null,
        },
        Value::DateTimeExtended(s) => S::Text(s.clone()),
        Value::Text(s) => S::Text(s.clone()),
        Value::Guid(s) => S::Text(s.trim_matches(['{', '}']).to_string()),
        Value::Binary(_) => S::Text("(file)".into()),
        _ => S::Null,
    }
}
