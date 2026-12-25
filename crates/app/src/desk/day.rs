//! Daily work: the rows of one date, what people type, locks, late entry, corrections, the workbook.
use super::decide::{Effective, Use};
use super::doubt::{Doubt, Says, State};
use super::store::{MarkKind, RowMark, Saved};
use super::wire::{from_json, say, to_json, typed};
use super::*;
use chrono::Days;
use std::collections::{HashMap, HashSet};

/// The rows of a date as they stood when the workbook was made. Later changes in the database do not
/// move them; an administrator can fetch them again.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Frozen {
    pub rows: Vec<RowNow>,
    pub by: String,
    pub at: DateTime<Utc>,
    #[serde(default)]
    pub times: u32,
    /// When the rows were taken from the database, which can be later than the first workbook.
    #[serde(default)]
    pub taken: Option<DateTime<Utc>>,
}
/// One row as the database gives it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RowNow {
    pub key: String,
    /// One per field of the report; blank where the database has no say.
    pub cells: Vec<Json>,
    /// What the database says in the columns by which a question names its rows.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub codes: BTreeMap<String, Json>,
    /// What it says in columns that a person types on this row, because the old workbook was right.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub apart: BTreeMap<String, Json>,
    /// People add the rows of these codes themselves, so this one is not used.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub aside: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Door {
    /// People can fill what is blank.
    Open,
    /// The same, after the date itself.
    Late,
    Closed,
    /// Its entries stand in the old workbook already; they stay as the staff wrote them.
    Book,
    /// The date has not come yet.
    Future,
}
/// Until when, and whether, blanks of a date can be filled.
pub fn door(day: NaiveDate, today: NaiveDate, late_days: u32) -> (Door, NaiveDate) {
    let until = day
        .checked_add_days(Days::new(late_days as u64))
        .unwrap_or(day);
    let d = if day > today {
        Door::Future
    } else if day == today {
        Door::Open
    } else if today <= until {
        Door::Late
    } else {
        Door::Closed
    };
    (d, until)
}

/// Everything known about one date of one report.
struct Sheet {
    report: Report,
    use_: Effective,
    rows: Vec<Line>,
    frozen: Option<Frozen>,
    door: Door,
    until: NaiveDate,
    /// The rows are read from a copy of the database, this one.
    copy: Option<Copied>,
    /// The workbook is made, and later something of this date changed in the books.
    touched: Option<DateTime<Utc>>,
    trouble: Option<String>,
    asked: Vec<Asked>,
}
/// A question that concerns this date.
struct Asked {
    say: String,
    /// None: which rows there are.
    heading: Option<String>,
    state: State,
    /// The rows it is about, by their place in `rows`.
    lines: Vec<usize>,
}
struct Line {
    key: String,
    by_hand: bool,
    left_out: Option<RowMark>,
    /// Typed values are here but the database no longer makes the row.
    gone: bool,
    /// What the database (or the fixed value) says, per field.
    base: Vec<Value>,
    saved: HashMap<String, Saved>,
    codes: BTreeMap<String, Json>,
    apart: BTreeMap<String, Json>,
    aside: bool,
}
impl Line {
    fn counts(&self) -> bool {
        self.left_out.is_none() && !self.gone && !self.aside
    }
}
/// How rows added by hand are called.
const HAND: &str = "hand-";
impl Sheet {
    /// Fill these rows people added with what the database says about their key. Gives those it says nothing about.
    fn look_up(&mut self, found: &[RowNow], lines: Vec<usize>) -> Vec<usize> {
        let Some(w) = self.use_.basis.as_ref().and_then(Basis::written) else {
            return lines;
        };
        let at: Option<Vec<usize>> = w
            .key
            .iter()
            .map(|k| self.report.fields.iter().position(|f| &f.heading == k))
            .collect();
        let Some(at) = at else { return lines };
        let mut left = vec![];
        for i in lines {
            let line = &self.rows[i];
            let key: Vec<Value> = at.iter().map(|f| self.value(line, *f)).collect();
            let key = written::row_key(&key);
            let of = |r: &RowNow| {
                let cell = |f: &usize| r.cells.get(*f).and_then(|j| from_json(j));
                written::row_key(
                    &at.iter()
                        .map(|f| cell(f).unwrap_or_default())
                        .collect::<Vec<_>>(),
                )
            };
            // As it stood when the workbook was made, unless the key was corrected since.
            let kept = found.iter().find(|r| r.key == line.key && of(r) == key);
            let by_key = || {
                let key = key.clone()?;
                let mut hits = found.iter().filter(|r| r.key == key);
                let one = hits.next()?;
                // Two records with the same key: nobody can say which one is meant.
                let again = format!("{key}#2");
                (hits.next().is_none() && !found.iter().any(|r| r.key == again)).then_some(one)
            };
            let Some(hit) = kept.or_else(by_key).cloned() else {
                left.push(i);
                continue;
            };
            for (f, v) in hit.cells.iter().enumerate() {
                let v = from_json(v).unwrap_or_default();
                if !at.contains(&f) && !v.is_blank() {
                    self.rows[i].base[f] = v;
                }
            }
            (self.rows[i].codes, self.rows[i].apart) = (hit.codes, hit.apart);
        }
        left
    }
    /// The row as the database gives it, with the key people typed where they chose it.
    fn as_given(&self, l: &Line) -> RowNow {
        let keyed = self.use_.by_people();
        let cell = |f: usize| match keyed && self.is_key(f) {
            true => to_json(&self.value(l, f)),
            false => to_json(&l.base[f]),
        };
        RowNow {
            key: l.key.clone(),
            cells: (0..l.base.len()).map(cell).collect(),
            codes: l.codes.clone(),
            apart: l.apart.clone(),
            aside: l.aside,
        }
    }
    /// People type what tells a row apart; the rest of the columns follow.
    fn is_key(&self, f: usize) -> bool {
        let w = self.use_.basis.as_ref().and_then(Basis::written);
        w.is_some_and(|w| w.key.contains(&self.report.fields[f].heading))
    }
    fn takes_typing(&self, line: &Line, f: usize) -> bool {
        let u = &self.use_.columns[f];
        if self.places(f) && self.use_.columns[f].expr().is_none() {
            return true;
        }
        if self.report.fields[f].derived {
            // On a row added by hand nobody but the person knows the name in a derived column.
            return line.by_hand && Some(f) != self.report.day_field;
        }
        // The old workbook has it already, once for the whole line.
        if matches!(u, Use::Typed) && !line.base[f].is_blank() {
            return false;
        }
        // Looked up for a row somebody added: typed only while the database has no answer.
        let looked_up = self.use_.by_people() && !line.base[f].is_blank() && !self.is_key(f);
        let apart = line.apart.contains_key(&self.report.fields[f].heading);
        apart || u.takes_typing() || (line.by_hand && matches!(u, Use::Db(_)) && !looked_up)
    }
    /// What stands in the cell now.
    fn value(&self, line: &Line, f: usize) -> Value {
        match line.saved.get(&self.report.fields[f].heading) {
            Some(s) => s.value.clone(),
            None => line.base[f].clone(),
        }
    }
    /// Without this name the workbook has no place for the row.
    fn places(&self, f: usize) -> bool {
        Some(f) != self.report.day_field && self.report.places.get(f) == Some(&true)
    }
    /// Is a blank here something staff would notice? Yes when the column was nearly always filled.
    fn wanted(&self, f: usize) -> bool {
        if self.use_.by_people() && self.is_key(f) {
            return true;
        }
        self.report.habits[f].filled >= 0.95
    }
    fn missing(&self) -> usize {
        self.rows
            .iter()
            .filter(|l| l.counts())
            .map(|l| {
                (0..self.report.fields.len())
                    .filter(|f| {
                        self.takes_typing(l, *f) && self.wanted(*f) && self.value(l, *f).is_blank()
                    })
                    .count()
            })
            .sum()
    }
}

