//! The company's own store: one SQLite file. History can be added to, never changed.
use crate::desk::store::*;
use crate::desk::wire::{from_json, to_json};
use chrono::{DateTime, NaiveDate, SecondsFormat, Utc};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde_json::Value as Json;
use std::path::Path;

pub struct Sqlite {
    pub db: Connection,
}
const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS meta(name TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;
CREATE TABLE IF NOT EXISTS docs(name TEXT PRIMARY KEY, json TEXT NOT NULL) STRICT;
CREATE TABLE IF NOT EXISTS saved(report TEXT, day TEXT, row TEXT, heading TEXT, value TEXT NOT NULL,
  by TEXT NOT NULL, at TEXT NOT NULL, PRIMARY KEY(report, day, row, heading)) STRICT;
CREATE TABLE IF NOT EXISTS marks(report TEXT, day TEXT, row TEXT, kind TEXT NOT NULL,
  by TEXT NOT NULL, at TEXT NOT NULL, PRIMARY KEY(report, day, row)) STRICT;
CREATE TABLE IF NOT EXISTS events(id INTEGER PRIMARY KEY AUTOINCREMENT, at TEXT NOT NULL, by TEXT NOT NULL,
  kind TEXT NOT NULL, report TEXT, day TEXT, detail TEXT NOT NULL) STRICT;
CREATE INDEX IF NOT EXISTS events_of ON events(report, day, id);
CREATE TRIGGER IF NOT EXISTS events_stay BEFORE UPDATE ON events BEGIN SELECT RAISE(ABORT, 'history is never changed'); END;
CREATE TRIGGER IF NOT EXISTS events_kept BEFORE DELETE ON events BEGIN SELECT RAISE(ABORT, 'history is never removed'); END;
CREATE TABLE IF NOT EXISTS people(name TEXT PRIMARY KEY COLLATE NOCASE, hash TEXT NOT NULL, admin INTEGER NOT NULL,
  active INTEGER NOT NULL DEFAULT 1, last TEXT) STRICT;
CREATE TABLE IF NOT EXISTS sessions(token BLOB PRIMARY KEY, name TEXT NOT NULL COLLATE NOCASE, used TEXT NOT NULL,
  made TEXT NOT NULL) STRICT;
";
const VERSION: i64 = 1;
pub fn stamp(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Millis, true)
}
fn broken(e: rusqlite::Error) -> StoreError {
    StoreError::Broken(format!("The app's own store answered: {e}"))
}
impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> Self {
        broken(e)
    }
}

