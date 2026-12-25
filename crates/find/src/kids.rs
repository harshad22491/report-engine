//! Values folded out of many rows: sums and counts with the filter nobody wrote down, first and last rows.
use crate::base::*;
use crate::cell::*;
use crate::lab::*;
use crate::links::{self, Src};
use crate::reg::*;
use crate::scope::*;
use crate::weigh;
use model::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

pub struct KidSet {
    pub over: Option<Over>,
    pub base: Pred,
    pub kids: Kids,
    /// Rows that pass `base`.
    pub ok: Vec<bool>,
    pub cost: f32,
    pub cats: Vec<Cat>,
    plain: OnceLock<Vec<Measure>>,
    pairs: OnceLock<Vec<Measure>>,
    long: OnceLock<Vec<weigh::Long>>,
    /// Bytes held here, taken from the room all sets share.
    held: Held,
}
/// Gives its bytes back when it goes.
struct Held {
    room: Arc<AtomicUsize>,
    own: AtomicUsize,
}
impl Held {
    /// Whether so many bytes more still fit; then they are taken.
    fn take(&self, bytes: usize, most: usize) -> bool {
        if self.room.load(Ordering::Relaxed) + bytes > most {
            return false;
        }
        self.room.fetch_add(bytes, Ordering::Relaxed);
        self.own.fetch_add(bytes, Ordering::Relaxed);
        true
    }
}
impl Drop for Held {
    fn drop(&mut self) {
        self.room
            .fetch_sub(self.own.load(Ordering::Relaxed), Ordering::Relaxed);
    }
}
/// What the sets of rows may hold together, and with the products of their columns.
const ROOM: usize = 420_000_000;
const ROOM_DEEP: usize = 700_000_000;
/// A column of few words, to filter by.
pub struct Cat {
    pub expr: Expr,
    pub ids: Vec<u8>,
    pub values: Vec<Value>,
    pub cost: f32,
}
pub struct Measure {
    pub expr: Expr,
    pub v: Vec<f64>,
    pub count: bool,
    pub cost: f32,
}

/// Columns with few different values among the rows of a frame.
pub fn cats(db: &Db, frame: &Frame, root: usize, dear: f32) -> Vec<Cat> {
    let mut out: Vec<Cat> = vec![];
    for (i, node) in frame.nodes.iter().enumerate() {
        if node.depth >= 90 || node.depth > 2 || node.cost > dear || i < root {
            continue;
        }
        for c in 0..db.width(node.table) {
            let col_ = db.col(node.table, c);
            if col_.date || db.distinct(node.table, c) > 4000 || col_.numeric && !col_.whole {
                continue;
            }
            // through a lookup the code itself is as good as its key
            if node.link.as_ref().is_some_and(|l| {
                l.on.iter()
                    .any(|(k, s)| *k == c && matches!(s, Src::Col(_)))
            }) {
                continue;
            }
            let mut seen: Map<Key, u8> = Map::default();
            let mut values = vec![];
            let mut ids = Vec::with_capacity(frame.n);
            let mut blank = false;
            for j in 0..frame.n {
                let k = match frame.rows[i][j] {
                    NONE => BLANK,
                    r => col_.key(r as usize),
                };
                blank |= k == BLANK;
                let next = seen.len();
                let id = *seen.entry(k).or_insert(next.min(40) as u8);
                if id as usize == values.len() {
                    values.push(frame.value(db, i, c, j).clone());
                }
                if seen.len() > 30 {
                    break;
                }
                ids.push(id);
            }
            if seen.len() < 2 || seen.len() > 30 {
                continue;
            }
            let _ = blank;
            if out
                .iter()
                .any(|o| same_split(&o.ids, &ids) && o.values.len() == values.len())
            {
                continue;
            }
            out.push(Cat {
                expr: col(&node.alias, db.name(node.table, c)),
                ids,
                values,
                cost: node.cost + 1.0 + c as f32 * 0.02,
            });
        }
    }
    out.sort_by(|a, b| a.cost.total_cmp(&b.cost));
    out.truncate(60);
    out
}
fn same_split(a: &[u8], b: &[u8]) -> bool {
    a == b
}
/// `expr` is one of the kept values, in the shortest way to say it.
pub fn one_of(cat: &Cat, keep: &[bool]) -> Pred {
    // a yes or no is said as the condition itself
    if let Expr::Case { when, otherwise } = &cat.expr {
        if let ([(p, Expr::Const(yes))], Expr::Const(_)) = (&when[..], &**otherwise) {
            let mut kept = cat.values.iter().zip(keep).filter(|x| *x.1).map(|x| x.0);
            if let (Some(v), None) = (kept.next(), kept.next()) {
                return if v == yes {
                    p.clone()
                } else {
                    Pred::Not(Box::new(p.clone()))
                };
            }
        }
    }
    let said = |want: bool| -> (Vec<Value>, bool) {
        let v: Vec<Value> = cat
            .values
            .iter()
            .zip(keep)
            .filter(|x| *x.1 == want)
            .map(|x| x.0.clone())
            .collect();
        let blank = v.iter().any(|x| x.is_blank());
        (v.into_iter().filter(|x| !x.is_blank()).collect(), blank)
    };
    let list = |v: Vec<Value>, blank: bool| {
        let e = || Box::new(cat.expr.clone());
        let mut p = vec![];
        if v.len() == 1 {
            p.push(cmp_pred(
                cat.expr.clone(),
                Op::Eq,
                Expr::Const(v[0].clone()),
            ));
        } else if !v.is_empty() {
            p.push(Pred::In { of: e(), values: v });
        }
        if blank {
            p.push(Pred::Blank(e()));
        }
        if p.len() == 1 {
            p.pop().unwrap()
        } else {
            Pred::Any(p)
        }
    };
    if let Expr::Case { when, .. } = &cat.expr {
        // the two sides of nought
        let p = when[0].0.clone();
        let first = cat
            .values
            .iter()
            .position(|v| Expr::Const(v.clone()) == when[0].1)
            == Some(0);
        return if keep[0] == first {
            p
        } else {
            Pred::Not(Box::new(p))
        };
    }
    let (kv, kb) = said(true);
    let (dv, db) = said(false);
    if dv.len() + (db as usize) < kv.len() + kb as usize || dv.is_empty() && db {
        if dv.len() == 1 && !db {
            return cmp_pred(cat.expr.clone(), Op::Ne, Expr::Const(dv[0].clone()));
        }
        return Pred::Not(Box::new(list(dv, db)));
    }
    list(kv, kb)
}

