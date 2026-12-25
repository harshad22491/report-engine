//! Rules worked out over many rows at once: a frame of rows with the lookups made from them, and the
//! value of any expression for each. Same meaning as the `eval` crate, column by column for speed.
use crate::base::*;
use crate::cell::*;
use crate::links::{Link, Src};
use chrono::{Datelike, Duration, NaiveDate};
use model::*;
use std::cmp::Ordering;

#[derive(Clone)]
pub struct Node {
    pub alias: String,
    pub table: usize,
    pub parent: usize,
    pub join: Option<Join>,
    pub cost: f32,
    pub depth: usize,
    /// Source columns the link used, so that a chain does not go back where it came from.
    pub link: Option<Link>,
}
#[derive(Clone, Default)]
pub struct Frame {
    pub n: usize,
    pub nodes: Vec<Node>,
    /// Per node, the row each line of the frame stands on.
    pub rows: Vec<Vec<u32>>,
    pub day: Vec<Option<NaiveDate>>,
}
/// Rows that belong to each line of a frame.
#[derive(Clone, Default)]
pub struct Kids {
    pub start: Vec<u32>,
    pub frame: Frame,
    /// Lines whose rows were left out, because all of them would be too many to look at.
    pub out: Vec<bool>,
    /// What still has to be asked of each row.
    pub rest: Pred,
}
impl Kids {
    /// Whether the rows of this line are here.
    pub fn has(&self, i: usize) -> bool {
        self.out.is_empty() || !self.out[i]
    }
    /// Leaves out the rows that the rest of the condition does not hold for.
    pub fn strain(&mut self, db: &Db) {
        let rest = std::mem::take(&mut self.rest);
        if rest == Pred::True {
            return;
        }
        let s = Scope {
            frame: std::mem::take(&mut self.frame),
            group: None,
        };
        let ok = s.test(db, &rest);
        let keep: Vec<usize> = (0..ok.len()).filter(|i| ok[*i]).collect();
        let mut left = 0;
        let mut j = 0;
        for x in &mut self.start {
            while j < *x as usize {
                left += ok[j] as u32;
                j += 1;
            }
            *x = left;
        }
        self.frame = s.frame.pick(&keep);
    }
    pub fn of(&self, i: usize) -> std::ops::Range<usize> {
        self.start[i] as usize..self.start[i + 1] as usize
    }
}
#[derive(Clone, Default)]
pub struct Scope {
    pub frame: Frame,
    /// For a grouped report: the rows behind each line. The frame then stands on the first of them.
    pub group: Option<Kids>,
}

pub fn col(alias: &str, column: &str) -> Expr {
    Expr::Col {
        alias: alias.into(),
        column: column.into(),
    }
}
pub fn call(f: Func, args: Vec<Expr>) -> Expr {
    Expr::Call { f, args }
}
pub fn cmp_pred(l: Expr, op: Op, r: Expr) -> Pred {
    Pred::Cmp {
        left: Box::new(l),
        op,
        right: Box::new(r),
    }
}
pub fn and(parts: Vec<Pred>) -> Pred {
    let mut v = vec![];
    for p in parts {
        match p {
            Pred::True => {}
            Pred::All(mut w) => v.append(&mut w),
            p => v.push(p),
        }
    }
    match v.len() {
        0 => Pred::True,
        1 => v.pop().unwrap(),
        _ => Pred::All(v),
    }
}

