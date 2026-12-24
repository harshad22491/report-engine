//! SQLite files, and the in-memory SQLite that folders and Tally exports are laid out in.
use crate::convert::{kind_of, Filler};
use crate::reader::{Meter, Reader, Safe, Shape, Wire};
use crate::{Access, Catalog, ColumnInfo, Dialect, Error, Limits, Result, Rows, TableInfo};
use chrono::NaiveDate;
use model::{Kind, Link};
use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, ErrorCode, OpenFlags};
use std::path::Path;
use std::time::{Duration, Instant};

pub(crate) struct Sqlite {
    con: Connection,
    label: String,
}

pub(crate) fn open(path: &Path) -> Result<Reader<Sqlite>> {
    let label = format!(
        "SQLite file {}",
        path.file_name().unwrap_or_default().to_string_lossy()
    );
    let fail = |e: rusqlite::Error| Error::Open(format!("{}: {e}", path.display()));
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let con = Connection::open_with_flags(path, flags).map_err(fail)?;
    let works = |c: &Connection| c.query_row("SELECT count(*) FROM sqlite_master", [], |_| Ok(()));
    let con = match works(&con) {
        Ok(()) => con,
        Err(first) => {
            // a file on a read-only disk whose write-ahead log cannot be opened: read the file as it is
            let mut uri = String::from("file:");
            for b in path.to_string_lossy().replace('\\', "/").bytes() {
                match b {
                    b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b'.' | b'-' | b'_' | b':' => {
                        uri.push(b as char)
                    }
                    _ => uri.push_str(&format!("%{b:02X}")),
                }
            }
            uri.push_str("?immutable=1");
            let c = Connection::open_with_flags(uri, flags | OpenFlags::SQLITE_OPEN_URI)
                .map_err(fail)?;
            works(&c).map_err(|_| fail(first))?;
            c
        }
    };
    finish(con, label)
}

/// From here on the connection only reads. Used also for the in-memory copy, once it is filled.
pub(crate) fn finish(mut con: Connection, label: String) -> Result<Reader<Sqlite>> {
    let fail = |e: rusqlite::Error| Error::Open(e.to_string());
    con.pragma_update(None, "query_only", true).map_err(fail)?;
    // the second lock: SQLite itself asks before every step
    con.authorizer(Some(|a: AuthContext<'_>| match a.action {
        AuthAction::Select | AuthAction::Read { .. } | AuthAction::Recursive => {
            Authorization::Allow
        }
        AuthAction::Function { function_name } => {
            if function_name.eq_ignore_ascii_case("load_extension") {
                Authorization::Deny
            } else {
                Authorization::Allow
            }
        }
        AuthAction::Pragma { pragma_name, .. } => {
            const READS: [&str; 5] = [
                "table_xinfo",
                "table_info",
                "index_list",
                "index_info",
                "foreign_key_list",
            ];
            if READS.contains(&pragma_name) {
                Authorization::Allow
            } else {
                Authorization::Deny
            }
        }
        _ => Authorization::Deny,
    }))
    .map_err(fail)?;
    Ok(Reader::new(Sqlite { con, label }))
}

fn said(e: rusqlite::Error) -> Error {
    match e.sqlite_error_code() {
        Some(ErrorCode::OperationInterrupted) => {
            Error::Timeout("the time limit was reached".into())
        }
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => Error::Locked(e.to_string()),
        Some(ErrorCode::ReadOnly | ErrorCode::AuthorizationForStatementDenied) => {
            Error::Refused(e.to_string())
        }
        _ => Error::Database(e.to_string()),
    }
}