/// Money in and money out in one column, told apart by the sign.
fn signs(db: &Db, fr: &Frame) -> Vec<Cat> {
    let t = fr.nodes[0].table;
    let mut out = vec![];
    for c in (0..db.width(t)).filter(|c| db.col(t, *c).numeric && !db.col(t, *c).code) {
        let x: Vec<f64> = (0..fr.n)
            .map(|j| number(&fr.value(db, 0, c, j)).unwrap_or(f64::NAN))
            .collect();
        let below = x.iter().filter(|x| **x < 0.0).count();
        if below * 50 < x.len() || below * 50 > x.len() * 49 {
            continue;
        }
        let e = col(&fr.nodes[0].alias, db.name(t, c));
        let p = cmp_pred(e, Op::Lt, Expr::Const(Value::Int(0)));
        let (minus, plus) = (Value::text("-"), Value::text("+"));
        out.push(Cat {
            expr: Expr::Case {
                when: vec![(p, Expr::Const(minus.clone()))],
                otherwise: Box::new(Expr::Const(plus.clone())),
            },
            ids: x.iter().map(|x| !(*x < 0.0) as u8).collect(),
            values: vec![minus, plus],
            cost: 2.0 + c as f32 * 0.02,
        });
    }
    out.truncate(3);
    out
}
/// Whether a date of the row is the same day as one of the record it hangs on: its first step, its last.
fn same_days(db: &Db, fr: &Frame) -> Vec<Cat> {
    let mut out = vec![];
    let t = fr.nodes[0].table;
    let own: Vec<usize> = (0..db.width(t))
        .filter(|c| db.col(t, *c).date)
        .take(4)
        .collect();
    for (i, node) in fr.nodes.iter().enumerate().skip(1) {
        if node.depth > 1 || node.cost > 9.0 {
            continue;
        }
        for c in (0..db.width(node.table))
            .filter(|c| db.col(node.table, *c).date)
            .take(4)
        {
            for o in &own {
                let ids: Vec<u8> = (0..fr.n)
                    .map(|j| {
                        let d = fr.value(db, 0, *o, j).as_date();
                        (d.is_some() && d == fr.value(db, i, c, j).as_date()) as u8
                    })
                    .collect();
                let yes = ids.iter().filter(|x| **x == 1).count();
                if yes * 20 < fr.n || yes * 20 > fr.n * 19 {
                    continue;
                }
                let day =
                    |a: &str, t: usize, c: usize| call(Func::DateOnly, vec![col(a, db.name(t, c))]);
                let p = cmp_pred(
                    day(&fr.nodes[0].alias, t, *o),
                    Op::Eq,
                    day(&node.alias, node.table, c),
                );
                let (n, y) = (Value::text("-"), Value::text("+"));
                out.push(Cat {
                    expr: Expr::Case {
                        when: vec![(p, Expr::Const(y.clone()))],
                        otherwise: Box::new(Expr::Const(n.clone())),
                    },
                    ids,
                    values: vec![n, y],
                    cost: node.cost + 3.0,
                });
            }
        }
    }
    out.truncate(6);
    out
}
/// First day of the month of the report date.
pub fn month_start() -> Expr {
    call(
        Func::AddDays,
        vec![
            Expr::ReportDate,
            call(
                Func::Sub,
                vec![
                    Expr::Const(Value::Int(1)),
                    call(Func::Day, vec![Expr::ReportDate]),
                ],
            ),
        ],
    )
}

impl KidSet {
    fn new(db: &Db, over: Option<Over>, kids: Kids, base: Pred, cost: f32) -> KidSet {
        let ok = vec![true; kids.frame.n];
        let mut s = KidSet {
            over,
            base,
            kids,
            ok,
            cost,
            cats: vec![],
            plain: OnceLock::new(),
            pairs: OnceLock::new(),
            long: OnceLock::new(),
            held: Held {
                room: db.room.clone(),
                own: AtomicUsize::new(0),
            },
        };
        s.cats = cats(db, &s.kids.frame, 0, 12.0);
        s.cats.extend(signs(db, &s.kids.frame));
        s.cats.extend(same_days(db, &s.kids.frame));
        let fr = &s.kids.frame;
        s.held.take(
            fr.n * (fr.nodes.len() * 4 + s.cats.len() + 60 + s.figures(db) * 8),
            usize::MAX,
        );
        s
    }
    /// How many columns can be added up.
    fn figures(&self, db: &Db) -> usize {
        let near = self
            .kids
            .frame
            .nodes
            .iter()
            .filter(|n| n.depth <= 1 && n.cost <= 9.0);
        near.map(|n| {
            (0..db.width(n.table))
                .filter(|c| {
                    let k = db.col(n.table, *c);
                    k.numeric && !k.code && k.min != k.max && !links::refers(db, n.table, *c)
                })
                .count()
        })
        .sum()
    }
    /// The fold as an expression, with the joins it needs.
    pub fn agg(&self, f: AggFunc, of: Expr, filter: Pred, order: Vec<(Expr, bool)>) -> Expr {
        let filter = and(vec![self.base.clone(), filter]);
        let mut used = vec![];
        aliases(&of, &mut used);
        pred_aliases(&filter, &mut used);
        order.iter().for_each(|o| aliases(&o.0, &mut used));
        let over = self.over.clone().map(|mut o| {
            let own: Vec<String> = self
                .kids
                .frame
                .nodes
                .iter()
                .filter(|n| n.depth < 90)
                .map(|n| n.alias.clone())
                .collect();
            o.joins = self
                .kids
                .frame
                .joins_for(&used)
                .into_iter()
                .filter(|j| own.contains(&j.alias))
                .collect();
            o.order_by = order;
            Box::new(o)
        });
        Expr::Agg {
            f,
            of: Box::new(of),
            filter,
            over,
        }
    }
    /// Columns of many words, to find one word in.
    pub fn long(&self, db: &Db) -> &[weigh::Long] {
        self.long.get_or_init(|| weigh::long(db, &self.kids.frame))
    }
    /// What can be added up over these rows: single columns, or products of two.
    pub fn some(&self, db: &Db, deep: bool) -> &[Measure] {
        let plain = self.plain.get_or_init(|| {
            let v = self.measures(db, self.over.is_none() || self.cost < 9.0);
            let more = v.len().saturating_sub(self.figures(db));
            self.held.take(more * self.kids.frame.n * 8, usize::MAX);
            v
        });
        if deep {
            self.pairs.get_or_init(|| {
                let k = self.multiplied(plain).len();
                let bytes = k * k.saturating_sub(1) / 2 * self.kids.frame.n * 8;
                if self.held.take(bytes, ROOM_DEEP) {
                    self.products(plain)
                } else {
                    vec![]
                }
            })
        } else {
            plain
        }
    }
    pub fn measures(&self, db: &Db, nested: bool) -> Vec<Measure> {
        let fr = &self.kids.frame;
        let mut out = vec![Measure {
            expr: Expr::Const(Value::Int(1)),
            v: vec![1.0; fr.n],
            count: true,
            cost: 0.0,
        }];
        for (i, node) in fr.nodes.iter().enumerate() {
            if node.depth > 1 || node.cost > 9.0 {
                continue;
            }
            for c in 0..db.width(node.table) {
                let k = db.col(node.table, c);
                if !k.numeric
                    || k.code
                    || k.min == k.max
                    || links::refers(db, node.table, c)
                    || (i > 0
                        && node
                            .link
                            .as_ref()
                            .is_some_and(|l| l.on.iter().any(|o| o.0 == c)))
                {
                    continue;
                }
                let v: Vec<f64> = (0..fr.n)
                    .map(|j| number(&fr.value(db, i, c, j)).unwrap_or(f64::NAN))
                    .collect();
                out.push(Measure {
                    expr: col(&node.alias, db.name(node.table, c)),
                    v,
                    count: false,
                    cost: node.cost + 1.0 + c as f32 * 0.02,
                });
            }
        }
        if nested {
            // sums of the rows below each of these rows
            let root = &fr.nodes[0];
            let inner = Scope {
                frame: fr.clone(),
                group: None,
            };
            for l in links::into(db, root.table)
                .iter()
                .filter(|l| l.cost < 9.0)
                .take(4)
            {
                let Some(over) = over_of(db, l, &root.alias) else {
                    continue;
                };
                let Some(k) = inner.kids(db, &over, &[], &Pred::True) else {
                    continue;
                };
                if k.frame.n > 400_000 {
                    continue;
                }
                for c in 0..db.width(l.from) {
                    let x = db.col(l.from, c);
                    if !x.numeric
                        || x.code
                        || x.min == x.max
                        || links::refers(db, l.from, c)
                        || l.on.iter().any(|o| matches!(o.1, Src::Col(a) if a == c))
                    {
                        continue;
                    }
                    let cells: Vec<f64> = k.frame.rows[0]
                        .iter()
                        .map(|r| number(&db.cell(l.from, c, *r as usize)).unwrap_or(0.0))
                        .collect();
                    let v: Vec<f64> = (0..fr.n)
                        .map(|i| {
                            if k.of(i).is_empty() {
                                f64::NAN
                            } else {
                                cells[k.of(i)].iter().sum()
                            }
                        })
                        .collect();
                    let expr = Expr::Agg {
                        f: AggFunc::Sum,
                        of: Box::new(col("child", db.name(l.from, c))),
                        filter: Pred::True,
                        over: Some(Box::new(over.clone())),
                    };
                    out.push(Measure {
                        expr,
                        v,
                        count: false,
                        cost: l.cost + 4.0,
                    });
                }
            }
        }
        out
    }
    /// Quantity times price, where a row holds only the two.
    fn multiplied<'m>(&self, m: &'m [Measure]) -> Vec<&'m Measure> {
        let mut v: Vec<&Measure> = m
            .iter()
            .filter(|m| !m.count && !matches!(m.expr, Expr::Agg { .. }))
            .collect();
        // what only says plus or minus is there to be multiplied with
        let sign = |m: &Measure| {
            m.v.iter().any(|x| *x == -1.0)
                && m.v
                    .iter()
                    .all(|x| x.is_nan() || [-1.0, 0.0, 1.0].contains(x))
        };
        v.sort_by_cached_key(|m| !sign(m));
        v.truncate(12);
        v
    }
    pub fn products(&self, m: &[Measure]) -> Vec<Measure> {
        let m = self.multiplied(m);
        let mut out = vec![];
        for i in 0..m.len() {
            for j in i + 1..m.len() {
                out.push(Measure {
                    expr: call(Func::Mul, vec![m[i].expr.clone(), m[j].expr.clone()]),
                    v: m[i].v.iter().zip(&m[j].v).map(|(a, b)| a * b).collect(),
                    count: false,
                    cost: m[i].cost + m[j].cost + 3.0,
                });
            }
        }
        out
    }
}