impl Frame {
    pub fn new(root: &str, table: usize, rows: Vec<u32>, day: Vec<Option<NaiveDate>>) -> Frame {
        Frame {
            n: rows.len(),
            nodes: vec![Node {
                alias: root.into(),
                table,
                parent: 0,
                join: None,
                cost: 0.0,
                depth: 0,
                link: None,
            }],
            rows: vec![rows],
            day,
        }
    }
    pub fn alias(&self, a: &str) -> Option<usize> {
        self.nodes.iter().position(|n| n.alias == a)
    }
    fn fresh(&self, db: &Db, table: usize) -> String {
        let name = &db.raw.tables[table].name;
        let base: String = name
            .rsplit('.')
            .next()
            .unwrap_or(name)
            .chars()
            .filter(|c| c.is_alphanumeric() || *c == '_')
            .collect::<String>()
            .to_lowercase();
        let base = if base.is_empty() || base == "row" || base == "child" {
            format!("t_{base}")
        } else {
            base
        };
        // a lookup made from a row of another table is never mistaken for one of the line itself
        let base = if self.nodes[0].alias == "child" {
            format!("its_{base}")
        } else {
            base
        };
        let mut a = base.clone();
        let mut i = 2;
        while self.alias(&a).is_some() {
            a = format!("{base}{i}");
            i += 1;
        }
        a
    }
    /// Follow a link from `parent`. Returns the new node, or the same one made before.
    pub fn follow(&mut self, db: &Db, parent: usize, l: &Link) -> usize {
        let from = self.nodes[parent].alias.clone();
        let mut on = vec![];
        let mut filter = vec![];
        let alias = self.fresh(db, l.to);
        for (c, s) in &l.on {
            match s {
                Src::Col(a) => on.push((
                    db.name(l.to, *c).to_string(),
                    col(&from, db.name(l.from, *a)),
                )),
                Src::Const(v) => filter.push(cmp_pred(
                    col(&alias, db.name(l.to, *c)),
                    Op::Eq,
                    Expr::Const(v.clone()),
                )),
            }
        }
        if let Some(i) = self.nodes.iter().position(|n| {
            n.parent == parent
                && n.table == l.to
                && n.join.as_ref().is_some_and(|j| {
                    j.on == on
                        && filter.len()
                            == n.link.as_ref().map_or(0, |k| {
                                k.on.iter().filter(|x| matches!(x.1, Src::Const(_))).count()
                            })
                        && filter
                            .iter()
                            .zip(consts(&j.filter))
                            .all(|(a, b)| const_of(a) == const_of(b))
                })
        }) {
            return i;
        }
        let ix = db.multi_index(l.to, &l.on.iter().map(|x| x.0).collect::<Vec<_>>());
        let base = &self.rows[parent];
        let parts: Vec<Result<&Col, Key>> =
            l.on.iter()
                .map(|(_, s)| match s {
                    Src::Col(a) => Ok(db.col(l.from, *a)),
                    Src::Const(v) => Err(key(v)),
                })
                .collect();
        let rows = base
            .iter()
            .map(|r| {
                if *r == NONE {
                    return NONE;
                }
                let k = joint(parts.iter().map(|p| match p {
                    Ok(c) => c.key(*r as usize),
                    Err(k) => *k,
                }));
                if k == BLANK {
                    NONE
                } else {
                    ix.get(k).first().copied().unwrap_or(NONE)
                }
            })
            .collect();
        let join = Join {
            alias: alias.clone(),
            table: db.raw.tables[l.to].name.clone(),
            on,
            filter: and(filter),
            pick: vec![],
            required: false,
        };
        let (cost, depth) = (
            self.nodes[parent].cost + l.cost + 1.0,
            self.nodes[parent].depth + 1,
        );
        self.nodes.push(Node {
            alias,
            table: l.to,
            parent,
            join: Some(join),
            cost,
            depth,
            link: Some(l.clone()),
        });
        self.rows.push(rows);
        self.nodes.len() - 1
    }
    /// Any join of the rule language.
    pub fn add_join(&mut self, db: &Db, j: &Join) -> Option<usize> {
        if let Some(i) = self.nodes.iter().position(|n| n.join.as_ref() == Some(j)) {
            return Some(i);
        }
        let t = db.table(&j.table)?;
        let cs: Option<Vec<usize>> = j.on.iter().map(|o| db.find_col(t, &o.0)).collect();
        let cs = cs?;
        let ix = db.multi_index(t, &cs);
        let keys: Vec<Vec<Key>> = j.on.iter().map(|o| self.keys(db, &o.1)).collect();
        let ok = if j.filter == Pred::True {
            None
        } else {
            let all = Scope {
                frame: Frame::new(
                    &j.alias,
                    t,
                    (0..db.rows(t) as u32).collect(),
                    vec![None; db.rows(t)],
                ),
                group: None,
            };
            Some(all.test(db, &j.filter))
        };
        let rank: Vec<(usize, bool)> = j
            .pick
            .iter()
            .filter_map(|(c, d)| Some((db.find_col(t, c)?, *d)))
            .collect();
        let rows = (0..self.n)
            .map(|i| {
                let k = joint(keys.iter().map(|k| k[i]));
                if k == BLANK && !cs.is_empty() {
                    return NONE;
                }
                let it = ix
                    .get(k)
                    .iter()
                    .copied()
                    .filter(|r| ok.as_ref().is_none_or(|o| o[*r as usize]));
                it.reduce(|a, b| {
                    for (c, desc) in &rank {
                        let o = cmp(&db.cell(t, *c, a as usize), &db.cell(t, *c, b as usize));
                        let o = if *desc { o.reverse() } else { o };
                        if o != Ordering::Equal {
                            return if o == Ordering::Less { a } else { b };
                        }
                    }
                    a
                })
                .unwrap_or(NONE)
            })
            .collect();
        let parent =
            j.on.iter()
                .find_map(|o| {
                    if let Expr::Col { alias, .. } = &o.1 {
                        self.alias(alias)
                    } else {
                        None
                    }
                })
                .unwrap_or(0);
        let depth = self.nodes[parent].depth + 1;
        self.nodes.push(Node {
            alias: j.alias.clone(),
            table: t,
            parent,
            join: Some(j.clone()),
            cost: 0.0,
            depth,
            link: None,
        });
        self.rows.push(rows);
        Some(self.nodes.len() - 1)
    }
    pub fn value(&self, db: &Db, node: usize, c: usize, i: usize) -> Value {
        match self.rows[node][i] {
            NONE => Value::Null,
            r => db.cell(self.nodes[node].table, c, r as usize),
        }
    }
    pub fn keys(&self, db: &Db, e: &Expr) -> Vec<Key> {
        if let Expr::Col { alias, column } = e {
            if let Some(n) = self.alias(alias) {
                if let Some(c) = db.find_col(self.nodes[n].table, column) {
                    let k = db.col(self.nodes[n].table, c);
                    return self.rows[n]
                        .iter()
                        .map(|r| {
                            if *r == NONE {
                                BLANK
                            } else {
                                k.key(*r as usize)
                            }
                        })
                        .collect();
                }
            }
        }
        let s = Scope {
            frame: self.clone(),
            group: None,
        };
        s.eval(db, e).iter().map(key).collect()
    }
    /// The joins an expression needs, in order.
    pub fn joins_for(&self, used: &[String]) -> Vec<Join> {
        let mut need = vec![false; self.nodes.len()];
        for (i, n) in self.nodes.iter().enumerate() {
            need[i] = used.contains(&n.alias);
        }
        for i in (1..self.nodes.len()).rev() {
            if need[i] {
                let mut a = vec![];
                if let Some(j) = &self.nodes[i].join {
                    j.on.iter().for_each(|o| aliases(&o.1, &mut a));
                }
                for (k, n) in self.nodes.iter().enumerate().take(i) {
                    need[k] |= a.contains(&n.alias);
                }
            }
        }
        self.nodes
            .iter()
            .zip(need)
            .filter(|x| x.1)
            .filter_map(|x| x.0.join.clone())
            .collect()
    }
    /// Only these lines, in this order.
    pub fn pick(&self, at: &[usize]) -> Frame {
        Frame {
            n: at.len(),
            nodes: self.nodes.clone(),
            rows: self
                .rows
                .iter()
                .map(|r| at.iter().map(|i| r[*i]).collect())
                .collect(),
            day: at.iter().map(|i| self.day[*i]).collect(),
        }
    }
}
fn consts(p: &Pred) -> Vec<&Pred> {
    match p {
        Pred::All(v) => v.iter().collect(),
        Pred::True => vec![],
        p => vec![p],
    }
}
fn const_of(p: &Pred) -> Option<(&str, &Expr)> {
    match p {
        Pred::Cmp { left, right, .. } => match &**left {
            Expr::Col { column, .. } => Some((column, right)),
            _ => None,
        },
        _ => None,
    }
}

