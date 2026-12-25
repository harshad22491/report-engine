//! Conditions learnt from examples: what sets the marked lines of a frame apart from the others.
//! The price of a condition is its length in bits; it stays only when it explains more than it costs.
use crate::base::*;
use crate::cell::*;
use crate::kids::{cats, one_of, Cat};
use crate::scope::*;
use chrono::NaiveDate;
use model::*;

/// Everything about the lines of a frame that a condition could use.
pub struct Facts {
    pub n: usize,
    pub cats: Vec<Cat>,
    /// Is this column blank?
    pub blank: Vec<(Expr, Vec<bool>, f32)>,
    /// Numbers and dates, for "more than" and "from ... on".
    pub sorted: Vec<(Expr, Vec<f64>, Vec<Value>, f32)>,
    /// How dates of the row stand to the report date.
    pub versus: Vec<(Pred, Vec<bool>, f32)>,
    /// Codes of many words, for what they begin with.
    pub heads: Vec<Begins>,
}
/// A column of short codes, too many to list.
pub struct Begins {
    expr: Expr,
    ids: Vec<u32>,
    words: Vec<String>,
    cost: f32,
}
impl Begins {
    fn all(db: &Db, frame: &Frame, dear: f32) -> Vec<Begins> {
        let mut out: Vec<Begins> = vec![];
        for (i, node) in frame.nodes.iter().enumerate() {
            if node.depth >= 90 || node.depth > 2 || node.cost > dear {
                continue;
            }
            for c in 0..db.width(node.table) {
                let k = db.col(node.table, c);
                let many = (31..=20_000).contains(&db.distinct(node.table, c));
                if k.date || k.numeric || !many {
                    continue;
                }
                let mut seen: Map<Key, u32> = Map::default();
                let mut words: Vec<String> = vec![];
                let ids: Vec<u32> = (0..frame.n)
                    .map(|j| {
                        let key = match frame.rows[i][j] {
                            NONE => BLANK,
                            r => k.key(r as usize),
                        };
                        *seen.entry(key).or_insert_with(|| {
                            words.push(show(&frame.value(db, i, c, j)).to_lowercase());
                            words.len() as u32 - 1
                        })
                    })
                    .collect();
                let long = words.iter().map(|w| w.chars().count()).sum::<usize>();
                if words.len() < 4 || long > words.len() * 14 {
                    continue;
                }
                out.push(Begins {
                    expr: col(&node.alias, db.name(node.table, c)),
                    ids,
                    words,
                    cost: node.cost + 1.0 + c as f32 * 0.02,
                });
            }
        }
        out.sort_by(|a, b| a.cost.total_cmp(&b.cost));
        out.truncate(16);
        out
    }
    /// Per beginning of one to six letters: how many lines, how many of them marked.
    fn count(&self, on: &[bool], good: &[bool]) -> Vec<(String, usize, usize)> {
        let mut n = vec![(0usize, 0usize); self.words.len()];
        for i in (0..on.len()).filter(|i| on[*i]) {
            let x = &mut n[self.ids[i] as usize];
            x.0 += 1;
            x.1 += good[i] as usize;
        }
        let mut by: std::collections::BTreeMap<&str, (usize, usize)> = Default::default();
        for (w, (a, b)) in self.words.iter().zip(&n).filter(|x| x.1 .0 > 0) {
            for (at, c) in w.char_indices().take(6) {
                let e = by.entry(&w[..at + c.len_utf8()]).or_default();
                *e = (e.0 + a, e.1 + b);
            }
        }
        by.into_iter()
            .filter(|x| x.1 .1 >= 3)
            .map(|(w, (a, b))| (w.to_string(), a, b))
            .collect()
    }
    fn pred(&self, heads: &[String]) -> Pred {
        let mut v: Vec<Pred> = heads
            .iter()
            .map(|h| Pred::StartsWith {
                of: Box::new(self.expr.clone()),
                prefix: h.to_uppercase(),
            })
            .collect();
        if v.len() == 1 {
            v.pop().unwrap()
        } else {
            Pred::Any(v)
        }
    }
    fn mask(&self, heads: &[String]) -> Vec<bool> {
        let w: Vec<bool> = self
            .words
            .iter()
            .map(|w| heads.iter().any(|h| w.starts_with(h.as_str())))
            .collect();
        self.ids.iter().map(|i| w[*i as usize]).collect()
    }
}