#[derive(Deserialize)]
struct SaveArgs {
    report: String,
    day: NaiveDate,
    #[serde(default)]
    values: Vec<Typing>,
    /// Needed from an administrator once the date is closed.
    #[serde(default)]
    reason: String,
}
#[derive(Deserialize)]
struct Typing {
    row: String,
    heading: String,
    /// As typed.
    text: String,
}
#[derive(Deserialize)]
struct RowArgs {
    report: String,
    day: NaiveDate,
    #[serde(default)]
    row: String,
    #[serde(default)]
    reason: String,
    /// For `leave_out`: put the row back.
    #[serde(default)]
    back: bool,
    /// For `generate`: go on although typed values are missing.
    #[serde(default)]
    anyway: bool,
    /// And although a question about some rows is open: the person has looked at them.
    #[serde(default)]
    looked: bool,
}

impl<S: Store> Desk<S> {
    /// Ask the rules for one date.
    fn fetch(
        &self,
        engine: &mut dyn Engine,
        r: &Report,
        e: &Effective,
        day: NaiveDate,
    ) -> Answer<Vec<RowNow>> {
        let Some(basis) = &e.basis else {
            return Ok(vec![]);
        };
        let mut exprs = r.key.clone();
        let mut at = vec![None; r.fields.len()];
        for (f, u) in e.columns.iter().enumerate() {
            if let Some(x) = u.expr() {
                at[f] = Some(exprs.len());
                exprs.push(x.clone());
            }
        }
        // The codes a question is about are asked for even where the column itself is not used.
        let mut codes: Vec<(String, usize)> = vec![];
        for d in &r.doubts {
            let there = basis
                .written()
                .is_some_and(|w| w.columns.iter().any(|c| c.0 == d.by));
            if there && !codes.iter().any(|c| c.0 == d.by) {
                codes.push((d.by.clone(), exprs.len()));
                exprs.push(Expr::Col {
                    alias: WrittenSql::ALIAS.into(),
                    column: d.by.clone(),
                });
            }
        }
        let answers = self.settled(&r.id)?;
        let theirs: Vec<&Doubt> = (answers.iter())
            .filter(|s| s.says == Says::Book && s.doubt.on(day))
            .map(|s| &s.doubt)
            .collect();
        let mut typed: HashMap<(String, String), Value> = HashMap::new();
        if !theirs.is_empty() {
            for s in self.store.saved(&r.id, day)? {
                typed.insert((s.row, s.heading), s.value);
            }
        }
        let mut when = self.company()?.when(vec![day]);
        when.known = r.old_days.last().copied().or(r.to);
        let mut made = written::rows(engine, basis, &exprs, &when).map_err(Refusal::Broken)?;
        if let Some(sql) = basis.written() {
            written::in_order(&mut made, sql, &r.habits, &at, r.key.len());
        }
        let by_people = basis.by_people();
        let mut seen: HashMap<String, usize> = HashMap::new();
        Ok(made
            .into_iter()
            .map(|m| {
                let key = &m.cells[..r.key.len()];
                let mut key = match by_people {
                    true => written::row_key(key).unwrap_or_default(),
                    false => json!(key.iter().map(to_json).collect::<Vec<_>>()).to_string(),
                };
                let n = seen.entry(key.clone()).or_default();
                *n += 1;
                if *n > 1 {
                    key += &format!("#{n}");
                }
                let codes = codes
                    .iter()
                    .map(|(h, i)| (h.clone(), to_json(&m.cells[*i])));
                let mut row = RowNow {
                    key,
                    codes: codes.collect(),
                    apart: BTreeMap::new(),
                    aside: false,
                    cells: at
                        .iter()
                        .enumerate()
                        .map(|(f, a)| match a {
                            Some(i) if basis.written().is_some() => {
                                to_json(&written::fit(m.cells[*i].clone(), &r.habits[f]))
                            }
                            Some(i) => to_json(&m.cells[*i]),
                            None => Json::Null,
                        })
                        .collect(),
                };
                for d in &theirs {
                    let by = |f: usize| {
                        let saved = typed.get(&(row.key.clone(), d.by.clone()));
                        [
                            row.codes.get(&d.by).and_then(from_json),
                            saved.cloned(),
                            from_json(&row.cells[f]).filter(|v| !v.is_blank()),
                        ]
                    };
                    let mine = (r.fields.iter().position(|x| x.heading == d.by))
                        .is_some_and(|f| by(f).iter().flatten().any(|v| d.has(v, &r.habits[f])));
                    if !mine {
                        continue;
                    }
                    match &d.heading {
                        None => row.aside = !by_people,
                        Some(h) => {
                            let f = r.fields.iter().position(|x| &x.heading == h);
                            if let Some(f) = f.filter(|f| e.columns[*f].expr().is_some()) {
                                let was = std::mem::take(&mut row.cells[f]);
                                row.apart.insert(h.clone(), was);
                            }
                        }
                    }
                }
                row
            })
            .collect())
    }