pub fn aliases(e: &Expr, out: &mut Vec<String>) {
    match e {
        Expr::Col { alias, .. } => {
            if !out.contains(alias) {
                out.push(alias.clone())
            }
        }
        Expr::Const(_) | Expr::ReportDate => {}
        Expr::Call { args, .. } => args.iter().for_each(|a| aliases(a, out)),
        Expr::Agg {
            of, filter, over, ..
        } => {
            aliases(of, out);
            pred_aliases(filter, out);
            if let Some(o) = over {
                over_aliases(o, out);
            }
        }
        Expr::Case { when, otherwise } => {
            when.iter().for_each(|(p, e)| {
                pred_aliases(p, out);
                aliases(e, out)
            });
            aliases(otherwise, out)
        }
        Expr::Map { of, otherwise, .. } => {
            aliases(of, out);
            if let Some(o) = otherwise {
                aliases(o, out)
            }
        }
    }
}
fn over_aliases(o: &Over, out: &mut Vec<String>) {
    o.on.iter().for_each(|x| aliases(&x.1, out));
    o.joins
        .iter()
        .for_each(|j| j.on.iter().for_each(|x| aliases(&x.1, out)));
}
pub fn pred_aliases(p: &Pred, out: &mut Vec<String>) {
    match p {
        Pred::True => {}
        Pred::All(v) | Pred::Any(v) => v.iter().for_each(|p| pred_aliases(p, out)),
        Pred::Not(p) => pred_aliases(p, out),
        Pred::Cmp { left, right, .. } => {
            aliases(left, out);
            aliases(right, out)
        }
        Pred::In { of, .. } | Pred::StartsWith { of, .. } | Pred::Contains { of, .. } => {
            aliases(of, out)
        }
        Pred::Blank(e) => aliases(e, out),
        Pred::Exists(o, p) => {
            over_aliases(o, out);
            pred_aliases(p, out)
        }
    }
}

