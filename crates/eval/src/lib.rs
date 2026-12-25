//! Runs a rule on a database held in memory. `semantics` says what the rule language means;
//! `typed` looks names up and decides types; `Ctx` keeps the indexes between calls.
//!
//! ```ignore
//! let ctx = eval::Ctx::new(&db);                       // once per database, shared by threads
//! let mut set = ctx.row_set(&rule, period, &opts)?;    // the rows of the report
//! let party = set.values(&expr)?;                      // one column, all rows at once
//! let paid = set.mask(&pred)?;                         // one condition, as bits
//! ```
//! A searcher that has the rows already starts from `ctx.row_set_of(&rule, row_ids, dates)`.
pub mod frame;
pub mod index;
mod pairs;
pub mod semantics;
pub mod typed;

use chrono::{Datelike, Days, NaiveDate, Weekday};
use frame::{cmp_keys, group_keys, Frame, GroupView, NO_ROW};
pub use frame::{Bits, Vector};
pub use index::Index;
use model::{Database, Expr, Period, Pred, RowRule, Value, Window};
use semantics::{day_no, no_day, time_day, Ty, NO_DAY};
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use typed::{compile, Res, Scope, TExpr, TJoin, TPred, TRule};

#[derive(Clone, Debug)]
pub struct Opts {
    /// Days of the week nobody works; for `Window::PreviousWorkingDays`.
    pub weekly_off: Vec<Weekday>,
    pub holidays: Vec<NaiveDate>,
    /// Only these report dates of the period. None: every day.
    pub dates: Option<Vec<NaiveDate>>,
}
impl Default for Opts {
    fn default() -> Self {
        Opts {
            weekly_off: vec![Weekday::Sun],
            holidays: vec![],
            dates: None,
        }
    }
}
impl Opts {
    pub fn works(&self, d: NaiveDate) -> bool {
        !self.weekly_off.contains(&d.weekday()) && !self.holidays.contains(&d)
    }
    /// The last working day before this one.
    pub fn day_before(&self, d: NaiveDate) -> Option<NaiveDate> {
        (1..800)
            .filter_map(|k| d.checked_sub_days(Days::new(k)))
            .find(|d| self.works(*d))
    }
}
/// First and last row date that belong to report date `d`. None: no report that day.
pub fn window_days(
    w: &Window,
    d: NaiveDate,
    opts: &Opts,
) -> Option<(Option<NaiveDate>, NaiveDate)> {
    let shift = |k: i32| {
        if k >= 0 {
            d.checked_add_days(Days::new(k as u64))
        } else {
            d.checked_sub_days(Days::new(k.unsigned_abs() as u64))
        }
    };
    Some(match w {
        Window::Same => (Some(d), d),
        Window::Offset(k) => (Some(shift(*k)?), shift(*k)?),
        Window::PreviousWorkingDays => {
            if !opts.works(d) {
                return None;
            }
            (Some(opts.day_before(d)?), shift(-1)?)
        }
        Window::SameMonth => {
            let first = d.with_day(1)?;
            (
                Some(first),
                first
                    .checked_add_months(chrono::Months::new(1))?
                    .pred_opt()?,
            )
        }
        Window::MonthToDate => (d.with_day(1), d),
        Window::UpTo => (None, d),
    })
}

#[derive(Clone, Debug, PartialEq)]
pub enum Base {
    /// A row of the rule's table.
    Row(u32),
    /// The rows a group is made of.
    Group(Vec<u32>),
}
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub date: NaiveDate,
    pub base: Base,
    pub values: Vec<Value>,
}
/// The rows a rule makes for the dates asked for, with their fields.
pub fn rows(
    db: &Database,
    rule: &RowRule,
    fields: &[Expr],
    period: Period,
    opts: &Opts,
) -> Result<Vec<Row>, String> {
    Ctx::new(db).rows(rule, fields, period, opts)
}