fn h(p: f64, n: f64) -> f64 {
    if n <= 0.0 || p <= 0.0 || p >= n {
        return 0.0;
    }
    let q = p / n;
    -n * (q * q.log2() + (1.0 - q) * (1.0 - q).log2())
}

impl Facts {
    pub fn new(db: &Db, frame: &Frame, dear: f32, versus: bool) -> Facts {
        let mut f = Facts {
            n: frame.n,
            cats: cats(db, frame, 0, dear),
            blank: vec![],
            sorted: vec![],
            versus: vec![],
            heads: vec![],
        };
        for (i, node) in frame.nodes.iter().enumerate() {
            if node.depth > 1 || node.cost > dear {
                continue;
            }
            for c in 0..db.width(node.table) {
                let k = db.col(node.table, c);
                let e = col(&node.alias, db.name(node.table, c));
                let cost = node.cost + 1.0 + c as f32 * 0.02;
                let b: Vec<bool> = (0..frame.n)
                    .map(|j| frame.rows[i][j] == NONE || k.key(frame.rows[i][j] as usize) == BLANK)
                    .collect();
                let m = b.iter().filter(|x| **x).count();
                if m > 0 && m < frame.n && !f.blank.iter().any(|o| o.1 == b) {
                    f.blank.push((e.clone(), b, cost));
                }
                // a border on a number that names things is no rule, however well it separates
                let names = k.code && db.distinct(node.table, c) > 50;
                if k.date && (versus || node.depth == 0) || k.numeric && !names && node.depth == 0 {
                    let v: Vec<Value> = (0..frame.n)
                        .map(|j| frame.value(db, i, c, j).clone())
                        .collect();
                    let x: Vec<f64> = v
                        .iter()
                        .map(|v| {
                            if k.date {
                                crate::arith::day_number(v)
                            } else {
                                number(v)
                            }
                            .unwrap_or(f64::NAN)
                        })
                        .collect();
                    if versus && k.date {
                        for op in [Op::Le, Op::Lt, Op::Gt, Op::Ge, Op::Eq] {
                            let p = cmp_pred(
                                call(Func::DateOnly, vec![e.clone()]),
                                op,
                                Expr::ReportDate,
                            );
                            let t: Vec<bool> = (0..frame.n)
                                .map(|j| match (v[j].as_date(), frame.day[j]) {
                                    (Some(a), Some(d)) => {
                                        holds(&Value::Date(a), op, &Value::Date(d))
                                    }
                                    _ => false,
                                })
                                .collect();
                            // "not yet": blank, or later than the report date
                            if m > 0 && matches!(op, Op::Gt | Op::Ge) {
                                let open: Vec<bool> =
                                    t.iter().zip(&v).map(|(t, v)| *t || v.is_blank()).collect();
                                f.versus.push((
                                    Pred::Any(vec![Pred::Blank(Box::new(e.clone())), p.clone()]),
                                    open,
                                    cost + 2.0,
                                ));
                            }
                            f.versus.push((p, t, cost + 1.0));
                        }
                    }
                    if node.depth == 0 {
                        f.sorted.push((e, x, v, cost));
                    }
                }
            }
        }
        f
    }
    /// With what the codes begin with; dearer to work out.
    pub fn with_heads(mut self, db: &Db, frame: &Frame, dear: f32) -> Facts {
        self.heads = Begins::all(db, frame, dear);
        self
    }