/// The rows of another table each line is tied to: a stretch of a list sorted by key and date.
struct Tied {
    t: usize,
    rows: std::sync::Arc<Keyed>,
    span: Vec<(usize, usize)>,
    /// What the ties do not say already.
    rest: Pred,
}
impl Tied {
    fn many(&self) -> usize {
        self.span.iter().map(|x| x.1 - x.0).sum()
    }
}
fn of_row(alias: &str, o: &Over) -> bool {
    alias == "child" || o.joins.iter().any(|j| j.alias == alias)
}
/// Every row of a table once, with the lookups of a fold.
fn whole_table(db: &Db, t: usize, o: &Over) -> Option<Scope> {
    let all = (0..db.rows(t) as u32).collect();
    let mut frame = Frame::new("child", t, all, vec![None; db.rows(t)]);
    for j in &o.joins {
        frame.add_join(db, j)?;
    }
    Some(Scope { frame, group: None })
}
/// Whether the report date, or another fold, is part of it.
fn today(e: &Expr) -> bool {
    match e {
        Expr::ReportDate | Expr::Agg { .. } => true,
        Expr::Col { .. } | Expr::Const(_) => false,
        Expr::Call { args, .. } => args.iter().any(today),
        Expr::Case { when, otherwise } => {
            when.iter().any(|w| today_in(&w.0) || today(&w.1)) || today(otherwise)
        }
        Expr::Map { of, otherwise, .. } => {
            today(of) || otherwise.as_ref().is_some_and(|o| today(o))
        }
    }
}
fn today_in(p: &Pred) -> bool {
    match p {
        Pred::True => false,
        Pred::All(v) | Pred::Any(v) => v.iter().any(today_in),
        Pred::Not(p) => today_in(p),
        Pred::Cmp { left, right, .. } => today(left) || today(right),
        Pred::In { of, .. } | Pred::StartsWith { of, .. } | Pred::Contains { of, .. } => today(of),
        Pred::Blank(e) => today(e),
        Pred::Exists(..) => true,
    }
}
fn days_of(v: &Value) -> Option<i32> {
    use chrono::Datelike;
    v.as_date().map(|d| d.num_days_from_ce())
}
/// Names a fold reads that are neither its rows nor lookups of its own.
fn outer(of: &Expr, filter: &Pred, o: &Over) -> Vec<String> {
    let mut a = vec![];
    aliases(of, &mut a);
    pred_aliases(filter, &mut a);
    o.order_by.iter().for_each(|x| aliases(&x.0, &mut a));
    o.joins
        .iter()
        .for_each(|j| j.on.iter().for_each(|x| aliases(&x.1, &mut a)));
    a.retain(|n| n != "child" && !o.joins.iter().any(|j| j.alias == *n));
    a
}