type LookupKey = (usize, Vec<(usize, Ty)>, String);
/// A database with the indexes built so far. Cheap to make, safe to share between threads.
pub struct Ctx<'a> {
    pub db: &'a Database,
    /// How many pairs of rows a fold or a lookup may hold at a time. The answers do not depend on it.
    pub pairs_at_once: usize,
    indexes: Mutex<HashMap<(usize, Vec<(usize, Ty)>), Arc<Index>>>,
    lookups: Mutex<HashMap<LookupKey, Arc<Index>>>,
}
impl<'a> Ctx<'a> {
    pub fn new(db: &'a Database) -> Self {
        Ctx {
            db,
            pairs_at_once: 1 << 18,
            indexes: Mutex::default(),
            lookups: Mutex::default(),
        }
    }
    /// Rows of a table that are here.
    pub fn rows_of(&self, table: usize) -> usize {
        self.db.tables[table]
            .columns
            .iter()
            .map(|c| c.cells.len())
            .max()
            .unwrap_or(0)
    }
    /// The index over these columns (each read as the type it is compared in), built once.
    pub fn index_of(&self, table: usize, cols: &[(usize, Ty)]) -> Arc<Index> {
        let key = (table, cols.to_vec());
        if let Some(i) = self.indexes.lock().unwrap().get(&key) {
            return i.clone();
        }
        let i = Arc::new(Index::build(
            &self.db.tables[table],
            self.rows_of(table),
            cols,
            None,
            &[],
        ));
        self.indexes.lock().unwrap().insert(key, i.clone());
        i
    }
    /// By name, each column in its own type.
    pub fn index(&self, table: &str, columns: &[&str]) -> Res<Arc<Index>> {
        let t = typed::table_index(self.db, table)?;
        let cols = columns
            .iter()
            .map(|c| {
                let c = typed::column_index(self.db, t, c)?;
                Ok((c, Ty::of_kind(self.db.tables[t].columns[c].kind)))
            })
            .collect::<Res<Vec<_>>>()?;
        Ok(self.index_of(t, &cols))
    }
    /// The index of a lookup: filtered, and with the row to take first.
    pub(crate) fn lookup_of(&self, j: &TJoin, cols: &[(usize, Ty)], slot: usize) -> Arc<Index> {
        if j.filter == TPred::True && j.pick.is_empty() {
            return self.index_of(j.table, cols);
        }
        let key = (
            j.table,
            cols.to_vec(),
            format!("{slot} {:?} {:?}", j.filter, j.pick),
        );
        if let Some(i) = self.lookups.lock().unwrap().get(&key) {
            return i.clone();
        }
        let n = self.rows_of(j.table);
        let all: Vec<u32> = (0..n as u32).collect();
        let mut slots: Vec<(usize, Cow<[u32]>)> = vec![(j.table, Cow::Borrowed(&[][..])); slot];
        slots.push((j.table, Cow::Borrowed(&all)));
        let keep = Frame {
            ctx: self,
            n,
            slots,
            dates: None,
            parent: None,
            groups: None,
        }
        .pred(&j.filter);
        let i = Arc::new(Index::build(
            &self.db.tables[j.table],
            n,
            cols,
            Some(&keep),
            &j.pick,
        ));
        let mut l = self.lookups.lock().unwrap();
        if l.len() >= 512 {
            l.clear();
        }
        l.insert(key, i.clone());
        i
    }

