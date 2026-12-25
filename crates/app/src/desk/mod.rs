//! Everything the screens do, without a server, a file or a clock: the local app and the page in the
//! browser both call `Desk::call`. Who asks and what time it is come from outside.
pub mod day;
pub mod decide;
pub mod doubt;
pub mod local;
pub mod plain;
pub mod proof;
pub mod store;
pub mod text;
pub mod wire;
pub mod written;

use chrono::{DateTime, NaiveDate, Utc};
use decide::Action;
use doubt::{Doubt, Found};
use model::*;
use proof::{Checked, Habit, Shown, Verdict};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use store::{Event, Op, Search, Store, StoreError};
use wire::DateStyle;
use written::Basis;

/// The data side: the company's database and its workbooks.
pub trait Engine {
    /// Rows for these dates (both included), with these expressions as columns.
    fn rows(&mut self, rule: &RowRule, exprs: &[Expr], when: &When) -> Result<Vec<Made>, String>;
    /// The rows a written SELECT gives for these dates, cells in the order of `sql.columns`.
    fn written(
        &mut self,
        _sql: &WrittenSql,
        _from: NaiveDate,
        _to: NaiveDate,
    ) -> Result<Vec<Made>, String> {
        Err("Written SELECTs run in the installed app, which has the database.".into())
    }
    /// When these rows come from a copy of the database and not from itself: the copy they come from.
    fn copied(&mut self, _sql: &WrittenSql) -> Option<Copied> {
        None
    }
    /// Why the copy could not be made again, when the last try failed.
    fn trouble(&mut self) -> Option<String> {
        None
    }
    /// When it was seen last that something of this date had changed in the books. None: not known.
    fn touched(&mut self, _day: NaiveDate) -> Option<DateTime<Utc>> {
        None
    }
    /// Make that copy again now.
    fn renew(&mut self) -> Result<(), String> {
        Ok(())
    }
    /// The list as it stands in the old workbook, with all its rows.
    fn region(&mut self, id: &str) -> Result<Arc<Region>, String>;
    /// The company's own workbook with these days filled in: its file name and its bytes.
    /// It was read back and compared before it is given out.
    fn fill(&mut self, id: &str, days: &[FillDay]) -> Result<Filled, NoFile>;
}
/// A copy of the database: when its reading began, and that moment's date on this computer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Copied {
    pub at: DateTime<Utc>,
    pub day: NaiveDate,
    /// Not made by this app: a folder of exports, as old as its newest file.
    pub files: bool,
}
impl Copied {
    /// Made after the date was over, so nothing of it is missing.
    pub fn after(&self, day: NaiveDate) -> bool {
        self.day > day
    }
}
/// Which report dates, and which days of the week nobody works.
#[derive(Clone, Debug)]
pub struct When {
    /// Sorted, never empty.
    pub dates: Vec<NaiveDate>,
    pub days_off: Vec<chrono::Weekday>,
    /// A date with rows in the old file, to try a new SELECT on.
    pub known: Option<NaiveDate>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Made {
    /// The report date the row is for.
    pub day: Option<NaiveDate>,
    pub cells: Vec<Value>,
}
/// One day of a report, ready for the workbook. Cells follow the region's fields;
/// None: leave the cell to the workbook (its formula, or nothing).
#[derive(Clone, Debug, PartialEq)]
pub struct FillDay {
    pub day: NaiveDate,
    pub rows: Vec<Vec<Option<Value>>>,
}
#[derive(Clone, Debug, Default)]
pub struct Filled {
    pub name: String,
    pub bytes: Vec<u8>,
    /// Anything the person should know about the file.
    pub notes: Vec<String>,
    /// What could not be compared when the file was read back; kept with the record of the run.
    pub unsure: Vec<String>,
}
/// Why there is no workbook.
#[derive(Clone, Debug)]
pub enum NoFile {
    Broken(String),
    /// It was made, but reading it back found faults, so nobody gets it.
    Stopped(Vec<check::Fault>),
}
impl From<String> for NoFile {
    fn from(s: String) -> Self {
        NoFile::Broken(s)
    }
}
impl From<&str> for NoFile {
    fn from(s: &str) -> Self {
        NoFile::Broken(s.into())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Actor {
    pub name: String,
    pub admin: bool,
}
#[derive(Clone, Copy, Debug)]
pub struct Now {
    pub at: DateTime<Utc>,
    /// The day it is where the office is.
    pub today: NaiveDate,
}
pub enum Reply {
    Json(Json),
    File(Filled),
}
/// Why something was not done, in words for the person.
#[derive(Clone, Debug, PartialEq)]
pub enum Refusal {
    /// Something in the request is wrong. `cells` points at the values that are.
    Wrong {
        say: String,
        cells: Json,
    },
    /// Only an administrator may.
    NotAllowed(String),
    NotFound(String),
    /// Somebody was faster, or the date is closed.
    Conflict(String),
    /// Typed values are missing; the person may decide to go on.
    Missing {
        say: String,
        count: usize,
    },
    /// The finished workbook was not right when it was read back. `faults` say where, for the person.
    Stopped {
        say: String,
        faults: Vec<String>,
    },
    /// Something about these rows is not settled; the person must say yes to go on.
    Asked {
        say: String,
        questions: Vec<Json>,
    },
    Broken(String),
}
impl Refusal {
    pub fn wrong(s: impl Into<String>) -> Self {
        Refusal::Wrong {
            say: s.into(),
            cells: Json::Null,
        }
    }
    pub fn status(&self) -> u16 {
        match self {
            Refusal::Wrong { .. } => 400,
            Refusal::NotAllowed(_) => 403,
            Refusal::NotFound(_) => 404,
            Refusal::Conflict(_) => 409,
            Refusal::Missing { .. } | Refusal::Asked { .. } => 422,
            Refusal::Stopped { .. } | Refusal::Broken(_) => 500,
        }
    }
    pub fn json(&self) -> Json {
        match self {
            Refusal::Wrong { say, cells } => json!({"error": say, "cells": cells}),
            Refusal::Missing { say, count } => json!({"error": say, "missing": count}),
            Refusal::Stopped { say, faults } => json!({"error": say, "faults": faults}),
            Refusal::Asked { say, questions } => json!({"error": say, "questions": questions}),
            Refusal::NotAllowed(s)
            | Refusal::NotFound(s)
            | Refusal::Conflict(s)
            | Refusal::Broken(s) => json!({"error": s}),
        }
    }
}
impl From<StoreError> for Refusal {
    fn from(e: StoreError) -> Self {
        match e {
            StoreError::Taken { heading, .. } => Refusal::Conflict(format!(
                "Somebody else has just saved “{heading}” for one of these rows. Nothing of yours was saved. Reload to see it."
            )),
            StoreError::Broken(s) => Refusal::Broken(s),
        }
    }
}
pub type Answer<T> = Result<T, Refusal>;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Company {
    pub name: String,
    pub dates: DateStyle,
    /// Typed values of a date may be entered for this many days after it.
    pub late_days: u32,
    /// Monday is 0.
    pub days_off: Vec<u8>,
}
impl Company {
    pub fn when(&self, dates: Vec<NaiveDate>) -> When {
        let day = |d: &u8| chrono::Weekday::try_from(*d).ok();
        When {
            dates,
            days_off: self.days_off.iter().filter_map(day).collect(),
            known: None,
        }
    }
}
impl Default for Company {
    fn default() -> Self {
        Company {
            name: String::new(),
            dates: DateStyle::DayFirst,
            late_days: 3,
            days_off: vec![6],
        }
    }
}
/// Everything kept about one report between runs.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Report {
    pub id: String,
    pub title: String,
    pub workbook: String,
    pub layout: Layout,
    pub fields: Vec<Field>,
    pub finding: Finding,
    pub habits: Vec<Habit>,
    /// Beside each column with a rule: how it compares with the old file.
    pub checked: Vec<Option<Checked>>,
    pub only_in_book: Vec<Shown>,
    pub only_in_db: Vec<String>,
    /// Why the comparison could not be made, if so.
    pub trouble: Option<String>,
    pub key: Vec<Expr>,
    /// The column that holds the report date.
    pub day_field: Option<usize>,
    /// The dates that already have entries in the old workbook.
    #[serde(default)]
    pub old_days: BTreeSet<NaiveDate>,
    /// Columns read from the layout (a name above a block of columns) that say where a row belongs.
    #[serde(default)]
    pub places: Vec<bool>,
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    pub rows: usize,
    /// What the old workbook and the database do not agree on for a few codes.
    #[serde(default)]
    pub doubts: Vec<Doubt>,
    /// The rows are not proven: nothing is used before a person says yes to them.
    #[serde(default)]
    pub waits: bool,
    /// Mistakes that are one only if the database is right in a doubt: their places in the two lists.
    #[serde(default)]
    pub doubted: Vec<(usize, usize)>,
}

/// Where findings come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Come {
    /// The automatic finder, over everything.
    Search,
    /// `engine prove --out`: SELECTs somebody wrote and the old workbooks proved, for some reports.
    Definitions,
}
impl Report {
    /// What the finding says about where the rows come from.
    pub fn basis(&self) -> Option<Basis> {
        match &self.finding.sql {
            Some(sql) => Some(Basis::Written {
                sql: sql.clone(),
                monthly: written::monthly(self.old_days.iter()),
            }),
            None => self.finding.rowset.clone().map(Basis::Rule),
        }
    }
    pub fn rows_verdict(&self) -> Verdict {
        match self.waits {
            true => Verdict::Check,
            false => proof::rows_verdict(&self.finding),
        }
    }
    /// The engine's word on one column. A written SELECT was proven somewhere else: where it does not do
    /// as well here, it is not called proved.
    pub fn verdict(&self, i: usize) -> Verdict {
        let h = &self.fields[i].heading;
        let Some(ff) = self.finding.fields.iter().find(|x| &x.heading == h) else {
            return Verdict::Typed;
        };
        if self.finding.sql.is_none() {
            return proof::verdict(ff);
        }
        // `prove` has looked at every difference and told slips from a wrong rule, which a share alone cannot:
        // one slip in 45 cells is already below it.
        let v = match &ff.source {
            Source::Rule(_)
                if ff.score.held_cells >= proof::ENOUGH_CELLS
                    && ff.confidence >= proof::ENOUGH_SURE =>
            {
                Verdict::Proved
            }
            _ => proof::verdict(ff),
        };
        if v != Verdict::Proved {
            return v;
        }
        let share = |right: usize, all: usize| right as f64 / all.max(1) as f64;
        let s = &ff.score;
        let said = share(s.matched + s.held_matched, s.cells + s.held_cells);
        match &self.checked[i] {
            Some(c) if c.cells > 0 && share(c.matched, c.cells) >= said - 0.03 => v,
            _ => Verdict::Check,
        }
    }
}

pub struct Desk<S: Store> {
    pub store: S,
}
#[derive(Deserialize, Default)]
#[serde(default)]
struct Ask {
    report: String,
    heading: String,
    day: Option<NaiveDate>,
    before: Option<i64>,
    dates: Option<DateStyle>,
    late_days: Option<u32>,
    days_off: Option<Vec<u8>>,
    name: Option<String>,
}
pub(crate) fn args<T: serde::de::DeserializeOwned>(j: &Json) -> Answer<T> {
    T::deserialize(j).map_err(|e| Refusal::wrong(format!("The request was not understood: {e}")))
}

impl<S: Store> Desk<S> {
    pub fn new(store: S) -> Self {
        Desk { store }
    }
    /// One door for every screen.
    pub fn call(
        &mut self,
        engine: &mut dyn Engine,
        who: &Actor,
        now: Now,
        method: &str,
        a: &Json,
    ) -> Answer<Reply> {
        let q: Ask = args(a)?;
        Ok(Reply::Json(match method {
            "status" => self.status(who, now)?,
            "proof" => self.proof(&q.report)?,
            "column" => self.column(&q.report, &q.heading)?,
            "settle" => self.settle(who, now, a)?,
            "decide" => self.decide(engine, who, now, a, true)?,
            "try_rule" => self.decide(engine, who, now, a, false)?,
            "mistakes" => self.mistakes()?,
            "mistakes_file" => return self.mistakes_file().map(Reply::File),
            "day" => self.day(engine, who, now, &q.report, q.day)?,
            "renew" => {
                engine.renew().map_err(Refusal::Conflict)?;
                self.day(engine, who, now, &q.report, q.day)?
            }
            "save" => self.save(engine, who, now, a)?,
            "correct" => self.correct(engine, who, now, a)?,
            "add_row" => self.add_row(engine, who, now, a)?,
            "leave_out" => self.leave_out(engine, who, now, a)?,
            "refresh" => self.refresh(engine, who, now, a)?,
            "generate" => return self.generate(engine, who, now, a).map(Reply::File),
            "history" => {
                let limit = 200;
                let events = self.store.events(&Search {
                    report: Some(q.report).filter(|r| !r.is_empty()),
                    day: q.day,
                    before: q.before,
                    limit,
                })?;
                json!({"more": events.len() == limit, "events": events.iter().map(event_json).collect::<Vec<_>>()})
            }
            "settings" => {
                admin(who)?;
                let mut c = self.company()?;
                let was = json!(c);
                if let Some(n) = q.name {
                    c.name = n.trim().chars().take(80).collect();
                }
                c.dates = q.dates.unwrap_or(c.dates);
                if let Some(d) = q.late_days {
                    if d > 366 {
                        return Err(Refusal::wrong("Late entry can be at most 366 days."));
                    }
                    c.late_days = d;
                }
                if let Some(d) = q.days_off {
                    if d.iter().any(|x| *x > 6) || d.len() > 6 {
                        return Err(Refusal::wrong(
                            "At least one day of the week must be a working day.",
                        ));
                    }
                    c.days_off = d;
                }
                self.store.write(vec![
                    Op::Doc("company".into(), json!(c)),
                    log(
                        who,
                        now,
                        "settings",
                        None,
                        None,
                        json!({"before": was, "after": c}),
                    ),
                ])?;
                json!(c)
            }
            _ => {
                return Err(Refusal::NotFound(format!(
                    "There is no action called {method}."
                )))
            }
        }))
    }