impl Scope {
    pub fn eval(&self, db: &Db, e: &Expr) -> Vec<Value> {
        let n = self.frame.n;
        match e {
            Expr::Col { alias, column } => {
                let Some(node) = self.frame.alias(alias) else {
                    return vec![Value::Null; n];
                };
                let Some(c) = db.find_col(self.frame.nodes[node].table, column) else {
                    return vec![Value::Null; n];
                };
                (0..n)
                    .map(|i| self.frame.value(db, node, c, i).clone())
                    .collect()
            }
            Expr::Const(v) => vec![v.clone(); n],
            Expr::ReportDate => self
                .frame
                .day
                .iter()
                .map(|d| d.map_or(Value::Null, Value::Date))
                .collect(),
            Expr::Call { f, args } => {
                let a: Vec<Vec<Value>> = args.iter().map(|a| self.eval(db, a)).collect();
                let mut one: Vec<Value> = Vec::with_capacity(a.len());
                (0..n)
                    .map(|i| {
                        one.clear();
                        one.extend(a.iter().map(|c| c[i].clone()));
                        apply(*f, &one)
                    })
                    .collect()
            }
            Expr::Agg {
                f,
                of,
                filter,
                over,
            } => {
                let made;
                let kids = match over {
                    None => match &self.group {
                        Some(k) => k,
                        None => return vec![Value::Null; n],
                    },
                    Some(o) => match self.tied(db, o, filter).and_then(|x| {
                        if let Some(v) = self.swift(db, *f, of, o, &x) {
                            return Some(Err(v));
                        }
                        self.brood(db, o, &outer(of, filter, o), &x, None).map(Ok)
                    }) {
                        Some(Err(v)) => return v,
                        Some(Ok(k)) => {
                            made = k;
                            &made
                        }
                        None => return vec![Value::Null; n],
                    },
                };
                let order = over.as_ref().map(|o| &o.order_by[..]).unwrap_or(&[]);
                fold_kids(db, kids, *f, of, filter, order)
            }
            Expr::Case { when, otherwise } => {
                let mut out = self.eval(db, otherwise);
                for (p, e) in when.iter().rev() {
                    let (t, v) = (self.test(db, p), self.eval(db, e));
                    for (i, x) in v.into_iter().enumerate() {
                        if t[i] {
                            out[i] = x;
                        }
                    }
                }
                out
            }
            Expr::Map {
                of,
                pairs,
                otherwise,
            } => {
                let m: Map<Key, &Value> = pairs.iter().rev().map(|(a, b)| (key(a), b)).collect();
                let v = self.eval(db, of);
                let o = otherwise.as_ref().map(|o| self.eval(db, o));
                v.iter()
                    .enumerate()
                    .map(|(i, x)| {
                        m.get(&key(x))
                            .map(|v| (*v).clone())
                            .unwrap_or_else(|| o.as_ref().map_or(Value::Null, |o| o[i].clone()))
                    })
                    .collect()
            }
        }
    }
    /// What ties the rows of another table to each line: keys, and dates between two bounds.
    fn tied(&self, db: &Db, o: &Over, filter: &Pred) -> Option<Tied> {
        let t = db.table(&o.table)?;
        let cs: Option<Vec<usize>> = o.on.iter().map(|x| db.find_col(t, &x.0)).collect();
        let cs = cs?;
        let keys_of = |e: &Expr| -> Vec<Key> {
            if self.group.is_some() || !matches!(e, Expr::Col { .. }) {
                self.eval(db, e).iter().map(key).collect()
            } else {
                self.frame.keys(db, e)
            }
        };
        let mut keys: Vec<Vec<Key>> = o.on.iter().map(|x| keys_of(&x.1)).collect();
        // conditions that tie a row to its line through a lookup, or to its date, choose the rows
        let own = |e: &Expr| {
            let mut a = vec![];
            aliases(e, &mut a);
            !a.is_empty() && a.iter().all(|a| of_row(a, o))
        };
        let parts = match filter {
            Pred::All(v) => &v[..],
            p => std::slice::from_ref(p),
        };
        let mut by: Option<&Expr> = None;
        let mut lims: Vec<(Op, Vec<Value>)> = vec![];
        let mut ties: Vec<&Expr> = vec![];
        let mut rest = vec![];
        for p in parts {
            if let Pred::Cmp { left, op, right } = p {
                if own(left) && !own(right) && !matches!(**right, Expr::Const(_)) {
                    let day = matches!(
                        &**left,
                        Expr::Call {
                            f: Func::DateOnly,
                            ..
                        }
                    );
                    if day && *op != Op::Ne && by.is_none_or(|b| *b == **left) {
                        by = Some(left);
                        lims.push((*op, self.eval(db, right)));
                        continue;
                    }
                    if !day && *op == Op::Eq {
                        ties.push(left);
                        keys.push(keys_of(right));
                        continue;
                    }
                }
            }
            rest.push(p.clone());
        }
        let plain = by.is_none() && ties.is_empty();
        if cs.is_empty() && plain && self.frame.n * db.rows(t) > 3_000_000 {
            return None;
        }
        let name = if plain {
            format!("{t} {cs:?}")
        } else {
            format!("{t} {cs:?} {ties:?} {by:?} {:?}", o.joins)
        };
        let rows = db.keyed(name, || {
            let mut k: Vec<Vec<Key>> = cs.iter().map(|c| db.col(t, *c).keys().collect()).collect();
            let mut d = None;
            if !plain {
                let s = whole_table(db, t, o)?;
                k.extend(ties.iter().map(|e| s.frame.keys(db, e)));
                d = by.map(|e| s.eval(db, e));
            }
            let all = (0..db.rows(t)).filter_map(|r| {
                let k = if k.is_empty() {
                    1
                } else {
                    joint(k.iter().map(|k| k[r]))
                };
                let d = match &d {
                    None => 0,
                    Some(d) => days_of(&d[r])?,
                };
                (k != BLANK).then_some((k, d, r as u32))
            });
            Some(all.collect())
        })?;
        let span = (0..self.frame.n)
            .map(|i| {
                let key = if keys.is_empty() {
                    1
                } else {
                    joint(keys.iter().map(|k| k[i]))
                };
                let (from, all) = if key == BLANK {
                    (0, &[][..])
                } else {
                    rows.get(key)
                };
                let (mut a, mut b) = (0, all.len());
                for (op, x) in &lims {
                    let Some(x) = days_of(&x[i]) else {
                        b = 0;
                        continue;
                    };
                    let lt = all.partition_point(|d| d.1 < x);
                    let le = all.partition_point(|d| d.1 <= x);
                    match op {
                        Op::Lt => b = b.min(lt),
                        Op::Le => b = b.min(le),
                        Op::Gt => a = a.max(le),
                        Op::Ge => a = a.max(lt),
                        Op::Eq => (a, b) = (a.max(lt), b.min(le)),
                        Op::Ne => {}
                    }
                }
                (from + a.min(b), from + b)
            })
            .collect();
        Some(Tied {
            t,
            rows,
            span,
            rest: and(rest),
        })
    }
    /// Totals and counts of many rows, by running sums: no row is touched twice.
    fn swift(&self, db: &Db, f: AggFunc, of: &Expr, o: &Over, x: &Tied) -> Option<Vec<Value>> {
        let mut a = vec![];
        aliases(of, &mut a);
        pred_aliases(&x.rest, &mut a);
        o.joins
            .iter()
            .for_each(|j| j.on.iter().for_each(|x| aliases(&x.1, &mut a)));
        if !matches!(f, AggFunc::Sum | AggFunc::Count | AggFunc::Avg)
            || x.many() < db.rows(x.t).max(20_000)
            || !a.iter().all(|a| of_row(a, o))
            || today(of)
            || today_in(&x.rest)
        {
            return None;
        }
        let s = whole_table(db, x.t, o)?;
        let (v, ok) = (s.eval(db, of), s.test(db, &x.rest));
        let (mut sum, mut n) = (vec![0.0f64], vec![0u32]);
        for (_, _, r) in &x.rows.0 {
            let r = *r as usize;
            let (mut a, mut b) = (*sum.last().unwrap(), *n.last().unwrap());
            if ok[r] && !v[r].is_blank() {
                let y = number(&v[r]);
                if f == AggFunc::Count || y.is_some() {
                    a += y.unwrap_or(0.0);
                    b += 1;
                }
            }
            sum.push(a);
            n.push(b);
        }
        let out = x.span.iter().map(|(a, b)| {
            let (s, n) = (sum[*b] - sum[*a], n[*b] - n[*a]);
            match f {
                AggFunc::Count => Value::Int(n as i64),
                _ if n == 0 => Value::Null,
                AggFunc::Avg => Value::Num(s / n as f64),
                _ => Value::Num((s * 1e6).round() / 1e6),
            }
        });
        Some(out.collect())
    }
    /// The rows of another table that belong to each line.
    /// `outer`: aliases of the line itself that the fold reads.
    pub fn kids(&self, db: &Db, o: &Over, outer: &[String], filter: &Pred) -> Option<Kids> {
        let x = self.tied(db, o, filter)?;
        self.brood(db, o, outer, &x, None)
    }
    /// The same for at most `most` rows, if need be of some lines only.
    pub fn some_kids(&self, db: &Db, o: &Over, filter: &Pred, most: usize) -> Option<Kids> {
        let x = self.tied(db, o, filter)?;
        self.brood(db, o, &[], &x, Some(most))
    }
    fn brood(
        &self,
        db: &Db,
        o: &Over,
        outer: &[String],
        x: &Tied,
        most: Option<usize>,
    ) -> Option<Kids> {
        let (t, n) = (x.t, self.frame.n);
        let mut out = vec![];
        match most {
            Some(most) if x.many() > most => {
                // lines with not too many rows, from all over the report
                let len = |i: usize| x.span[i].1 - x.span[i].0;
                let light: Vec<usize> = (0..n).filter(|i| len(*i) <= most / 60).collect();
                if light.len() < 40 {
                    return None;
                }
                out = vec![true; n];
                let mut left = most;
                for j in 0..light.len() {
                    let i = light[(j * 7919 + 13) % light.len()];
                    if out[i] && len(i) <= left {
                        out[i] = false;
                        left -= len(i);
                    }
                }
            }
            None if x.many() > 2_000_000 => return None,
            _ => {}
        }
        let mut start = vec![0u32];
        let (mut rows, mut day): (Vec<u32>, _) = (vec![], vec![]);
        for i in 0..n {
            if out.is_empty() || !out[i] {
                let from = rows.len();
                rows.extend(x.rows.0[x.span[i].0..x.span[i].1].iter().map(|x| x.2));
                rows[from..].sort_unstable();
                day.resize(rows.len(), self.frame.day[i]);
            }
            start.push(rows.len() as u32);
        }
        // a filter inside a fold may look back at the line it belongs to
        let mut frame = Frame::new("child", t, rows, day);
        if self.frame.nodes.iter().any(|n| outer.contains(&n.alias)) {
            let line: Vec<u32> = (0..self.frame.n)
                .flat_map(|i| std::iter::repeat_n(i as u32, (start[i + 1] - start[i]) as usize))
                .collect();
            for (n, r) in self
                .frame
                .nodes
                .iter()
                .zip(&self.frame.rows)
                .filter(|x| outer.contains(&x.0.alias))
            {
                frame.nodes.push(Node {
                    depth: 99,
                    ..n.clone()
                });
                frame
                    .rows
                    .push(line.iter().map(|l| r[*l as usize]).collect());
            }
        }
        for j in &o.joins {
            frame.add_join(db, j)?;
        }
        Some(Kids {
            start,
            frame,
            out,
            rest: x.rest.clone(),
        })
    }
    pub fn test(&self, db: &Db, p: &Pred) -> Vec<bool> {
        let n = self.frame.n;
        match p {
            Pred::True => vec![true; n],
            Pred::All(v) => v.iter().fold(vec![true; n], |a, p| {
                a.iter()
                    .zip(self.test(db, p))
                    .map(|(x, y)| *x && y)
                    .collect()
            }),
            Pred::Any(v) => v.iter().fold(vec![false; n], |a, p| {
                a.iter()
                    .zip(self.test(db, p))
                    .map(|(x, y)| *x || y)
                    .collect()
            }),
            Pred::Not(p) => self.test(db, p).into_iter().map(|x| !x).collect(),
            Pred::Cmp { left, op, right } => {
                let (a, b) = (self.eval(db, left), self.eval(db, right));
                a.iter().zip(&b).map(|(x, y)| holds(x, *op, y)).collect()
            }
            Pred::In { of, values } => {
                let s: Set<Key> = values.iter().map(key).collect();
                self.eval(db, of)
                    .iter()
                    .map(|v| !v.is_blank() && s.contains(&key(v)))
                    .collect()
            }
            Pred::Blank(e) => self.eval(db, e).iter().map(|v| v.is_blank()).collect(),
            Pred::StartsWith { of, prefix } => {
                let p = prefix.to_uppercase();
                self.eval(db, of)
                    .iter()
                    .map(|v| show(v).to_uppercase().starts_with(&p))
                    .collect()
            }
            Pred::Contains { of, part } => {
                let p = part.to_uppercase();
                self.eval(db, of)
                    .iter()
                    .map(|v| show(v).to_uppercase().contains(&p))
                    .collect()
            }
            Pred::Exists(o, p) => match self.kids(db, o, &outer(&Expr::ReportDate, p, o), p) {
                Some(k) => {
                    let t = Scope {
                        frame: k.frame.clone(),
                        group: None,
                    }
                    .test(db, p);
                    (0..n).map(|i| k.of(i).any(|j| t[j])).collect()
                }
                None => vec![false; n],
            },
        }
    }
}