    /// A condition that keeps (nearly) every marked line and drops as many others as it can.
    /// `conj`: false looks for the best single split instead, true side = marked.
    fn step(
        &self,
        on: &[bool],
        good: &[bool],
        conj: bool,
        days: Option<&[Option<NaiveDate>]>,
    ) -> Option<(Pred, Vec<bool>, f64)> {
        let n = on.iter().filter(|x| **x).count() as f64;
        let p = (0..self.n).filter(|i| on[*i] && good[*i]).count() as f64;
        if p == 0.0 || p == n {
            return None;
        }
        let before = h(p, n);
        let base = p / n;
        let mut best: Option<(Pred, Vec<bool>, f64)> = None;
        let mut offer = |pred: &dyn Fn() -> Pred,
                         mask: &dyn Fn(usize) -> bool,
                         kn: f64,
                         kp: f64,
                         price: f64| {
            // conj: what is dropped must be dropped almost purely
            if conj && (p - kp) > 0.03 * p + 0.5 {
                return;
            }
            if kn <= 0.0 || kn >= n {
                return;
            }
            let after = h(kp, kn) + h(p - kp, n - kn);
            let gain = before - after - price;
            let sure = !conj || kp > 0.0;
            if sure && gain > best.as_ref().map_or(3.0, |b| b.2) {
                best = Some((pred(), (0..self.n).map(mask).collect(), gain));
            }
        };
        let width = ((self.cats.len() + self.blank.len() + self.versus.len()).max(2) as f64).log2();
        for cat in &self.cats {
            let w = cat.values.len();
            let (mut a, mut b) = (vec![0f64; w], vec![0f64; w]);
            for i in 0..self.n {
                if on[i] {
                    a[cat.ids[i] as usize] += 1.0;
                    b[cat.ids[i] as usize] += good[i] as u8 as f64;
                }
            }
            let each = (w as f64).log2().max(1.0) + 1.5;
            let keep: Vec<bool> = (0..w)
                .map(|v| {
                    if a[v] == 0.0 {
                        return true;
                    }
                    if conj {
                        !(b[v] <= 0.02 * a[v] && -(1.0 - base).log2() * a[v] > each)
                    } else {
                        b[v] / a[v] > 0.5
                    }
                })
                .collect();
            let (kn, kp) = (0..w)
                .filter(|v| keep[*v])
                .fold((0.0, 0.0), |s, v| (s.0 + a[v], s.1 + b[v]));
            let k = keep.iter().filter(|k| **k).count();
            let words = k.min(w - k) as f64;
            offer(
                &|| one_of(cat, &keep),
                &|i| keep[cat.ids[i] as usize],
                kn,
                kp,
                width + words * each + cat.cost as f64 * 1.5,
            );
        }
        for (e, m, cost) in &self.blank {
            let (mut bn, mut bp) = (0.0, 0.0);
            for i in 0..self.n {
                if on[i] && m[i] {
                    bn += 1.0;
                    bp += good[i] as u8 as f64;
                }
            }
            let c = width + 2.0 + *cost as f64 * 1.5;
            offer(&|| Pred::Blank(Box::new(e.clone())), &|i| m[i], bn, bp, c);
            offer(
                &|| Pred::Not(Box::new(Pred::Blank(Box::new(e.clone())))),
                &|i| !m[i],
                n - bn,
                p - bp,
                c,
            );
        }
        for b in self.heads.iter().filter(|_| conj) {
            // the longest beginning that all marked lines share, or as good as all
            let all = b.count(on, good);
            let top = all
                .iter()
                .filter(|x| x.2 as f64 >= p * 0.97 - 0.5)
                .min_by_key(|x| (x.1, std::cmp::Reverse(x.0.len())));
            // of beginnings that let in the same lines the shortest says it
            let top = top.and_then(|t| {
                all.iter()
                    .filter(|x| (x.1, x.2) == (t.1, t.2) && t.0.starts_with(&x.0))
                    .min_by_key(|x| x.0.len())
            });
            if let Some((w, a, k)) = top {
                let one = [w.clone()];
                let m = b.mask(&one);
                let price = width + 2.0 + 4.0 * w.chars().count() as f64 + b.cost as f64 * 1.5;
                offer(&|| b.pred(&one), &|i| m[i], *a as f64, *k as f64, price);
            }
        }
        for (pr, m, cost) in &self.versus {
            let (mut bn, mut bp) = (0.0, 0.0);
            for i in 0..self.n {
                if on[i] && m[i] {
                    bn += 1.0;
                    bp += good[i] as u8 as f64;
                }
            }
            offer(
                &|| pr.clone(),
                &|i| m[i],
                bn,
                bp,
                width + 2.0 + *cost as f64 * 1.5,
            );
        }
        // thresholds
        let mut cut = |e: &Expr, x: &[f64], v: &[Value], cost: f64| {
            let mut o: Vec<usize> = (0..self.n).filter(|i| on[*i] && !x[*i].is_nan()).collect();
            if o.len() < 12 {
                return;
            }
            o.sort_by(|a, b| x[*a].total_cmp(&x[*b]));
            let zero = |v: f64| v == 0.0;
            let (mut kn, mut kp) = (0.0, 0.0);
            let (tn, tp) = o
                .iter()
                .fold((0.0, 0.0), |s, i| (s.0 + 1.0, s.1 + good[*i] as u8 as f64));
            let mut found: Option<(f64, usize, bool, f64, f64)> = None;
            for w in 0..o.len() - 1 {
                kn += 1.0;
                kp += good[o[w]] as u8 as f64;
                let (a, b) = (x[o[w]], x[o[w + 1]]);
                if a == b {
                    continue;
                }
                for (up, an, ap) in [(false, kn, kp), (true, tn - kn, tp - kp)] {
                    if conj && (p - ap) > 0.03 * p + 0.5 {
                        continue;
                    }
                    let gain = before - h(ap, an) - h(p - ap, n - an);
                    // a border at zero is one people use; any other must earn its place
                    let price = if zero(a) || zero(b) { 3.0 } else { 9.0 };
                    if found.is_none_or(|f| gain - price > f.0) {
                        found = Some((gain - price, w, up, an, ap));
                    }
                }
            }
            if let Some((_, w, up, an, ap)) = found {
                let (a, b) = (x[o[w]], x[o[w + 1]]);
                let price = if zero(a) || zero(b) { 3.0 } else { 9.0 };
                let (op, val, lim) = match (up, zero(a), zero(b)) {
                    (true, true, _) => (Op::Gt, v[o[w]].clone(), a),
                    (true, ..) => (Op::Ge, v[o[w + 1]].clone(), b),
                    (false, _, true) => (Op::Lt, v[o[w + 1]].clone(), b),
                    (false, ..) => (Op::Le, v[o[w]].clone(), a),
                };
                let val = match val {
                    Value::DateTime(t) => Value::Date(t.date()),
                    v => v,
                };
                let test = |i: usize| match op {
                    Op::Gt => x[i] > lim,
                    Op::Ge => x[i] >= lim,
                    Op::Lt => x[i] < lim,
                    _ => x[i] <= lim,
                };
                let e2 = if matches!(val, Value::Date(_)) && *e != Expr::ReportDate {
                    call(Func::DateOnly, vec![e.clone()])
                } else {
                    e.clone()
                };
                offer(
                    &|| cmp_pred(e2.clone(), op, Expr::Const(val.clone())),
                    &test,
                    an,
                    ap,
                    width + price + cost * 1.5,
                );
            }
        };
        if let Some(d) = days {
            let v: Vec<Value> = d
                .iter()
                .map(|d| d.map_or(Value::Null, Value::Date))
                .collect();
            let x: Vec<f64> = v
                .iter()
                .map(|v| crate::arith::day_number(v).unwrap_or(f64::NAN))
                .collect();
            cut(&Expr::ReportDate, &x, &v, 0.0);
        }
        for (e, x, v, cost) in &self.sorted {
            let isdate = v.iter().any(|v| v.as_date().is_some());
            // running numbers grow with the date: a border on them is a date in disguise
            if !(conj && isdate) && !(conj && self.serial(x)) {
                cut(e, x, v, *cost as f64);
            }
        }
        best
    }

