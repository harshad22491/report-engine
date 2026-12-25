//! What people decided about the rules, and what the daily work therefore uses.
use super::proof::{self, Checked, Verdict};
use super::*;

pub type Decisions = BTreeMap<String, Decision>;
/// One person's word on one column (or on the rows: heading “”).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Decision {
    pub action: Action,
    /// What the column uses from now on. None: people type it.
    pub source: Option<Source>,
    /// Lookups the rule needs, kept with it so that a later search cannot take them away.
    #[serde(default)]
    pub lookups: Vec<Join>,
    /// For the rows: the rule as decided.
    #[serde(default)]
    pub rows: Option<RowRule>,
    /// How a corrected rule compares with the old files.
    #[serde(default)]
    pub checked: Option<Checked>,
    pub by: String,
    pub at: DateTime<Utc>,
    #[serde(default)]
    pub note: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Accept,
    /// Do not use it: people type the column.
    Reject,
    Correct,
    /// Take the decision back.
    Undo,
}
impl Decision {
    pub fn new(action: Action, who: &Actor, now: Now, note: &str) -> Self {
        Decision {
            action,
            source: None,
            lookups: vec![],
            rows: None,
            checked: None,
            by: who.name.clone(),
            at: now.at,
            note: note.trim().chars().take(500).collect(),
        }
    }
    /// Use the rule that was found for this column.
    pub fn accept(&mut self, r: &Report, heading: &str) -> Answer<()> {
        let ff = r.finding.fields.iter().find(|x| x.heading == heading);
        let ff = ff.ok_or_else(|| Refusal::wrong("There is no rule to accept."))?;
        self.source = Some(match &ff.source {
            Source::Unsure { best: Some(e), .. } => Source::Rule(e.clone()),
            s => s.clone(),
        });
        if let (Some(e), Some(rows)) = (
            self.source.as_ref().and_then(expr_of),
            r.finding.rowset.as_ref(),
        ) {
            self.lookups = needed(e, &rows.joins);
        }
        Ok(())
    }
    /// Does it take values from the database?
    pub fn reads(&self) -> bool {
        self.rows.is_some() || self.source.as_ref().and_then(expr_of).is_some()
    }
    pub fn json(&self) -> Json {
        let what = match &self.source {
            None => "typed",
            Some(Source::Rule(_)) => "rule",
            Some(Source::RuleThenTyped(_)) => "rule_then_typed",
            Some(Source::Constant(_)) => "constant",
            Some(Source::RunningNumber { .. }) => "running",
            Some(Source::Formula(_)) => "formula",
            Some(_) => "blank",
        };
        json!({
            "action": self.action, "by": self.by, "at": self.at, "note": self.note, "source": what,
            "cells": self.checked.as_ref().map(|c| c.cells),
            "matched": self.checked.as_ref().map(|c| c.matched),
        })
    }
}
/// How the daily work fills a column.
#[derive(Clone, Debug)]
pub enum Use {
    Db(Expr),
    /// From the database, but people may change it.
    DbThenTyped(Expr),
    Typed,
    /// Typed until somebody has looked at the rule the engine proposes.
    Waiting,
    Formula,
    Constant(Value),
    Running(Option<String>),
    Blank,
}
impl Use {
    pub fn word(&self) -> &'static str {
        match self {
            Use::Db(_) => "db",
            Use::DbThenTyped(_) => "db_typed",
            Use::Typed => "typed",
            Use::Waiting => "waiting",
            Use::Formula => "formula",
            Use::Constant(_) => "constant",
            Use::Running(_) => "running",
            Use::Blank => "blank",
        }
    }
    pub fn expr(&self) -> Option<&Expr> {
        match self {
            Use::Db(e) | Use::DbThenTyped(e) => Some(e),
            _ => None,
        }
    }
    /// May a person put a value here?
    pub fn takes_typing(&self) -> bool {
        matches!(self, Use::Typed | Use::Waiting | Use::DbThenTyped(_))
    }
}
#[derive(Clone, Debug)]
pub struct Effective {
    /// Set when the database is asked.
    pub basis: Option<Basis>,
    pub columns: Vec<Use>,
}
impl Effective {
    pub fn rows_from_db(&self) -> bool {
        self.basis.is_some() && !self.by_people()
    }
    /// People choose the rows; the database is asked about those.
    pub fn by_people(&self) -> bool {
        self.basis.as_ref().is_some_and(Basis::by_people)
    }
    pub fn rule(&self) -> Option<&RowRule> {
        self.basis.as_ref().and_then(Basis::rule)
    }
}
pub fn expr_of(s: &Source) -> Option<&Expr> {
    match s {
        Source::Rule(e) | Source::RuleThenTyped(e) => Some(e),
        Source::Unsure { best, .. } => best.as_ref(),
        _ => None,
    }
}
/// Every column the finder has a rule for, also the ones it is not sure of.
pub fn ruled_fields(fields: &[Field], finding: &Finding) -> Vec<(usize, Expr)> {
    let one = |(i, f): (usize, &Field)| {
        let ff = finding.fields.iter().find(|x| x.heading == f.heading)?;
        Some((i, expr_of(&ff.source)?.clone()))
    };
    fields.iter().enumerate().filter_map(one).collect()
}
fn used(s: &Source) -> Use {
    match s {
        Source::Rule(e) => Use::Db(e.clone()),
        Source::RuleThenTyped(e) => Use::DbThenTyped(e.clone()),
        Source::Formula(_) => Use::Formula,
        Source::Constant(v) => Use::Constant(v.clone()),
        Source::RunningNumber { restart } => Use::Running(restart.clone()),
        Source::Blank => Use::Blank,
        Source::Typed { .. } => Use::Typed,
        Source::Unsure { .. } => Use::Waiting,
    }
}