    /// The rows of the report for a period: window, joins, filter, groups, having and order all applied.
    pub fn row_set(&self, rule: &RowRule, period: Period, opts: &Opts) -> Res<RowSet<'_, 'a>> {
        let (typed, _) = compile(self.db, rule, &[])?;
        let n = self.rows_of(typed.table);
        let mut set = RowSet {
            ctx: self,
            rule: rule.clone(),
            typed,
            slots: vec![],
            dates: vec![],
            groups: None,
        };
        let days = report_days(period, opts);
        // Base rows first cut to the period when the date stands on the row itself.
        match set.typed.day.clone() {
            None => {
                set.slots = vec![(set.typed.table, (0..n as u32).collect())];
                set.dates = vec![day_no(period.to); n];
                set.add_joins();
            }
            Some((date, window)) => {
                set.slots = vec![(set.typed.table, (0..n as u32).collect())];
                set.dates = vec![NO_DAY; n];
                let early = only_base(&date);
                if !early {
                    set.add_joins();
                }
                let v = set.frame().expr(&date);
                let at = place(&v, &window, &days, opts);
                set.take(&at.iter().map(|p| p.0).collect::<Vec<_>>());
                set.dates = at.into_iter().map(|p| p.1).collect();
                if early {
                    set.add_joins();
                }
            }
        }
        let keep = set.frame().pred(&set.typed.filter);
        set.retain(&keep);
        set.finish();
        Ok(set)
    }
    /// A row set over rows the caller chose, one report date each. Only the table and the joins of the
    /// rule are used (rows without a required match are dropped), so a searcher can try filters
    /// (`mask`, `retain`) and groups (`group`) on it.
    pub fn row_set_of(
        &self,
        rule: &RowRule,
        rows: Vec<u32>,
        dates: Vec<NaiveDate>,
    ) -> Res<RowSet<'_, 'a>> {
        if rows.len() != dates.len() {
            return Err("one date per row is needed".into());
        }
        let bare = RowRule {
            table: rule.table.clone(),
            joins: rule.joins.clone(),
            filter: Pred::True,
            group_by: vec![],
            having: Pred::True,
            day: None,
            order_by: vec![],
        };
        let (typed, _) = compile(self.db, &bare, &[])?;
        let mut set = RowSet {
            ctx: self,
            rule: bare,
            slots: vec![(typed.table, rows)],
            typed,
            dates: dates.into_iter().map(day_no).collect(),
            groups: None,
        };
        set.add_joins();
        Ok(set)
    }
    pub fn rows(
        &self,
        rule: &RowRule,
        fields: &[Expr],
        period: Period,
        opts: &Opts,
    ) -> Res<Vec<Row>> {
        let set = self.row_set(rule, period, opts)?;
        let mut columns = fields
            .iter()
            .map(|e| set.values(e).map(|v| v.into_iter()))
            .collect::<Res<Vec<_>>>()?;
        Ok((0..set.len())
            .map(|i| Row {
                date: set.date(i),
                base: set.base(i),
                values: columns.iter_mut().map(|c| c.next().unwrap()).collect(),
            })
            .collect())
    }
}
fn report_days(period: Period, opts: &Opts) -> Vec<NaiveDate> {
    let mut v: Vec<NaiveDate> = match &opts.dates {
        Some(d) => d
            .iter()
            .copied()
            .filter(|d| *d >= period.from && *d <= period.to)
            .collect(),
        None => period
            .from
            .iter_days()
            .take_while(|d| *d <= period.to)
            .collect(),
    };
    v.sort_unstable();
    v.dedup();
    v
}
fn only_base(e: &TExpr) -> bool {
    use typed::Node::*;
    match &e.node {
        Col { slot, .. } => *slot == 0,
        Const(_) => true,
        Cast(e) => only_base(e),
        Call { args, .. } => args.iter().all(only_base),
        _ => false,
    }
}
/// Which report dates each row date belongs to: (position, report date).
fn place(v: &Vector, w: &Window, days: &[NaiveDate], opts: &Opts) -> Vec<(u32, i32)> {
    let day_at = |i: usize| match v {
        Vector::Day(d) => d[i],
        Vector::Time(t) => time_day(t[i]),
        _ => NO_DAY,
    };
    let spans: Vec<(i32, i32, i32)> = days
        .iter()
        .filter_map(|d| {
            let (a, b) = window_days(w, *d, opts)?;
            Some((a.map_or(NO_DAY + 1, day_no), day_no(b), day_no(*d)))
        })
        .collect();
    // `a` and `b` both grow with the report date, so the matching spans stand side by side.
    let mut out = vec![];
    for i in 0..v.len() {
        let x = day_at(i);
        if x == NO_DAY {
            continue;
        }
        let from = spans.partition_point(|s| s.1 < x);
        for s in spans[from..].iter().take_while(|s| s.0 <= x) {
            out.push((i as u32, s.2));
        }
    }
    out
}