pub fn holds(a: &Value, op: Op, b: &Value) -> bool {
    if a.is_blank() || b.is_blank() {
        let same = a.is_blank() && b.is_blank();
        return op == Op::Eq && same || op == Op::Ne && !same;
    }
    match op {
        Op::Eq => key(a) == key(b),
        Op::Ne => key(a) != key(b),
        Op::Lt => cmp(a, b) == Ordering::Less,
        Op::Le => cmp(a, b) != Ordering::Greater,
        Op::Gt => cmp(a, b) == Ordering::Greater,
        Op::Ge => cmp(a, b) != Ordering::Less,
    }
}

pub fn fold_kids(
    db: &Db,
    kids: &Kids,
    f: AggFunc,
    of: &Expr,
    filter: &Pred,
    order: &[(Expr, bool)],
) -> Vec<Value> {
    let inner = Scope {
        frame: kids.frame.clone(),
        group: None,
    };
    let v = inner.eval(db, of);
    let ok = if *filter == Pred::True {
        None
    } else {
        Some(inner.test(db, filter))
    };
    let ord: Vec<(Vec<Value>, bool)> = order.iter().map(|(e, d)| (inner.eval(db, e), *d)).collect();
    (0..kids.start.len() - 1)
        .map(|i| {
            let mut at: Vec<usize> = kids
                .of(i)
                .filter(|j| ok.as_ref().is_none_or(|o| o[*j]))
                .collect();
            if !ord.is_empty() {
                at.sort_by(|a, b| {
                    for (v, desc) in &ord {
                        let o = cmp(&v[*a], &v[*b]);
                        if o != Ordering::Equal {
                            return if *desc { o.reverse() } else { o };
                        }
                    }
                    Ordering::Equal
                });
            }
            fold(f, !order.is_empty(), at.iter().map(|j| &v[*j]))
        })
        .collect()
}
pub fn fold<'v>(f: AggFunc, ordered: bool, mut it: impl Iterator<Item = &'v Value>) -> Value {
    // the first and last row count, blank or not; every other fold skips blanks
    match f {
        AggFunc::First => return it.next().cloned().unwrap_or_default(),
        AggFunc::Last => return it.last().cloned().unwrap_or_default(),
        _ => {}
    }
    let it = it.filter(|v| !v.is_blank());
    match f {
        AggFunc::Count => Value::Int(it.count() as i64),
        AggFunc::CountDistinct => Value::Int(it.map(key).collect::<Set<Key>>().len() as i64),
        AggFunc::Sum | AggFunc::Avg => {
            let (mut s, mut n) = (0.0, 0);
            for v in it {
                if let Some(x) = number(v) {
                    s += x;
                    n += 1;
                }
            }
            match (n, f) {
                (0, _) => Value::Null,
                (_, AggFunc::Avg) => Value::Num(s / n as f64),
                _ => Value::Num(s),
            }
        }
        AggFunc::Min => it.min_by(|a, b| cmp(a, b)).cloned().unwrap_or_default(),
        AggFunc::Max => it.max_by(|a, b| cmp(a, b)).cloned().unwrap_or_default(),
        AggFunc::First | AggFunc::Last => Value::Null,
        AggFunc::JoinText => {
            let mut seen: Set<Key> = Set::default();
            let mut v: Vec<&Value> = it.filter(|v| seen.insert(key(v))).collect();
            if !ordered {
                v.sort_by(|a, b| cmp(a, b));
            }
            let p: Vec<String> = v.into_iter().map(show).collect();
            if p.is_empty() {
                Value::Null
            } else {
                Value::text(p.join(", "))
            }
        }
    }
}