impl Wire for Sqlite {
    fn dialect(&self) -> Dialect {
        Dialect::Sqlite
    }
    fn describe(&self) -> String {
        self.label.clone()
    }
    fn access(&mut self) -> Result<Access> {
        Ok(Access::ReadOnly)
    }
    fn catalog(&mut self) -> Result<Catalog> {
        let mut out = Catalog::default();
        let mut st = self
            .con
            .prepare(
                "SELECT name, type FROM sqlite_master WHERE type IN ('table','view') \
                 AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' ORDER BY rowid",
            )
            .map_err(said)?;
        let names: Vec<(String, bool)> = st
            .query_map([], |r| Ok((r.get(0)?, r.get::<_, String>(1)? == "view")))
            .and_then(|r| r.collect())
            .map_err(said)?;
        for (name, view) in names {
            let mut info = TableInfo {
                name: name.clone(),
                table: name.clone(),
                view,
                ..TableInfo::default()
            };
            let mut st = self
                .con
                .prepare(
                    "SELECT name, type, pk FROM pragma_table_xinfo(?1) WHERE hidden IN (0,2,3)",
                )
                .map_err(said)?;
            let cols = st.query_map([&name], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            });
            let cols: Vec<(String, String, i64)> = match cols.and_then(|r| r.collect()) {
                Ok(c) => c,
                Err(_) if view => continue, // a view over something that is gone
                Err(e) => return Err(said(e)),
            };
            for (column, declared, pk) in &cols {
                info.columns.push(ColumnInfo {
                    name: column.clone(),
                    kind: Kind::default(),
                    declared: declared.clone(),
                    primary_key: *pk > 0,
                });
            }
            for c in &mut info.columns {
                c.kind = match kind_of(&c.declared) {
                    Some(k) => k,
                    None => self.guess(&name, &c.name)?,
                };
            }
            if !view {
                // max(rowid) is instant but counts deleted rows too; SQLite files are small enough to count
                let q = format!(
                    "SELECT count(*) FROM {}",
                    crate::reader::name(Dialect::Sqlite, &name)?
                );
                info.rows = self
                    .con
                    .query_row(&q, [], |r| r.get::<_, i64>(0))
                    .ok()
                    .map(|n| n as u64);
                info.counted = true;
                let mut keys: Vec<(i64, String)> = cols
                    .iter()
                    .filter(|c| c.2 > 0)
                    .map(|c| (c.2, c.0.clone()))
                    .collect();
                keys.sort();
                if !keys.is_empty() {
                    info.indexes.push(keys.into_iter().map(|k| k.1).collect());
                }
                let list: Vec<(String, String, i64, String, String)> = self
                    .con
                    .prepare(
                        "SELECT l.name, i.name, i.seqno, '', '' FROM pragma_index_list(?1) l, \
                         pragma_index_info(l.name) i WHERE i.name IS NOT NULL ORDER BY l.name, i.seqno",
                    )
                    .and_then(|mut s| {
                        s.query_map([&name], |r| {
                            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                        })?
                        .collect()
                    })
                    .map_err(said)?;
                let mut last = String::new();
                for (ix, col, ..) in list {
                    if ix != last {
                        info.indexes.push(vec![]);
                        last = ix;
                    }
                    info.indexes.last_mut().unwrap().push(col);
                }
                info.indexes.dedup();
                let fks: Vec<(i64, String, String, Option<String>)> = self
                    .con
                    .prepare(
                        "SELECT id, \"table\", \"from\", \"to\" FROM pragma_foreign_key_list(?1) ORDER BY id, seq",
                    )
                    .and_then(|mut s| {
                        s.query_map([&name], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                            .collect()
                    })
                    .map_err(said)?;
                let mut id = -1;
                for (n, to_table, from, to) in fks {
                    if n != id {
                        id = n;
                        out.links.push(Link {
                            from_table: name.clone(),
                            from_columns: vec![],
                            to_table,
                            to_columns: vec![],
                        });
                    }
                    let l = out.links.last_mut().unwrap();
                    l.from_columns.push(from);
                    l.to_columns.extend(to);
                }
            }
            out.tables.push(info);
        }
        // `REFERENCES customer` without columns means its primary key; spell table names as declared
        let keys: Vec<(String, Vec<String>)> = out
            .tables
            .iter()
            .map(|t| {
                let k = t.columns.iter().filter(|c| c.primary_key);
                (t.name.clone(), k.map(|c| c.name.clone()).collect())
            })
            .collect();
        for l in &mut out.links {
            if let Some((n, k)) = keys.iter().find(|k| k.0.eq_ignore_ascii_case(&l.to_table)) {
                l.to_table = n.clone();
                if l.to_columns.len() != l.from_columns.len() {
                    l.to_columns = k.clone();
                }
            }
        }
        out.links.retain(|l| {
            l.from_columns.len() == l.to_columns.len() && keys.iter().any(|k| k.0 == l.to_table)
        });
        Ok(out)
    }

