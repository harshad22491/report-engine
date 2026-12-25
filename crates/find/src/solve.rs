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
use crate::weigh;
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
    /// Share of the lines a rule must be right on to stop the search.
    pub bar: f64,
    /// A second look: what only the first look can find is left out.
    pub again: bool,
    /// Keep count of the time each stage takes.
    pub timed: bool,
}

/// Good enough to stop looking.
pub fn settled(c: &Cand) -> bool {
    c.fit.rate() >= 0.955 && (c.fit.held_n < 5 || c.fit.held() >= 0.93) && c.fit.distinct > 0
}

/// Where the time goes, while tuning.
pub static SPENT: std::sync::Mutex<Vec<(&str, f64)>> = std::sync::Mutex::new(vec![]);
pub struct Watch(Option<std::time::Instant>);
impl Watch {
    pub fn new(on: bool) -> Watch {
        Watch(on.then(std::time::Instant::now))
    }
    pub fn lap(&mut self, name: &'static str) {
        if let Some(t) = &mut self.0 {
            let mut s = SPENT.lock().unwrap();
            let x = t.elapsed().as_secs_f64();
            match s.iter_mut().find(|s| s.0 == name) {
                Some(s) => s.1 += x,
                None => s.push((name, x)),
            }
            *t = std::time::Instant::now();
        }
    }
}