fn over_of(db: &Db, l: &links::Link, alias: &str) -> Option<Over> {
    let on: Option<Vec<(String, Expr)>> =
        l.on.iter()
            .map(|(c, s)| match s {
                Src::Col(a) => Some((
                    db.name(l.from, *a).to_string(),
                    col(alias, db.name(l.to, *c)),
                )),
                Src::Const(_) => None,
            })
            .collect();
    Some(Over {
        table: db.raw.tables[l.from].name.clone(),
        on: on?,
        joins: vec![],
        order_by: vec![],
    })
}

/// Rows of other tables that belong to the lines of `scope`. `daily`: the same row stands on many dates,
/// so what belongs to a line also hangs on the date.
pub fn sets(
    db: &Db,
    scope: &Scope,
    daily: bool,
    dates: &[(usize, usize)],
    by: &[Expr],
) -> Vec<KidSet> {
    let mut plan: Vec<(Over, Pred, f32)> = vec![];
    let grouped = scope.group.is_some();
    let mut near: Vec<usize> = (0..scope.frame.nodes.len())
        .filter(|i| scope.frame.nodes[*i].depth <= 1 && scope.frame.nodes[*i].cost < 9.0)
        .take(9)
        .collect();
    if grouped {
        near.clear();
    }
    if daily {
        let monthly = scope
            .frame
            .day
            .iter()
            .flatten()
            .all(|d| chrono::Datelike::day(d) == 1);
        around(db, scope, by, monthly, &mut plan);
        for i in near {
            let node = &scope.frame.nodes[i];
            let most = if i == 0 { 16 } else { 5 };
            for l in links::into(db, node.table)
                .iter()
                .filter(|l| l.cost < 13.0)
                .take(most)
            {
                let Some(over) = over_of(db, l, &node.alias) else {
                    continue;
                };
                let cost = node.cost * 1.5 + l.cost + 2.0;
                let had = plan.len();
                for (d, joins, far) in dates_of(db, l.from) {
                    windows(&mut plan, &over, &d, joins, monthly, cost + far);
                }
                if !monthly {
                    for p in still_open(db, l.from) {
                        plan.push((over.clone(), p, cost + 2.5));
                    }
                }
                if plan.len() == had {
                    plan.push((over.clone(), Pred::True, cost));
                }
                if i > 0 {
                    continue;
                }
                // rows below these: they name the line through the row above them
                for m in links::into(db, l.from)
                    .iter()
                    .filter(|m| m.cost < 9.0)
                    .take(3)
                {
                    let mut fr = Frame::new("child", m.from, vec![], vec![]);
                    let at = fr.follow(db, 0, m);
                    let up = lifted(&fr, at);
                    let ties: Vec<Pred> = over
                        .on
                        .iter()
                        .map(|(c, e)| cmp_pred(col(&up.alias, c), Op::Eq, e.clone()))
                        .collect();
                    let deep = Over {
                        table: db.raw.tables[m.from].name.clone(),
                        on: vec![],
                        joins: vec![up.clone()],
                        order_by: vec![],
                    };
                    let mut own = vec![];
                    for c in 0..db.width(l.from) {
                        let k = db.col(l.from, c);
                        if k.date && k.blanks * 2 <= k.len() {
                            own.push(call(
                                Func::DateOnly,
                                vec![col(&up.alias, db.name(l.from, c))],
                            ));
                        }
                    }
                    for (d, _, _) in dates_of(db, m.from).into_iter().filter(|d| d.1.is_empty()) {
                        own.push(d);
                    }
                    if !monthly {
                        for p in still_open(db, m.from) {
                            let mut v = ties.clone();
                            v.push(p);
                            plan.push((deep.clone(), and(v), cost + m.cost + 5.0));
                        }
                    }
                    for d in own {
                        let from = plan.len();
                        windows(&mut plan, &deep, &d, vec![], monthly, cost + m.cost + 3.0);
                        for p in &mut plan[from..] {
                            let mut v = ties.clone();
                            v.push(p.1.clone());
                            p.1 = and(v);
                        }
                    }
                }
            }
        }
    } else if scope.group.is_none() {
        for i in near {
            let node = &scope.frame.nodes[i];
            let most = if i == 0 { 16 } else { 5 };
            for l in links::into(db, node.table)
                .iter()
                .filter(|l| l.cost < 13.0)
                .take(most)
            {
                if let Some(over) = over_of(db, l, &node.alias) {
                    plan.push((over, Pred::True, node.cost * 1.5 + l.cost + 2.0));
                }
            }
        }
    }
    for (t, c) in dates {
        let over = Over {
            table: db.raw.tables[*t].name.clone(),
            on: vec![(db.name(*t, *c).to_string(), Expr::ReportDate)],
            joins: vec![],
            order_by: vec![],
        };
        plan.push((over, Pred::True, 6.0));
    }
    if scope.group.is_none() && !daily {
        // rows of the same bill and also of the same item: two codes the row and the line share
        let more: Vec<Plan> = plan
            .iter()
            .filter(|p| p.2 < 16.0)
            .take(14)
            .cloned()
            .collect();
        let root = scope.frame.nodes[0].table;
        let mine = links::out_of(db, root);
        for (over, base, cost) in more {
            let Some(t) = db.table(&over.table) else {
                continue;
            };
            for l in links::out_of(db, t)
                .iter()
                .filter(|l| l.on.len() == 1 && l.cost < 9.0)
            {
                let Src::Col(c) = l.on[0].1 else { continue };
                if over.on.iter().any(|o| o.0 == db.name(t, c)) || db.distinct(t, c) < 5 {
                    continue;
                }
                let to = mine.iter().find(|m| {
                    m.to == l.to && m.on.len() == 1 && m.on[0].0 == l.on[0].0 && m.cost < 9.0
                });
                let Some(Src::Col(r)) = to.map(|m| m.on[0].1.clone()) else {
                    continue;
                };
                if over.on.iter().any(|o| o.1 == col("row", db.name(root, r))) {
                    continue;
                }
                let mut o = over.clone();
                o.on.push((db.name(t, c).to_string(), col("row", db.name(root, r))));
                plan.push((o, base.clone(), cost + 2.0));
            }
        }
    }
    plan.sort_by(|a, b| a.2.total_cmp(&b.2));
    let mut seen: Vec<(Over, Pred)> = vec![];
    plan.retain(|p| {
        let new = !seen.iter().any(|s| s.0 == p.0 && s.1 == p.1);
        if new {
            seen.push((p.0.clone(), p.1.clone()));
        }
        new
    });
    plan.truncate(if daily { 90 } else { 70 });
    build(db, scope, &plan)
}
/// Rows of any table that belong to the person, the place, the thing a line of a grouped report stands for:
/// they lead to the same entry through their own lookups.
fn around(db: &Db, scope: &Scope, by: &[Expr], monthly: bool, plan: &mut Vec<Plan>) {
    let Some(g) = &scope.group else { return };
    let fr = &scope.frame;
    // the columns that name the line, with the place they stand in
    let keys: Vec<(usize, usize, &Expr)> = by
        .iter()
        .filter_map(|e| {
            let Expr::Col { alias, column } = e else {
                return None;
            };
            let n = fr.alias(alias)?;
            let c = db.find_col(fr.nodes[n].table, column)?;
            (!db.col(fr.nodes[n].table, c).date).then_some((n, c, e))
        })
        .collect();
    if keys.is_empty() || keys.len() > 3 || keys.len() < by.iter().filter(|e| plain(e)).count() {
        return;
    }
    for (q, &(node, c, e)) in keys.iter().enumerate() {
        // where the name lives, and what must be equal there
        let mut homes: Vec<(usize, Vec<(usize, Expr)>, f32)> = vec![];
        let t = fr.nodes[node].table;
        if node == 0 {
            homes.push((t, vec![(c, e.clone())], 3.0));
            for l in links::out_of(db, t).iter().filter(|l| l.cost < 9.0) {
                if let [(k, Src::Col(a))] = l.on[..] {
                    if a == c {
                        homes.push((l.to, vec![(k, e.clone())], 0.0));
                    }
                }
            }
        } else {
            let rows = g.frame.rows.get(node);
            let one =
                rows.is_some_and(|r| (0..fr.n).all(|l| g.of(l).all(|j| r[j] == r[g.of(l).start])));
            let id: Option<Vec<(usize, Expr)>> = fr.nodes[node].link.as_ref().map(|l| {
                l.on.iter()
                    .map(|(k, _)| (*k, col(&fr.nodes[node].alias, db.name(t, *k))))
                    .collect()
            });
            homes.push(match id.filter(|_| one) {
                Some(id) => (t, id, 0.0),
                None => (t, vec![(c, e.clone())], 0.5),
            });
        }
        for (home, tie, far) in homes {
            // ways that lead there, the nearest first
            let mut ways: Vec<(Vec<&links::Link>, f32)> = vec![];
            for l in links::into(db, home)
                .iter()
                .filter(|l| l.cost < 13.0)
                .take(16)
            {
                ways.push((vec![l], l.cost));
                for m in links::into(db, l.from)
                    .iter()
                    .filter(|m| m.cost < 9.0)
                    .take(6)
                {
                    ways.push((vec![m, l], l.cost + m.cost + 1.0));
                }
            }
            ways.push((vec![], 0.0));
            for (way, cost) in ways {
                let from = way.first().map_or(home, |l| l.from);
                let mut f = Frame::new("child", from, vec![], vec![]);
                let mut at = 0;
                for l in &way {
                    at = f.follow(db, at, l);
                }
                let mut ties: Vec<(Expr, Expr)> = tie
                    .iter()
                    .map(|(k, e)| (col(&f.nodes[at].alias, db.name(home, *k)), e.clone()))
                    .collect();
                // the other names of the line
                let mut all = true;
                for (p, &(node, c, e)) in keys.iter().enumerate() {
                    if p != q {
                        let t = fr.nodes[node].table;
                        match reach(db, &mut f, t, c, node == 0) {
                            Some(x) => ties.push((x, e.clone())),
                            None => all = false,
                        }
                    }
                }
                if !all {
                    continue;
                }
                // the last step is not needed when the code itself is in the row before
                if let Some(l) = way.last().filter(|_| keys.len() == 1) {
                    let own: Option<Vec<usize>> = tie
                        .iter()
                        .map(|(k, _)| {
                            l.on.iter().find_map(|o| match o {
                                (x, Src::Col(a)) if x == k => Some(*a),
                                _ => None,
                            })
                        })
                        .collect();
                    if let Some(own) = own {
                        f.nodes.pop();
                        f.rows.pop();
                        let last = &f.nodes[f.nodes.len() - 1];
                        ties = own
                            .iter()
                            .zip(&tie)
                            .map(|(a, (_, e))| {
                                (col(&last.alias, db.name(last.table, *a)), e.clone())
                            })
                            .collect();
                    }
                }
                let joins: Vec<Join> = f.nodes[1..].iter().filter_map(|n| n.join.clone()).collect();
                let ties: Vec<Pred> = ties
                    .into_iter()
                    .map(|(a, e)| cmp_pred(a, Op::Eq, e))
                    .collect();
                let over = Over {
                    table: db.raw.tables[from].name.clone(),
                    on: vec![],
                    joins,
                    order_by: vec![],
                };
                let cost = cost + far + 2.0;
                let mut days: Vec<(Expr, f32)> = vec![];
                for (i, n) in f.nodes.iter().enumerate().take(2) {
                    for c in 0..db.width(n.table) {
                        let k = db.col(n.table, c);
                        if k.date && k.blanks * 2 <= k.len() && days.len() < 6 {
                            let e = col(&n.alias, db.name(n.table, c));
                            days.push((call(Func::DateOnly, vec![e]), i as f32));
                        }
                    }
                }
                let begun = plan.len();
                for (d, more) in &days {
                    windows(plan, &over, d, vec![], monthly, cost + more);
                }
                if !monthly {
                    for p in still_open(db, from) {
                        plan.push((over.clone(), p, cost + 2.5));
                    }
                }
                if days.is_empty() {
                    plan.push((over.clone(), Pred::True, cost + 1.0));
                }
                for p in &mut plan[begun..] {
                    let mut v = ties.clone();
                    v.push(p.1.clone());
                    p.1 = and(v);
                }
            }
        }
    }
}
fn plain(e: &Expr) -> bool {
    matches!(e, Expr::Col { .. })
}
/// The column `c` of table `t` seen from one of the places already there, or one step on.
fn reach(db: &Db, f: &mut Frame, t: usize, c: usize, own: bool) -> Option<Expr> {
    let name = db.name(t, c).to_string();
    if let Some(n) = f.nodes.iter().find(|n| n.table == t) {
        return Some(col(&n.alias, &name));
    }
    for i in 0..f.nodes.len() {
        let from = f.nodes[i].table;
        for l in links::out_of(db, from).iter().filter(|l| l.cost < 9.0) {
            if l.to == t && !own {
                let at = f.follow(db, i, l);
                return Some(col(&f.nodes[at].alias, &name));
            }
            // a code both tables look up in the same place
            if let ([(k, Src::Col(a))], true) = (&l.on[..], own) {
                let same = links::out_of(db, t).iter().any(|m| {
                    m.to == l.to && matches!(&m.on[..], [(x, Src::Col(y))] if x == k && *y == c)
                });
                if same {
                    return Some(col(&f.nodes[i].alias, db.name(from, *a)));
                }
            }
        }
    }
    None
}
/// A lookup under a name that cannot be mistaken for one of the line's own.
fn lifted(fr: &Frame, at: usize) -> Join {
    let mut j = fr.nodes[at].join.clone().unwrap();
    let old = std::mem::take(&mut j.alias);
    j.alias = format!("of_{old}");
    let name = |a: &str| {
        if a == old {
            format!("of_{old}")
        } else {
            a.to_string()
        }
    };
    rename_pred(&mut j.filter, &name);
    j
}
fn rename_pred(p: &mut Pred, name: &dyn Fn(&str) -> String) {
    match p {
        Pred::All(v) | Pred::Any(v) => v.iter_mut().for_each(|p| rename_pred(p, name)),
        Pred::Not(p) => rename_pred(p, name),
        Pred::Cmp { left, right, .. } => {
            rename(left, name);
            rename(right, name)
        }
        Pred::In { of, .. } | Pred::Blank(of) => rename(of, name),
        _ => {}
    }
}
/// The dates of a table's rows: their own, or those of what they belong to.
fn dates_of(db: &Db, t: usize) -> Vec<(Expr, Vec<Join>, f32)> {
    let good = |t: usize, c: &usize| {
        let k = db.col(t, *c);
        k.date && k.blanks * 2 <= k.len()
    };
    let mut out: Vec<(Expr, Vec<Join>, f32)> = (0..db.width(t))
        .filter(|c| good(t, c))
        .map(|c| {
            (
                call(Func::DateOnly, vec![col("child", db.name(t, c))]),
                vec![],
                c as f32 * 0.02,
            )
        })
        .collect();
    for l in links::out_of(db, t).iter().filter(|l| l.cost < 9.0).take(6) {
        let mut fr = Frame::new("child", t, vec![], vec![]);
        let at = fr.follow(db, 0, l);
        let j = lifted(&fr, at);
        // a list of things has no day of its own
        if db.rows(l.to) * 40 < db.rows(t) {
            continue;
        }
        for c in (0..db.width(l.to)).filter(|c| good(l.to, c)) {
            let e = call(Func::DateOnly, vec![col(&j.alias, db.name(l.to, c))]);
            out.push((e, vec![j.clone()], l.cost + 1.0));
        }
    }
    out.truncate(6);
    out
}
/// Rows that had begun and not ended by the end of the report date, for tables with a beginning and an end.
fn still_open(db: &Db, t: usize) -> Vec<Pred> {
    let dates: Vec<usize> = (0..db.width(t))
        .filter(|c| db.col(t, *c).date)
        .take(6)
        .collect();
    let n = db.rows(t);
    let step = (n / 400).max(1);
    let mut out = vec![];
    for &a in &dates {
        for &b in dates.iter().filter(|b| **b != a) {
            let (mut both, mut after, mut later) = (0, 0, 0);
            for r in (0..n).step_by(step) {
                if let (Some(x), Some(y)) = (db.cell(t, a, r).as_date(), db.cell(t, b, r).as_date())
                {
                    both += 1;
                    after += (y >= x) as usize;
                    later += (y > x) as usize;
                }
            }
            if both < 10 || after * 100 < both * 97 || later * 3 < both {
                continue;
            }
            let day = |c: usize| call(Func::DateOnly, vec![col("child", db.name(t, c))]);
            let gone = cmp_pred(day(b), Op::Le, Expr::ReportDate);
            out.push(and(vec![
                cmp_pred(day(a), Op::Le, Expr::ReportDate),
                Pred::Not(Box::new(gone)),
            ]));
        }
    }
    out.truncate(4);
    out
}
/// The rows of the report date, up to it, before it, since the first of the month.
fn windows(
    plan: &mut Vec<Plan>,
    over: &Over,
    d: &Expr,
    joins: Vec<Join>,
    monthly: bool,
    cost: f32,
) {
    let mut over = over.clone();
    over.joins.extend(joins);
    let day = |op, e: Expr| cmp_pred(d.clone(), op, e);
    if monthly {
        // the report date is the first of the month
        let later = |n: i64| {
            let k = Expr::Const(Value::Int(n));
            call(Func::AddDays, vec![Expr::ReportDate, k])
        };
        let back = call(Func::Day, vec![later(31)]);
        let one = Expr::Const(Value::Int(1));
        let next = call(
            Func::AddDays,
            vec![later(31), call(Func::Sub, vec![one, back])],
        );
        let from = day(Op::Ge, Expr::ReportDate);
        let to = day(Op::Lt, next);
        plan.push((over.clone(), and(vec![from, to.clone()]), cost + 1.0));
        plan.push((over.clone(), to, cost + 2.0));
        plan.push((over, day(Op::Lt, Expr::ReportDate), cost + 2.5));
        return;
    }
    let mut same = over.clone();
    match d {
        Expr::Call { args, .. } if matches!(&args[0], Expr::Col { alias, .. } if alias == "child") =>
        {
            if let Expr::Col { column, .. } = &args[0] {
                same.on.push((column.clone(), Expr::ReportDate));
            }
            plan.push((same, Pred::True, cost + 1.0));
        }
        _ => plan.push((same, day(Op::Eq, Expr::ReportDate), cost + 1.0)),
    }
    // all that came before is much to look through: what is near and of the day comes first
    plan.push((over.clone(), day(Op::Le, Expr::ReportDate), cost + 4.0));
    plan.push((over.clone(), day(Op::Lt, Expr::ReportDate), cost + 5.0));
    let from = day(Op::Ge, month_start());
    plan.push((
        over,
        and(vec![day(Op::Le, Expr::ReportDate), from]),
        cost + 3.0,
    ));
}
type Plan = (Over, Pred, f32);
fn build(db: &Db, scope: &Scope, plan: &[Plan]) -> Vec<KidSet> {
    // a row looked at costs some hundred bytes with its lookups and figures: the nearest tables get the most
    let each = |t: usize| {
        let k = (0..db.width(t)).filter(|c| {
            let k = db.col(t, *c);
            k.numeric && !k.code && k.min != k.max
        });
        200 + k.count() * 8
    };
    let mut out: Vec<KidSet> = vec![];
    for part in plan.chunks(8) {
        let left = ROOM.saturating_sub(db.room.load(Ordering::Relaxed));
        if left < ROOM / 50 {
            break;
        }
        let sets = par(part.len(), |i| {
            if db.time.late() {
                return None;
            }
            let (over, base, cost) = &part[i];
            let most = left / 6 / each(db.table(&over.table)?);
            let mut k = scope.some_kids(db, over, base, most.clamp(6_000, 220_000))?;
            k.strain(db);
            if k.frame.n == 0 {
                return None;
            }
            widen(db, &mut k.frame, 2, 14, 11.0);
            Some(KidSet::new(db, Some(over.clone()), k, base.clone(), *cost))
        });
        out.extend(sets.into_iter().flatten());
    }
    out
}
/// The report's own table from the start, or from the first of the month, up to the report date: all of it,
/// or the rows that share a person, an item, a place with the line.
pub fn running(db: &Db, scope: &Scope, rule: &RowRule) -> Vec<KidSet> {
    let Some(d) = rule
        .day
        .as_ref()
        .filter(|d| !matches!(d.date, Expr::Const(_)))
    else {
        return vec![];
    };
    let Some(t) = db.table(&rule.table) else {
        return vec![];
    };
    let name = |a: &str| {
        if a == "row" {
            "child".to_string()
        } else {
            format!("run_{a}")
        }
    };
    let mut used = vec![];
    aliases(&d.date, &mut used);
    let joins: Vec<Join> = scope
        .frame
        .joins_for(&used)
        .into_iter()
        .map(|mut j| {
            j.alias = name(&j.alias);
            j.on.iter_mut().for_each(|x| rename(&mut x.1, &name));
            j
        })
        .collect();
    let mut date = d.date.clone();
    rename(&mut date, &name);
    if !matches!(
        date,
        Expr::Call {
            f: Func::DateOnly,
            ..
        }
    ) {
        date = call(Func::DateOnly, vec![date]);
    }
    let day = |op| cmp_pred(date.clone(), op, Expr::ReportDate);
    // columns every row of a line shares
    let same = |c: usize| {
        let k = db.col(t, c);
        scope.group.as_ref().is_none_or(|g| {
            let r = &g.frame.rows[0];
            (0..scope.frame.n).all(|i| {
                let mut x = g.of(i).map(|j| k.key(r[j] as usize));
                x.next().is_none_or(|a| x.all(|b| a == b))
            })
        })
    };
    let mut by: Vec<Vec<usize>> = vec![vec![]];
    for l in links::out_of(db, t).iter().filter(|l| l.cost < 11.0) {
        let c: Vec<usize> =
            l.on.iter()
                .filter_map(|o| if let Src::Col(c) = o.1 { Some(c) } else { None })
                .collect();
        if c.len() == l.on.len() && !by.contains(&c) && c.iter().all(|c| same(*c)) && by.len() < 7 {
            by.push(c);
        }
    }
    let mut plan: Vec<Plan> = vec![];
    for c in by {
        let over = Over {
            table: rule.table.clone(),
            on: c
                .iter()
                .map(|c| (db.name(t, *c).to_string(), col("row", db.name(t, *c))))
                .collect(),
            joins: joins.clone(),
            order_by: vec![],
        };
        let cost = 9.0 + c.len() as f32;
        let from = cmp_pred(date.clone(), Op::Ge, month_start());
        plan.push((over.clone(), and(vec![day(Op::Le), from]), cost));
        plan.push((over.clone(), day(Op::Le), cost));
        plan.push((over, day(Op::Lt), cost + 1.0));
    }
    build(db, scope, &plan)
}
fn rename(e: &mut Expr, name: &dyn Fn(&str) -> String) {
    match e {
        Expr::Col { alias, .. } => *alias = name(alias),
        Expr::Call { args, .. } => args.iter_mut().for_each(|a| rename(a, name)),
        _ => {}
    }
}
/// Plain totals of a set, for sums with other columns.
pub fn totals(db: &Db, k: &KidSet, lines: usize) -> Vec<(Expr, f32, Vec<f64>)> {
    k.measures(db, false)
        .iter()
        .map(|m| {
            let v = (0..lines)
                .map(|i| {
                    if !k.kids.has(i) {
                        return f64::NAN;
                    }
                    let r = k.kids.of(i).filter(|j| k.ok[*j] && !m.v[*j].is_nan());
                    r.map(|j| m.v[j]).sum()
                })
                .collect();
            let f = if m.count {
                AggFunc::Count
            } else {
                AggFunc::Sum
            };
            let e = call(
                Func::Coalesce,
                vec![
                    k.agg(f, m.expr.clone(), Pred::True, vec![]),
                    Expr::Const(Value::Int(0)),
                ],
            );
            (e, k.cost + m.cost + 3.0, v)
        })
        .collect()
}
pub fn group_set(db: &Db, scope: &Scope) -> Option<KidSet> {
    scope
        .group
        .as_ref()
        .map(|g| KidSet::new(db, None, g.clone(), Pred::True, 1.0))
}

