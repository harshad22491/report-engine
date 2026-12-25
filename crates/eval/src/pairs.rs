//! What a row makes of the rows of another table: folds, existence, and the one row of a lookup.
//!
//! Few pairs are simply made. Many are not: equalities inside the condition (same person, same month)
//! become keys, one bound (up to this day) becomes a stretch of the sorted rows of a key, and the fold of a
//! stretch comes from running figures. What is left of a condition is tried on pairs, a part at a time.
use crate::frame::*;
use crate::index::{sort_rows, Index, KeyMap};
use crate::semantics::Ty;
use crate::typed::{konst, Node, TExpr, TJoin, TOver, TPred};
use crate::Ctx;
use model::{AggFunc, Op, Value};
use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub(crate) struct Ask<'q> {
    pub f: AggFunc,
    /// None: the number of the row itself.
    pub of: Option<&'q TExpr>,
    pub ty: Ty,
    /// The order rows are taken in, before the primary key.
    pub pick: &'q [(usize, bool)],
}

/// Calls `f` on every place where an expression reads its frame: a column, the report date, or something of
/// the frame around it. Folds inside read it too, from one frame deeper each.
fn places(e: &mut TExpr, depth: usize, f: &mut dyn FnMut(&mut TExpr)) {
    if depth == 0 && matches!(e.node, Node::Col { .. } | Node::ReportDate | Node::Outer(_)) {
        return f(e);
    }
    match &mut e.node {
        Node::Outer(x) => places(x, depth - 1, f),
        Node::Cast(x) => places(x, depth, f),
        Node::Call { args, .. } => args.iter_mut().for_each(|a| places(a, depth, f)),
        Node::Child {
            of, filter, over, ..
        } => {
            places(of, depth + 1, f);
            places_over(filter, over, depth, f);
        }
        Node::Case { when, otherwise } => {
            for (p, x) in when {
                places_pred(p, depth, f);
                places(x, depth, f);
            }
            places(otherwise, depth, f);
        }
        Node::Map { of, otherwise, .. } => {
            places(of, depth, f);
            places(otherwise, depth, f);
        }
        // The rows of a group are never read from a frame of rows.
        Node::Col { .. } | Node::ReportDate | Node::Const(_) | Node::Key(_) | Node::Fold { .. } => {
        }
    }
}
fn places_pred(p: &mut TPred, depth: usize, f: &mut dyn FnMut(&mut TExpr)) {
    match p {
        TPred::True | TPred::False => {}
        TPred::All(v) | TPred::Any(v) => v.iter_mut().for_each(|p| places_pred(p, depth, f)),
        TPred::Not(p) => places_pred(p, depth, f),
        TPred::Cmp { left, right, .. } => {
            places(left, depth, f);
            places(right, depth, f);
        }
        TPred::In { of, .. } | TPred::StartsWith { of, .. } | TPred::Contains { of, .. } => {
            places(of, depth, f)
        }
        TPred::Blank(e) => places(e, depth, f),
        TPred::Exists { over, filter } => places_over(filter, over, depth, f),
    }
}
fn places_over(filter: &mut TPred, o: &mut TOver, depth: usize, f: &mut dyn FnMut(&mut TExpr)) {
    o.on.iter_mut().for_each(|x| places(&mut x.2, depth, f));
    places_pred(filter, depth + 1, f);
    o.joins
        .iter_mut()
        .for_each(|j| places_join(j, depth + 1, f));
    o.order_by
        .iter_mut()
        .for_each(|x| places(&mut x.0, depth + 1, f));
}
fn places_join(j: &mut TJoin, depth: usize, f: &mut dyn FnMut(&mut TExpr)) {
    j.on.iter_mut().for_each(|x| places(&mut x.2, depth, f));
    places_pred(&mut j.filter, depth, f);
}