pub(super) fn aliases(e: &Expr, out: &mut Vec<String>) {
    match e {
        Expr::Col { alias, .. } => out.push(alias.clone()),
        Expr::Const(_) | Expr::ReportDate => {}
        Expr::Call { args, .. } => args.iter().for_each(|a| aliases(a, out)),
        Expr::Agg {
            of, filter, over, ..
        } => {
            aliases(of, out);
            in_pred(filter, out);
            if let Some(o) = over {
                in_over(o, out);
            }
        }
        Expr::Case { when, otherwise } => {
            for (p, e) in when {
                in_pred(p, out);
                aliases(e, out);
            }
            aliases(otherwise, out);
        }
        Expr::Map { of, otherwise, .. } => {
            aliases(of, out);
            if let Some(o) = otherwise {
                aliases(o, out);
            }
        }
    }
}
fn in_over(o: &Over, out: &mut Vec<String>) {
    o.on.iter().for_each(|x| aliases(&x.1, out));
    o.order_by.iter().for_each(|x| aliases(&x.0, out));
    for j in &o.joins {
        j.on.iter().for_each(|x| aliases(&x.1, out));
        in_pred(&j.filter, out);
    }
}
fn in_pred(p: &Pred, out: &mut Vec<String>) {
    match p {
        Pred::True => {}
        Pred::All(v) | Pred::Any(v) => v.iter().for_each(|p| in_pred(p, out)),
        Pred::Not(p) => in_pred(p, out),
        Pred::Cmp { left, right, .. } => {
            aliases(left, out);
            aliases(right, out);
        }
        Pred::In { of, .. }
        | Pred::Blank(of)
        | Pred::StartsWith { of, .. }
        | Pred::Contains { of, .. } => aliases(of, out),
        Pred::Exists(o, p) => {
            in_over(o, out);
            in_pred(p, out);
        }
    }
}
/// The lookups a rule needs, with the lookups those need, in order.
fn needed(e: &Expr, joins: &[Join]) -> Vec<Join> {
    let mut want = vec![];
    aliases(e, &mut want);
    let mut keep = vec![false; joins.len()];
    for i in (0..joins.len()).rev() {
        if want.contains(&joins[i].alias) {
            keep[i] = true;
            joins[i].on.iter().for_each(|x| aliases(&x.1, &mut want));
            in_pred(&joins[i].filter, &mut want);
        }
    }
    joins
        .iter()
        .zip(keep)
        .filter(|x| x.1)
        .map(|x| x.0.clone())
        .collect()
}
/// Add the lookups a decision brought with it. False when a name now means something else.
fn merge(rule: &mut RowRule, lookups: &[Join]) -> bool {
    for l in lookups {
        match rule.joins.iter().find(|j| j.alias == l.alias) {
            None => rule.joins.push(l.clone()),
            Some(j) if j.table == l.table && j.on == l.on && j.filter == l.filter => {}
            Some(_) => return false,
        }
    }
    true
}

