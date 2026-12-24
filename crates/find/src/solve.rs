//! One column after another: from the plain to the composed, until something explains the values.
use crate::arith::{self, Num};
use crate::base::*;
use crate::cell::*;
use crate::kids::{self, KidSet, Pick};
use crate::lab::*;
use crate::learn::Facts;
use crate::reg::*;
use crate::scope::*;
use crate::text::{self, Word};
use model::*;

pub struct Bench<'a, 'd> {
    pub full: Lab<'a, 'd>,
    /// A few hundred lines to search on; everything found is judged on `full`.
    pub small: Lab<'a, 'd>,
    pub at: Vec<usize>,
    pub sets: Vec<KidSet>,
    pub facts: Facts,
    pub picks: Vec<Pick>,
    pub words: Vec<Word>,
    pub nums: Vec<Num>,
}

/// Good enough to stop looking.
pub fn settled(c: &Cand) -> bool {
    c.fit.rate() >= 0.955 && (c.fit.held_n < 5 || c.fit.held() >= 0.93) && c.fit.distinct > 0
}

impl<'a, 'd> Bench<'a, 'd> {
    pub fn new(full: Lab<'a, 'd>, daily: bool, dates: &[(usize, usize)]) -> Bench<'a, 'd> {
        let n = full.line.len();
        let step = n.div_ceil(420).max(1);
        let at: Vec<usize> = (0..n).step_by(step).collect();
        let small = full.cut(&at);
        let db = full.db;
        let mut sets = kids::sets(db, &small.scope, daily, dates);
        if let Some(g) = kids::group_set(db, &small.scope) {
            sets.insert(0, g);
        }
        let facts = Facts::new(db, &full.scope.frame, 12.0, false);
        let mut b = Bench {
            full,
            small,
            at,
            sets,
            facts,
            picks: vec![],
            words: vec![],
            nums: vec![],
        };
        b.pools();
        b
    }
    /// Plain columns near the row, ready for sums and for text.
    fn pools(&mut self) {
        let (db, fr) = (self.small.db, &self.small.scope.frame);
        let (mut words, mut nums) = (vec![], vec![]);
        let mut seen: Set<Key> = Set::default();
        for (i, node) in fr.nodes.iter().enumerate() {
            if node.depth > 3 || node.cost > 18.0 {
                continue;
            }
            for c in 0..db.width(node.table) {
                let k = db.col(node.table, c);
                if k.blanks == k.keys.len() || k.min == k.max && k.numeric {
                    continue;
                }
                let v: Vec<Value> = (0..fr.n).map(|j| fr.value(db, i, c, j).clone()).collect();
                // two columns with the same content are one
                if !seen.insert(v.iter().fold(i as u64 * 0, |h, v| mix(h, key(v)))) {
                    continue;
                }
                let e = col(&node.alias, db.name(node.table, c));
                let cost = node.cost + 1.0 + c as f32 * 0.02;
                if k.date || k.numeric {
                    let x: Vec<f64> = v
                        .iter()
                        .map(|v| {
                            if k.date {
                                arith::day_number(v)
                            } else {
                                number(v)
                            }
                            .unwrap_or(f64::NAN)
                        })
                        .collect();
                    if node.depth < 2 || node.cost < 9.0 && !k.whole {
                        nums.push(Num {
                            expr: e.clone(),
                            cost,
                            v: x,
                            date: k.date,
                        });
                    }
                }
                words.push(Word { expr: e, cost, v });
            }
        }
        let d: Vec<Value> = fr
            .day
            .iter()
            .map(|d| d.map_or(Value::Null, Value::Date))
            .collect();
        if d.iter().any(|d| !d.is_blank()) {
            nums.push(Num {
                expr: Expr::ReportDate,
                cost: 1.0,
                v: d.iter()
                    .map(|v| arith::day_number(v).unwrap_or(f64::NAN))
                    .collect(),
                date: true,
            });
            words.push(Word {
                expr: Expr::ReportDate,
                cost: 1.0,
                v: d,
            });
        }
        nums.sort_by(|a, b| a.cost.total_cmp(&b.cost));
        nums.truncate(120);
        words.sort_by(|a, b| a.cost.total_cmp(&b.cost));
        words.truncate(700);
        // plain totals of the nearest rows below
        let mut more: Vec<Num> = par(self.sets.len().min(10), |i| {
            let k = &self.sets[i];
            if k.cost > 14.0 {
                return vec![];
            }
            k.measures(db, false)
                .into_iter()
                .take(12)
                .map(|m| {
                    let v = (0..fr.n)
                        .map(|l| {
                            k.kids
                                .of(l)
                                .filter(|j| k.ok[*j] && !m.v[*j].is_nan())
                                .map(|j| m.v[j])
                                .sum()
                        })
                        .collect();
                    Num {
                        expr: k.agg(
                            if m.count {
                                AggFunc::Count
                            } else {
                                AggFunc::Sum
                            },
                            m.expr.clone(),
                            Pred::True,
                            vec![],
                        ),
                        cost: k.cost + m.cost + 3.0,
                        v,
                        date: false,
                    }
                })
                .collect()
        })
        .into_iter()
        .flatten()
        .collect();
        nums.append(&mut more);
        self.words = words;
        self.nums = nums;
    }
    /// A rule found for one column helps with the next: totals are made of parts.
    pub fn learn(&mut self, c: &Cand) {
        let v = self.small.scope.eval(self.small.db, &c.expr);
        if v.iter().filter(|v| number(v).is_some()).count() * 2 > v.len() {
            let cost = c.cost.min(6.0) * 0.6;
            self.nums.insert(
                0,
                Num {
                    expr: c.expr.clone(),
                    cost,
                    v: v.iter().map(|v| number(v).unwrap_or(f64::NAN)).collect(),
                    date: false,
                },
            );
            // a blank that stands for zero counts as zero in a sum
            if v.iter().any(|v| v.is_blank()) {
                let e = call(
                    Func::Coalesce,
                    vec![c.expr.clone(), Expr::Const(Value::Int(0))],
                );
                self.nums.insert(
                    1,
                    Num {
                        expr: e,
                        cost: cost + 0.5,
                        v: v.iter().map(|v| number(v).unwrap_or(0.0)).collect(),
                        date: false,
                    },
                );
            }
        }
    }