impl Sqlite {
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        let db = Connection::open(path)?;
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.pragma_update(None, "synchronous", "FULL")?;
        let found: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if found > VERSION {
            return Err(StoreError::Broken(
                "This store was made by a newer version of the app. Install that version.".into(),
            ));
        }
        db.execute_batch(SCHEMA)?;
        db.pragma_update(None, "user_version", VERSION)?;
        Ok(Sqlite { db })
    }
    pub fn meta(&self, name: &str) -> Result<Option<String>, StoreError> {
        let q = "SELECT value FROM meta WHERE name = ?";
        Ok(self.db.query_row(q, [name], |r| r.get(0)).optional()?)
    }
    pub fn set_meta(&self, name: &str, value: &str) -> Result<(), StoreError> {
        let q =
            "INSERT INTO meta VALUES(?, ?) ON CONFLICT(name) DO UPDATE SET value = excluded.value";
        self.db.execute(q, [name, value])?;
        Ok(())
    }
    /// A whole and consistent copy, also while the app is in use. Never overwrites.
    pub fn copy_to(&self, path: &Path) -> Result<(), StoreError> {
        let half = path.with_extension("part");
        let io = |e: std::io::Error| StoreError::Broken(format!("The copy could not be made: {e}"));
        if half.exists() {
            std::fs::remove_file(&half).map_err(io)?;
        }
        self.db.execute("VACUUM INTO ?", [half.to_string_lossy()])?;
        let ok: String =
            Connection::open(&half)?.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
        if ok != "ok" {
            return Err(StoreError::Broken(
                "The copy did not pass its check.".into(),
            ));
        }
        std::fs::rename(&half, path).map_err(io)
    }
}
fn one(tx: &Transaction, op: Op) -> Result<(), StoreError> {
    match op {
        Op::Doc(name, j) => {
            let q = "INSERT INTO docs VALUES(?, ?) ON CONFLICT(name) DO UPDATE SET json = excluded.json";
            tx.prepare_cached(q)?
                .execute(params![name, j.to_string()])?;
        }
        Op::DropDoc(name) => {
            tx.execute("DELETE FROM docs WHERE name = ?", [name])?;
        }
        Op::Save(ref s) | Op::Replace(ref s) => {
            let q = if matches!(op, Op::Save(_)) {
                "INSERT INTO saved VALUES(?, ?, ?, ?, ?, ?, ?) ON CONFLICT DO NOTHING"
            } else {
                "INSERT INTO saved VALUES(?, ?, ?, ?, ?, ?, ?) ON CONFLICT DO UPDATE SET value = excluded.value, by = excluded.by, at = excluded.at"
            };
            let n = tx.prepare_cached(q)?.execute(params![
                s.report,
                s.day.to_string(),
                s.row,
                s.heading,
                to_json(&s.value).to_string(),
                s.by,
                stamp(s.at)
            ])?;
            if n == 0 {
                return Err(StoreError::Taken {
                    row: s.row.clone(),
                    heading: s.heading.clone(),
                });
            }
        }
        Op::Mark(m) => {
            let kind = match m.kind {
                MarkKind::Added => "added",
                MarkKind::LeftOut => "left out",
            };
            let q = "INSERT INTO marks VALUES(?, ?, ?, ?, ?, ?) ON CONFLICT DO UPDATE SET kind = excluded.kind, by = excluded.by, at = excluded.at";
            tx.execute(
                q,
                params![m.report, m.day.to_string(), m.row, kind, m.by, stamp(m.at)],
            )?;
        }
        Op::Unmark { report, day, row } => {
            let q = "DELETE FROM marks WHERE report = ? AND day = ? AND row = ?";
            tx.execute(q, params![report, day.to_string(), row])?;
        }
        Op::Log(e) => {
            let q =
                "INSERT INTO events(at, by, kind, report, day, detail) VALUES(?, ?, ?, ?, ?, ?)";
            let day = e.day.map(|d| d.to_string());
            tx.prepare_cached(q)?.execute(params![
                stamp(e.at),
                e.by,
                e.kind,
                e.report,
                day,
                e.detail.to_string()
            ])?;
        }
    }
    Ok(())
}
fn bad<T, E: std::fmt::Display>(r: Result<T, E>) -> rusqlite::Result<T> {
    r.map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(
            0,
            rusqlite::types::Type::Text,
            e.to_string().into(),
        )
    })
}
fn time(s: String) -> rusqlite::Result<DateTime<Utc>> {
    bad(s.parse())
}
impl Store for Sqlite {
    fn write(&mut self, ops: Vec<Op>) -> Result<(), StoreError> {
        // Dropped without commit: nothing of it stays.
        let tx = self.db.transaction()?;
        for op in ops {
            one(&tx, op)?;
        }
        Ok(tx.commit()?)
    }
    fn doc(&self, name: &str) -> Result<Option<Json>, StoreError> {
        let q = "SELECT json FROM docs WHERE name = ?";
        let s: Option<String> = self
            .db
            .prepare_cached(q)?
            .query_row([name], |r| r.get(0))
            .optional()?;
        s.map(|s| serde_json::from_str(&s))
            .transpose()
            .map_err(|e| StoreError::Broken(format!("A saved setting cannot be read: {e}")))
    }
    fn docs(&self, prefix: &str) -> Result<Vec<String>, StoreError> {
        let q = "SELECT name FROM docs WHERE substr(name, 1, length(?1)) = ?1 ORDER BY name";
        let mut s = self.db.prepare_cached(q)?;
        let all = s.query_map([prefix], |r| r.get(0))?;
        Ok(all.collect::<Result<_, _>>()?)
    }
    fn saved(&self, report: &str, day: NaiveDate) -> Result<Vec<Saved>, StoreError> {
        let q = "SELECT row, heading, value, by, at FROM saved WHERE report = ? AND day = ?";
        let mut s = self.db.prepare_cached(q)?;
        let all = s.query_map(params![report, day.to_string()], |r| {
            let v: Json = bad(serde_json::from_str(&r.get::<_, String>(2)?))?;
            Ok(Saved {
                report: report.into(),
                day,
                row: r.get(0)?,
                heading: r.get(1)?,
                value: bad(from_json(&v).ok_or("not a value"))?,
                by: r.get(3)?,
                at: time(r.get(4)?)?,
            })
        })?;
        Ok(all.collect::<Result<_, _>>()?)
    }
    fn marks(&self, report: &str, day: NaiveDate) -> Result<Vec<RowMark>, StoreError> {
        let q = "SELECT row, kind, by, at FROM marks WHERE report = ? AND day = ?";
        let mut s = self.db.prepare_cached(q)?;
        let all = s.query_map(params![report, day.to_string()], |r| {
            Ok(RowMark {
                report: report.into(),
                day,
                row: r.get(0)?,
                kind: if r.get::<_, String>(1)? == "added" {
                    MarkKind::Added
                } else {
                    MarkKind::LeftOut
                },
                by: r.get(2)?,
                at: time(r.get(3)?)?,
            })
        })?;
        Ok(all.collect::<Result<_, _>>()?)
    }
    fn events(&self, find: &Search) -> Result<Vec<Event>, StoreError> {
        let q = "SELECT id, at, by, kind, report, day, detail FROM events
            WHERE (?1 IS NULL OR report = ?1) AND (?2 IS NULL OR day = ?2) AND (?3 IS NULL OR id < ?3)
            ORDER BY id DESC LIMIT ?4";
        let mut s = self.db.prepare_cached(q)?;
        let day = find.day.map(|d| d.to_string());
        let all = s.query_map(
            params![find.report, day, find.before, find.limit as i64],
            |r| {
                Ok(Event {
                    id: r.get(0)?,
                    at: time(r.get(1)?)?,
                    by: r.get(2)?,
                    kind: r.get(3)?,
                    report: r.get(4)?,
                    day: r.get::<_, Option<String>>(5)?.and_then(|d| d.parse().ok()),
                    detail: bad(serde_json::from_str(&r.get::<_, String>(6)?))?,
                })
            },
        )?;
        Ok(all.collect::<Result<_, _>>()?)
    }
}
