//! What the daily screens keep. Two homes: SQLite in the app, memory in the browser page.
use chrono::{DateTime, NaiveDate, Utc};
use model::Value;
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use std::collections::BTreeMap;

/// A value a person saved. It is locked from then on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub report: String,
    pub day: NaiveDate,
    /// The row's key (see `day::row_key`).
    pub row: String,
    pub heading: String,
    pub value: Value,
    pub by: String,
    pub at: DateTime<Utc>,
}
/// Something a person did about a whole row.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RowMark {
    pub report: String,
    pub day: NaiveDate,
    pub row: String,
    pub kind: MarkKind,
    pub by: String,
    pub at: DateTime<Utc>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MarkKind {
    /// The row was added by hand.
    Added,
    /// The database makes this row, but it does not belong in the report.
    LeftOut,
}
/// One line of history. Never changed or removed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Event {
    #[serde(default)]
    pub id: i64,
    pub at: DateTime<Utc>,
    pub by: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub day: Option<NaiveDate>,
    /// Anything else: row, heading, before, after, reason.
    #[serde(default)]
    pub detail: Json,
}
#[derive(Clone, Debug)]
pub enum Op {
    /// A settings document, replaced as a whole.
    Doc(String, Json),
    DropDoc(String),
    /// Save a value that must not be there yet.
    Save(Saved),
    /// Replace a saved value (corrections only).
    Replace(Saved),
    Mark(RowMark),
    Unmark {
        report: String,
        day: NaiveDate,
        row: String,
    },
    Log(Event),
}
#[derive(Clone, Debug, PartialEq)]
pub enum StoreError {
    /// Somebody saved this value first.
    Taken {
        row: String,
        heading: String,
    },
    Broken(String),
}
#[derive(Clone, Debug, Default)]
pub struct Search {
    pub report: Option<String>,
    pub day: Option<NaiveDate>,
    /// Only events older than this id.
    pub before: Option<i64>,
    pub limit: usize,
}
pub trait Store {
    /// All of it or none of it.
    fn write(&mut self, ops: Vec<Op>) -> Result<(), StoreError>;
    fn doc(&self, name: &str) -> Result<Option<Json>, StoreError>;
    /// Names of documents that start with this.
    fn docs(&self, prefix: &str) -> Result<Vec<String>, StoreError>;
    fn saved(&self, report: &str, day: NaiveDate) -> Result<Vec<Saved>, StoreError>;
    fn marks(&self, report: &str, day: NaiveDate) -> Result<Vec<RowMark>, StoreError>;
    fn events(&self, find: &Search) -> Result<Vec<Event>, StoreError>;
}

#[derive(Default)]
pub struct Memory {
    docs: BTreeMap<String, Json>,
    saved: BTreeMap<(String, NaiveDate, String, String), Saved>,
    marks: BTreeMap<(String, NaiveDate, String), RowMark>,
    events: Vec<Event>,
}
impl Store for Memory {
    fn write(&mut self, ops: Vec<Op>) -> Result<(), StoreError> {
        let mut fresh = std::collections::HashSet::new();
        for op in &ops {
            if let Op::Save(s) = op {
                let key = key(s);
                if self.saved.contains_key(&key) || !fresh.insert(key) {
                    return Err(StoreError::Taken {
                        row: s.row.clone(),
                        heading: s.heading.clone(),
                    });
                }
            }
        }
        for op in ops {
            match op {
                Op::Doc(n, j) => {
                    self.docs.insert(n, j);
                }
                Op::DropDoc(n) => {
                    self.docs.remove(&n);
                }
                Op::Save(s) | Op::Replace(s) => {
                    self.saved.insert(key(&s), s);
                }
                Op::Mark(m) => {
                    self.marks
                        .insert((m.report.clone(), m.day, m.row.clone()), m);
                }
                Op::Unmark { report, day, row } => {
                    self.marks.remove(&(report, day, row));
                }
                Op::Log(mut e) => {
                    e.id = self.events.len() as i64 + 1;
                    self.events.push(e);
                }
            }
        }
        Ok(())
    }
    fn doc(&self, name: &str) -> Result<Option<Json>, StoreError> {
        Ok(self.docs.get(name).cloned())
    }
    fn docs(&self, prefix: &str) -> Result<Vec<String>, StoreError> {
        let hit = |k: &&String| k.starts_with(prefix);
        Ok(self.docs.keys().filter(hit).cloned().collect())
    }
    fn saved(&self, report: &str, day: NaiveDate) -> Result<Vec<Saved>, StoreError> {
        let hit = |s: &&Saved| s.report == report && s.day == day;
        Ok(self.saved.values().filter(hit).cloned().collect())
    }
    fn marks(&self, report: &str, day: NaiveDate) -> Result<Vec<RowMark>, StoreError> {
        let hit = |s: &&RowMark| s.report == report && s.day == day;
        Ok(self.marks.values().filter(hit).cloned().collect())
    }
    fn events(&self, find: &Search) -> Result<Vec<Event>, StoreError> {
        let hit = |e: &&Event| {
            find.report
                .as_ref()
                .is_none_or(|r| e.report.as_ref() == Some(r))
                && find.day.is_none_or(|d| e.day == Some(d))
                && find.before.is_none_or(|b| e.id < b)
        };
        Ok(self
            .events
            .iter()
            .rev()
            .filter(hit)
            .take(find.limit)
            .cloned()
            .collect())
    }
}
fn key(s: &Saved) -> (String, NaiveDate, String, String) {
    (s.report.clone(), s.day, s.row.clone(), s.heading.clone())
}