    pub fn judge(&self, g: &Goal, found: Vec<(Expr, f32)>, best: &mut Option<Cand>) {
        let got = par(found.len(), |i| {
            self.full.weigh(g, found[i].0.clone(), found[i].1)
        });
        for c in got {
            better(best, c);
        }
    }

    /// The best rule for a column on the lines of `on`.
    pub fn solve(&self, f: usize, on: Vec<bool>, depth: usize) -> Option<Cand> {
        let g = self.full.goal_on(f, on.clone());
        if g.probe.is_empty() {
            return None;
        }
        let small_on: Vec<bool> = self.at.iter().map(|i| on[*i]).collect();
        let s = self.small.goal_on(f, small_on);
        if s.probe.is_empty() {
            return None;
        }
        let (db, small) = (self.full.db, &self.small);
        let mut best: Option<Cand> = None;
        let mut partial: Vec<(Expr, f32)> = vec![];
        let ok = |b: &Option<Cand>| b.as_ref().is_some_and(settled);

        // 1. a column of the row or of a lookup
        let one = std::slice::from_ref(&s);
        let mut c = vec![vec![]];
        small.direct(one, &mut c, &small.scope.frame, 0.0, 0.12, &|e| e);
        if g.fld.is == Is::Date && Some(f) != self.full.reg.day {
            let x = small.scope.eval(db, &Expr::ReportDate);
            c[0].push(Cand {
                expr: Expr::ReportDate,
                cost: 1.0,
                fit: small.fit(&s, &x),
            });
        }
        let mut c = c.pop().unwrap();
        c.sort_by(|a, b| b.worth().total_cmp(&a.worth()));
        partial.extend(c.iter().take(40).map(|c| (bare(&c.expr), c.cost)));
        self.judge(
            &g,
            c.iter().take(12).map(|c| (bare(&c.expr), c.cost)).collect(),
            &mut best,
        );
        if ok(&best) {
            return best;
        }

        // 2. one row out of many
        let mut c = vec![vec![]];
        for p in &self.picks {
            let k = &self.sets[p.set];
            small.direct(one, &mut c, &p.frame(k), p.cost, 0.12, &|e| p.expr(k, e));
        }
        let mut c = c.pop().unwrap();
        c.sort_by(|a, b| b.worth().total_cmp(&a.worth()));
        partial.extend(c.iter().take(30).map(|c| (bare(&c.expr), c.cost)));
        self.judge(
            &g,
            c.iter().take(8).map(|c| (bare(&c.expr), c.cost)).collect(),
            &mut best,
        );
        if ok(&best) {
            return best;
        }

        // 3. sums and counts
        if g.fld.is == Is::Number {
            let train: Vec<usize> = (0..small.line.len())
                .filter(|i| s.on[*i] && !small.held[*i])
                .collect();
            let few: Vec<usize> = train
                .iter()
                .copied()
                .step_by((train.len() / 130).max(1))
                .collect();
            let ident: Vec<usize> = (0..small.line.len()).collect();
            for deep in [false, true] {
                let mut c = kids::numbers(small, &self.sets, &ident, &[(&s, few.clone())], deep);
                c.sort_by(|a, b| (b.3 - b.2 as f64 * 0.003).total_cmp(&(a.3 - a.2 as f64 * 0.003)));
                partial.extend(c.iter().take(10).map(|c| (c.1.clone(), c.2)));
                self.judge(
                    &g,
                    c.into_iter().take(10).map(|c| (c.1, c.2)).collect(),
                    &mut best,
                );
                if ok(&best) {
                    return best;
                }
            }
        }
        // 4. arithmetic
        if g.fld.is != Is::Text {
            let c = arith::combine(small, &s, &self.nums, depth == 0);
            partial.extend(c.iter().take(6).cloned());
            self.judge(&g, c, &mut best);
            if ok(&best) {
                return best;
            }
        }
        // 5. pieces of text
        if g.fld.is == Is::Text || s.y.iter().any(|v| matches!(v, Value::Text(_))) {
            let c = text::part_of(&s, &self.words, 0.8);
            self.judge(&g, c, &mut best);
            if ok(&best) {
                return best;
            }
            if let Some(c) = text::assemble(&s, &s.probe, &self.words) {
                self.judge(&g, vec![c], &mut best);
                if ok(&best) {
                    return best;
                }
            }
        }
        // 6. a code list, or another rule for every kind of row
        if let Some(c) = self.by_kind(&g, &s, &partial) {
            better(&mut best, c);
            if ok(&best) {
                return best;
            }
        }
        // 7. right on some rows: find what those have in common, then solve the others on their own
        if depth < 2 {
            let mut tried = 0;
            let mut seen: Set<Key> = Set::default();
            let mut start: Vec<(Expr, f32)> =
                best.iter().map(|b| (bare(&b.expr), b.cost)).collect();
            start.extend(partial);
            let mut looked = 0;
            for (e, cost) in start {
                looked += 1;
                if tried >= 3 || looked > 60 {
                    break;
                }
                let x = self.full.scope.eval(db, &e);
                let same = self.full.same(&g, &x);
                let sure: Vec<bool> = (0..same.len()).map(|i| same[i]).collect();
                if !seen.insert(sure.iter().fold(1, |h, b| mix(h, *b as u64))) {
                    continue;
                }
                let train: Vec<bool> = (0..same.len())
                    .map(|i| g.on[i] && !self.full.held[i])
                    .collect();
                let n = train.iter().filter(|x| **x).count();
                let m = (0..same.len()).filter(|i| train[*i] && same[*i]).count();
                if m * 12 < n || m < 6 || m == n {
                    continue;
                }
                let Some((p, side)) = self.facts.split(&train, &same, &self.full.scope.frame.day)
                else {
                    continue;
                };
                let (mut inside, mut hit) = (0, 0);
                for i in 0..same.len() {
                    if train[i] && side[i] {
                        inside += 1;
                        hit += same[i] as usize;
                    }
                }
                if hit * 100 < inside * 93 || hit * 100 < m * 60 {
                    continue;
                }
                tried += 1;
                let rest: Vec<bool> = (0..same.len()).map(|i| g.on[i] && !side[i]).collect();
                let blank = rest
                    .iter()
                    .zip(&g.y)
                    .filter(|(r, _)| **r)
                    .all(|(_, y)| y.is_blank());
                let other = if blank {
                    None
                } else {
                    self.solve(f, rest, depth + 1)
                };
                let first = self.full.weigh(
                    &self
                        .full
                        .goal_on(f, (0..same.len()).map(|i| g.on[i] && side[i]).collect()),
                    e,
                    cost,
                );
                let (o, oc) = match other {
                    Some(c) if c.fit.rate() > 0.8 => (c.expr, c.cost),
                    _ if blank => (Expr::Const(Value::Null), 1.0),
                    _ => continue,
                };
                let e = Expr::Case {
                    when: vec![(p, first.expr)],
                    otherwise: Box::new(o),
                };
                better(&mut best, self.full.weigh(&g, e, cost + oc + 8.0));
                if ok(&best) {
                    return best;
                }
            }
        }
        best
    }