impl<'a, 'd> Bench<'a, 'd> {
    pub fn new(
        full: Lab<'a, 'd>,
        daily: bool,
        dates: &[(usize, usize)],
        by: &[Expr],
    ) -> Bench<'a, 'd> {
        let n = full.line.len();
        let step = n.div_ceil(420).max(1);
        let at: Vec<usize> = (0..n).step_by(step).collect();
        let small = full.cut(&at);
        let db = full.db;
        let mut sets = kids::sets(db, &small.scope, daily, dates, by);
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
            bar: 0.955,
            timed: false,
            again: false,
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
                if k.blanks == k.len() || k.min == k.max && k.numeric {
                    continue;
                }
                let v: Vec<Value> = (0..fr.n).map(|j| fr.value(db, i, c, j).clone()).collect();
                // two columns with the same content are one
                if !seen.insert(v.iter().fold(i as u64 * 0, |h, v| mix(h, key(v)))) {
                    continue;
                }
                let e = col(&node.alias, db.name(node.table, c));
                let cost = node.cost + 1.0 + c as f32 * 0.02;
                if k.date || k.numeric && !k.code && !crate::links::refers(db, node.table, c) {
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
                            if !k.kids.has(l) {
                                return f64::NAN;
                            }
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
        words.extend(
            more.iter()
                .filter(|m| m.v.iter().all(|x| x.is_finite()))
                .take(40)
                .map(|m| Word {
                    expr: m.expr.clone(),
                    cost: m.cost,
                    v: m.v.iter().map(|x| kids::whole(*x)).collect(),
                }),
        );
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

    /// Takes the column's own rule out of the numbers to build with, or all that comes of it is the same again.
    pub fn without(&mut self, own: &Expr) -> Vec<Num> {
        let is = |e: &Expr| {
            e == own
                || matches!(e, Expr::Call { f: Func::Coalesce, args } if args.first() == Some(own))
        };
        let (out, keep) = self.nums.drain(..).partition(|n| is(&n.expr));
        self.nums = keep;
        out
    }

    pub fn judge(&self, g: &Goal, found: Vec<(Expr, f32)>, best: &mut Option<Cand>) {
        let got = par(found.len(), |i| {
            self.full.weigh(g, found[i].0.clone(), found[i].1)
        });
        for c in got {
            better(best, c);
        }
    }

    /// The rules of other columns over another stretch of time.
    pub fn periods(&self, f: usize, known: &[(Expr, f32)]) -> Option<Cand> {
        let g = self.full.goal(f);
        let small = self.small.goal(f);
        let all: Vec<(Expr, f32)> = known
            .iter()
            .flat_map(|(e, c)| {
                crate::period::others(e)
                    .into_iter()
                    .map(move |e| (e, c + 2.0))
            })
            .collect();
        let first = par(all.len(), |i| {
            if self.small.db.time.late() {
                return 0.0;
            }
            let c = self.small.weigh(&small, all[i].0.clone(), all[i].1);
            c.fit.rate()
        });
        let mut best = None;
        for (x, _) in all.into_iter().zip(first).filter(|x| x.1 > 0.6) {
            better(&mut best, self.full.weigh(&g, x.0, x.1));
        }
        best
    }

    fn balance(&self, s: &Goal) -> Vec<(Expr, f32)> {
        let (db, small) = (self.small.db, &self.small);
        let train: Vec<usize> = (0..small.line.len())
            .filter(|i| s.on[*i] && !small.held[*i] && !s.y[*i].is_blank())
            .collect();
        if train.len() < 8 {
            return vec![];
        }
        let few: Vec<usize> = train
            .iter()
            .copied()
            .step_by((train.len() / 130).max(1))
            .collect();
        // columns that hold amounts, not marks and small counts
        let amount = |n: &&Num| {
            let big = n.v.iter().filter(|x| x.abs() > 1.5).count();
            !n.date && big * 10 >= n.v.len() && !matches!(n.expr, Expr::Agg { .. })
        };
        let bases: Vec<&Num> = self.nums.iter().filter(amount).take(8).collect();
        let sets: Vec<&KidSet> = self
            .sets
            .iter()
            .filter(|k| k.cost < 16.0)
            .take(24)
            .collect();
        let sums: Vec<(Expr, f32, Vec<f64>)> =
            par(sets.len(), |i| kids::totals(db, sets[i], small.line.len()))
                .into_iter()
                .flatten()
                .collect();
        let tol = 0.5 / 10f64.powi(s.fld.dec as i32) * 1.0001;
        let mut out: Vec<(f64, Expr, f32)> = vec![];
        for b in &bases {
            let zero = Expr::Const(Value::Int(0));
            let own = if b.v.iter().any(|x| x.is_nan()) {
                call(Func::Coalesce, vec![b.expr.clone(), zero.clone()])
            } else {
                b.expr.clone()
            };
            let at = |l: usize| if b.v[l].is_nan() { 0.0 } else { b.v[l] };
            for sign in [1.0, -1.0] {
                let mut goal = s.clone();
                for (l, y) in goal.y.iter_mut().enumerate() {
                    *y = Value::Num(number(y).unwrap_or(0.0) - sign * at(l));
                }
                let left: Vec<f64> = goal.y.iter().map(|y| number(y).unwrap_or(0.0)).collect();
                let join = |e: Expr| {
                    if sign > 0.0 {
                        call(Func::Add, vec![own.clone(), e])
                    } else {
                        call(Func::Sub, vec![e, own.clone()])
                    }
                };
                // rows that say something: more was booked than nothing
                for (e, cost, v) in &sums {
                    for k in [1.0, -1.0] {
                        let right = |l: &&usize| (k * v[**l] - left[**l]).abs() <= tol;
                        let first = few.iter().take(20).filter(right).count();
                        if first < 5.min(few.len() / 2) {
                            continue;
                        }
                        let told = |l: &&usize| v[**l].abs() > 0.0;
                        let hit = few.iter().filter(told).filter(right).count();
                        let n = few.iter().filter(told).count().max(1);
                        let share = hit as f64 / n as f64;
                        if hit >= 5 && share > 0.3 {
                            let e = if k > 0.0 {
                                join(e.clone())
                            } else if sign > 0.0 {
                                call(Func::Sub, vec![own.clone(), e.clone()])
                            } else {
                                let both = call(Func::Add, vec![own.clone(), e.clone()]);
                                call(Func::Sub, vec![zero.clone(), both])
                            };
                            out.push((share, e, b.cost + cost + 2.0));
                        }
                    }
                }
                if out.iter().any(|o| o.0 > 0.9) {
                    continue;
                }
                let ways = par(sets.len().min(12), |i| {
                    let set = std::slice::from_ref(sets[i]);
                    let ident: Vec<usize> = (0..small.line.len()).collect();
                    let g = [(&goal, few.clone())];
                    let mut o: Vec<weigh::Way> = kids::numbers(small, set, &ident, &g, false)
                        .into_iter()
                        .map(|c| (c.1, c.2, c.3))
                        .collect();
                    if b.cost < 6.0 && !o.iter().any(|o| o.2 > 0.9) {
                        let ms = sets[i].some(db, false);
                        o.extend(weigh::weights(db, sets[i], ms, &goal, &few));
                    }
                    o
                });
                for (e, cost, share) in ways.into_iter().flatten().filter(|w| w.2 > 0.5) {
                    let e = call(Func::Coalesce, vec![e, zero.clone()]);
                    out.push((share, join(e), b.cost + cost + 2.0));
                }
            }
        }
        out.sort_by(|a, b| (b.0 - b.2 as f64 * 0.003).total_cmp(&(a.0 - a.2 as f64 * 0.003)));
        out.into_iter().take(8).map(|o| (o.1, o.2)).collect()
    }

    /// Totals over the report's own table up to the report date.
    pub fn solve_running(&self, f: usize, sets: &[KidSet]) -> Option<Cand> {
        let g = self.full.goal_on(f, vec![true; self.full.line.len()]);
        let s = self.small.goal_on(f, vec![true; self.at.len()]);
        if s.probe.is_empty() || sets.is_empty() {
            return None;
        }
        let train: Vec<usize> = (0..self.at.len())
            .filter(|i| s.on[*i] && !self.small.held[*i])
            .collect();
        let few: Vec<usize> = train
            .iter()
            .copied()
            .step_by((train.len() / 130).max(1))
            .collect();
        let ident: Vec<usize> = (0..self.small.line.len()).collect();
        let mut c = kids::numbers(&self.small, sets, &ident, &[(&s, few)], false);
        c.sort_by(|a, b| (b.3 - b.2 as f64 * 0.003).total_cmp(&(a.3 - a.2 as f64 * 0.003)));
        let mut best = None;
        self.judge(
            &g,
            c.into_iter().take(6).map(|c| (c.1, c.2)).collect(),
            &mut best,
        );
        let ok = |b: &Option<Cand>| b.as_ref().is_some_and(settled);
        if !ok(&best) {
            let few: Vec<usize> = train
                .iter()
                .copied()
                .step_by((train.len() / 160).max(1))
                .collect();
            for deep in [false, true] {
                let c: Vec<weigh::Way> = par(sets.len(), |i| {
                    if self.full.db.time.late() {
                        return vec![];
                    }
                    weigh::weights(
                        self.full.db,
                        &sets[i],
                        sets[i].some(self.full.db, deep),
                        &s,
                        &few,
                    )
                })
                .into_iter()
                .flatten()
                .collect();
                self.judge(&g, c.into_iter().map(|c| (c.0, c.1)).collect(), &mut best);
                if ok(&best) {
                    break;
                }
            }
        }
        best
    }

    /// The best rule for a column on the lines of `on`.
    /// Conditions of one figure tried on the others.
    pub fn share(&self, open: &[usize], best: &mut [Option<Cand>]) {
        let mut all: Vec<Pred> = vec![];
        for &f in open {
            if let Some(c) = best[f].as_ref().filter(|c| settled(c)) {
                for p in crate::rows::literals(&c.expr) {
                    if !all.contains(&p) {
                        all.push(p);
                    }
                }
            }
        }
        all.truncate(24);
        for &f in open {
            let Some(old) = best[f].clone().filter(|c| c.fit.all() > 0.8) else {
                continue;
            };
            let have = crate::rows::literals(&old.expr);
            let more: Vec<(Expr, f32)> = all
                .iter()
                .filter(|p| !have.contains(p))
                .filter_map(|p| Some((narrower(&bare(&old.expr), p)?, old.cost + 3.0)))
                .collect();
            if more.is_empty() {
                continue;
            }
            let g = self.full.goal(f);
            let got = par(more.len(), |i| {
                self.full.weigh(&g, more[i].0.clone(), more[i].1)
            });
            for c in got {
                let right = |c: &Cand| c.fit.m + c.fit.held_m;
                let now = best[f].as_ref().map_or(0, right);
                if right(&c) >= now + 3 && c.fit.held_m >= old.fit.held_m {
                    best[f] = Some(c);
                }
            }
        }
    }
    /// A rule that is right up to some date and wrong from there on: what holds since? The rule for the time
    /// since is fitted on its first dates and proven on its last.
    pub fn turned(&mut self, f: usize, old: &Cand) -> Option<Cand> {
        let g = self.full.goal(f);
        let ok = self
            .full
            .same(&g, &self.full.scope.eval(self.full.db, &old.expr));
        let mut by: std::collections::BTreeMap<chrono::NaiveDate, (usize, usize)> =
            Default::default();
        for (i, d) in self.full.scope.frame.day.iter().enumerate() {
            let e = by.entry((*d)?).or_default();
            // a blank or a nought agrees by itself
            if !g.y[i].is_blank() && number(&g.y[i]) != Some(0.0) {
                e.0 += ok[i] as usize;
                e.1 += !ok[i] as usize;
            }
        }
        let days: Vec<(chrono::NaiveDate, (usize, usize))> = by.into_iter().collect();
        let (right, wrong) = days
            .iter()
            .fold((0, 0), |a, d| (a.0 + d.1 .0, a.1 + d.1 .1));
        let (mut r, mut w) = (0, 0);
        let mut best = (0, 0, 0, 0);
        for i in 0..days.len() {
            if r + (wrong - w) > best.0 {
                best = (r + wrong - w, i, r, w);
            }
            r += days[i].1 .0;
            w += days[i].1 .1;
        }
        let (_, cut, r, w) = best;
        let (r2, w2) = (right - r, wrong - w);
        if self.timed {
            eprintln!(
                "    turn at {cut} of {}: {r} right {w} wrong, then {r2} and {w2}",
                days.len()
            );
        }
        if cut < 6
            || days.len() - cut < 6
            || r + w < 24
            || r2 + w2 < 24
            || r * 100 < (r + w) * 70
            || r2 * 100 > (r2 + w2) * 60
        {
            return None;
        }
        let from = days[cut].0;
        let mut part = |days: &[(chrono::NaiveDate, (usize, usize))]| {
            let (first, last) = (days[0].0, days[days.len() - 1].0);
            let test = days[days.len() * 2 / 3].0;
            let own = (self.full.held.clone(), self.small.held.clone(), self.again);
            for lab in [&mut self.full, &mut self.small] {
                lab.held = lab
                    .scope
                    .frame
                    .day
                    .iter()
                    .map(|d| d.is_some_and(|d| d >= test))
                    .collect();
            }
            self.again = false;
            let on = (0..ok.len())
                .map(|i| self.full.scope.frame.day[i].is_some_and(|d| d >= first && d <= last))
                .collect();
            let new = self.solve(f, on, 1);
            (self.full.held, self.small.held, self.again) = own;
            if self.timed {
                let c = new.as_ref();
                eprintln!(
                    "    from {first} to {last}: {:?} {:?}",
                    c.map(|c| (c.fit.rate(), c.fit.held())),
                    c.map(|c| crate::explain::expr(&c.expr, &[]))
                );
            }
            new.filter(settled)
        };
        let new = part(&days[cut..])?;
        let old = &if r * 100 < (r + w) * 95 {
            part(&days[..cut])?
        } else {
            old.clone()
        };
        let since = cmp_pred(Expr::ReportDate, Op::Ge, Expr::Const(Value::Date(from)));
        let e = Expr::Case {
            when: vec![(since, new.expr)],
            otherwise: Box::new(old.expr.clone()),
        };
        Some(self.full.weigh(&g, e, old.cost + new.cost + 8.0))
    }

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
        let mut watch = Watch::new(self.timed);
        let mut partial: Vec<(Expr, f32)> = vec![];
        let ok = |b: &Option<Cand>| {
            self.full.db.time.late()
                || b.as_ref()
                    .is_some_and(|c| settled(c) && c.fit.all() >= self.bar)
        };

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

        watch.lap("column");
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

        watch.lap("picks");
        if self.timed
            && std::env::var("FIND_SHOW").is_ok_and(|x| x.split(',').any(|x| x == g.fld.heading))
        {
            for k in &self.sets {
                eprintln!(
                    "    set {:.1} {} rows {} {}",
                    k.cost,
                    k.over.as_ref().map_or("", |o| &o.table),
                    k.kids.frame.n,
                    crate::explain::pred(&k.base, &[])
                );
            }
        }
        // 3. sums and counts
        if g.fld.is == Is::Number && !self.again {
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
                if self.timed
                    && std::env::var("FIND_SHOW").is_ok_and(|x| x.contains(&g.fld.heading))
                {
                    for c in c.iter().take(6) {
                        eprintln!(
                            "    sum {:.3} {:.0} {}",
                            c.3,
                            c.2,
                            crate::explain::expr(&c.1, &[])
                        );
                    }
                }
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
        watch.lap("sums");
        // rows that count differently: one account of many, returns taken off, grams among kilos
        if g.fld.is == Is::Number && !self.again {
            let train: Vec<usize> = (0..small.line.len())
                .filter(|i| s.on[*i] && !small.held[*i])
                .collect();
            let few: Vec<usize> = train
                .iter()
                .copied()
                .step_by((train.len() / 160).max(1))
                .collect();
            for deep in [false, true] {
                let mut c: Vec<weigh::Way> = par(self.sets.len().min(48), |i| {
                    if db.time.late() {
                        return vec![];
                    }
                    let k = &self.sets[i];
                    if k.cost > if deep { 12.0 } else { 20.0 } {
                        return vec![];
                    }
                    weigh::weights(db, k, k.some(db, deep), &s, &few)
                })
                .into_iter()
                .flatten()
                .collect();
                c.sort_by(|a, b| (b.2 - b.1 as f64 * 0.003).total_cmp(&(a.2 - a.1 as f64 * 0.003)));
                partial.extend(c.iter().take(8).map(|c| (c.0.clone(), c.1)));
                self.judge(
                    &g,
                    c.into_iter().take(8).map(|c| (c.0, c.1)).collect(),
                    &mut best,
                );
                if ok(&best) {
                    return best;
                }
            }
        }
        watch.lap("weights");
        // 4. arithmetic
        if g.fld.is != Is::Text {
            let c = arith::combine(small, &s, &self.nums, depth == 0);
            partial.extend(c.iter().take(6).cloned());
            self.judge(&g, c, &mut best);
            if ok(&best) {
                return best;
            }
        }
        // 4b. a balance: what a column says, more or less by what was booked since
        if g.fld.is == Is::Number && depth == 0 && !self.again {
            let c = self.balance(&s);
            partial.extend(c.iter().take(4).cloned());
            self.judge(&g, c, &mut best);
            if ok(&best) {
                return best;
            }
        }
        watch.lap("arithmetic");
        // a rule that changed on some date leaves its two halves whole
        if depth == 0 && g.fld.is == Is::Number && !self.again {
            let mut day: Vec<(chrono::NaiveDate, usize)> = (0..s.y.len())
                .filter(|i| s.on[*i] && !small.held[*i])
                .filter_map(|i| Some((small.scope.frame.day[i]?, i)))
                .collect();
            day.sort();
            let k = day.len() * 3 / 10;
            if k >= 12 && day[0].0 != day[day.len() - 1].0 {
                for part in [&day[..k], &day[day.len() - k..]] {
                    let mut on = vec![false; s.y.len()];
                    part.iter().for_each(|x| on[x.1] = true);
                    let g = small.goal_on(f, on);
                    let at: Vec<usize> = part.iter().map(|x| x.1).collect();
                    let ident: Vec<usize> = (0..small.line.len()).collect();
                    let mut c = kids::numbers(small, &self.sets, &ident, &[(&g, at)], false);
                    c.sort_by(|a, b| {
                        (b.3 - b.2 as f64 * 0.003).total_cmp(&(a.3 - a.2 as f64 * 0.003))
                    });
                    let sums = c
                        .into_iter()
                        .filter(|c| c.3 > 0.85)
                        .take(3)
                        .map(|c| (c.1, c.2));
                    partial.extend(sums);
                    partial.extend(
                        arith::combine(small, &g, &self.nums, true)
                            .into_iter()
                            .take(3),
                    );
                }
            }
        }
        watch.lap("halves");
        if g.fld.is == Is::Text
            && g.y
                .iter()
                .any(|v| matches!(v, Value::Text(t) if t.contains(',')))
        {
            let train: Vec<usize> = (0..small.line.len())
                .filter(|i| s.on[*i] && !small.held[*i])
                .take(260)
                .collect();
            let c: Vec<weigh::Way> = par(self.sets.len(), |i| {
                if db.time.late() {
                    return vec![];
                }
                weigh::joined(db, &self.sets[i], &s, &train)
            })
            .into_iter()
            .flatten()
            .collect();
            self.judge(&g, c.into_iter().map(|c| (c.0, c.1)).collect(), &mut best);
            if ok(&best) {
                return best;
            }
        }
        watch.lap("lists");
        // 5. pieces of text
        if g.fld.is == Is::Text || s.y.iter().any(|v| matches!(v, Value::Text(_))) {
            let c = text::part_of(&s, &self.words, 0.8);
            self.judge(&g, c, &mut best);
            if ok(&best) {
                return best;
            }
            let words: Vec<&Word> = self.words.iter().collect();
            if let Some(c) = text::assemble(&s, &s.probe, &words) {
                self.judge(&g, vec![c], &mut best);
                if ok(&best) {
                    return best;
                }
            }
        }
        watch.lap("text");
        // 6. a code list, or another rule for every kind of row
        if let Some(c) = self.by_kind(&g, &s, &partial) {
            better(&mut best, c);
            if ok(&best) {
                return best;
            }
        }
        watch.lap("kinds");
        // 7. right on some rows: find what those have in common, then solve the others on their own
        if depth < 2 {
            let mut start: Vec<(Expr, f32)> =
                best.iter().map(|b| (bare(&b.expr), b.cost)).collect();
            start.extend(partial);
            start.truncate(90);
            let mut seen: Set<Key> = Set::default();
            let mut ranked: Vec<(usize, Expr, f32)> = par(start.len(), |i| {
                let same = small.same(&s, &small.scope.eval(db, &start[i].0));
                let mark = same.iter().fold(1, |h, b| mix(h, *b as u64));
                let m = (0..same.len()).filter(|i| s.on[*i] && !small.held[*i] && same[*i]);
                (m.count(), mark)
            })
            .into_iter()
            .zip(start)
            .filter(|(m, _)| seen.insert(m.1))
            .map(|(m, e)| (m.0, e.0, e.1))
            .collect();
            ranked.sort_by(|a, b| b.0.cmp(&a.0).then(a.2.total_cmp(&b.2)));
            let mut tried = 0;
            for (_, e, cost) in ranked.into_iter().take(14) {
                if tried >= 3 {
                    break;
                }
                let x = self.full.scope.eval(db, &e);
                let same = self.full.same(&g, &x);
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
                if hit * 100 < inside * 93 || hit * 100 < m * 25 {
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
    /// Searched on the small bench; the best ways are learnt again on every line.
    fn by_kind(&self, g: &Goal, s: &Goal, partial: &[(Expr, f32)]) -> Option<Cand> {
        let db = self.full.db;
        let small = &self.small;
        let mut sw: Vec<(Expr, Vec<Key>, f32, Option<usize>)> = self
            .facts
            .cats
            .iter()
            .map(|c| {
                let k: Vec<Key> = c.values.iter().map(key).collect();
                let ids = self.at.iter().map(|i| k[c.ids[*i] as usize]).collect();
                (c.expr.clone(), ids, c.cost, None)
            })
            .collect();
        let plain = self
            .picks
            .iter()
            .enumerate()
            .filter(|p| p.1.filter == Pred::True);
        for (pi, p) in plain.take(30) {
            let k = &self.sets[p.set];
            for c in kids::cats(db, &p.frame(k), 0, 6.0) {
                if c.values.len() <= 16 {
                    let v: Vec<Key> = c.values.iter().map(key).collect();
                    let ids = c.ids.iter().map(|i| v[*i as usize]).collect();
                    sw.push((p.expr(k, c.expr.clone()), ids, c.cost + p.cost, Some(pi)));
                }
            }
        }
        sw.sort_by(|a, b| a.2.total_cmp(&b.2));
        sw.truncate(110);
        let judge = |lab: &Lab, g: &Goal, e: Expr, c: f32| {
            let x = lab.scope.eval(db, &e);
            let same = lab.same(g, &x);
            (e, c, same)
        };
        let mut seen: Set<Key> = Set::default();
        let xs: Vec<Way> = par(partial.len().min(80), |i| {
            judge(small, s, partial[i].0.clone(), partial[i].1)
        })
        .into_iter()
        .filter(|x| seen.insert(x.2.iter().fold(1, |h, b| mix(h, *b as u64))))
        .collect();
        let text = g.fld.is == Is::Text;
        // only what occurs in the texts can be a piece of them
        let written: Vec<(usize, String)> = s
            .probe
            .iter()
            .map(|i| (*i, show(&s.y[*i]).to_uppercase()))
            .collect();
        let near: Vec<&Word> = self
            .words
            .iter()
            .filter(|w| {
                text && written
                    .iter()
                    .filter(|(i, t)| {
                        let p = show(&w.v[*i]).to_uppercase();
                        let p = p.trim().trim_start_matches('0');
                        !p.is_empty() && t.contains(p)
                            || matches!(&w.v[*i], Value::Date(_) | Value::DateTime(_))
                    })
                    .nth(2)
                    .is_some()
            })
            .collect();
        let mut found: Vec<(f32, Expr, Vec<(Expr, f32)>, f32)> = par(sw.len(), |si| {
            if db.time.late() {
                return None;
            }
            let (e, ids, cost, pick) = &sw[si];
            let words: Vec<Word> = match pick {
                Some(p) if text => self.pick_words(*p),
                _ => vec![],
            };
            let more = |kind: Key| -> Option<Way> {
                if !text {
                    return None;
                }
                let at: Vec<usize> = (0..ids.len())
                    .filter(|i| s.on[*i] && !small.held[*i] && ids[*i] == kind)
                    .take(24)
                    .collect();
                let own: Vec<&Word> = words.iter().collect();
                let got = text::assemble(s, &at, &own);
                let (e, c) = got.or_else(|| text::assemble(s, &at, &near))?;
                Some(judge(small, s, e, c))
            };
            let k = kinds(small, s, ids, e, *cost, &xs, &more)?;
            Some((k.score, e.clone(), k.used, *cost))
        })
        .into_iter()
        .flatten()
        .collect();
        found.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut best = None;
        for (_, e, used, cost) in found.into_iter().take(4) {
            let ids: Vec<Key> = self.full.scope.eval(db, &e).iter().map(key).collect();
            let xs: Vec<Way> = used
                .into_iter()
                .map(|u| judge(&self.full, g, u.0, u.1))
                .collect();
            if let Some(k) = kinds(&self.full, g, &ids, &e, cost, &xs, &|_| None) {
                better(&mut best, self.full.weigh(g, k.expr, k.price));
            }
        }
        best
    }
    /// The columns of a picked row, as pieces of text.
    fn pick_words(&self, p: usize) -> Vec<Word> {
        let (db, p) = (self.full.db, &self.picks[p]);
        let k = &self.sets[p.set];
        let fr = p.frame(k);
        let mut out = vec![];
        for (i, node) in fr.nodes.iter().enumerate().filter(|n| n.1.depth <= 1) {
            for c in 0..db.width(node.table) {
                let x = db.col(node.table, c);
                if x.date || x.numeric && !x.whole || x.blanks == x.len() {
                    continue;
                }
                let v = (0..fr.n).map(|j| fr.value(db, i, c, j).clone()).collect();
                let e = p.expr(k, col(&node.alias, db.name(node.table, c)));
                out.push(Word {
                    expr: e,
                    cost: p.cost + node.cost + 1.0 + c as f32 * 0.02,
                    v,
                });
            }
        }
        out
    }
}

/// A rule, its price, and the lines it is right on.
type Way = (Expr, f32, Vec<bool>);
struct Kinds {
    score: f32,
    expr: Expr,
    price: f32,
    /// The rules the expression is made of.
    used: Vec<(Expr, f32)>,
}

/// What explains the lines of each kind: one word, or one of the rules in `xs`; `more` makes a new one.
fn kinds(
    lab: &Lab,
    g: &Goal,
    ids: &[Key],
    switch: &Expr,
    cost: f32,
    xs: &[Way],
    more: &dyn Fn(Key) -> Option<Way>,
) -> Option<Kinds> {
    let n = lab.line.len();
    let train: Vec<bool> = (0..n).map(|i| g.on[i] && !lab.held[i]).collect();
    let total = train.iter().filter(|t| **t).count();
    let mut by: Map<Key, Vec<usize>> = Map::default();
    (0..n)
        .filter(|i| train[*i])
        .for_each(|i| by.entry(ids[i]).or_default().push(i));
    if by.len() < 2 || by.len() > 40 {
        return None;
    }
    let mut by: Vec<(Key, Vec<usize>)> = by.into_iter().collect();
    by.sort_by_key(|k| (std::cmp::Reverse(k.1.len()), k.0));
    let mut own: Vec<Way> = vec![];
    // kind, word or number of a rule (own ones after `xs`), lines right, lines
    let mut how: Vec<(Key, Result<Value, usize>, usize, usize)> = vec![];
    let (mut hit, mut price, mut seen) = (0usize, cost + 2.0, 0usize);
    let mut used: Vec<usize> = vec![];
    let word = 1.0 + (g.fld.distinct as f32).max(2.0).log2();
    for (k, at) in &by {
        let mut c: Map<Key, (usize, usize)> = Map::default();
        at.iter()
            .for_each(|i| c.entry(g.keys[*i]).or_insert((0, *i)).0 += 1);
        let (cn, ci) = c.values().copied().max().unwrap();
        let mut b: (usize, Result<Value, usize>, f32) = (cn, Ok(g.y[ci].clone()), word);
        for (xi, x) in xs.iter().chain(&own).enumerate() {
            let m = at.iter().filter(|i| x.2[**i]).count();
            let c = if used.contains(&xi) { 1.0 } else { x.1 + 3.0 };
            if m as f32 * 2.0 - c > b.0 as f32 * 2.0 - b.2 {
                b = (m, Err(xi), c);
            }
        }
        if b.0 * 10 < at.len() * 9 && at.len() >= 8 {
            if let Some(w) = more(*k) {
                let m = at.iter().filter(|i| w.2[**i]).count();
                if m > b.0 {
                    b = (m, Err(xs.len() + own.len()), w.1 + 3.0);
                    own.push(w);
                }
            }
        }
        if let Err(x) = b.1 {
            used.push(x);
        }
        hit += b.0;
        price += b.2;
        how.push((*k, b.1, b.0, at.len()));
        seen += at.len();
        if (hit + total - seen) * 100 < total * 60 {
            return None;
        }
    }
    if hit * 100 < total * 60 {
        return None;
    }
    // each kind must have been seen often enough to be more than memory
    let singles = how.iter().filter(|h| h.3 < 2).count();
    if singles * 3 > how.len() && how.len() > 3 {
        return None;
    }
    let word_of: Map<Key, Value> = lab
        .scope
        .eval(lab.db, switch)
        .into_iter()
        .map(|v| (key(&v), v))
        .collect();
    let all_words = how.iter().all(|h| h.1.is_ok());
    let way = |i: usize| {
        if i < xs.len() {
            &xs[i]
        } else {
            &own[i - xs.len()]
        }
    };
    let expr = if all_words {
        let pairs: Vec<(Value, Value)> = how
            .iter()
            .filter(|h| h.0 != BLANK)
            .map(|h| (word_of[&h.0].clone(), h.1.clone().unwrap()))
            .filter(|p| !p.1.is_blank())
            .collect();
        // a different word for nearly every code is a list of names learnt by heart: the next code has none
        let different = pairs.iter().map(|p| key(&p.1)).collect::<Set<Key>>().len();
        if pairs.is_empty() || pairs.len() > 12 && different * 10 > pairs.len() * 6 {
            return None;
        }
        let e = Expr::Map {
            of: Box::new(switch.clone()),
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
        let mut groups: Vec<(Expr, Vec<Value>, bool, usize)> = vec![];
        for h in &how {
            let e = match &h.1 {
                Ok(v) => Expr::Const(v.clone()),
                Err(i) => way(*i).0.clone(),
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
        // the commonest rule stands last, as "otherwise"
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
                    1 => p.push(cmp_pred(switch.clone(), Op::Eq, Expr::Const(v[0].clone()))),
                    _ => p.push(Pred::In {
                        of: Box::new(switch.clone()),
                        values: v,
                    }),
                }
                if blank {
                    p.push(Pred::Blank(Box::new(switch.clone())));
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
    used.sort();
    used.dedup();
    Some(Kinds {
        score: hit as f32 / total as f32 * 100.0 - price * 0.05,
        expr,
        price,
        used: used
            .into_iter()
            .map(|i| (way(i).0.clone(), way(i).1))
            .collect(),
    })
}

/// The same total over fewer rows, when the condition is about the rows it adds up.
fn narrower(e: &Expr, p: &Pred) -> Option<Expr> {
    match e {
        Expr::Agg {
            f,
            of,
            over,
            filter,
        } => {
            let mut used = vec![];
            pred_aliases(p, &mut used);
            let own = match over {
                Some(o) => used
                    .iter()
                    .all(|a| *a == "child" || o.joins.iter().any(|j| j.alias == *a)),
                None => true,
            };
            own.then(|| Expr::Agg {
                f: *f,
                of: of.clone(),
                over: over.clone(),
                filter: and(vec![filter.clone(), p.clone()]),
            })
        }
        Expr::Call { f, args } if !args.is_empty() => {
            let first = narrower(&args[0], p)?;
            let mut a = vec![first];
            a.extend(args[1..].iter().cloned());
            Some(call(*f, a))
        }
        _ => None,
    }
}

/// Without the rounding and blanking put around it.
pub fn bare(e: &Expr) -> Expr {
    match e {
        Expr::Call {
            f: Func::Round | Func::NullIf | Func::Coalesce,
            args,
        } if args.len() == 2 && matches!(args[1], Expr::Const(_)) => bare(&args[0]),
        Expr::Call {
            f: Func::DateOnly | Func::ToNumber | Func::Trim | Func::Upper | Func::Lower,
            args,
        } => bare(&args[0]),
        e => e.clone(),
    }
}