struct Groups<'a> {
    keys: Vec<Vector<'a>>,
    exprs: Vec<Expr>,
    typed: Vec<TExpr>,
    dates: Vec<i32>,
    group_of: Vec<u32>,
}
/// Report rows, before any field is worked out.
pub struct RowSet<'c, 'a> {
    pub ctx: &'c Ctx<'a>,
    rule: RowRule,
    typed: TRule,
    slots: Vec<(usize, Vec<u32>)>,
    dates: Vec<i32>,
    groups: Option<Groups<'a>>,
}
impl<'c, 'a> RowSet<'c, 'a> {
    /// Rows, or groups when there are any.
    pub fn len(&self) -> usize {
        self.groups
            .as_ref()
            .map_or(self.dates.len(), |g| g.dates.len())
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn date(&self, i: usize) -> NaiveDate {
        let d = match &self.groups {
            Some(g) => g.dates[i],
            None => self.dates[i],
        };
        no_day(d).unwrap_or_default()
    }
    /// Row ids of the rule's table, one per line (not per group).
    pub fn base_rows(&self) -> &[u32] {
        &self.slots[0].1
    }
    /// Row ids of a joined table by alias; `frame::NO_ROW` where nothing matched.
    pub fn joined_rows(&self, alias: &str) -> Option<&[u32]> {
        let i = self
            .rule
            .joins
            .iter()
            .position(|j| j.alias.eq_ignore_ascii_case(alias))?;
        Some(&self.slots[i + 1].1)
    }
    /// The group of each line.
    pub fn group_of(&self) -> Option<&[u32]> {
        self.groups.as_ref().map(|g| &g.group_of[..])
    }
    pub fn base(&self, i: usize) -> Base {
        let rows = &self.slots[0].1;
        match &self.groups {
            None => Base::Row(rows[i]),
            Some(g) => Base::Group(
                g.group_of
                    .iter()
                    .zip(rows)
                    .filter(|(g, _)| **g == i as u32)
                    .map(|(_, r)| *r)
                    .collect(),
            ),
        }
    }
    fn frame(&self) -> Frame<'_, 'a> {
        Frame {
            ctx: self.ctx,
            n: self.dates.len(),
            slots: self
                .slots
                .iter()
                .map(|(t, r)| (*t, Cow::Borrowed(&r[..])))
                .collect(),
            dates: Some(&self.dates),
            parent: None,
            groups: None,
        }
    }
    fn with_scope<T>(&self, f: impl FnOnce(&Scope, &Frame<'_, 'a>) -> Res<T>) -> Res<T> {
        let mut aliases = vec![("row".to_string(), self.typed.table)];
        for (j, t) in self.rule.joins.iter().zip(&self.typed.joins) {
            aliases.push((j.alias.clone(), t.table));
        }
        let scope = Scope {
            db: self.ctx.db,
            aliases,
            parent: None,
            groups: None,
        };
        let lines = self.frame();
        match &self.groups {
            None => f(&scope, &lines),
            Some(g) => {
                let outer = Scope {
                    db: self.ctx.db,
                    aliases: vec![],
                    parent: None,
                    groups: Some((&g.exprs, &g.typed, &scope)),
                };
                f(
                    &outer,
                    &Frame {
                        ctx: self.ctx,
                        n: g.dates.len(),
                        slots: vec![],
                        dates: Some(&g.dates),
                        parent: None,
                        groups: Some(GroupView {
                            keys: &g.keys,
                            lines: &lines,
                            group_of: &g.group_of,
                        }),
                    },
                )
            }
        }
    }
    /// One field over all rows (or groups), with its type.
    pub fn column(&self, e: &Expr) -> Res<(Ty, Vector<'a>)> {
        self.with_scope(|s, f| {
            let t = s.expr(e)?;
            Ok((t.ty, f.expr(&t)))
        })
    }
    pub fn values(&self, e: &Expr) -> Res<Vec<Value>> {
        let (ty, v) = self.column(e)?;
        Ok(v.values(ty))
    }
    pub fn mask(&self, p: &Pred) -> Res<Bits> {
        self.with_scope(|s, f| Ok(f.pred(&s.pred(p)?)))
    }
    fn add_joins(&mut self) {
        let mut slots = std::mem::take(&mut self.slots);
        let dates = std::mem::take(&mut self.dates);
        let mut f = Frame {
            ctx: self.ctx,
            n: dates.len(),
            slots: slots.drain(..).map(|(t, r)| (t, Cow::Owned(r))).collect(),
            dates: Some(&dates),
            parent: None,
            groups: None,
        };
        for j in &self.typed.joins {
            f.add_join(&TJoin {
                required: false,
                ..j.clone()
            });
        }
        self.slots = f
            .slots
            .into_iter()
            .map(|(t, r)| (t, r.into_owned()))
            .collect();
        self.dates = dates;
        let need: Vec<usize> = (0..self.typed.joins.len())
            .filter(|&i| self.typed.joins[i].required)
            .collect();
        if !need.is_empty() {
            let keep = Bits::from_fn(self.dates.len(), |i| {
                need.iter().all(|&j| self.slots[j + 1].1[i] != NO_ROW)
            });
            self.retain_lines(&keep);
        }
    }
    fn take(&mut self, at: &[u32]) {
        for (_, r) in &mut self.slots {
            *r = at.iter().map(|&i| r[i as usize]).collect();
        }
        self.dates = at.iter().map(|&i| self.dates[i as usize]).collect();
    }
    fn retain_lines(&mut self, keep: &Bits) {
        if keep.count() < self.dates.len() {
            let at: Vec<u32> = keep.ones().map(|i| i as u32).collect();
            self.take(&at);
        }
    }
    /// Keep only these rows (or groups).
    pub fn retain(&mut self, keep: &Bits) {
        match &mut self.groups {
            None => self.retain_lines(keep),
            Some(_) => {
                let at: Vec<u32> = keep.ones().map(|i| i as u32).collect();
                self.take_groups(&at)
            }
        }
    }
    fn take_groups(&mut self, at: &[u32]) {
        let g = self.groups.as_mut().unwrap();
        let mut new = vec![NO_ROW; g.dates.len()];
        at.iter()
            .enumerate()
            .for_each(|(i, &old)| new[old as usize] = i as u32);
        g.keys = g.keys.iter().map(|k| k.gather(at)).collect();
        g.dates = at.iter().map(|&i| g.dates[i as usize]).collect();
        let group_of: Vec<u32> = g.group_of.iter().map(|&o| new[o as usize]).collect();
        let lines = Bits::from_fn(group_of.len(), |i| group_of[i] != NO_ROW);
        g.group_of = lines.ones().map(|i| group_of[i]).collect();
        self.retain_lines(&lines);
    }
    /// One row per report date and distinct set of these values.
    pub fn group(&mut self, by: &[Expr]) -> Res<()> {
        self.groups = None;
        let (typed, vectors) = self.with_scope(|s, f| {
            let t = by.iter().map(|e| s.expr(e)).collect::<Res<Vec<_>>>()?;
            let v: Vec<Vector> = t.iter().map(|t| f.expr(t).as_group()).collect();
            Ok((t, v))
        })?;
        let n = self.dates.len();
        let keys = group_keys(&vectors, n);
        let mut seen = HashMap::new();
        let (mut first, mut group_of) = (vec![], Vec::with_capacity(n));
        for (i, k) in keys.into_iter().enumerate() {
            let g = *seen.entry((self.dates[i], k)).or_insert_with(|| {
                first.push(i as u32);
                first.len() as u32 - 1
            });
            group_of.push(g);
        }
        self.groups = Some(Groups {
            keys: vectors.iter().map(|v| v.gather(&first)).collect(),
            exprs: by.to_vec(),
            typed,
            dates: first.iter().map(|&i| self.dates[i as usize]).collect(),
            group_of,
        });
        Ok(())
    }
    /// Groups, having and order, as the rule says.
    fn finish(&mut self) {
        if !self.rule.group_by.is_empty() {
            let by = self.rule.group_by.clone();
            self.group(&by).expect("checked when compiled");
        }
        if self.typed.having != TPred::True {
            let having = self.rule.having.clone();
            let keep = self.mask(&having).expect("checked when compiled");
            self.retain(&keep);
        }
        let mut keys: Vec<(Vector<'a>, bool)> = self
            .rule
            .order_by
            .iter()
            .map(|(e, d)| (self.column(e).expect("checked when compiled").1, *d))
            .collect();
        let n = self.len();
        let mut at: Vec<u32> = (0..n as u32).collect();
        match &self.groups {
            Some(g) => {
                keys.extend(g.keys.iter().map(|k| (k.clone(), false)));
                at.sort_by(|&a, &b| {
                    g.dates[a as usize]
                        .cmp(&g.dates[b as usize])
                        .then_with(|| cmp_keys(&keys, a, b))
                });
                drop(keys);
                self.take_groups(&at);
            }
            None => {
                let rows = &self.slots[0].1;
                let mut order: Vec<u32> = rows.clone();
                frame::sorted_by_table_order(self.ctx, self.typed.table, &mut order);
                order.dedup();
                let mut rank = vec![0u32; self.ctx.rows_of(self.typed.table)];
                order
                    .iter()
                    .enumerate()
                    .for_each(|(i, &r)| rank[r as usize] = i as u32);
                at.sort_by(|&a, &b| {
                    self.dates[a as usize]
                        .cmp(&self.dates[b as usize])
                        .then_with(|| cmp_keys(&keys, a, b))
                        .then_with(|| {
                            rank[rows[a as usize] as usize].cmp(&rank[rows[b as usize] as usize])
                        })
                });
                self.take(&at);
            }
        }
    }
}