    /// `y` hangs on a column of few words: a word for each (a code list), or a rule for each.
    fn by_kind(&self, g: &Goal, s: &Goal, partial: &[(Expr, f32)]) -> Option<Cand> {
        let db = self.full.db;
        let lab = &self.full;
        let n = lab.line.len();
        let train: Vec<bool> = (0..n).map(|i| g.on[i] && !lab.held[i]).collect();
        let total = train.iter().filter(|t| **t).count();
        // switches: columns of the row, and of rows picked for it
        struct Switch {
            expr: Expr,
            ids: Vec<Key>,
            cost: f32,
        }
        let mut sw: Vec<Switch> = self
            .facts
            .cats
            .iter()
            .map(|c| {
                let k: Vec<Key> = c.values.iter().map(key).collect();
                Switch {
                    expr: c.expr.clone(),
                    ids: c.ids.iter().map(|i| k[*i as usize]).collect(),
                    cost: c.cost,
                }
            })
            .collect();
        for p in self
            .picks
            .iter()
            .filter(|p| p.filter == Pred::True)
            .take(24)
        {
            let k = &self.sets[p.set];
            let fr = p.frame(k);
            for c in kids::cats(db, &fr, 0, 6.0) {
                if c.values.len() <= 16 {
                    sw.push(Switch {
                        expr: p.expr(k, c.expr.clone()),
                        ids: vec![],
                        cost: c.cost + p.cost,
                    });
                }
            }
        }
        sw.sort_by(|a, b| a.cost.total_cmp(&b.cost));
        sw.truncate(90);
        let words = g.fld.distinct;
        let xs: Vec<(Expr, f32, Vec<bool>)> = {
            let mut seen: Set<Key> = Set::default();
            par(partial.len().min(60), |i| {
                let x = lab.scope.eval(db, &partial[i].0);
                (partial[i].0.clone(), partial[i].1, lab.same(g, &x))
            })
            .into_iter()
            .filter(|x| seen.insert(x.2.iter().fold(1, |h, b| mix(h, *b as u64))))
            .collect()
        };
        let mut found: Vec<(f32, usize, Expr, f32)> = par(sw.len(), |si| {
            let w = &sw[si];
            let ids: Vec<Key> = if w.ids.is_empty() {
                lab.scope.eval(db, &w.expr).iter().map(key).collect()
            } else {
                w.ids.clone()
            };
            let mut kinds: Map<Key, Vec<usize>> = Map::default();
            (0..n)
                .filter(|i| train[*i])
                .for_each(|i| kinds.entry(ids[i]).or_default().push(i));
            if kinds.len() < 2 || kinds.len() > 40 {
                return None;
            }
            let mut kinds: Vec<(Key, Vec<usize>)> = kinds.into_iter().collect();
            kinds.sort_by_key(|k| std::cmp::Reverse(k.1.len()));
            // what explains each kind: one word, or one of the partial rules
            let mut how: Vec<(Key, Result<Value, usize>, usize, usize)> = vec![];
            let (mut hit, mut price) = (0usize, w.cost + 2.0);
            let mut used: Vec<usize> = vec![];
            for (k, at) in &kinds {
                let mut c: Map<Key, (usize, usize)> = Map::default();
                at.iter()
                    .for_each(|i| c.entry(g.keys[*i]).or_insert((0, *i)).0 += 1);
                let (cn, ci) = c.values().copied().max().unwrap();
                let mut b: (usize, Result<Value, usize>, f32) =
                    (cn, Ok(g.y[ci].clone()), 1.0 + (words as f32).log2());
                for (xi, x) in xs.iter().enumerate() {
                    let m = at.iter().filter(|i| x.2[**i]).count();
                    let c = if used.contains(&xi) { 1.0 } else { x.1 + 3.0 };
                    if m as f32 * 2.0 - c > b.0 as f32 * 2.0 - b.2 {
                        b = (m, Err(xi), c);
                    }
                }
                if let Err(x) = b.1 {
                    used.push(x);
                }
                hit += b.0;
                price += b.2;
                how.push((*k, b.1, b.0, at.len()));
            }
            if hit * 100 < total * 60 {
                return None;
            }
            // each word must have been seen often enough to be more than memory
            let singles = how.iter().filter(|h| h.3 < 2).count();
            if singles * 3 > how.len() && how.len() > 3 {
                return None;
            }
            let word_of: Map<Key, Value> = {
                let v = lab.scope.eval(db, &w.expr);
                v.into_iter().map(|v| (key(&v), v)).collect()
            };
            // pieces still open: text put together for that kind of row
            for h in how.iter_mut() {
                if h.2 * 10 < h.3 * 9 && h.3 >= 8 && g.fld.is == Is::Text && hit * 10 > total * 5 {
                    let at: Vec<usize> = (0..self.at.len())
                        .filter(|i| s.on[*i] && !self.small.held[*i] && ids[self.at[*i]] == h.0)
                        .take(24)
                        .collect();
                    if let Some((e, c)) = text::assemble(s, &at, &self.words) {
                        let same = lab.same(g, &lab.scope.eval(db, &e));
                        let m = (0..n)
                            .filter(|i| train[*i] && ids[*i] == h.0 && same[*i])
                            .count();
                        if m > h.2 {
                            hit += m - h.2;
                            h.2 = m;
                            price += c;
                            h.1 = Err(usize::MAX - extra_push(e));
                        }
                    }
                }
            }
            let all_words = how.iter().all(|h| h.1.is_ok());
            let expr = if all_words {
                let pairs = how
                    .iter()
                    .filter(|h| h.0 != BLANK)
                    .map(|h| (word_of[&h.0].clone(), h.1.clone().unwrap()))
                    .filter(|p| !p.1.is_blank())
                    .collect::<Vec<_>>();
                if pairs.is_empty() {
                    return None;
                }
                let e = Expr::Map {
                    of: Box::new(w.expr.clone()),
                    pairs,
                    otherwise: None,
                };
                match how.iter().find(|h| h.0 == BLANK) {
                    Some(h) if !h.1.as_ref().unwrap().is_blank() => {
                        call(Func::Coalesce, vec![e, Expr::Const(h.1.clone().unwrap())])
                    }
                    _ => e,
                }
            } else {
                // the commonest rule stands last, as "otherwise"
                let mut groups: Vec<(Expr, Vec<Value>, bool, usize)> = vec![];
                for h in &how {
                    let e = match &h.1 {
                        Ok(v) => Expr::Const(v.clone()),
                        Err(i) if *i > xs.len() => extra_get(usize::MAX - *i),
                        Err(i) => xs[*i].0.clone(),
                    };
                    let v = word_of[&h.0].clone();
                    match groups.iter_mut().find(|g| g.0 == e) {
                        Some(g) => {
                            g.2 |= v.is_blank();
                            g.1.push(v);
                            g.3 += h.3;
                        }
                        None => groups.push((e, vec![v.clone()], v.is_blank(), h.3)),
                    }
                }
                if groups.len() < 2 {
                    return None;
                }
                let last = groups
                    .iter()
                    .enumerate()
                    .filter(|g| !matches!(g.1 .0, Expr::Const(_)))
                    .max_by_key(|g| g.1 .3)
                    .map_or(0, |g| g.0);
                let o = groups.remove(last);
                let when = groups
                    .into_iter()
                    .map(|(e, v, blank, _)| {
                        let v: Vec<Value> = v.into_iter().filter(|v| !v.is_blank()).collect();
                        let mut p = vec![];
                        match v.len() {
                            0 => {}
                            1 => {
                                p.push(cmp_pred(w.expr.clone(), Op::Eq, Expr::Const(v[0].clone())))
                            }
                            _ => p.push(Pred::In {
                                of: Box::new(w.expr.clone()),
                                values: v,
                            }),
                        }
                        if blank {
                            p.push(Pred::Blank(Box::new(w.expr.clone())));
                        }
                        (
                            if p.len() == 1 {
                                p.pop().unwrap()
                            } else {
                                Pred::Any(p)
                            },
                            e,
                        )
                    })
                    .collect();
                Expr::Case {
                    when,
                    otherwise: Box::new(o.0),
                }
            };
            let rate = hit as f32 / total as f32;
            Some((rate * 100.0 - price * 0.05, si, expr, price))
        })
        .into_iter()
        .flatten()
        .collect();
        found.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut best = None;
        for (_, _, e, c) in found.into_iter().take(5) {
            better(&mut best, lab.weigh(g, e, c));
        }
        best
    }
}
// texts put together inside `by_kind`, kept by number while the pieces are being compared
thread_local!(static EXTRA: std::cell::RefCell<Vec<Expr>> = const { std::cell::RefCell::new(vec![]) });
fn extra_push(e: Expr) -> usize {
    EXTRA.with(|x| {
        x.borrow_mut().push(e);
        x.borrow().len() - 1
    })
}
fn extra_get(i: usize) -> Expr {
    EXTRA.with(|x| x.borrow()[i].clone())
}

/// Without the rounding and blanking put around it.
pub fn bare(e: &Expr) -> Expr {
    match e {
        Expr::Call {
            f: Func::Round | Func::NullIf | Func::Coalesce,
            args,
        } if args.len() == 2 && matches!(args[1], Expr::Const(_)) => bare(&args[0]),
        Expr::Call {
            f: Func::DateOnly | Func::ToNumber,
            args,
        } => bare(&args[0]),
        e => e.clone(),
    }
}
