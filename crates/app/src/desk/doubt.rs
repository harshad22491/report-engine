//! Questions that are left although a report is proven: for a few codes the old workbook goes another way than the
//! database from some day on, and only the company knows which one is right. Until an administrator has said it,
//! the rows concerned are marked and no workbook is made without a clear yes.
use super::decide::{Action, Decision, Decisions, Effective, Use};
use super::proof::{Habit, Verdict};
use super::wire::{say, to_json};
use super::*;
use model::{Expr, Mistake, MistakeKind};
use std::collections::HashSet;

/// As `engine prove --out` writes it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Doubt {
    /// The column in question. None: which rows there are.
    pub heading: Option<String>,
    /// The rows that have one of `values` in this column, from the day `from` on.
    pub by: String,
    pub values: Vec<Value>,
    pub from: Option<NaiveDate>,
    /// The same in the words of `prove`.
    pub text: String,
}
/// One report in the file that `engine prove --out` writes.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Proven {
    #[serde(flatten)]
    pub finding: Finding,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub doubts: Vec<Doubt>,
    /// What holds once a person has said yes to the rows, which `prove` did not accept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting: Option<Box<Finding>>,
}
/// What is known about one list when it is set up.
#[derive(Clone, Debug, Default)]
pub struct Found {
    pub finding: Finding,
    pub doubts: Vec<Doubt>,
    /// Nothing of it is used before a person says yes to the rows.
    pub waits: bool,
}
impl From<Finding> for Found {
    fn from(finding: Finding) -> Self {
        Found {
            finding,
            ..Found::default()
        }
    }
}
impl From<Proven> for Found {
    fn from(p: Proven) -> Self {
        match p.waiting {
            Some(w) if p.finding.sql.is_none() && w.sql.is_some() => Found {
                finding: *w,
                doubts: p.doubts,
                waits: true,
            },
            _ => Found {
                finding: p.finding,
                doubts: p.doubts,
                waits: false,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Says {
    /// The database is right, for these rows too.
    Database,
    /// The workbook is right: a person types these.
    Book,
    /// Nobody knows yet. The workbook is made, with a remark each time.
    Later,
}
/// An administrator's word on one question.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Settled {
    pub doubt: Doubt,
    pub says: Says,
    pub by: String,
    pub at: DateTime<Utc>,
    #[serde(default)]
    pub note: String,
    /// The rule of the column was accepted with it.
    #[serde(default)]
    pub accepted: bool,
}
impl Settled {
    fn json(&self) -> Json {
        json!({"says": self.says, "by": self.by, "at": self.at, "note": self.note})
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Open,
    Later,
    Database,
    Book,
    /// People type the whole column, or choose the rows: nothing of the database is left to doubt.
    Moot,
}

impl Doubt {
    /// What the screens call it. Another question has another name.
    pub fn id(&self) -> String {
        json!([self.heading, self.by, self.from, self.values]).to_string()
    }
    pub fn on(&self, day: NaiveDate) -> bool {
        self.from.is_none_or(|d| day >= d)
    }
    pub fn has(&self, v: &Value, habit: &Habit) -> bool {
        let forms = |v: &Value| [v.clone(), written::fit(v.clone(), habit)];
        let k = forms(v).map(|v| find::cell::key(&v));
        (self.values.iter().flat_map(forms)).any(|x| k.contains(&find::cell::key(&x)))
    }
    /// Does an answer to `old` answer this one? Not when there are more codes in it, or earlier days.
    fn covered_by(&self, old: &Doubt) -> bool {
        let known =
            |v: &Value| (old.values.iter()).any(|o| find::cell::key(o) == find::cell::key(v));
        (&self.heading, &self.by) == (&old.heading, &old.by)
            && self.from >= old.from
            && self.values.iter().all(known)
    }
    /// For anybody who works with the report.
    pub fn say(&self, dates: DateStyle) -> String {
        let name = |v: &Value| match v.is_blank() {
            true => "no value".to_string(),
            false => format!("“{}”", say(v, dates)),
        };
        let names: Vec<String> = self.values.iter().map(name).collect();
        let since = match self.from {
            Some(d) => format!(" since {}", dates.show(d)),
            None => String::new(),
        };
        let what = match &self.heading {
            Some(h) => format!("do not say the same in {h}"),
            None => "do not have the same rows".into(),
        };
        format!(
            "For {} {}, the old workbook and the database {what}{since}.",
            self.by,
            listed(&names, 6)
        )
    }
}
/// `a, b and c`, or the first ones and how many more.
pub fn listed(all: &[String], most: usize) -> String {
    let n = all.len();
    if n > most {
        return format!("{} and {} more", all[..most].join(", "), n - most);
    }
    match all {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}
/// The answers that still answer something, and how many do not.
pub fn kept(old: Vec<Settled>, now: &[Doubt], same_select: bool) -> (Vec<Settled>, Vec<Settled>) {
    let (mut keep, mut gone) = (vec![], vec![]);
    for s in old {
        match now.iter().find(|d| same_select && d.covered_by(&s.doubt)) {
            Some(d) => keep.push(Settled {
                doubt: d.clone(),
                ..s
            }),
            None => gone.push(s),
        }
    }
    (keep, gone)
}
/// The yes to a column that was given with an answer goes with it.
pub fn taken_back(s: &Settled, said: &mut Decisions) -> bool {
    let Some(h) = s.doubt.heading.as_ref().filter(|_| s.accepted) else {
        return false;
    };
    let mine = |d: &Decision| d.action == Action::Accept && d.at == s.at;
    said.get(h).is_some_and(mine) && said.remove(h).is_some()
}
pub fn state(r: &Report, e: &Effective, said: &Decisions, d: &Doubt, all: &[Settled]) -> State {
    let moot = match &d.heading {
        None => said.get("").is_some_and(|x| x.action == Action::Reject),
        Some(h) => match r.fields.iter().position(|f| &f.heading == h) {
            None => true,
            Some(i) => !matches!(
                e.columns[i],
                Use::Db(_) | Use::DbThenTyped(_) | Use::Waiting
            ),
        },
    };
    if moot {
        return State::Moot;
    }
    match all.iter().find(|s| &s.doubt == d).map(|s| s.says) {
        None => State::Open,
        Some(Says::Later) => State::Later,
        Some(Says::Database) => State::Database,
        Some(Says::Book) => State::Book,
    }
}
/// Which mistakes of the old files hang on a question: the place of each, and of its question.
pub(super) fn doubted(
    r: &Report,
    region: &Region,
    days: &[Option<NaiveDate>],
    exprs: &[(usize, Expr)],
    extra: &[usize],
    made: &[Made],
) -> Vec<(usize, usize)> {
    let mut out = vec![];
    for (j, d) in r.doubts.iter().enumerate() {
        let by = |f: usize| r.fields[f].heading == d.by;
        let on = |day: Option<NaiveDate>| day.is_none_or(|x| d.on(x));
        let line = |i: usize| {
            on(days[i])
                && (region.rows[i].cells.iter().enumerate())
                    .any(|(f, c)| by(f) && d.has(&c.value, &r.habits[f]))
        };
        let row = |m: &Made| {
            on(m.day)
                && (exprs.iter().zip(&m.cells)).any(|((f, _), v)| by(*f) && d.has(v, &r.habits[*f]))
        };
        let rows = extra.iter().map(|m| &made[*m]);
        let missing: HashSet<(&str, u64)> = rows
            .filter(|m| d.heading.is_none() && row(m))
            .flat_map(|m| exprs.iter().zip(&m.cells))
            .map(|((f, _), v)| (r.fields[*f].heading.as_str(), find::cell::key(v)))
            .collect();
        for (i, m) in r.finding.mistakes.iter().enumerate() {
            let hangs = match (&d.heading, m.kind) {
                (None, MistakeKind::MissingRow) => {
                    missing.contains(&(&m.heading, find::cell::key(&m.expected)))
                }
                (None, MistakeKind::ExtraRow) => at(region, &m.at).is_some_and(line),
                (Some(h), _) => h == &m.heading && at(region, &m.at).is_some_and(line),
                _ => false,
            };
            if hangs {
                out.push((i, j));
            }
        }
    }
    out
}
fn at(region: &Region, place: &str) -> Option<usize> {
    (region.rows.iter()).position(|r| !place.is_empty() && r.cells.iter().any(|c| c.at == place))
}

#[derive(Deserialize)]
struct Settle {
    report: String,
    doubt: String,
    /// Null: take the answer back.
    says: Option<Says>,
    #[serde(default)]
    note: String,
}
impl<S: Store> Desk<S> {
    pub fn settled(&self, id: &str) -> Answer<Vec<Settled>> {
        match self.store.doc(&format!("doubts/{id}"))? {
            None => Ok(vec![]),
            Some(j) => serde_json::from_value(j)
                .map_err(|e| Refusal::Broken(format!("The saved answers cannot be read: {e}"))),
        }
    }
    /// The questions of a report for the screens.
    pub(super) fn questions(&self, r: &Report, e: &Effective) -> Answer<Vec<Json>> {
        let dates = self.company()?.dates;
        let (said, all) = (self.decisions(&r.id)?, self.settled(&r.id)?);
        let one = |d: &Doubt| {
            json!({
                "id": d.id(), "heading": d.heading, "by": d.by, "from": d.from, "say": d.say(dates),
                "text": d.text, "values": d.values.iter().map(to_json).collect::<Vec<_>>(),
                "state": state(r, e, &said, d, &all),
                "answer": all.iter().find(|s| &s.doubt == d).map(Settled::json),
            })
        };
        Ok(r.doubts.iter().map(one).collect())
    }
    /// The mistakes to tell people, and how many are not told: while nobody knows which one is right, or when it
    /// is the workbook, they are none.
    pub(super) fn told<'a>(
        &self,
        r: &'a Report,
        e: &Effective,
    ) -> Answer<(Vec<&'a Mistake>, usize)> {
        let all = &r.finding.mistakes;
        let (said, answers) = (self.decisions(&r.id)?, self.settled(&r.id)?);
        if r.waits && said.get("").is_none_or(|d| d.action != Action::Accept) {
            return Ok((vec![], all.len()));
        }
        let state = |j: &usize| state(r, e, &said, &r.doubts[*j], &answers);
        let told = |i: &usize| {
            let mut on = r.doubted.iter().filter(|x| x.0 == *i);
            on.all(|x| matches!(state(&x.1), State::Database | State::Moot))
        };
        let told: Vec<_> = (0..all.len()).filter(told).map(|i| &all[i]).collect();
        let n = told.len();
        Ok((told, all.len() - n))
    }
    /// Why nothing comes from the database, when it is the rows that wait for a yes.
    pub(super) fn rows_wait(&self, r: &Report) -> Answer<Option<String>> {
        if !r.waits || self.decisions(&r.id)?.contains_key("") {
            return Ok(None);
        }
        let s = &r.finding.score;
        let part = |n: usize, a: &str, b: &str| {
            let is = if n == 1 { "is" } else { "are" };
            (n > 0).then(|| format!("{} of the {a} {is} not in the {b}", text::count(n, "row")))
        };
        let parts = [
            part(s.rows.saturating_sub(s.rows_found), "workbook", "database"),
            part(s.rows_extra, "database", "workbook"),
        ];
        let parts: Vec<String> = parts.into_iter().flatten().collect();
        Ok(Some(match &r.trouble {
            Some(_) => "Which rows belong in this report is not sure yet, and here they could not be set beside the workbook. Nothing is filled from the database until an administrator says yes to them.".into(),
            None if parts.is_empty() => "An administrator must say yes to the rows of this report first. Until then nothing is filled from the database.".into(),
            None => format!(
                "Which rows belong in this report is not sure yet: {}. Nothing is filled from the database until an administrator says yes to them.",
                parts.join(", and ")
            ),
        }))
    }
    pub(super) fn settle(&mut self, who: &Actor, now: Now, a: &Json) -> Answer<Json> {
        admin(who)?;
        let q: Settle = args(a)?;
        let r = self.report(&q.report)?;
        let note: String = q.note.trim().chars().take(500).collect();
        let d = (r.doubts.iter().find(|d| d.id() == q.doubt)).ok_or_else(|| {
            Refusal::Conflict("This question is no longer asked. Load the page again.".into())
        })?;
        let mut said = self.decisions(&r.id)?;
        let mut all = self.settled(&r.id)?;
        let mut before = None;
        if let Some(i) = all.iter().position(|s| &s.doubt == d) {
            let old = all.remove(i);
            taken_back(&old, &mut said);
            before = Some(old.says);
        }
        if q.says.is_none() && before.is_none() {
            return Err(Refusal::Conflict(
                "There is no answer to take back. Load the page again.".into(),
            ));
        }
        if let Some(says) = q.says {
            if says != Says::Later && note.is_empty() {
                return Err(Refusal::wrong("Say who gave this answer, or why."));
            }
            let mut accepted = false;
            if let (Some(h), Says::Database | Says::Book) = (&d.heading, says) {
                match said.get(h) {
                    Some(x) if !x.reads() => {
                        return Err(Refusal::Conflict(format!(
                            "People type all of {h}, so there is nothing to answer here."
                        )))
                    }
                    Some(_) => {}
                    // What holds for the other rows was only kept back for this question.
                    None if r.verdict(r.field(h)?) != Verdict::Proved => {
                        let mut yes = Decision::new(Action::Accept, who, now, &note);
                        yes.accept(&r, h)?;
                        said.insert(h.clone(), yes);
                        accepted = true;
                    }
                    None => {}
                }
            }
            all.push(Settled {
                doubt: d.clone(),
                says,
                by: who.name.clone(),
                at: now.at,
                note: note.clone(),
                accepted,
            });
        }
        let detail = json!({
            "question": d.say(self.company()?.dates), "heading": d.heading,
            "before": before, "after": q.says, "reason": note,
        });
        self.store.write(vec![
            Op::Doc(format!("doubts/{}", r.id), json!(all)),
            Op::Doc(format!("decide/{}", r.id), json!(said)),
            log(who, now, "question", Some(&r.id), None, detail),
        ])?;
        self.proof(&r.id)
    }
}