/// What a part of a condition reads.
#[derive(Clone, Copy, Default)]
struct Reach {
    outside: bool,
    /// The last table of the frame.
    slot: Option<usize>,
}
impl Reach {
    fn of(walk: impl FnOnce(&mut dyn FnMut(&mut TExpr))) -> Reach {
        let mut r = Reach::default();
        walk(&mut |e| match e.node {
            Node::Col { slot, .. } => r.slot = r.slot.max(Some(slot)),
            _ => r.outside = true,
        });
        r
    }
    /// Only the tables up to this one.
    fn within(self, slot: usize) -> bool {
        !self.outside && self.slot.is_none_or(|s| s <= slot)
    }
    fn only_outside(self) -> bool {
        self.outside && self.slot.is_none()
    }
}
fn conjuncts(p: TPred, out: &mut Vec<TPred>) {
    match p {
        TPred::True => {}
        TPred::All(v) => v.into_iter().for_each(|p| conjuncts(p, out)),
        p => out.push(p),
    }
}
/// A condition in parts.
#[derive(Default)]
struct Parts {
    /// On the other table (and its lookups) alone.
    inside: Vec<TPred>,
    /// On the row alone.
    outside: Vec<TPred>,
    /// Values of the other table that are the same as one of the row; two blanks are the same.
    equal: Vec<(TExpr, TExpr)>,
    /// One value of the other table, and what it is held against.
    bound: Option<(TExpr, Vec<(Op, TExpr)>)>,
    /// What needs both rows at once.
    rest: Vec<TPred>,
}
impl Parts {
    fn new(filter: TPred, slot: usize) -> Parts {
        let mut all = vec![];
        conjuncts(filter, &mut all);
        let mut parts = Parts::default();
        let mut bounds: Vec<(TExpr, Vec<(Op, TExpr)>)> = vec![];
        for mut p in all {
            let r = Reach::of(|f| places_pred(&mut p, 0, f));
            if r.within(slot) {
                parts.inside.push(p);
                continue;
            }
            if r.only_outside() {
                parts.outside.push(p);
                continue;
            }
            let TPred::Cmp {
                mut left,
                op,
                mut right,
            } = p
            else {
                parts.rest.push(p);
                continue;
            };
            let l = Reach::of(|f| places(&mut left, 0, f));
            let r = Reach::of(|f| places(&mut right, 0, f));
            let (own, op, other) = if l.within(slot) && r.only_outside() {
                (left, op, right)
            } else if r.within(slot) && l.only_outside() {
                let op = match op {
                    Op::Lt => Op::Gt,
                    Op::Le => Op::Ge,
                    Op::Gt => Op::Lt,
                    Op::Ge => Op::Le,
                    op => op,
                };
                (right, op, left)
            } else {
                parts.rest.push(TPred::Cmp { left, op, right });
                continue;
            };
            match op {
                Op::Eq => parts.equal.push((own, other)),
                Op::Ne => parts.rest.push(TPred::Cmp {
                    left: own,
                    op,
                    right: other,
                }),
                _ => match bounds.iter_mut().find(|b| b.0 == own) {
                    Some(b) => b.1.push((op, other)),
                    None => bounds.push((own, vec![(op, other)])),
                },
            }
        }
        // One value can be sorted by: the one with the most to say.
        bounds.sort_by_key(|b| std::cmp::Reverse(b.1.len()));
        let mut bounds = bounds.into_iter();
        parts.bound = bounds.next();
        for (own, held) in bounds {
            parts
                .rest
                .extend(held.into_iter().map(|(op, right)| TPred::Cmp {
                    left: own.clone(),
                    op,
                    right,
                }));
        }
        parts
    }
}