    fn sheet(
        &self,
        engine: &mut dyn Engine,
        now: Now,
        id: &str,
        day: Option<NaiveDate>,
    ) -> Answer<(NaiveDate, Sheet)> {
        let report = self.report(id)?;
        let day = day.unwrap_or(now.today);
        let use_ = self.effective(&report)?;
        let frozen: Option<Frozen> = self
            .store
            .doc(&frozen_name(id, day))?
            .and_then(|j| serde_json::from_value(j).ok());
        let from_db = match &frozen {
            Some(f) => f.rows.clone(),
            None if day > now.today => vec![],
            None => self.fetch(engine, &report, &use_, day)?,
        };
        let written = use_.basis.as_ref().and_then(Basis::written);
        let copy = match written.filter(|_| frozen.is_none() && day <= now.today) {
            Some(w) => engine.copied(w),
            None => None,
        };
        let taken = frozen.as_ref().map(|f| f.taken.unwrap_or(f.at));
        let touched = taken.and_then(|t| engine.touched(day).filter(|at| *at > t));
        let trouble = copy.and_then(|_| engine.trouble());
        // Where people choose the rows, what the database gave is only looked up below.
        let (from_db, to_look_up) = match use_.by_people() {
            true => (vec![], from_db),
            false => (from_db, vec![]),
        };
        let n = report.fields.len();
        let mut saved: HashMap<String, HashMap<String, Saved>> = HashMap::new();
        for s in self.store.saved(id, day)? {
            saved
                .entry(s.row.clone())
                .or_default()
                .insert(s.heading.clone(), s);
        }
        let mut marks: HashMap<String, RowMark> = HashMap::new();
        for m in self.store.marks(id, day)? {
            marks.insert(m.row.clone(), m);
        }
        let mut rows: Vec<Line> = from_db
            .into_iter()
            .map(|r| {
                let mut base: Vec<Value> = r
                    .cells
                    .iter()
                    .map(|j| from_json(j).unwrap_or_default())
                    .collect();
                base.resize(n, Value::Null);
                Line {
                    saved: saved.remove(&r.key).unwrap_or_default(),
                    left_out: marks.remove(&r.key),
                    key: r.key,
                    by_hand: false,
                    gone: false,
                    base,
                    codes: r.codes,
                    apart: r.apart,
                    aside: r.aside,
                }
            })
            .collect();
        let mut rest: Vec<RowMark> = marks.into_values().collect();
        rest.sort_by_key(|m| (m.at, m.row.clone()));
        for m in rest.into_iter().filter(|m| m.kind == MarkKind::Added) {
            rows.push(Line {
                saved: saved.remove(&m.row).unwrap_or_default(),
                key: m.row,
                by_hand: true,
                left_out: None,
                gone: false,
                base: vec![Value::Null; n],
                codes: BTreeMap::new(),
                apart: BTreeMap::new(),
                aside: false,
            });
        }
        let mut lost: Vec<_> = saved.into_iter().collect();
        lost.sort_by(|a, b| a.0.cmp(&b.0));
        for (key, values) in lost {
            rows.push(Line {
                key,
                by_hand: false,
                left_out: None,
                gone: true,
                base: vec![Value::Null; n],
                saved: values,
                codes: BTreeMap::new(),
                apart: BTreeMap::new(),
                aside: false,
            });
        }
        let mut sheet = Sheet {
            door: Door::Closed,
            until: day,
            report,
            use_,
            rows,
            frozen,
            copy,
            touched,
            trouble,
            asked: vec![],
        };
        (sheet.door, sheet.until) = door(day, now.today, self.company()?.late_days);
        if sheet.report.old_days.contains(&day) {
            sheet.door = Door::Book;
        }
        fixed_columns(&mut sheet, day);
        if let Layout::Cross { measures } = &sheet.report.layout.clone() {
            let region = engine.region(id).map_err(Refusal::Broken)?;
            known_lines(&mut sheet, &region, measures);
        }
        if sheet.use_.by_people() {
            let all = (0..sheet.rows.len()).collect();
            let left = sheet.look_up(&to_look_up, all);
            // A row added, or a key corrected, after the workbook was made.
            if sheet.frozen.is_some() && !left.is_empty() {
                let live = self.fetch(engine, &sheet.report, &sheet.use_, day)?;
                sheet.look_up(&live, left);
            }
        }
        sheet.asked = self.asked(&sheet, day)?;
        Ok((day, sheet))
    }
    /// The questions that concern this date, with their rows. A question about which rows there are concerns every
    /// date: a row that is missing cannot be marked.
    fn asked(&self, s: &Sheet, day: NaiveDate) -> Answer<Vec<Asked>> {
        let r = &s.report;
        let closed = matches!(s.door, Door::Book | Door::Future) || s.use_.basis.is_none();
        if closed || r.doubts.is_empty() {
            return Ok(vec![]);
        }
        let dates = self.company()?.dates;
        let (said, answers) = (self.decisions(&r.id)?, self.settled(&r.id)?);
        let mut out = vec![];
        for d in r.doubts.iter().filter(|d| d.on(day)) {
            let state = doubt::state(r, &s.use_, &said, d, &answers);
            if matches!(state, State::Moot | State::Database) {
                continue;
            }
            let Some(by) = r.fields.iter().position(|f| f.heading == d.by) else {
                continue;
            };
            let mine = |l: &Line| {
                let now = Some(s.value(l, by)).filter(|v| !v.is_blank());
                let db = l.codes.get(&d.by).and_then(from_json);
                now.iter().chain(&db).any(|v| d.has(v, &r.habits[by]))
            };
            // What a person writes on a row of their own is not the database's word.
            let theirs = |l: &Line| l.by_hand && !s.use_.by_people();
            let about = |l: &Line| match (&d.heading, state) {
                (None, State::Book) => l.aside,
                (None, _) => l.counts() && mine(l),
                (Some(h), State::Book) => l.counts() && l.apart.contains_key(h),
                (Some(_), _) => l.counts() && !theirs(l) && mine(l),
            };
            let lines: Vec<usize> = (0..s.rows.len()).filter(|i| about(&s.rows[*i])).collect();
            if lines.is_empty() && (d.heading.is_some() || state == State::Book) {
                continue;
            }
            // The rows people were to add for it are there.
            let added = |l: &Line| l.by_hand && l.counts() && mine(l);
            let done = state == State::Book && d.heading.is_none() && s.rows.iter().any(added);
            out.push(Asked {
                say: d.say(dates),
                heading: d.heading.clone(),
                state,
                lines: if done { vec![] } else { lines },
            });
        }
        Ok(out)
    }