#[derive(Deserialize)]
struct Decide {
    report: String,
    #[serde(default)]
    heading: String,
    action: Action,
    #[serde(default)]
    note: String,
    /// For `correct`: rule, rule_then_typed, typed, constant, running, blank, formula.
    #[serde(default)]
    kind: String,
    #[serde(default)]
    rule: String,
    /// Extra lookups, one per line.
    #[serde(default)]
    lookups: String,
}

impl<S: Store> Desk<S> {
    pub fn decisions(&self, id: &str) -> Answer<Decisions> {
        let j = self.store.doc(&format!("decide/{id}"))?;
        match j {
            None => Ok(Decisions::new()),
            Some(j) => serde_json::from_value(j)
                .map_err(|e| Refusal::Broken(format!("The saved decisions cannot be read: {e}"))),
        }
    }
    /// The rules as they stand after people had their say. A rule nobody has looked at is used
    /// only when it is proved.
    pub fn effective(&self, r: &Report) -> Answer<Effective> {
        let decisions = self.decisions(&r.id)?;
        let ready = match r.rows_verdict() {
            Verdict::Proved => true,
            // Nothing to prove about rows that people choose.
            Verdict::Typed => r.finding.sql.is_some() && r.trouble.is_none(),
            _ => false,
        };
        let written = r.finding.sql.is_some();
        let mut basis = match decisions.get("") {
            Some(d) if d.action == Action::Reject => None,
            Some(d) if d.rows.is_some() && !written => d.rows.clone().map(Basis::Rule),
            Some(d) if d.action == Action::Accept && written => r.basis(),
            _ if ready => r.basis(),
            _ => None,
        };
        let mut columns = vec![];
        for (i, f) in r.fields.iter().enumerate() {
            let ff = r.finding.fields.iter().find(|x| x.heading == f.heading);
            let u = match decisions.get(&f.heading) {
                Some(d) => match &d.source {
                    None => Use::Typed,
                    Some(s) => {
                        let fits = match &mut basis {
                            Some(Basis::Rule(r)) => merge(r, &d.lookups),
                            _ => true,
                        };
                        if fits {
                            used(s)
                        } else {
                            Use::Waiting
                        }
                    }
                },
                None => match ff {
                    None => Use::Typed,
                    Some(_) if r.verdict(i) == Verdict::Check => Use::Waiting,
                    Some(x) => used(&x.source),
                },
            };
            // Without rows from the database there is nothing to read a rule on.
            let fits = |e: &Expr| basis.as_ref().is_some_and(|b| written::fits(b, e));
            columns.push(if u.expr().is_none_or(fits) {
                u
            } else {
                Use::Waiting
            });
        }
        Ok(Effective { basis, columns })
    }