pub struct Found {
    pub f: AggFunc,
    pub of: Expr,
    pub filter: Vec<(Pred, f32)>,
    pub scale: f64,
    pub hits: f64,
    pub cost: f32,
}
pub const SCALES: [f64; 6] = [1.0, 1e-3, 1e-2, 1e3, 1e-5, 0.1];

/// The filter under which the sum of `m` over each line's rows gives `y`. Dropping rows only makes a sum
/// smaller, so every condition that never takes the sum below the book's figure is a step the right way.
pub fn sum_with_filter(
    k: &KidSet,
    lines: &[usize],
    y: &[f64],
    dec: u8,
    m: &Measure,
    start: &[usize],
) -> Option<Found> {
    let _ = start;
    let n = lines.len();
    let falls = m.v.iter().all(|v| !(*v < 0.0));
    let mut on: Vec<bool> = k.ok.clone();
    let total = |on: &[bool]| -> Vec<f64> {
        lines
            .iter()
            .map(|l| {
                k.kids
                    .of(*l)
                    .filter(|j| on[*j] && !m.v[*j].is_nan())
                    .map(|j| m.v[j])
                    .sum()
            })
            .collect()
    };
    let x0 = total(&on);
    let filled = y.iter().filter(|v| **v != 0.0).count();
    if filled < 2 {
        return None;
    }
    let mut best: Option<Found> = None;
    for scale in SCALES {
        let tol = 0.5 / pow10(dec) * 1.0001;
        let hit = |x: f64, y: f64| (x * scale - y).abs() <= tol + y.abs() * 1e-11;
        let hits = |x: &[f64]| {
            x.iter()
                .zip(y)
                .filter(|(x, y)| hit(**x, **y) && **y != 0.0)
                .count() as f64
                / filled as f64
                * (1.0
                    - 0.5
                        * x.iter()
                            .zip(y)
                            .filter(|(x, y)| !hit(**x, **y) && **y == 0.0)
                            .count() as f64
                        / n as f64)
        };
        let h0 = hits(&x0);
        if scale != 1.0 && m.count {
            break;
        }
        let mut cur = Found {
            f: if m.count {
                AggFunc::Count
            } else {
                AggFunc::Sum
            },
            of: m.expr.clone(),
            filter: vec![],
            scale,
            hits: h0,
            cost: k.cost + m.cost + if scale == 1.0 { 0.0 } else { 3.0 },
        };
        if falls && h0 < 0.995 {
            if scale != 1.0 && x0.iter().zip(y).all(|(x, y)| x * scale > y * 200.0) {
                continue;
            }
            let under = x0
                .iter()
                .zip(y)
                .filter(|(x, y)| **x * scale < **y - tol)
                .count();
            if under * 100 > n * 12 {
                continue;
            }
            let mut x = x0.clone();
            on.clone_from(&k.ok);
            let mut used = vec![false; k.cats.len()];
            for _ in 0..4 {
                let mut step: Option<(f64, f64, usize, Vec<bool>, Vec<f64>, f32)> = None;
                for (ci, cat) in k.cats.iter().enumerate() {
                    if used[ci] {
                        continue;
                    }
                    let w = cat.values.len();
                    let mut s = vec![0f64; n * w];
                    for (li, l) in lines.iter().enumerate() {
                        for j in k.kids.of(*l) {
                            if on[j] && !m.v[j].is_nan() {
                                s[li * w + cat.ids[j] as usize] += m.v[j];
                            }
                        }
                    }
                    let mut keep = vec![true; w];
                    let mut z = x.clone();
                    let mut order: Vec<usize> = (0..w).collect();
                    let weight: Vec<f64> =
                        (0..w).map(|v| (0..n).map(|l| s[l * w + v]).sum()).collect();
                    order.sort_by(|a, b| weight[*b].total_cmp(&weight[*a]));
                    for v in order {
                        let (mut good, mut bad) = (0, 0);
                        for l in 0..n {
                            let q = s[l * w + v];
                            if q != 0.0 {
                                if z[l] * scale < y[l] - tol {
                                    // already short: says nothing
                                } else if (z[l] - q) * scale < y[l] - tol {
                                    bad += 1
                                } else {
                                    good += 1
                                }
                            }
                        }
                        if good > 0 && bad * 20 <= good {
                            keep[v] = false;
                            (0..n).for_each(|l| z[l] -= s[l * w + v]);
                        }
                    }
                    if keep.iter().all(|k| *k) || keep.iter().all(|k| !*k) {
                        continue;
                    }
                    let h = hits(&z);
                    let gap: f64 = z
                        .iter()
                        .zip(y)
                        .map(|(x, y)| ((x * scale - y).max(0.0) / (y.abs() + 1.0)).min(5.0))
                        .sum::<f64>()
                        / n as f64;
                    let words = keep
                        .iter()
                        .filter(|k| **k)
                        .count()
                        .min(keep.iter().filter(|k| !**k).count());
                    let price = cat.cost + 1.0 + words as f32 * 1.5;
                    let b = step.as_ref();
                    if b.is_none_or(|b| {
                        h > b.0 + 0.02
                            || h > b.0 - 0.02
                                && gap + price as f64 * 0.003 < b.1 + b.5 as f64 * 0.003
                    }) {
                        step = Some((h, gap, ci, keep, z, price));
                    }
                }
                let Some((h, _, ci, keep, z, price)) = step else {
                    break;
                };
                // near the end a condition must still put lines right, or it only learns mistakes
                if cur.hits > 0.9 && (h - cur.hits) * (filled as f64) < 1.5 {
                    break;
                }
                used[ci] = true;
                let cat = &k.cats[ci];
                on.iter_mut()
                    .zip(&cat.ids)
                    .for_each(|(o, id)| *o &= keep[*id as usize]);
                cur.filter.push((one_of(cat, &keep), price));
                cur.cost += price;
                cur.hits = h;
                x = z;
                if h > 0.995 {
                    break;
                }
            }
        }
        if cur.hits > 0.5
            && best
                .as_ref()
                .is_none_or(|b| cur.hits - cur.cost as f64 * 0.001 > b.hits - b.cost as f64 * 0.001)
        {
            let done = cur.hits > 0.97;
            best = Some(cur);
            if done {
                break;
            }
        }
    }
    best
}