    /// Hardly any value twice.
    fn serial(&self, x: &[f64]) -> bool {
        let k: Set<Key> = x
            .iter()
            .filter(|x| !x.is_nan())
            .map(|x| num_key(*x))
            .collect();
        k.len() * 10 > self.n * 3
    }
    /// Without the facts that take a lookup.
    pub fn near(mut self) -> Facts {
        self.cats.retain(|c| c.cost < 2.0);
        self.blank.retain(|c| c.2 < 2.0);
        self.versus.retain(|c| c.2 < 4.0);
        self
    }

    /// One condition whose truth is the mark, as nearly as possible.
    pub fn split(
        &self,
        on: &[bool],
        good: &[bool],
        days: &[Option<NaiveDate>],
    ) -> Option<(Pred, Vec<bool>)> {
        self.step(on, good, false, Some(days)).map(|x| (x.0, x.1))
    }

    /// The conditions the marked lines have in common and the others do not.
    pub fn filter(&self, on: &[bool], good: &[bool], depth: usize) -> (Vec<Pred>, Vec<bool>) {
        let mut mask = on.to_vec();
        let mut parts: Vec<(Pred, Vec<bool>)> = vec![];
        for _ in 0..5 {
            let Some((p, m, _)) = self.step(&mask, good, true, None) else {
                break;
            };
            mask.iter_mut().zip(&m).for_each(|(a, b)| *a &= b);
            parts.push((p, m));
        }
        let count = |m: &[bool]| {
            (0..self.n).fold((0usize, 0usize), |s, i| {
                if m[i] {
                    (s.0 + 1, s.1 + good[i] as usize)
                } else {
                    s
                }
            })
        };
        self.idle(on, &mut parts, &mut mask);
        // "not yet" holds for a blank date too, unless the lines say otherwise: rows that ended before the
        // copy was made have no blanks to learn from, those of a later day have
        for i in 0..parts.len() {
            let Some(open) = self.not_yet(&parts[i].0) else {
                continue;
            };
            let more = (0..self.n).filter(|j| {
                on[*j]
                    && open.1[*j]
                    && !parts[i].1[*j]
                    && parts.iter().enumerate().all(|(k, x)| k == i || x.1[*j])
            });
            let (mut b, mut g) = (0, 0);
            more.for_each(|j| {
                g += good[j] as usize;
                b += !good[j] as usize;
            });
            if g >= b {
                parts[i] = (open.0.clone(), open.1.clone());
                mask = on.to_vec();
                for (_, x) in &parts {
                    mask.iter_mut().zip(x).for_each(|(a, b)| *a &= b);
                }
            }
        }
        // still strangers inside: maybe two kinds of rows, each with its own mark
        let (n, p) = count(&mask);
        if depth > 0 && n > p + 2 && (n - p) * 20 > n {
            let sure = self.sure(&mask, good);
            if let Some((pred, m)) = sure {
                let rest: Vec<bool> = mask.iter().zip(&m).map(|(a, b)| *a && !b).collect();
                let (rn, rp) = count(&rest);
                if rp * 50 < p.max(1) {
                    parts.push((pred, m.clone()));
                    mask.iter_mut().zip(&m).for_each(|(a, b)| *a &= b);
                } else {
                    let (sub, sm) = self.filter(&rest, good, depth - 1);
                    let (sn, sp) = count(&sm);
                    if !sub.is_empty()
                        && h(rp as f64, rn as f64)
                            > h(sp as f64, sn as f64) + h((rp - sp) as f64, (rn - sn) as f64) + 10.0
                        && sp * 10 >= rp * 9
                    {
                        let any: Vec<bool> =
                            (0..self.n).map(|i| mask[i] && (m[i] || sm[i])).collect();
                        parts.push((Pred::Any(vec![pred, and(sub)]), any.clone()));
                        mask = any;
                    }
                }
            }
        }
        self.idle(on, &mut parts, &mut mask);
        (parts.into_iter().map(|x| x.0).collect(), mask)
    }
    /// Takes out conditions that the others made idle.
    fn idle(&self, on: &[bool], parts: &mut Vec<(Pred, Vec<bool>)>, mask: &mut Vec<bool>) {
        let count = |m: &[bool]| m.iter().filter(|x| **x).count();
        let mut i = 0;
        while parts.len() > 1 && i < parts.len() {
            let mut m = on.to_vec();
            for (_, x) in parts.iter().enumerate().filter(|x| x.0 != i).map(|x| x.1) {
                m.iter_mut().zip(x).for_each(|(a, b)| *a &= b);
            }
            if count(&m) <= count(mask) {
                parts.remove(i);
                *mask = m;
            } else {
                i += 1;
            }
        }
    }
    /// The same condition on a date with blank dates let in.
    fn not_yet(&self, p: &Pred) -> Option<&(Pred, Vec<bool>, f32)> {
        self.versus
            .iter()
            .find(|x| matches!(&x.0, Pred::Any(v) if v.len() == 2 && v[1] == *p))
    }
    /// A condition under which nearly every line is marked, covering a fair share of them.
    fn sure(&self, on: &[bool], good: &[bool]) -> Option<(Pred, Vec<bool>)> {
        let p = (0..self.n).filter(|i| on[*i] && good[*i]).count();
        let mut best: Option<(f64, Pred, Vec<bool>)> = None;
        for cat in &self.cats {
            let w = cat.values.len();
            let (mut a, mut b) = (vec![0usize; w], vec![0usize; w]);
            for i in 0..self.n {
                if on[i] {
                    a[cat.ids[i] as usize] += 1;
                    b[cat.ids[i] as usize] += good[i] as usize;
                }
            }
            let keep: Vec<bool> = (0..w)
                .map(|v| a[v] >= 3 && b[v] * 100 >= a[v] * 97)
                .collect();
            let got: usize = (0..w).filter(|v| keep[*v]).map(|v| b[v]).sum();
            let k = keep.iter().filter(|k| **k).count();
            if k == 0 || k == w || got * 10 < p {
                continue;
            }
            let s = got as f64 - k as f64 * 4.0 - cat.cost as f64 * 2.0;
            if s > best.as_ref().map_or(0.0, |x| x.0) {
                best = Some((
                    s,
                    one_of(cat, &keep),
                    (0..self.n).map(|i| keep[cat.ids[i] as usize]).collect(),
                ));
            }
        }
        for b in &self.heads {
            let mut all: Vec<(String, usize, usize)> = b
                .count(on, good)
                .into_iter()
                .filter(|x| x.2 * 100 >= x.1 * 97 && x.2 * 20 >= p)
                .collect();
            // the shortest first; what begins with one already taken adds nothing
            all.sort_by_key(|x| (x.0.len(), std::cmp::Reverse(x.2)));
            let mut take: Vec<(String, usize, usize)> = vec![];
            for x in all {
                if !take.iter().any(|t| x.0.starts_with(&t.0)) {
                    take.push(x);
                }
            }
            take.truncate(4);
            let got: usize = take.iter().map(|x| x.2).sum();
            if take.is_empty() || got * 10 < p {
                continue;
            }
            let letters: usize = take.iter().map(|x| x.0.chars().count() + 2).sum();
            let s = got as f64 - letters as f64 * 2.0 - b.cost as f64 * 2.0;
            if s > best.as_ref().map_or(0.0, |x| x.0) {
                let w: Vec<String> = take.into_iter().map(|x| x.0).collect();
                best = Some((s, b.pred(&w), b.mask(&w)));
            }
        }
        best.map(|x| (x.1, x.2))
    }
}