    pub fn company(&self) -> Answer<Company> {
        Ok(match self.store.doc("company")? {
            Some(j) => serde_json::from_value(j).unwrap_or_default(),
            None => Company::default(),
        })
    }
    pub fn report_ids(&self) -> Answer<Vec<String>> {
        let ids = self.store.doc("reports")?.unwrap_or(Json::Null);
        Ok(serde_json::from_value(ids).unwrap_or_default())
    }
    pub fn report(&self, id: &str) -> Answer<Report> {
        let j = self
            .store
            .doc(&format!("report/{id}"))?
            .ok_or_else(|| Refusal::NotFound("This report is not set up here.".into()))?;
        serde_json::from_value(j).map_err(|e| {
            Refusal::Broken(format!(
                "The saved set-up of this report cannot be read: {e}"
            ))
        })
    }

    /// Keep what the finder said (`Search`) or what was written and proven for some reports
    /// (`Definitions`). A search leaves proven SELECTs alone. Decisions people made earlier stay.
    pub fn install(
        &mut self,
        engine: &mut dyn Engine,
        who: &Actor,
        now: Now,
        db: &Database,
        findings: Vec<impl Into<Found>>,
        from: Come,
        mut progress: impl FnMut(&str),
    ) -> Answer<()> {
        let mut findings: Vec<Found> = findings.into_iter().map(Into::into).collect();
        let company = self.company()?;
        let mut ops = vec![];
        let before = self.report_ids()?;
        let mut ids = match from {
            Come::Search => vec![],
            Come::Definitions => before.clone(),
        };
        let (mut dropped, mut answers_dropped) = (0, 0);
        if from == Come::Search {
            for f in findings.iter_mut() {
                if !before.contains(&f.finding.region) {
                    continue;
                }
                let old = self.report(&f.finding.region)?;
                if old.finding.sql.is_some() {
                    *f = Found {
                        finding: old.finding,
                        doubts: old.doubts,
                        waits: old.waits,
                    };
                }
            }
        }
        let new = findings.iter().map(|f| f.finding.region.as_str());
        let known = before.iter().map(String::as_str);
        let mut regions: Vec<&str> = new.collect();
        let n = regions.len();
        if from == Come::Definitions {
            regions.extend(known.filter(|k| !findings.iter().any(|f| &f.finding.region == k)));
        }
        let mut titles = titles(&regions);
        titles.truncate(n);
        for (f, title) in findings.into_iter().zip(titles.clone()) {
            progress(&title);
            let Found {
                finding: f,
                doubts,
                waits,
            } = f;
            let region = engine.region(&f.region).map_err(Refusal::Broken)?;
            if region.fields.iter().all(|x| x.derived) || region.rows.is_empty() {
                continue;
            }
            let (region, f) = distinct(&region, f);
            let mut r = build(engine, &region, f, title, db, &company, doubts);
            r.waits = waits;
            if from == Come::Definitions {
                // What people said about the old rule says nothing about this one.
                let mut said = self.decisions(&r.id)?;
                let n = said.len();
                let old = before
                    .contains(&r.id)
                    .then(|| self.report(&r.id))
                    .transpose()?;
                let same = old.is_some_and(|o| o.finding.sql == r.finding.sql);
                let answers = self.settled(&r.id)?;
                let (answers, gone) = doubt::kept(answers, &r.doubts, same);
                for s in &gone {
                    doubt::taken_back(s, &mut said);
                }
                ops.push(Op::Doc(format!("doubts/{}", r.id), json!(answers)));
                answers_dropped += gone.len();
                if !same {
                    said.retain(|h, d| !h.is_empty() && d.action == Action::Correct && !d.reads());
                }
                if said.len() < n {
                    dropped += n - said.len();
                    ops.push(Op::Doc(format!("decide/{}", r.id), json!(said)));
                }
            }
            if !ids.contains(&r.id) {
                ids.push(r.id.clone());
            }
            ops.push(Op::Doc(format!("report/{}", r.id), json!(r)));
        }
        for old in self.store.docs("report/")? {
            if !ids.iter().any(|i| old == format!("report/{i}")) {
                ops.push(Op::DropDoc(old));
            }
        }
        let n = ids.len();
        ops.push(Op::Doc("reports".into(), json!(ids)));
        let (kind, detail) = match from {
            Come::Search => ("setup", json!({ "reports": n })),
            Come::Definitions => (
                "definitions",
                json!({"reports": titles, "decisions_dropped": dropped,
                    "answers_dropped": answers_dropped}),
            ),
        };
        ops.push(log(who, now, kind, None, None, detail));
        Ok(self.store.write(ops)?)
    }