/// Tries every fold on every goal that is a number. Works on a sample of the lines; the caller weighs what comes back.
pub fn numbers(
    lab: &Lab,
    sets: &[KidSet],
    lines: &[usize],
    goals: &[(&Goal, Vec<usize>)],
    deep: bool,
) -> Vec<(usize, Expr, f32, f64)> {
    let one = |si: usize| {
        if lab.db.time.late() {
            return vec![];
        }
        let k = &sets[si];
        let mut out: Vec<(usize, Expr, f32, f64)> = vec![];
        let plain = k.some(lab.db, false);
        let ms = k.some(lab.db, deep);
        for (gi, (g, at)) in goals.iter().enumerate() {
            if g.fld.is != Is::Number {
                continue;
            }
            let at: Vec<usize> = at.iter().copied().filter(|l| k.kids.has(*l)).collect();
            if at.len() < 5 {
                continue;
            }
            let y: Vec<f64> = at
                .iter()
                .map(|l| number(&g.y[lines[*l]]).unwrap_or(0.0))
                .collect();
            // a first look at few lines, and not at millions of rows
            let mut few: Vec<usize> = (0..at.len()).step_by((at.len() / 36).max(1)).collect();
            let size = |i: &usize| k.kids.of(at[*i]).len();
            if few.iter().map(size).sum::<usize>() > 9_000 {
                few.sort_by_key(size);
                let mut sum = 0;
                let mut n = 0;
                few.retain(|i| {
                    sum += size(i);
                    n += 1;
                    n <= 12 || sum <= 9_000
                });
                few.sort_unstable();
            }
            let (fa, fy): (Vec<usize>, Vec<f64>) = few.iter().map(|i| (at[*i], y[*i])).unzip();
            for m in ms {
                if m.count && g.fld.dec > 0 {
                    continue;
                }
                if sum_with_filter(k, &fa, &fy, g.fld.dec, m, &[]).is_none() {
                    continue;
                }
                if let Some(f) = sum_with_filter(k, &at, &y, g.fld.dec, m, &[]) {
                    let e = k.agg(
                        f.f,
                        f.of.clone(),
                        and(f.filter.iter().map(|x| x.0.clone()).collect()),
                        vec![],
                    );
                    out.push((gi, scaled(e, f.scale), f.cost + 3.0, f.hits));
                }
            }
            if deep {
                continue;
            }
            // the greatest, the least, how many different
            for m in plain
                .iter()
                .filter(|m| !m.count && matches!(m.expr, Expr::Col { .. }))
            {
                for f in [AggFunc::Max, AggFunc::Min, AggFunc::Avg] {
                    let (mut hit, mut n) = (0, 0);
                    for (l, y) in fa.iter().zip(&fy) {
                        let it = k
                            .kids
                            .of(*l)
                            .filter(|j| k.ok[*j] && !m.v[*j].is_nan())
                            .map(|j| m.v[j]);
                        let x = match f {
                            AggFunc::Max => it.fold(f64::MIN, f64::max),
                            AggFunc::Min => it.fold(f64::MAX, f64::min),
                            _ => {
                                let (s, c) = it.fold((0.0, 0), |a, x| (a.0 + x, a.1 + 1));
                                s / c as f64
                            }
                        };
                        n += 1;
                        hit += near(*y, x, g.fld.dec) as usize;
                    }
                    if hit * 10 > n * 7 {
                        out.push((
                            gi,
                            k.agg(f, m.expr.clone(), Pred::True, vec![]),
                            k.cost + m.cost + 5.0,
                            hit as f64 / n as f64,
                        ));
                    }
                }
            }
            if g.fld.dec == 0 {
                for (i, node) in k
                    .kids
                    .frame
                    .nodes
                    .iter()
                    .enumerate()
                    .filter(|x| x.1.depth < 1)
                {
                    for c in 0..lab.db.width(node.table) {
                        if !lab.db.keylike(node.table, c) {
                            continue;
                        }
                        let keys = lab.db.col(node.table, c);
                        let hit = fa
                            .iter()
                            .zip(&fy)
                            .filter(|(l, y)| {
                                let s: Set<Key> = k
                                    .kids
                                    .of(**l)
                                    .filter(|j| k.ok[*j])
                                    .map(|j| k.kids.frame.rows[i][j])
                                    .filter(|r| *r != NONE)
                                    .map(|r| keys.key(r as usize))
                                    .filter(|k| *k != BLANK)
                                    .collect();
                                s.len() as f64 == **y
                            })
                            .count();
                        if hit * 10 > fa.len() * 7 {
                            out.push((
                                gi,
                                k.agg(
                                    AggFunc::CountDistinct,
                                    col(&node.alias, lab.db.name(node.table, c)),
                                    Pred::True,
                                    vec![],
                                ),
                                k.cost + 6.0 + c as f32 * 0.05,
                                hit as f64 / fa.len() as f64,
                            ));
                        }
                    }
                }
            }
        }
        out
    };
    // the nearest tables first; when they answer everything the far ones need not be asked
    let mut got: Vec<(usize, Expr, f32, f64)> = vec![];
    let mut from = 0;
    while from < sets.len() {
        let to = (from + 12).min(sets.len());
        got.extend(par(to - from, |i| one(from + i)).into_iter().flatten());
        from = to;
        let known = |gi: usize| got.iter().any(|x| x.0 == gi && x.3 >= 0.985);
        if goals
            .iter()
            .enumerate()
            .all(|(gi, g)| g.0.fld.distinct < 6 || known(gi))
            && goals.iter().any(|g| g.0.fld.distinct >= 6)
        {
            break;
        }
    }
    got
}
pub fn scaled(e: Expr, k: f64) -> Expr {
    if k == 1.0 {
        return e;
    }
    let (f, k) = if k < 1.0 {
        (Func::Div, (1.0 / k).round())
    } else {
        (Func::Mul, k)
    };
    call(f, vec![e, Expr::Const(whole(k))])
}
pub fn whole(k: f64) -> Value {
    if k == k.round() && k.abs() < 9e15 {
        Value::Int(k as i64)
    } else {
        Value::Num(k)
    }
}