pub const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

pub fn apply(f: Func, a: &[Value]) -> Value {
    let num = |i: usize| a.get(i).and_then(number);
    let int = |i: usize| num(i).map(|x| x.max(0.0) as usize).unwrap_or(0);
    let txt = |i: usize| a.get(i).map(show).unwrap_or_default();
    let text = |s: String| {
        if s.trim().is_empty() {
            Value::Null
        } else {
            Value::text(s.trim())
        }
    };
    let day = |i: usize| a.get(i).and_then(|v| v.as_date());
    let two = |g: fn(f64, f64) -> f64| match (num(0), num(1)) {
        (Some(x), Some(y)) => Value::Num(g(x, y)),
        _ => Value::Null,
    };
    match f {
        Func::Add => two(|x, y| x + y),
        Func::Sub => two(|x, y| x - y),
        Func::Mul => two(|x, y| x * y),
        Func::Div => match (num(0), num(1)) {
            (Some(x), Some(y)) if y != 0.0 => Value::Num(x / y),
            _ => Value::Null,
        },
        Func::Neg => num(0).map_or(Value::Null, |x| Value::Num(-x)),
        Func::Abs => num(0).map_or(Value::Null, |x| Value::Num(x.abs())),
        Func::Round => num(0).map_or(Value::Null, |x| Value::Num(round(x, int(1) as u8))),
        _ if a.first().is_none_or(|v| v.is_blank())
            && !matches!(f, Func::Concat | Func::Coalesce) =>
        {
            Value::Null
        }
        Func::Trim => text(txt(0)),
        Func::Upper => text(txt(0).to_uppercase()),
        Func::Lower => text(txt(0).to_lowercase()),
        Func::Concat => {
            let s: String = a
                .iter()
                .map(|v| match v {
                    Value::Text(t) => t.to_string(),
                    v => show(v),
                })
                .collect();
            if s.is_empty() {
                Value::Null
            } else {
                Value::text(s)
            }
        }
        Func::Left => text(txt(0).chars().take(int(1)).collect()),
        Func::Right => {
            let s: Vec<char> = txt(0).chars().collect();
            text(s[s.len().saturating_sub(int(1))..].iter().collect())
        }
        Func::Mid => text(
            txt(0)
                .chars()
                .skip(int(1).max(1) - 1)
                .take(int(2))
                .collect(),
        ),
        Func::Before => {
            match raw(a, 1).and_then(|s| txt(0).split_once(&*s).map(|x| x.0.to_string())) {
                Some(s) => text(s),
                None => text(txt(0)),
            }
        }
        Func::After => {
            match raw(a, 1).and_then(|s| txt(0).split_once(&*s).map(|x| x.1.to_string())) {
                Some(s) => text(s),
                None => Value::Null,
            }
        }
        Func::PadLeft => {
            let (s, w, p) = (
                txt(0),
                int(1),
                raw(a, 2).and_then(|p| p.chars().next()).unwrap_or(' '),
            );
            let n = s.chars().count();
            Value::text(format!("{}{s}", p.to_string().repeat(w.saturating_sub(n))))
        }
        Func::Len => Value::Int(txt(0).chars().count() as i64),
        Func::ToText => Value::text(txt(0)),
        Func::ToNumber => num(0).map_or(Value::Null, Value::Num),
        Func::DateOnly => day(0).map_or(Value::Null, Value::Date),
        Func::AddDays => match (day(0), num(1)) {
            (Some(d), Some(n)) => d
                .checked_add_signed(Duration::days(n as i64))
                .map_or(Value::Null, Value::Date),
            _ => Value::Null,
        },
        Func::DaysBetween => match (day(0), day(1)) {
            (Some(x), Some(y)) => Value::Int((x - y).num_days()),
            _ => Value::Null,
        },
        Func::Year => day(0).map_or(Value::Null, |d| Value::Int(d.year() as i64)),
        Func::Month => day(0).map_or(Value::Null, |d| Value::Int(d.month() as i64)),
        Func::Day => day(0).map_or(Value::Null, |d| Value::Int(d.day() as i64)),
        Func::TimeText => match (&a[0], raw(a, 1).and_then(|f| Clock::of(&f))) {
            (Value::DateTime(t), Some(form)) => Value::text(form.write(*t)),
            _ => Value::Null,
        },
        Func::MonthName => day(0).map_or(Value::Null, |d| Value::text(MONTHS[d.month0() as usize])),
        Func::Coalesce => a
            .iter()
            .find(|v| !v.is_blank())
            .cloned()
            .unwrap_or_default(),
        Func::NullIf => {
            if a.len() > 1 && (key(&a[0]) == key(&a[1])) {
                Value::Null
            } else {
                a[0].clone()
            }
        }
    }
}
fn raw(a: &[Value], i: usize) -> Option<String> {
    match a.get(i)? {
        Value::Text(t) => Some(t.to_string()),
        v => Some(show(v)),
    }
}