    fn status(&self, who: &Actor, now: Now) -> Answer<Json> {
        let c = self.company()?;
        let mut reports = vec![];
        for id in self.report_ids()? {
            let r = self.report(&id)?;
            let e = self.effective(&r)?;
            let mut n: BTreeMap<&str, usize> = BTreeMap::new();
            for (i, col) in e.columns.iter().enumerate() {
                if !r.fields[i].derived {
                    *n.entry(col.word()).or_default() += 1;
                }
            }
            reports.push(json!({
                "id": r.id, "title": r.title, "workbook": r.workbook, "from": r.from, "to": r.to,
                "rows": r.rows, "columns": n, "mistakes": self.told(&r, &e)?.0.len(),
                "rows_ready": e.rows_from_db(), "rows_wait": self.rows_wait(&r)?,
                "questions": self.questions(&r, &e)?,
            }));
        }
        Ok(json!({
            "company": c, "user": {"name": who.name, "admin": who.admin},
            "today": now.today, "reports": reports,
        }))
    }

    fn proof(&self, id: &str) -> Answer<Json> {
        let r = self.report(id)?;
        let e = self.effective(&r)?;
        let decisions = self.decisions(id)?;
        let rows_said = r
            .finding
            .rowset
            .as_ref()
            .map(|rule| e.rule().unwrap_or(rule));
        let exact = rows_said.map(sql::explain_rows);
        let rows_said = rows_said
            .map(plain::rows)
            .or(r.finding.sql.as_ref().map(written::explain));
        let columns: Vec<_> = (0..r.fields.len())
            .map(|i| self.column_json(&r, &e, &decisions, i, false))
            .collect();
        Ok(json!({
            "id": r.id, "title": r.title, "workbook": r.workbook, "layout": layout_words(&r.layout),
            "from": r.from, "to": r.to, "rows": r.rows,
            "rowset": {
                "verdict": r.rows_verdict(), "explain": rows_said, "exact": exact,
                "doubt": proof::doubt(&r.finding),
                "score": r.finding.score, "used": e.basis.is_some(), "by_people": e.by_people(),
                "sql": r.finding.sql.as_ref().map(|w| &w.text),
                "filter": e.rule().or(r.finding.rowset.as_ref()).map(|x| text::pred(&x.filter)),
                "only_in_book": r.only_in_book, "only_in_db": r.only_in_db,
                "decision": decisions.get("").map(|d| d.json()),
            },
            "columns": columns, "trouble": r.trouble,
            "rows_wait": self.rows_wait(&r)?, "questions": self.questions(&r, &e)?,
        }))
    }
    fn column_json(
        &self,
        r: &Report,
        e: &decide::Effective,
        decisions: &decide::Decisions,
        i: usize,
        full: bool,
    ) -> Json {
        let f = &r.fields[i];
        let ff = r.finding.fields.iter().find(|x| x.heading == f.heading);
        let d = decisions.get(&f.heading);
        let verdict = r.verdict(i);
        // The rule itself in words; the finder's own words where there is no rule.
        let source = d.and_then(|d| d.source.as_ref()).or(ff.map(|x| &x.source));
        let rows = e.rule().or(r.finding.rowset.as_ref());
        let said = match (rows, source) {
            (Some(rows), Some(Source::Rule(x) | Source::RuleThenTyped(x)))
                if r.finding.sql.is_none() =>
            {
                Some(plain::column(rows, x))
            }
            _ => ff.map(|x| x.explain.clone()),
        };
        let mut j = json!({
            "heading": f.heading, "letter": f.letter, "derived": f.derived,
            "kind": r.habits[i].kind, "percent": f.percent, "decimals": f.decimals,
            "filled": r.habits[i].filled,
            "verdict": verdict, "explain": said.unwrap_or_default(),
            "confidence": ff.map(|x| x.confidence), "score": ff.map(|x| x.score),
            "used": e.columns[i].word(), "decision": d.map(|d| d.json()),
        });
        if full {
            let rule = source.and_then(decide::expr_of);
            let mut checked = r.checked[i].clone();
            if let Some(c) = d.and_then(|d| d.checked.clone()) {
                checked = Some(c);
            }
            let joins = rows.map(|x| &x.joins);
            let extra = json!({
                "rule": rule.map(|e| match &r.finding.sql {
                    Some(w) => written::in_words(w, e).unwrap_or_else(|| "-".into()),
                    None => text::expr(e),
                }),
                "exact": match (rows, rule) {
                    (Some(rows), Some(x)) if r.finding.sql.is_none() => Some(sql::explain(rows, x)),
                    _ => None,
                },
                "written": r.finding.sql.is_some(),
                "lookups": joins.map(|j| j.iter().map(text::join).collect::<Vec<_>>()),
                "table": r.finding.rowset.as_ref().map(|x| &x.table),
                "why": match source {
                    Some(Source::Typed { why }) | Some(Source::Unsure { why, .. }) => Some(why),
                    _ => None,
                },
                "formula": match source { Some(Source::Formula(f)) => Some(f), _ => None },
                "checked": checked, "samples": r.habits[i].samples, "usual": r.habits[i].usual,
                "mistakes": r.finding.mistakes.iter().filter(|m| m.heading == f.heading).count(),
            });
            if let (Json::Object(a), Json::Object(b)) = (&mut j, extra) {
                a.extend(b);
            }
        }
        j
    }
    fn column(&self, id: &str, heading: &str) -> Answer<Json> {
        let r = self.report(id)?;
        let i = r.field(heading)?;
        let e = self.effective(&r)?;
        Ok(self.column_json(&r, &e, &self.decisions(id)?, i, true))
    }