impl<'a> Ctx<'a> {
    /// The rows of a table by key, each key's rows in the order they are taken.
    fn pairing(&self, over: &TOver, pick: &[(usize, bool)]) -> Arc<Index> {
        let cols: Vec<(usize, Ty)> = over.on.iter().map(|(c, m, _)| (*c, *m)).collect();
        let j = TJoin {
            alias: String::new(),
            table: over.table,
            on: vec![],
            filter: TPred::True,
            own_filter: true,
            pick: pick.to_vec(),
            required: false,
        };
        self.lookup_of(&j, &cols, 0)
    }
}
impl<'f, 'a> Frame<'f, 'a> {
    /// A fold over the rows of another table that belong to each row here.
    pub(crate) fn ask(&self, ask: &Ask, filter: &TPred, over: &TOver) -> Vector<'a> {
        let index = self.ctx.pairing(over, ask.pick);
        let keys: Vec<Vector> = over.on.iter().map(|o| self.expr(&o.2)).collect();
        let keys = row_keys(&keys, self.n);
        let hits = |k: &Option<u128>| k.map_or(&[][..], |k| index.get(k));
        let pairs: usize = keys.iter().map(|k| hits(k).len()).sum();
        if pairs > self.ctx.pairs_at_once {
            return self.ask_many(ask, filter, over, &index, &keys);
        }
        let mut parents = Vec::with_capacity(pairs);
        let mut rows = Vec::with_capacity(pairs);
        for (p, k) in keys.iter().enumerate() {
            parents.extend(std::iter::repeat_n(p as u32, hits(k).len()));
            rows.extend_from_slice(hits(k));
        }
        let mut child = Frame {
            ctx: self.ctx,
            n: pairs,
            slots: vec![(over.table, Cow::Owned(rows))],
            dates: None,
            parent: Some((self, parents)),
            groups: None,
        };
        over.joins.iter().for_each(|j| child.add_join(j));
        child.fold_up(ask, filter, &over.order_by, 0, self.n)
    }
    /// The first row a lookup finds for each row, where its condition looks at both.
    pub(crate) fn first_of(&self, j: &TJoin) -> Vec<u32> {
        let here = self.slots.len();
        let mut filter = j.filter.clone();
        places_pred(&mut filter, 0, &mut |e| match &mut e.node {
            Node::Col { slot, .. } if *slot == here => *slot = 0,
            _ => {
                let x = std::mem::replace(e, konst(Value::Null));
                *e = TExpr {
                    ty: x.ty,
                    node: Node::Outer(Box::new(x)),
                };
            }
        });
        let over = TOver {
            table: j.table,
            on: j.on.clone(),
            joins: vec![],
            order_by: vec![],
        };
        let ask = Ask {
            f: AggFunc::First,
            of: None,
            ty: Ty::Int,
            pick: &j.pick,
        };
        let Vector::Num(rows) = self.ask(&ask, &filter, &over) else {
            unreachable!("numbers of rows")
        };
        rows.into_iter()
            .map(|r| if r.is_nan() { NO_ROW } else { r as u32 })
            .collect()
    }
    /// What is asked of the rows here.
    fn asked(&self, ask: &Ask) -> Vector<'a> {
        match ask.of {
            Some(e) => self.expr(e),
            None => Vector::Num(self.slots[0].1.iter().map(|&r| r as f64).collect()),
        }
    }
    /// Folds a frame of pairs into the `n` rows of its parent from `first` on.
    fn fold_up(
        &self,
        ask: &Ask,
        filter: &TPred,
        order_by: &[(TExpr, bool)],
        first: u32,
        n: usize,
    ) -> Vector<'a> {
        let mut at: Vec<u32> = self.pred(filter).ones().map(|i| i as u32).collect();
        let of = self.asked(ask);
        let ordered = matches!(ask.f, AggFunc::First | AggFunc::Last | AggFunc::JoinText)
            && !order_by.is_empty();
        if ordered {
            let keys: Vec<(Vector, bool)> =
                order_by.iter().map(|(e, d)| (self.expr(e), *d)).collect();
            at.sort_by(|&a, &b| cmp_keys(&keys, a, b));
        }
        let parents = &self.parent.as_ref().expect("a frame of pairs").1;
        fold_rows(
            ask.f,
            &of,
            &at,
            |i| parents[i as usize] - first,
            n,
            ask.ty,
            ordered,
        )
    }
    fn ask_many(
        &self,
        ask: &Ask,
        filter: &TPred,
        over: &TOver,
        index: &Index,
        keys: &[Option<u128>],
    ) -> Vector<'a> {
        let (ctx, n) = (self.ctx, self.n);
        let plain = |rows: Vec<u32>| Frame {
            ctx,
            n: rows.len(),
            slots: vec![(over.table, Cow::Owned(rows))],
            dates: None,
            parent: None,
            groups: None,
        };
        // Everything read from the rows here is worked out once and then only looked up.
        let mut of = ask.of.cloned();
        let mut order_by = over.order_by.clone();
        let mut joins = over.joins.clone();
        let mut filter = filter.clone();
        let mut read: Vec<TExpr> = vec![];
        let mut once = |e: &mut TExpr| {
            if let Node::Outer(x) = &mut e.node {
                let i = read.iter().position(|r| *r == **x).unwrap_or(read.len());
                if i == read.len() {
                    read.push((**x).clone());
                }
                x.node = Node::Key(i);
            }
        };
        of.iter_mut().for_each(|e| places(e, 0, &mut once));
        order_by
            .iter_mut()
            .for_each(|x| places(&mut x.0, 0, &mut once));
        joins.iter_mut().for_each(|j| places_join(j, 0, &mut once));
        places_pred(&mut filter, 0, &mut once);
        let read: Vec<Vector> = read.iter().map(|x| self.expr(x)).collect();
        let given = Frame {
            n,
            slots: vec![],
            groups: Some(GroupView {
                keys: &read,
                lines: self,
                group_of: &[],
            }),
            ..plain(vec![])
        };
        let side = Frame {
            n,
            slots: vec![],
            parent: Some((&given, (0..n as u32).collect())),
            ..plain(vec![])
        };

        // The rows of the other table within reach, in the order they are taken.
        let mut seen = HashSet::new();
        let mut rows = vec![];
        for k in keys.iter().flatten() {
            if seen.insert(*k) {
                rows.extend_from_slice(index.get(*k));
            }
        }
        let table = &ctx.db.tables[over.table];
        sort_rows(table, ask.pick, &mut rows);
        let mut base = plain(rows);
        let early = joins
            .iter()
            .take_while(|j| !Reach::of(|f| places_join(&mut (*j).clone(), 0, f)).outside)
            .count();
        joins[..early].iter().for_each(|j| base.add_join(j));
        let parts = Parts::new(filter, early);
        let mut keep = Bits::all(base.n, true);
        parts.inside.iter().for_each(|p| keep.and(&base.pred(p)));
        base.keep(&keep.ones().map(|i| i as u32).collect::<Vec<_>>());
        let mut live = Bits::from_fn(n, |i| keys[i].is_some());
        parts.outside.iter().for_each(|p| live.and(&side.pred(p)));

        // Their places sorted by key and by the value with a bound.
        let m = base.n;
        let on: Vec<Vector> = over
            .on
            .iter()
            .map(|(c, mode, _)| read_as(&table.columns[*c], &base.slots[0].1, *mode))
            .collect();
        let same: Vec<Vector> = parts.equal.iter().map(|e| base.expr(&e.0)).collect();
        let mut groups: KeyMap<u32> = KeyMap::default();
        let group: Vec<u32> = row_keys(&on, m)
            .into_iter()
            .zip(group_keys(&same, m))
            .map(|(a, b)| {
                let next = groups.len() as u32;
                let a = a.expect("a row found by its key");
                *groups.entry(join_keys(a, b)).or_insert(next)
            })
            .collect();
        drop((on, same));
        let bound = parts.bound.as_ref().map(|(own, held)| {
            let held: Vec<(Op, Vector)> = held.iter().map(|(op, e)| (*op, side.expr(e))).collect();
            (base.expr(own), held)
        });
        let mut line: Vec<u32> = (0..m as u32).collect();
        if let Some((own, _)) = &bound {
            line.retain(|&i| !own.blank_at(i as usize));
        }
        line.sort_unstable_by(|&a, &b| {
            let o = group[a as usize].cmp(&group[b as usize]);
            let o = o.then_with(|| match &bound {
                Some((own, _)) => own.cmp_at(a as usize, b as usize),
                None => Ordering::Equal,
            });
            o.then(a.cmp(&b))
        });
        let mut spans = vec![(0u32, 0u32); groups.len()];
        for (i, &p) in line.iter().enumerate() {
            let s = &mut spans[group[p as usize] as usize];
            if s.0 == s.1 {
                *s = (i as u32, i as u32);
            }
            s.1 += 1;
        }
        // The stretch of that line which belongs to each row here.
        let same: Vec<Vector> = parts.equal.iter().map(|e| side.expr(&e.1)).collect();
        let same = group_keys(&same, n);
        let stretch: Vec<(u32, u32)> = (0..n)
            .map(|i| {
                let found = keys[i]
                    .filter(|_| live.get(i))
                    .and_then(|k| groups.get(&join_keys(k, same[i])));
                let Some(&g) = found else { return (0, 0) };
                let (mut a, mut b) = spans[g as usize];
                let Some((own, held)) = &bound else {
                    return (a, b);
                };
                for (op, v) in held {
                    if v.blank_at(i) {
                        return (0, 0);
                    }
                    let upto = |last: bool| {
                        a + line[a as usize..b.max(a) as usize].partition_point(|&p| {
                            match own.cmp_with(p as usize, v, i) {
                                Ordering::Less => true,
                                Ordering::Equal => last,
                                Ordering::Greater => false,
                            }
                        }) as u32
                    };
                    match op {
                        Op::Lt => b = upto(false),
                        Op::Le => b = upto(true),
                        Op::Ge => a = upto(false),
                        _ => a = upto(true),
                    }
                }
                if a < b {
                    (a, b)
                } else {
                    (0, 0)
                }
            })
            .collect();
        drop((bound, same));

        let ask = Ask {
            of: of.as_ref(),
            ..*ask
        };
        let mut both = Reach::default();
        for e in of
            .clone()
            .iter_mut()
            .chain(order_by.clone().iter_mut().map(|x| &mut x.0))
        {
            both.outside |= Reach::of(|f| places(e, 0, f)).outside;
        }
        let alone = parts.rest.is_empty() && early == joins.len() && !both.outside;
        if alone && ask.f != AggFunc::JoinText {
            let order: Vec<(Vector, bool)> = match ask.f {
                AggFunc::First | AggFunc::Last => {
                    order_by.iter().map(|(e, d)| (base.expr(e), *d)).collect()
                }
                _ => vec![],
            };
            let of = base.asked(&ask);
            if let Some(v) = running(&ask, &of, &order, &line, &group, &stretch) {
                return v;
            }
        }

        // Pairs, a part at a time.
        let none = Vector::blanks(ask.of.map_or(Ty::Int, |e| e.ty), 0);
        let mut out = fold_rows(ask.f, &none, &[], |i| i, n, ask.ty, false);
        let rest = TPred::All(parts.rest);
        let (mut parents, mut at): (Vec<u32>, Vec<u32>) = (vec![], vec![]);
        for (i, &(a, b)) in stretch.iter().enumerate() {
            let from = at.len();
            at.extend_from_slice(&line[a as usize..b as usize]);
            at[from..].sort_unstable();
            parents.resize(at.len(), i as u32);
            if at.is_empty() || at.len() < ctx.pairs_at_once && i + 1 < n {
                continue;
            }
            let (first, last) = (parents[0], parents[at.len() - 1]);
            let mut child = Frame {
                n: at.len(),
                slots: base
                    .slots
                    .iter()
                    .map(|(t, r)| (*t, Cow::Owned(at.iter().map(|&p| r[p as usize]).collect())))
                    .collect(),
                parent: Some((&given, std::mem::take(&mut parents))),
                ..plain(vec![])
            };
            at.clear();
            joins[early..].iter().for_each(|j| child.add_join(j));
            let count = (last - first + 1) as usize;
            let v = child.fold_up(&ask, &rest, &order_by, first, count);
            (0..count).for_each(|g| out.copy(first as usize + g, &v, g));
        }
        out
    }
}
/// The fold of each stretch of `line` from figures that run along it. None: they do not hold here.
fn running<'a>(
    ask: &Ask,
    of: &Vector<'a>,
    order: &[(Vector, bool)],
    line: &[u32],
    group: &[u32],
    stretch: &[(u32, u32)],
) -> Option<Vector<'a>> {
    let filled = |i: &u32| !of.blank_at(*i as usize);
    match ask.f {
        AggFunc::Count | AggFunc::Sum | AggFunc::Avg => {
            let mut counts = vec![0u32];
            counts.extend(line.iter().scan(0, |c, i| {
                *c += filled(i) as u32;
                Some(*c)
            }));
            let count = |&(a, b): &(u32, u32)| counts[b as usize] - counts[a as usize];
            if ask.f == AggFunc::Count {
                return Some(Vector::Num(
                    stretch.iter().map(|s| count(s) as f64).collect(),
                ));
            }
            let Vector::Num(x) = of else {
                unreachable!("sums are over numbers")
            };
            let mut sums = vec![Total::default()];
            let mut sum = Total::default();
            for i in line {
                if filled(i) {
                    sum.add(x[*i as usize]);
                }
                if !sum.finite() {
                    return None;
                }
                sums.push(sum);
            }
            Some(Vector::Num(
                stretch
                    .iter()
                    .map(|s| {
                        sums[s.1 as usize]
                            .less(sums[s.0 as usize])
                            .fold(count(s), ask.f)
                    })
                    .collect(),
            ))
        }
        AggFunc::CountDistinct => {
            // Only the last row with a value counts for it: a tree of counts, filled up to the end of each
            // stretch in turn.
            let mut turns: Vec<u32> = (0..stretch.len() as u32).collect();
            turns.sort_unstable_by_key(|&i| stretch[i as usize].1);
            let mut tree = vec![0i32; line.len() + 1];
            let mut last: HashMap<(u32, u128), usize> = HashMap::new();
            let mut out = vec![0f64; stretch.len()];
            let mut done = 0;
            for t in turns {
                let (a, b) = stretch[t as usize];
                while done < b as usize {
                    let p = line[done] as usize;
                    done += 1;
                    if let Some(k) = of.key_at(p) {
                        add(&mut tree, done, 1);
                        if let Some(old) = last.insert((group[p], k), done) {
                            add(&mut tree, old, -1);
                        }
                    }
                }
                out[t as usize] = (upto(&tree, b as usize) - upto(&tree, a as usize)) as f64;
            }
            Some(Vector::Num(out))
        }
        AggFunc::Min | AggFunc::Max | AggFunc::First | AggFunc::Last => {
            // The best row of a stretch is the one of the lowest rank: a tree of lowest ranks.
            let mut ranked = line.to_vec();
            if matches!(ask.f, AggFunc::Min | AggFunc::Max) {
                ranked.retain(filled);
            }
            ranked.sort_unstable_by(|&a, &b| {
                let (i, j) = (a as usize, b as usize);
                match ask.f {
                    AggFunc::Min => of.cmp_at(i, j).then(a.cmp(&b)),
                    AggFunc::Max => of.cmp_at(j, i).then(a.cmp(&b)),
                    AggFunc::First => cmp_keys(order, a, b).then(a.cmp(&b)),
                    _ => cmp_keys(order, b, a).then(b.cmp(&a)),
                }
            });
            let mut rank = vec![u32::MAX; group.len()];
            for (r, &i) in ranked.iter().enumerate() {
                rank[i as usize] = r as u32;
            }
            let leaves = line.len();
            let mut tree = vec![u32::MAX; 2 * leaves];
            for (i, &p) in line.iter().enumerate() {
                tree[leaves + i] = rank[p as usize];
            }
            for i in (1..leaves).rev() {
                tree[i] = tree[2 * i].min(tree[2 * i + 1]);
            }
            let mut out = Vector::blanks(ask.ty, stretch.len());
            for (i, &(a, b)) in stretch.iter().enumerate() {
                let (mut a, mut b) = (a as usize + leaves, b as usize + leaves);
                let mut best = u32::MAX;
                while a < b {
                    if a & 1 == 1 {
                        best = best.min(tree[a]);
                        a += 1;
                    }
                    if b & 1 == 1 {
                        b -= 1;
                        best = best.min(tree[b]);
                    }
                    a /= 2;
                    b /= 2;
                }
                if best != u32::MAX {
                    out.copy(i, of, ranked[best as usize] as usize);
                }
            }
            Some(out)
        }
        AggFunc::JoinText => None,
    }
}
fn add(tree: &mut [i32], mut i: usize, by: i32) {
    while i < tree.len() {
        tree[i] += by;
        i += i & i.wrapping_neg();
    }
}
fn upto(tree: &[i32], mut i: usize) -> i32 {
    let mut n = 0;
    while i > 0 {
        n += tree[i];
        i &= i - 1;
    }
    n
}