/// One row out of many: the first or last by some order, maybe among rows of one kind. Returns for each way
/// the row chosen per line; the caller looks at its columns as at any other row.
pub struct Pick {
    pub set: usize,
    pub order: Vec<(Expr, bool)>,
    pub last: bool,
    pub filter: Pred,
    pub row: Vec<Option<usize>>,
    pub cost: f32,
}
pub fn picks(db: &Db, sets: &[KidSet], filtered: bool) -> Vec<Pick> {
    let mut out = vec![];
    for (si, k) in sets.iter().enumerate() {
        if k.over.is_none() || !k.kids.out.is_empty() {
            continue;
        }
        let n = k.kids.start.len() - 1;
        let fr = &k.kids.frame;
        let t = fr.nodes[0].table;
        let single = (0..n).all(|i| k.kids.of(i).len() <= 1);
        // ways to put the rows in order: by day or by a number that differs within the line
        let mut orders: Vec<(Option<usize>, bool)> = vec![];
        if single {
            orders.push((None, false));
        } else {
            let mut o: Vec<(f32, usize)> = (0..db.width(t))
                .filter_map(|c| {
                    let x = db.col(t, c);
                    if !(x.date || x.numeric && x.whole) || x.blanks * 5 > x.len() {
                        return None;
                    }
                    let (mut ties, mut pairs) = (0, 0);
                    for i in 0..n {
                        let r = k.kids.of(i);
                        for j in r.clone().skip(1).take(6) {
                            pairs += 1;
                            ties += (cmp(&fr.value(db, 0, c, j), &fr.value(db, 0, c, j - 1))
                                == std::cmp::Ordering::Equal)
                                as usize;
                        }
                    }
                    let tie = ties as f32 / (pairs as f32).max(1.0);
                    (tie < 0.6).then_some((
                        tie * 4.0 + if x.date { 0.0 } else { 0.5 } + c as f32 * 0.05,
                        c,
                    ))
                })
                .collect();
            o.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (_, c) in o.into_iter().take(4) {
                orders.push((Some(c), false));
                orders.push((Some(c), true));
            }
        }
        let mut filters: Vec<(Pred, Vec<bool>, f32)> = vec![(Pred::True, k.ok.clone(), 0.0)];
        if filtered {
            for cat in k.cats.iter().filter(|c| c.values.len() <= 14).take(10) {
                for v in 0..cat.values.len() {
                    let keep: Vec<bool> = (0..cat.values.len()).map(|i| i == v).collect();
                    let m: Vec<bool> = cat
                        .ids
                        .iter()
                        .zip(&k.ok)
                        .map(|(id, o)| *o && *id as usize == v)
                        .collect();
                    filters.push((one_of(cat, &keep), m, cat.cost + 3.0));
                }
            }
        }
        for (p, on, fc) in &filters {
            for (c, last) in &orders {
                let row: Vec<Option<usize>> = (0..n)
                    .map(|i| {
                        let it = k.kids.of(i).filter(|j| on[*j]);
                        match c {
                            None => it.last(),
                            Some(c) => it.reduce(|a, b| {
                                let o = cmp(&fr.value(db, 0, *c, a), &fr.value(db, 0, *c, b));
                                // among equals the first stored comes first
                                match (o, last) {
                                    (std::cmp::Ordering::Greater, false)
                                    | (
                                        std::cmp::Ordering::Less | std::cmp::Ordering::Equal,
                                        true,
                                    ) => b,
                                    _ => a,
                                }
                            }),
                        }
                    })
                    .collect();
                let order = c
                    .map(|c| vec![(col(&fr.nodes[0].alias, db.name(t, c)), false)])
                    .unwrap_or_default();
                out.push(Pick {
                    set: si,
                    order,
                    last: *last,
                    filter: p.clone(),
                    row,
                    cost: k.cost + fc + 2.0,
                });
            }
        }
    }
    out
}
impl Pick {
    /// The chosen rows as a frame of their own; a line without a row stands on none.
    pub fn frame(&self, k: &KidSet) -> Frame {
        let f = &k.kids.frame;
        Frame {
            n: self.row.len(),
            nodes: f.nodes.clone(),
            rows: f
                .rows
                .iter()
                .map(|r| self.row.iter().map(|x| x.map_or(NONE, |j| r[j])).collect())
                .collect(),
            day: vec![None; self.row.len()],
        }
    }
    pub fn expr(&self, k: &KidSet, of: Expr) -> Expr {
        k.agg(
            if self.last {
                AggFunc::Last
            } else {
                AggFunc::First
            },
            of,
            self.filter.clone(),
            self.order.clone(),
        )
    }
}