    fn mistakes(&self) -> Answer<Json> {
        let (mut out, mut held) = (vec![], 0);
        for id in self.report_ids()? {
            let r = self.report(&id)?;
            let (told, kept) = self.told(&r, &self.effective(&r)?)?;
            held += kept;
            for m in told {
                out.push(json!({
                    "report": r.id, "title": r.title, "workbook": r.workbook, "at": m.at,
                    "heading": m.heading, "in_book": wire::to_json(&m.in_book),
                    "expected": wire::to_json(&m.expected), "kind": m.kind,
                    "explain": m.explain, "confidence": m.confidence,
                }));
            }
        }
        out.sort_by(|a, b| {
            let sure = |j: &Json| j["confidence"].as_f64().unwrap_or(0.0);
            sure(b).total_cmp(&sure(a))
        });
        Ok(json!({ "mistakes": out, "held": held }))
    }
    /// The list as a file for Excel. A cell that starts like a formula is written as text.
    fn mistakes_file(&self) -> Answer<Filled> {
        let dates = self.company()?.dates;
        let safe = |s: &str| {
            let number = s.parse::<f64>().is_ok();
            let s = if s.starts_with(['=', '+', '-', '@', '\t']) && !number {
                format!("'{s}")
            } else {
                s.into()
            };
            format!("\"{}\"", s.replace('"', "\"\""))
        };
        let mut s = String::from(
            "\u{feff}Workbook,Cell,Column,In the file,The database says,Kind,Why,How sure\r\n",
        );
        for id in self.report_ids()? {
            let r = self.report(&id)?;
            for m in self.told(&r, &self.effective(&r)?)?.0 {
                let line = [
                    safe(&r.workbook),
                    safe(&m.at),
                    safe(&m.heading),
                    safe(&wire::say(&m.in_book, dates)),
                    safe(&wire::say(&m.expected, dates)),
                    safe(mistake_words(m.kind)),
                    safe(&m.explain),
                    format!("{:.0}%", m.confidence * 100.0),
                ];
                s += &(line.join(",") + "\r\n");
            }
        }
        Ok(Filled {
            name: "Mistakes.csv".into(),
            bytes: s.into_bytes(),
            notes: vec![],
            unsure: vec![],
        })
    }
}

impl Report {
    pub fn field(&self, heading: &str) -> Answer<usize> {
        self.fields
            .iter()
            .position(|f| f.heading == heading)
            .ok_or_else(|| Refusal::NotFound(format!("There is no column “{heading}”.")))
    }
}
pub(crate) fn admin(who: &Actor) -> Answer<()> {
    if who.admin {
        Ok(())
    } else {
        Err(Refusal::NotAllowed(
            "Only an administrator can do this.".into(),
        ))
    }
}
pub(crate) fn log(
    who: &Actor,
    now: Now,
    kind: &str,
    report: Option<&str>,
    day: Option<NaiveDate>,
    detail: Json,
) -> Op {
    Op::Log(Event {
        id: 0,
        at: now.at,
        by: who.name.clone(),
        kind: kind.into(),
        report: report.map(Into::into),
        day,
        detail,
    })
}
fn event_json(e: &Event) -> Json {
    json!(e)
}
pub fn mistake_words(k: MistakeKind) -> &'static str {
    match k {
        MistakeKind::DigitsSwapped => "Two digits swapped",
        MistakeKind::DecimalPoint => "Decimal point in the wrong place",
        MistakeKind::Typo => "Typing slip",
        MistakeKind::WrongRow => "Belongs to another row",
        MistakeKind::WrongDay => "Wrong date",
        MistakeKind::WrongCode => "Wrong code",
        MistakeKind::MissingRow => "Row is missing",
        MistakeKind::ExtraRow => "Row should not be there",
        MistakeKind::DoubleRow => "Row entered twice",
        MistakeKind::Stale => "Changed in the database since",
        MistakeKind::BrokenFormula => "Broken formula",
        MistakeKind::Other => "Does not agree",
    }
}
fn layout_words(l: &Layout) -> String {
    match l {
        Layout::List => "One line per record".into(),
        Layout::SheetPerPeriod => "The same list on one sheet per month".into(),
        Layout::Cross { measures } if measures.len() > 1 => {
            format!(
                "Names down, days across, {} columns per day",
                measures.len()
            )
        }
        Layout::Cross { .. } => "Names down, days across".into(),
    }
}
/// How far the search is, 0 to 1, and where it will be after the list it is at, when `find` says it is at `part`
/// of the lists. A long list counts for more, but not in step with its length.
pub fn progress(regions: &[Region], part: f32) -> (f32, f32, String) {
    let weight = |r: &Region| ((r.rows.len() * r.fields.len()).max(1) as f32).sqrt();
    let at = part.clamp(0.0, 1.0) * regions.len() as f32;
    let i = (at + 1e-3) as usize;
    let Some(now) = regions.get(i) else {
        return (1.0, 1.0, String::new());
    };
    let before: f32 = regions[..i].iter().map(weight).sum();
    let all: f32 = regions.iter().map(weight).sum();
    let done = (before + weight(now) * (at - i as f32).max(0.0)) / all;
    let ids: Vec<&str> = regions.iter().map(|r| r.id.as_str()).collect();
    let title = titles(&ids).swap_remove(i);
    (
        done,
        (before + weight(now)) / all,
        format!("Report {} of {}: {title}", i + 1, regions.len()),
    )
}
/// `Workbook` when it holds one list, else `Workbook: sheet`.
fn titles(regions: &[&str]) -> Vec<String> {
    let parts: Vec<Vec<&str>> = regions.iter().map(|r| r.split(" / ").collect()).collect();
    let stem = |s: &str| {
        let s = s.trim();
        match s.rsplit_once('.') {
            Some((a, x)) if x.len() <= 4 && x.to_lowercase().starts_with("xl") => a.to_string(),
            _ => s.to_string(),
        }
    };
    let mut out: Vec<String> = vec![];
    for (i, p) in parts.iter().enumerate() {
        let book = stem(p[0]);
        let alone = parts.iter().filter(|x| x[0] == p[0]).count() == 1;
        let mut t = match p.get(1) {
            Some(sheet) if !alone => format!("{book}: {}", sheet.trim()),
            _ => book,
        };
        if out.contains(&t) {
            t = format!("{t} ({})", i + 1);
        }
        out.push(t);
    }
    out
}