    fn run(
        &mut self,
        sql: &Safe,
        dates: &[NaiveDate],
        shape: Shape,
        limits: &Limits,
    ) -> Result<Rows> {
        let meter = Meter::new(limits);
        let end = Instant::now() + Duration::from_secs(limits.seconds.max(1) as u64);
        let _ = self
            .con
            .busy_timeout(Duration::from_secs(limits.lock_seconds as u64));
        self.con
            .progress_handler(10_000, Some(move || Instant::now() > end))
            .map_err(said)?;
        let r = self.rows(sql.text(), dates, shape, meter);
        let _ = self.con.progress_handler(0, None::<fn() -> bool>);
        r
    }
}
impl Sqlite {
    /// A column without a type (or a view's sum): look at the first values.
    fn guess(&self, table: &str, column: &str) -> Result<Kind> {
        let (t, c) = (
            crate::reader::name(Dialect::Sqlite, table)?,
            crate::reader::name(Dialect::Sqlite, column)?,
        );
        let q = format!("SELECT {c} FROM {t} WHERE {c} IS NOT NULL LIMIT 200");
        let mut f = Filler::new(column, "", None, false);
        let Ok(mut st) = self.con.prepare(&q) else {
            return Ok(Kind::Text);
        };
        let Ok(mut rows) = st.query([]) else {
            return Ok(Kind::Text);
        };
        while let Ok(Some(r)) = rows.next() {
            put(&mut f, r.get_ref(0).map_err(said)?);
        }
        Ok(f.done().kind)
    }
    fn rows(&self, sql: &str, dates: &[NaiveDate], shape: Shape, mut meter: Meter) -> Result<Rows> {
        let mut st = self.con.prepare(sql).map_err(said)?;
        if !st.readonly() {
            return Err(Error::Refused("the statement would change data".into()));
        }
        let mut fill: Vec<Filler> = match shape {
            Some((_, cols)) => cols
                .iter()
                .map(|c| Filler::new(&c.name, &c.declared, Some(c.kind), c.primary_key))
                .collect(),
            None => st
                .columns()
                .map(|c| {
                    let d = c.decl_type().unwrap_or("");
                    Filler::new(c.name(), d, kind_of(d), false)
                })
                .collect(),
        };
        for i in 1..=st.parameter_count() {
            let d = dates
                .get(i - 1)
                .ok_or(Error::Refused("a third date".into()))?;
            st.raw_bind_parameter(i, d.to_string()).map_err(said)?;
        }
        let mut cut = None;
        let mut rows = st.raw_query();
        while let Some(r) = rows.next().map_err(said)? {
            cut = meter.full(&fill);
            if cut.is_some() {
                break;
            }
            for (i, f) in fill.iter_mut().enumerate() {
                put(f, r.get_ref(i).map_err(said)?);
            }
            meter.rows += 1;
        }
        drop(rows);
        Ok(meter.done(shape.map_or("", |s| s.0), fill, cut))
    }
}
fn put(f: &mut Filler, v: ValueRef) {
    match v {
        ValueRef::Null => f.put(model::Value::Null),
        ValueRef::Integer(n) => f.int(n),
        ValueRef::Real(n) => f.num(n),
        ValueRef::Text(t) => f.text(&String::from_utf8_lossy(t)),
        ValueRef::Blob(_) => f.text("(file)"),
    }
}