    pub(super) fn day(
        &self,
        engine: &mut dyn Engine,
        who: &Actor,
        now: Now,
        id: &str,
        day: Option<NaiveDate>,
    ) -> Answer<Json> {
        let (day, s) = self.sheet(engine, now, id, day)?;
        Ok(self.day_json(who, day, &s))
    }
    fn day_json(&self, who: &Actor, day: NaiveDate, s: &Sheet) -> Json {
        let r = &s.report;
        let may_type = match s.door {
            Door::Open | Door::Late => true,
            Door::Closed => who.admin,
            Door::Future | Door::Book => false,
        };
        let columns: Vec<_> = r
            .fields
            .iter()
            .enumerate()
            .map(|(i, f)| {
                json!({
                    "heading": f.heading, "use": s.use_.columns[i].word(), "derived": f.derived,
                    "kind": r.habits[i].kind, "percent": f.percent, "decimals": f.decimals,
                    "wanted": s.wanted(i), "usual": r.habits[i].usual, "date": r.day_field == Some(i),
                })
            })
            .collect();
        let rows: Vec<_> = s
            .rows
            .iter()
            .map(|l| {
                let cells: Vec<_> = (0..r.fields.len())
                    .map(|f| {
                        let mut j = json!({ "v": to_json(&s.value(l, f)) });
                        if let Some(x) = l.saved.get(&r.fields[f].heading) {
                            j["by"] = json!(x.by);
                            j["at"] = json!(x.at);
                            if !l.base[f].is_blank() {
                                j["db"] = to_json(&l.base[f]);
                            }
                        } else if let (true, Some(db)) =
                            (l.counts(), l.apart.get(&r.fields[f].heading))
                        {
                            j["db"] = db.clone();
                            if may_type {
                                j["open"] = json!(true);
                            }
                        } else if may_type && l.counts() && s.takes_typing(l, f) {
                            j["open"] = json!(true);
                        }
                        j
                    })
                    .collect();
                json!({
                    "key": l.key, "by_hand": l.by_hand, "gone": l.gone, "aside": l.aside,
                    "left_out": l.left_out.as_ref().map(|m| json!({"by": m.by, "at": m.at})),
                    "cells": cells,
                })
            })
            .collect();
        json!({
            "report": r.id, "title": r.title, "day": day, "door": s.door, "until": s.until,
            "may_type": may_type, "may_correct": who.admin && !matches!(s.door, Door::Future | Door::Book),
            "needs_reason": s.door == Door::Closed,
            "columns": columns, "rows": rows, "missing": s.missing(),
            "rows_from_db": s.use_.rows_from_db(), "rows_rule": r.basis().is_some(),
            "looked_up_by": s.use_.basis.as_ref().and_then(Basis::written).filter(|w| w.rows_by_people).map(|w| &w.key),
            "generated": s.frozen.as_ref().map(|f| json!({"by": f.by, "at": f.at, "times": f.times})),
            "workbook": r.workbook,
            "copy": s.copy.map(|c| json!({"at": c.at, "whole": c.after(day), "files": c.files, "trouble": s.trouble})),
            "touched": s.touched,
            "asked": s.asked.iter().map(|q| json!({
                "say": q.say, "heading": q.heading, "state": q.state,
                "rows": q.lines.iter().map(|i| &s.rows[*i].key).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        })
    }

    pub(super) fn save(
        &mut self,
        engine: &mut dyn Engine,
        who: &Actor,
        now: Now,
        a: &Json,
    ) -> Answer<Json> {
        let q: SaveArgs = args(a)?;
        let (day, s) = self.sheet(engine, now, &q.report, Some(q.day))?;
        let dates = self.company()?.dates;
        let reason = q.reason.trim();
        match s.door {
            Door::Future => return Err(Refusal::Conflict("This date has not come yet.".into())),
            Door::Book => return Err(in_book()),
            Door::Closed if !who.admin => {
                return Err(Refusal::Conflict(format!(
                "This date closed after {}. An administrator can still add a value, with a reason.",
                dates.show(s.until)
            )))
            }
            Door::Closed if reason.is_empty() => {
                return Err(Refusal::wrong(
                    "This date is closed. Say why the value is added now.",
                ))
            }
            _ => {}
        }
        let mut ops = vec![];
        let mut wrong = vec![];
        for t in &q.values {
            let mut bad = |m: String| {
                wrong.push(json!({"row": t.row, "heading": t.heading, "say": m}));
            };
            let Some(f) = s.report.fields.iter().position(|f| f.heading == t.heading) else {
                bad("There is no such column.".into());
                continue;
            };
            let Some(line) = s.rows.iter().find(|l| l.key == t.row && l.counts()) else {
                bad("This row is no longer in the report.".into());
                continue;
            };
            if line.saved.contains_key(&t.heading) {
                bad("Already saved. An administrator can correct it.".into());
                continue;
            }
            if !s.takes_typing(line, f) {
                bad("This column is not typed.".into());
                continue;
            }
            let v = match typed(
                &t.text,
                s.report.habits[f].kind,
                s.report.fields[f].percent,
                dates,
            ) {
                Ok(v) => v,
                Err(m) => {
                    bad(m);
                    continue;
                }
            };
            // Clearing a value the database gave is a decision; leaving a blank blank is not.
            if v.is_blank() && line.base[f].is_blank() {
                continue;
            }
            if v == line.base[f] {
                continue;
            }
            let kind = match s.door {
                Door::Open => "save",
                Door::Late => "lateEntry",
                _ => "adminEntry",
            };
            ops.push(log(
                who,
                now,
                kind,
                Some(&q.report),
                Some(day),
                json!({"row": name(&s, line, dates), "key": t.row, "heading": t.heading,
                       "before": to_json(&line.base[f]), "after": to_json(&v), "reason": reason}),
            ));
            ops.push(Op::Save(Saved {
                report: q.report.clone(),
                day,
                row: t.row.clone(),
                heading: t.heading.clone(),
                value: v,
                by: who.name.clone(),
                at: now.at,
            }));
        }
        if !wrong.is_empty() {
            let n = wrong.len();
            return Err(Refusal::Wrong {
                say: if n == 1 {
                    "One value needs another look. Nothing was saved yet.".into()
                } else {
                    format!("{n} values need another look. Nothing was saved yet.")
                },
                cells: json!(wrong),
            });
        }
        let saved = ops.len() / 2;
        self.store.write(ops)?;
        let mut j = self.day(engine, who, now, &q.report, Some(day))?;
        j["saved"] = json!(saved);
        Ok(j)
    }

    pub(super) fn correct(
        &mut self,
        engine: &mut dyn Engine,
        who: &Actor,
        now: Now,
        a: &Json,
    ) -> Answer<Json> {
        admin(who)?;
        let q: SaveArgs = args(a)?;
        let reason = q.reason.trim();
        if reason.is_empty() {
            return Err(Refusal::wrong("Say why the value is corrected."));
        }
        let [t] = &q.values[..] else {
            return Err(Refusal::wrong("Correct one value at a time."));
        };
        let dates = self.company()?.dates;
        let (day, s) = self.sheet(engine, now, &q.report, Some(q.day))?;
        let f = s.report.field(&t.heading)?;
        let line = s.rows.iter().find(|l| l.key == t.row);
        let old = line.and_then(|l| l.saved.get(&t.heading));
        let (Some(line), Some(old)) = (line, old) else {
            return Err(Refusal::NotFound(
                "There is no saved value here to correct.".into(),
            ));
        };
        let v = typed(
            &t.text,
            s.report.habits[f].kind,
            s.report.fields[f].percent,
            dates,
        )
        .map_err(|m| Refusal::Wrong {
            cells: json!([{"row": t.row, "heading": t.heading, "say": m}]),
            say: m,
        })?;
        let detail = json!({"row": name(&s, line, dates), "key": t.row, "heading": t.heading,
            "before": to_json(&old.value), "after": to_json(&v), "was_by": old.by, "reason": reason});
        self.store.write(vec![
            Op::Replace(Saved {
                value: v,
                by: who.name.clone(),
                at: now.at,
                ..old.clone()
            }),
            log(who, now, "correction", Some(&q.report), Some(day), detail),
        ])?;
        self.day(engine, who, now, &q.report, Some(day))
    }

    /// A door that also covers whole rows: open dates for everyone, closed ones for administrators with a reason.
    fn may_change_rows(&self, who: &Actor, s: &Sheet, reason: &str) -> Answer<()> {
        match s.door {
            Door::Future => Err(Refusal::Conflict("This date has not come yet.".into())),
            Door::Book => Err(in_book()),
            Door::Closed if !who.admin => Err(Refusal::Conflict(
                "This date is closed. Ask an administrator.".into(),
            )),
            Door::Closed if reason.trim().is_empty() => Err(Refusal::wrong(
                "This date is closed. Say why it is changed now.",
            )),
            _ => Ok(()),
        }
    }
    pub(super) fn add_row(
        &mut self,
        engine: &mut dyn Engine,
        who: &Actor,
        now: Now,
        a: &Json,
    ) -> Answer<Json> {
        let q: RowArgs = args(a)?;
        let (day, s) = self.sheet(engine, now, &q.report, Some(q.day))?;
        self.may_change_rows(who, &s, &q.reason)?;
        let used: HashSet<&str> = s.rows.iter().map(|l| l.key.as_str()).collect();
        let n = (1..)
            .find(|n| !used.contains(format!("{HAND}{n}").as_str()))
            .unwrap_or(1);
        self.store.write(vec![
            Op::Mark(RowMark {
                report: q.report.clone(),
                day,
                row: format!("{HAND}{n}"),
                kind: MarkKind::Added,
                by: who.name.clone(),
                at: now.at,
            }),
            log(
                who,
                now,
                "rowAdded",
                Some(&q.report),
                Some(day),
                json!({"key": format!("{HAND}{n}"), "reason": q.reason.trim()}),
            ),
        ])?;
        self.day(engine, who, now, &q.report, Some(day))
    }
    pub(super) fn leave_out(
        &mut self,
        engine: &mut dyn Engine,
        who: &Actor,
        now: Now,
        a: &Json,
    ) -> Answer<Json> {
        let q: RowArgs = args(a)?;
        let dates = self.company()?.dates;
        let (day, s) = self.sheet(engine, now, &q.report, Some(q.day))?;
        self.may_change_rows(who, &s, &q.reason)?;
        let line = s
            .rows
            .iter()
            .find(|l| l.key == q.row)
            .ok_or_else(|| Refusal::NotFound("This row is no longer in the report.".into()))?;
        if !q.back && q.reason.trim().is_empty() {
            return Err(Refusal::wrong(
                "Say why this row does not belong in the report.",
            ));
        }
        if line.aside {
            return Err(Refusal::Conflict(
                "People add the rows of these codes themselves, so this one is not used. Add a row by hand.".into(),
            ));
        }
        let gone = || Op::Unmark {
            report: q.report.clone(),
            day,
            row: q.row.clone(),
        };
        let (op, kind) = if q.back {
            if line.left_out.is_none() {
                return Err(Refusal::Conflict(
                    "This row is already in the report.".into(),
                ));
            }
            (gone(), "rowPutBack")
        } else if line.by_hand {
            if !line.saved.is_empty() && !who.admin {
                return Err(Refusal::NotAllowed(
                    "This row has saved values. An administrator can remove it.".into(),
                ));
            }
            (gone(), "rowRemoved")
        } else {
            let m = RowMark {
                report: q.report.clone(),
                day,
                row: q.row.clone(),
                kind: MarkKind::LeftOut,
                by: who.name.clone(),
                at: now.at,
            };
            (Op::Mark(m), "rowLeftOut")
        };
        let detail = json!({"row": name(&s, line, dates), "key": q.row, "reason": q.reason.trim()});
        self.store.write(vec![
            op,
            log(who, now, kind, Some(&q.report), Some(day), detail),
        ])?;
        self.day(engine, who, now, &q.report, Some(day))
    }

    /// Fetch the database's part of a generated date again.
    pub(super) fn refresh(
        &mut self,
        engine: &mut dyn Engine,
        who: &Actor,
        now: Now,
        a: &Json,
    ) -> Answer<Json> {
        admin(who)?;
        let q: RowArgs = args(a)?;
        if q.reason.trim().is_empty() {
            return Err(Refusal::wrong(
                "Say why the figures are taken from the database again.",
            ));
        }
        let (day, s) = self.sheet(engine, now, &q.report, Some(q.day))?;
        let Some(old) = s.frozen else {
            return Err(Refusal::Conflict(
                "This date has not been generated yet; it already follows the database.".into(),
            ));
        };
        // The figures of now, not those of the last copy.
        engine.renew().map_err(Refusal::Conflict)?;
        let mut rows = self.fetch(engine, &s.report, &s.use_, day)?;
        if s.use_.by_people() {
            let mut now = self.sheet(engine, now, &q.report, Some(day))?.1;
            for l in &mut now.rows {
                l.base = vec![Value::Null; s.report.fields.len()];
            }
            fixed_columns(&mut now, day);
            let all = (0..now.rows.len()).collect();
            now.look_up(&rows, all);
            rows = now.rows.iter().map(|l| now.as_given(l)).collect();
        }
        let before: HashMap<&str, &RowNow> = old.rows.iter().map(|r| (r.key.as_str(), r)).collect();
        let changed = rows
            .iter()
            .filter(|r| {
                before
                    .get(r.key.as_str())
                    .is_none_or(|b| b.cells != r.cells || b.aside != r.aside)
            })
            .count();
        let detail = json!({"rows_before": old.rows.len(), "rows_after": rows.len(),
            "rows_changed": changed, "reason": q.reason.trim()});
        let new = Frozen {
            rows,
            by: old.by,
            at: old.at,
            times: old.times,
            taken: Some(now.at),
        };
        self.store.write(vec![
            Op::Doc(frozen_name(&q.report, day), json!(new)),
            log(who, now, "refresh", Some(&q.report), Some(day), detail),
        ])?;
        self.day(engine, who, now, &q.report, Some(day))
    }

    /// The company's own workbook with every generated date up to and including this one.
    pub(super) fn generate(
        &mut self,
        engine: &mut dyn Engine,
        who: &Actor,
        now: Now,
        a: &Json,
    ) -> Answer<Filled> {
        let q: RowArgs = args(a)?;
        let (day, s) = self.sheet(engine, now, &q.report, Some(q.day))?;
        if s.door == Door::Future {
            return Err(Refusal::Conflict("This date has not come yet.".into()));
        }
        if s.door == Door::Book {
            return Err(in_book());
        }
        if !s.rows.iter().any(Line::counts) {
            return Err(Refusal::Conflict("There are no rows on this date.".into()));
        }
        // Exports are often made when the day's work is done; those get a remark below.
        let short = |c: &Copied| !c.after(day) && (c.day < day || !c.files && day < now.today);
        if let Some(c) = s.copy.filter(short) {
            let on = wire::say(&Value::Date(c.day), self.company()?.dates);
            if c.files {
                return Err(Refusal::Conflict(format!(
                    "The exports in the folder were last written on {on}, before this date. Export again into the same folder first."
                )));
            }
            return Err(Refusal::Conflict(format!(
                "The copy of the database was made on {on}, before this date was over, so rows can be missing. Press “Read it again” first."
            )));
        }
        let homeless = (0..s.report.fields.len()).find(|f| {
            let blank = |l: &Line| l.counts() && s.value(l, *f).is_blank();
            s.places(*f) && s.rows.iter().any(blank)
        });
        if let Some(f) = homeless {
            return Err(Refusal::Conflict(format!(
                "Fill in “{}” on every row first. It says where in the workbook the row belongs.",
                s.report.fields[f].heading
            )));
        }
        let missing = s.missing();
        if missing > 0 && !q.anyway {
            return Err(Refusal::Missing {
                say: if missing == 1 {
                    "One value that is usually filled is still blank.".into()
                } else {
                    format!("{missing} values that are usually filled are still blank.")
                },
                count: missing,
            });
        }
        let dates = self.company()?.dates;
        // What a person must have looked at, and what is only repeated on the workbook.
        let open: Vec<&Asked> = (s.asked.iter())
            .filter(|q| match q.state {
                State::Book => q.heading.is_none() && !q.lines.is_empty(),
                _ => true,
            })
            .collect();
        let names = |q: &Asked| -> Vec<String> {
            q.lines
                .iter()
                .map(|i| name(&s, &s.rows[*i], dates))
                .collect()
        };
        let must: Vec<Json> = open
            .iter()
            .filter(|q| q.state != State::Later)
            .map(|q| json!({"say": q.say, "do": to_do(q), "rows": names(q)}))
            .collect();
        if !must.is_empty() && !q.looked {
            return Err(Refusal::Asked {
                say: match must.len() {
                    1 => "One question about this date is still open.".into(),
                    n => format!("{n} questions about this date are still open."),
                },
                questions: must,
            });
        }
        let mut days = vec![];
        for name in self.store.docs(&frozen_name(&q.report, None))? {
            let d: Option<NaiveDate> = name.rsplit('/').next().and_then(|d| d.parse().ok());
            if let Some(d) = d.filter(|d| *d < day && !s.report.old_days.contains(d)) {
                let (_, other) = self.sheet(engine, now, &q.report, Some(d))?;
                days.push(fill_day(&other, d));
            }
        }
        days.push(fill_day(&s, day));
        days.sort_by_key(|d| d.day);
        let region = engine.region(&q.report).map_err(Refusal::Broken)?;
        number_on(&s.report, &s.use_, &region, &mut days);
        let mut out = match engine.fill(&q.report, &days) {
            Ok(f) => f,
            Err(NoFile::Broken(s)) => return Err(Refusal::Broken(s)),
            Err(NoFile::Stopped(f)) => return Err(self.stopped(who, now, &q.report, day, &f)?),
        };
        match s.copy.filter(|c| !c.after(day)) {
            Some(c) if c.files && day < now.today => out.notes.push(
                "The exports in the folder were written on this date itself: what was entered after that is not in the workbook."
                    .into(),
            ),
            Some(_) => out.notes.push(
                "This date is not over yet: what is entered later today is not in the workbook."
                    .into(),
            ),
            None => {}
        }
        let mut asked = vec![];
        for q in &open {
            let rows = match q.lines.len() {
                0 => String::new(),
                _ => format!(" It is about {}.", doubt::listed(&names(q), SHOWN)),
            };
            out.notes.push(match q.state {
                State::Book => format!(
                    "{} People add these rows by hand, and none was added.{rows}",
                    q.say
                ),
                _ => format!("Still open: {}{rows}", q.say),
            });
            asked.push(json!({"question": q.say, "state": q.state, "rows": names(q)}));
        }
        let taken = s.frozen.as_ref().map(|f| f.taken.unwrap_or(f.at));
        let kept = Frozen {
            taken: taken.or(s.copy.map(|c| c.at)).or(Some(now.at)),
            times: s.frozen.as_ref().map_or(0, |f| f.times) + 1,
            by: who.name.clone(),
            at: now.at,
            rows: match s.frozen {
                Some(f) => f.rows,
                None => {
                    let looked_up = s.use_.by_people();
                    let own = |l: &&Line| !l.gone && (looked_up || !l.by_hand);
                    s.rows.iter().filter(own).map(|l| s.as_given(l)).collect()
                }
            },
        };
        let detail = json!({"rows": s.rows.iter().filter(|l| l.counts()).count(),
            "missing": missing, "file": out.name, "days": days.len(), "not_compared": out.unsure,
            "questions": asked});
        self.store.write(vec![
            Op::Doc(frozen_name(&q.report, day), json!(kept)),
            log(who, now, "generate", Some(&q.report), Some(day), detail),
        ])?;
        let lost = s.rows.iter().filter(|l| l.gone).count();
        if lost > 0 {
            out.notes.push(format!(
                "{lost} row(s) with typed values are no longer in the database and were left out."
            ));
        }
        Ok(out)
    }
}

/// As many as fit on a screen.
const SHOWN: usize = 8;
impl<S: Store> Desk<S> {
    /// The finished file was wrong: keep a record of the run without anybody's values, and say what a person can act on.
    fn stopped(
        &mut self,
        who: &Actor,
        now: Now,
        report: &str,
        day: NaiveDate,
        faults: &[check::Fault],
    ) -> Answer<Refusal> {
        let at: Vec<Json> = faults
            .iter()
            .take(20)
            .map(|f| json!({"kind": f.kind.name(), "sheet": f.sheet, "cell": f.cell}))
            .collect();
        let detail = json!({"faults": faults.len(), "at": at});
        self.store.write(vec![log(
            who,
            now,
            "generateStopped",
            Some(report),
            Some(day),
            detail,
        )])?;
        // One wrong total row is one thing to look at, however many columns it adds up.
        let row = |f: &check::Fault| f.cell.trim_start_matches(char::is_alphabetic).to_string();
        let mut groups: Vec<(&check::Fault, Vec<&str>)> = vec![];
        for f in faults {
            let same = groups.iter_mut().find(|(g, _)| {
                f.kind == check::Kind::Total
                    && (g.kind, &g.sheet, row(g)) == (f.kind, &f.sheet, row(f))
                    && !f.cell.is_empty()
            });
            match same {
                Some(g) => g.1.push(&f.cell),
                None => groups.push((f, vec![])),
            }
        }
        let mut say: Vec<String> = groups
            .iter()
            .take(SHOWN)
            .map(|(f, more)| match more.len() {
                0 => f.to_string(),
                1..=3 => format!("{f} The same in {}.", more.join(", ")),
                n => format!("{f} The same in {n} more cells of this row."),
            })
            .collect();
        if groups.len() > SHOWN {
            say.push(format!("… and {} more like these.", groups.len() - SHOWN));
        }
        Ok(Refusal::Stopped {
            say: "No workbook was made. The finished file was read back before it was given to you, and it was not right. Your old workbook and everything you typed are as they were.".into(),
            faults: say,
        })
    }
}
/// What the person should look at before the yes.
fn to_do(q: &Asked) -> &'static str {
    match (&q.heading, q.state, q.lines.is_empty()) {
        (_, State::Book, _) => "People add these rows by hand, and none is there yet.",
        (None, _, true) => {
            "No such row comes from the database on this date. Is one missing? Then add it by hand."
        }
        (None, ..) => "Look whether these rows belong in the report, and whether one is missing.",
        _ => "Look at the marked rows.",
    }
}
fn in_book() -> Refusal {
    Refusal::Conflict(
        "This date already stands in the old workbook. Its entries stay as they are.".into(),
    )
}
fn frozen_name(report: &str, day: impl Into<Option<NaiveDate>>) -> String {
    match day.into() {
        Some(d) => format!("frozen/{report}/{d}"),
        None => format!("frozen/{report}/"),
    }
}
/// The part of a list within which a running number counts on.
/// `None`: the number goes on through the whole list, so it is known only when the workbook is filled.
fn number_group(
    r: &Report,
    restart: &Option<String>,
    day: NaiveDate,
    at: impl Fn(usize) -> Value,
) -> String {
    match restart {
        None => String::new(),
        Some(h) => match r.fields.iter().position(|x| &x.heading == h) {
            Some(f) if Some(f) == r.day_field => day.to_string(),
            Some(f) => text::value(&at(f)),
            None => day.format("%Y-%m").to_string(),
        },
    }
}
/// Dates, fixed words and the numbers that start again every day.
fn fixed_columns(s: &mut Sheet, day: NaiveDate) {
    let mut k = 0;
    for i in 0..s.rows.len() {
        k += s.rows[i].counts() as i64;
        for f in 0..s.report.fields.len() {
            if s.report.day_field == Some(f) && s.rows[i].base[f].is_blank() {
                s.rows[i].base[f] = Value::Date(day);
            }
            let daily = |h: &String| {
                let at = s.report.fields.iter().position(|x| &x.heading == h);
                at.is_some() && at == s.report.day_field
            };
            match &s.use_.columns[f] {
                Use::Constant(v) => s.rows[i].base[f] = v.clone(),
                Use::Running(Some(h)) if s.rows[i].counts() && daily(h) => {
                    s.rows[i].base[f] = Value::Int(k)
                }
                _ => {}
            }
        }
    }
}
/// Where the days stand side by side a line has its number and names once, for all days. What people typed there
/// before is not asked again.
fn known_lines(s: &mut Sheet, region: &Region, measures: &[String]) {
    let Some(sql) = s.use_.basis.as_ref().and_then(Basis::written) else {
        return;
    };
    let r = &s.report;
    let is_day = |f: &usize| Some(*f) == r.day_field;
    let at = |h: &String| r.fields.iter().position(|x| &x.heading == h);
    let key: Vec<usize> = (sql.key.iter().filter_map(at))
        .filter(|f| !is_day(f))
        .collect();
    let ask: Vec<usize> = (0..r.fields.len())
        .filter(|f| !is_day(f) && matches!(s.use_.columns[*f], Use::Typed))
        .filter(|f| !measures.contains(&r.fields[*f].heading))
        .collect();
    let mut known: HashMap<(String, usize), Value> = HashMap::new();
    // Of the newest sheet: a line that is not on it any more has lost its number.
    let day = |x: &&Record| r.day_field.and_then(|d| x.cells[d].value.as_date());
    let sheet = |x: &Record| {
        let at = x.cells.iter().find(|c| !c.at.is_empty())?;
        Some(at.at.rsplit_once('!')?.0.to_string())
    };
    let newest = region.rows.iter().max_by_key(day).and_then(sheet);
    for x in region.rows.iter().filter(|x| sheet(x) == newest) {
        let v = |f: &usize| written::fit(x.cells[*f].value.clone(), &r.habits[*f]);
        let Some(k) = written::row_key(&key.iter().map(v).collect::<Vec<_>>()) else {
            continue;
        };
        for f in ask.iter().filter(|f| !x.cells[**f].value.is_blank()) {
            known.insert((k.clone(), *f), x.cells[*f].value.clone());
        }
    }
    for l in &mut s.rows {
        let v: Vec<Value> = key.iter().map(|f| l.base[*f].clone()).collect();
        let Some(k) = written::row_key(&v) else {
            continue;
        };
        for f in &ask {
            if let Some(v) = known.get(&(k.clone(), *f)) {
                l.base[*f] = v.clone();
            }
        }
    }
}
/// Numbers the new rows on from the last row of the workbook.
fn number_on(r: &Report, use_: &Effective, region: &Region, days: &mut [FillDay]) {
    for f in 0..r.fields.len() {
        let Use::Running(restart) = &use_.columns[f] else {
            continue;
        };
        let last = region.rows.iter().rev().find_map(|x| {
            let n = x.cells.get(f)?.value.as_f64()?;
            let day = r.day_field.and_then(|d| x.cells.get(d)?.value.as_date());
            let group = number_group(r, restart, day.or(r.to).unwrap_or_default(), |i| {
                x.cells[i].value.clone()
            });
            Some((group, n as i64))
        });
        let mut at = last.unwrap_or_default();
        for d in days.iter_mut() {
            for row in &mut d.rows {
                let group = number_group(r, restart, d.day, |i| row[i].clone().unwrap_or_default());
                at = if group == at.0 {
                    (group, at.1 + 1)
                } else {
                    (group, 1)
                };
                row[f] = Some(Value::Int(at.1));
            }
        }
    }
}
fn fill_day(s: &Sheet, day: NaiveDate) -> FillDay {
    let rows = s.rows.iter().filter(|l| l.counts());
    FillDay {
        day,
        rows: rows
            .map(|l| {
                (0..s.report.fields.len())
                    .map(|f| match s.use_.columns[f] {
                        Use::Formula => None,
                        _ => Some(s.value(l, f)).filter(|v| !v.is_blank()),
                    })
                    .collect()
            })
            .collect(),
    }
}
/// A row in words, for the history.
fn name(s: &Sheet, line: &Line, dates: DateStyle) -> String {
    let mut parts = vec![];
    for f in 0..s.report.fields.len() {
        let v = s.value(line, f);
        let code = matches!(v, Value::Text(_) | Value::Int(_));
        let steady = !matches!(s.use_.columns[f], Use::Running(_) | Use::Constant(_));
        if code && steady && !v.is_blank() {
            parts.push(say(&v, dates));
        }
        if parts.len() == 2 {
            break;
        }
    }
    parts.join(" · ")
}