/// Two columns with the same heading get a number, so that every word people say about one is about one.
fn distinct(region: &Region, mut f: Finding) -> (Region, Finding) {
    let mut region = region.clone();
    let same_order = f.fields.len() == region.fields.len()
        && f.fields
            .iter()
            .zip(&region.fields)
            .all(|(a, b)| a.heading == b.heading);
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for i in 0..region.fields.len() {
        let field = &mut region.fields[i];
        if field.heading.trim().is_empty() {
            field.heading = format!("Column {}", field.letter);
        }
        let n = seen.entry(field.heading.clone()).or_default();
        *n += 1;
        if *n > 1 {
            field.heading = format!("{} ({n})", field.heading);
        }
        if same_order {
            f.fields[i].heading = field.heading.clone();
        }
    }
    if let Some(w) = f.sql.as_mut().filter(|_| same_order) {
        // The SELECT names a doubled heading twice; which is which is only sure when all are there.
        let mut n: BTreeMap<String, usize> = BTreeMap::new();
        for c in &mut w.columns {
            let k = n.entry(c.0.clone()).or_default();
            *k += 1;
            if *k > 1 {
                c.0 = format!("{} ({k})", c.0);
            }
        }
        for (h, all) in seen.iter().filter(|x| *x.1 > 1) {
            let has = n.get(h).copied().unwrap_or(0);
            let own = |x: &str| x == h || (2..=*all).any(|i| x == format!("{h} ({i})"));
            if has != *all {
                w.columns.retain(|c| !own(&c.0));
            }
        }
        for x in &mut f.fields {
            let h = x.heading.clone();
            if let Source::Rule(e)
            | Source::RuleThenTyped(e)
            | Source::Unsure { best: Some(e), .. } = &mut x.source
            {
                if w.columns.iter().any(|c| c.0 == h) {
                    written::renamed(e, &h);
                } else {
                    x.source = Source::Unsure {
                        best: None,
                        why: "Two columns have this heading, and the SELECT does not say which one it fills.".into(),
                    };
                }
            }
        }
    }
    (region, f)
}
fn build(
    engine: &mut dyn Engine,
    region: &Region,
    finding: Finding,
    title: String,
    db: &Database,
    company: &Company,
    doubts: Vec<Doubt>,
) -> Report {
    let days = proof::record_days(region, Some(&finding));
    let known: Vec<_> = days.iter().flatten().copied().collect();
    let exprs = decide::ruled_fields(&region.fields, &finding);
    let mut r = Report {
        id: region.id.clone(),
        title,
        workbook: region.workbook.clone(),
        layout: region.layout.clone(),
        fields: region.fields.clone(),
        habits: proof::habits(region),
        checked: vec![None; region.fields.len()],
        only_in_book: vec![],
        only_in_db: vec![],
        trouble: None,
        key: vec![],
        day_field: proof::day_column(region, Some(&finding)),
        old_days: proof::filled_days(region, &days),
        places: proof::places(region, &days),
        from: known.iter().min().copied(),
        to: known.iter().max().copied(),
        rows: region.rows.len(),
        doubts,
        waits: false,
        doubted: vec![],
        finding,
    };
    let Some(basis) = r.basis() else {
        return r;
    };
    let exprs: Vec<_> = exprs
        .into_iter()
        .filter(|e| written::fits(&basis, &e.1))
        .collect();
    r.key = match &basis {
        Basis::Rule(rule) => proof::row_key(rule, db),
        Basis::Written { sql, .. } => written::key(sql),
    };
    match proof::compare(engine, company, region, &r.finding, &basis, &exprs) {
        Err(e) => {
            r.trouble = Some(e);
            if basis.written().is_some() {
                r.finding.score.rows_found = 0;
            }
        }
        Ok((checked, aligned, made)) => {
            if basis.written().is_some() {
                // Counted here, on this company's own database.
                let s = &mut r.finding.score;
                s.rows = region.rows.len();
                s.rows_found = aligned.pairs.len();
                s.rows_extra = aligned.only_in_db.len();
            }
            for ((i, _), c) in exprs.iter().zip(checked) {
                r.checked[*i] = Some(c);
            }
            let name = |i: usize| {
                let c = region.rows[i].cells.iter().find(|c| !c.at.is_empty());
                Shown {
                    at: c.map(|c| c.at.clone()).unwrap_or_default(),
                    day: days[i],
                    row: proof::row_name(region, i, usize::MAX),
                    ..Shown::default()
                }
            };
            r.doubted = doubt::doubted(&r, region, &days, &exprs, &aligned.only_in_db, &made);
            r.only_in_book = aligned
                .only_in_book
                .iter()
                .rev()
                .take(50)
                .map(|i| name(*i))
                .collect();
            r.only_in_db = aligned
                .only_in_db
                .iter()
                .rev()
                .take(50)
                .map(|m| {
                    let v = made[*m].cells.iter().filter(|v| !v.is_blank()).take(4);
                    v.map(|v| wire::say(v, DateStyle::DayFirst))
                        .collect::<Vec<_>>()
                        .join(" · ")
                })
                .collect();
        }
    }
    r
}