    /// Accept, reject, correct or undo. With `keep` false the rule is only tried out.
    pub fn decide(
        &mut self,
        engine: &mut dyn Engine,
        who: &Actor,
        now: Now,
        a: &Json,
        keep: bool,
    ) -> Answer<Json> {
        admin(who)?;
        let q: Decide = args(a)?;
        let r = self.report(&q.report)?;
        let mut all = self.decisions(&q.report)?;
        let before = all.get(&q.heading).map(Decision::json);
        let mut d = Decision::new(q.action, who, now, &q.note);
        let mut said = String::new();
        if q.heading.is_empty() {
            // Nobody has proven these rows: the yes has a name and a reason.
            if r.waits && q.action == Action::Accept && d.note.is_empty() {
                return Err(Refusal::wrong("Say why these are the right rows."));
            }
            self.decide_rows(engine, &r, &q, &mut d)?;
        } else {
            let i = r.field(&q.heading)?;
            match q.action {
                Action::Accept => d.accept(&r, &q.heading)?,
                Action::Reject | Action::Undo => {}
                Action::Correct => {
                    said = self.correction(engine, &r, i, &q, &mut d)?;
                }
            }
        }
        let shown = json!({
            "checked": d.checked, "explain": said, "decision": d.json(),
        });
        if !keep {
            return Ok(shown);
        }
        let after = d.json();
        if q.action == Action::Undo {
            all.remove(&q.heading);
        } else {
            all.insert(q.heading.clone(), d);
        }
        let detail = json!({
            "heading": q.heading, "action": q.action, "before": before,
            "after": if q.action == Action::Undo { Json::Null } else { after },
            "rule": if q.action == Action::Correct { json!(q.rule) } else { Json::Null },
            "reason": q.note,
        });
        self.store.write(vec![
            Op::Doc(format!("decide/{}", q.report), json!(all)),
            log(who, now, "decision", Some(&q.report), None, detail),
        ])?;
        Ok(shown)
    }
    fn decide_rows(
        &self,
        engine: &mut dyn Engine,
        r: &Report,
        q: &Decide,
        d: &mut Decision,
    ) -> Answer<()> {
        let none =
            || Refusal::wrong("The engine found no rule for the rows. People add them by hand.");
        if r.finding.sql.is_some() {
            return match q.action {
                Action::Correct => Err(rewrite()),
                _ => Ok(()),
            };
        }
        let mut rule = r.finding.rowset.clone().ok_or_else(none)?;
        match q.action {
            Action::Reject | Action::Undo => return Ok(()),
            Action::Accept => {}
            Action::Correct => {
                rule.filter = if q.rule.trim().is_empty() {
                    Pred::True
                } else {
                    text::parse_pred(&q.rule).map_err(Refusal::wrong)?
                };
                let region = engine.region(&r.id).map_err(Refusal::Broken)?;
                let exprs = ruled_fields(&r.fields, &r.finding);
                let (_, al, _) = proof::compare(
                    engine,
                    &self.company()?,
                    &region,
                    &r.finding,
                    &Basis::Rule(rule.clone()),
                    &exprs,
                )
                .map_err(Refusal::wrong)?;
                // For the rows: cells = rows of the old file, matched = found, exceptions = extra ones.
                d.checked = Some(Checked {
                    cells: region.rows.len(),
                    matched: al.pairs.len(),
                    examples: vec![],
                    exceptions: vec![proof::Shown::default(); al.only_in_db.len().min(200)],
                });
            }
        }
        d.rows = Some(rule);
        Ok(())
    }
    /// Read what the developer wrote, try it on the old file, and say how it went.
    fn correction(
        &self,
        engine: &mut dyn Engine,
        r: &Report,
        i: usize,
        q: &Decide,
        d: &mut Decision,
    ) -> Answer<String> {
        let dates = self.company()?.dates;
        d.source = match q.kind.as_str() {
            "typed" => None,
            "blank" => Some(Source::Blank),
            "constant" => {
                let v = wire::typed(&q.rule, r.habits[i].kind, r.fields[i].percent, dates);
                Some(Source::Constant(v.map_err(Refusal::wrong)?))
            }
            "running" => Some(Source::RunningNumber {
                restart: Some(q.rule.trim().to_string()).filter(|s| !s.is_empty()),
            }),
            "formula" => match &r.fields[i].formula {
                Some((f, _)) => Some(Source::Formula(f.clone())),
                None => {
                    return Err(Refusal::wrong(
                        "The workbook has no formula in this column.",
                    ))
                }
            },
            "rule" | "rule_then_typed" if r.finding.sql.is_some() => return Err(rewrite()),
            "rule" | "rule_then_typed" => {
                let e = text::parse_expr(&q.rule).map_err(Refusal::wrong)?;
                let extra = text::parse_joins(&q.lookups).map_err(Refusal::wrong)?;
                let mut rule = match self.effective(r)?.rule().cloned().or(r.finding.rowset.clone()) {
                    Some(x) => x,
                    None => {
                        return Err(Refusal::wrong(
                            "People decide which rows are in this report, so no column can come from the database yet.",
                        ))
                    }
                };
                for l in extra {
                    match rule.joins.iter_mut().find(|j| j.alias == l.alias) {
                        Some(j) if *j == l => {}
                        Some(_) => {
                            return Err(Refusal::wrong(format!(
                            "The name {} is already used for another lookup. Choose another name.",
                            l.alias
                        )))
                        }
                        None => rule.joins.push(l),
                    }
                }
                let mut names = vec![];
                aliases(&e, &mut names);
                for n in &names {
                    let known = ["row", "child"].contains(&n.as_str())
                        || rule.joins.iter().any(|j| &j.alias == n)
                        || in_text(&e, n);
                    if !known {
                        return Err(Refusal::wrong(format!(
                            "There is no lookup called {n}. Add it under Lookups, for example: {n}: TableName on code = row.code"
                        )));
                    }
                }
                let said = sql::explain(&rule, &e);
                let region = engine.region(&r.id).map_err(Refusal::Broken)?;
                // The other columns help to find which row is which; the new rule is the last one.
                let mut exprs: Vec<_> = ruled_fields(&r.fields, &r.finding)
                    .into_iter()
                    .filter(|x| x.0 != i)
                    .collect();
                exprs.push((i, e.clone()));
                let (mut checked, _, _) = proof::compare(
                    engine,
                    &self.company()?,
                    &region,
                    &r.finding,
                    &Basis::Rule(rule.clone()),
                    &exprs,
                )
                .map_err(Refusal::wrong)?;
                d.checked = checked.pop();
                d.lookups = needed(&e, &rule.joins);
                d.source = Some(if q.kind == "rule" {
                    Source::Rule(e)
                } else {
                    Source::RuleThenTyped(e)
                });
                return Ok(said);
            }
            k => return Err(Refusal::wrong(format!("“{k}” is not a kind of column."))),
        };
        Ok(String::new())
    }
}
fn rewrite() -> Refusal {
    Refusal::wrong("This report is filled by a written SELECT. Change the SELECT, let `engine prove` check it, and load the definitions again under Set up.")
}
/// Names of lookups made inside a fold belong to the rule itself.
fn in_text(e: &Expr, name: &str) -> bool {
    fn over(o: &Over, n: &str) -> bool {
        o.joins.iter().any(|j| j.alias == n) || o.on.iter().any(|x| in_text(&x.1, n))
    }
    match e {
        Expr::Agg { of, over: o, .. } => {
            in_text(of, name) || o.as_ref().is_some_and(|o| over(o, name))
        }
        Expr::Call { args, .. } => args.iter().any(|a| in_text(a, name)),
        Expr::Map { of, otherwise, .. } => {
            in_text(of, name) || otherwise.as_ref().is_some_and(|o| in_text(o, name))
        }
        Expr::Case { when, otherwise } => {
            in_text(otherwise, name)
                || when.iter().any(|(p, e)| {
                    in_text(e, name) || matches!(p, Pred::Exists(o, _) if over(o, name))
                })
        }
        _ => false,
    }
}
