//! Sums, differences, products and ratios of two or three numbers; dates some days apart.
use crate::cell::*;
use crate::kids::scaled;
use crate::lab::*;
use crate::reg::*;
use crate::scope::*;
use model::*;

/// A number (or a date as a day count) worked out for every line.
#[derive(Clone)]
pub struct Num {
    pub expr: Expr,
    pub cost: f32,
    pub v: Vec<f64>,
    pub date: bool,
}
pub fn day_number(v: &Value) -> Option<f64> {
    use chrono::Datelike;
    v.as_date().map(|d| d.num_days_from_ce() as f64)
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum O {
    Add,
    Sub,
    Rsub,
    Mul,
    Div,
    Rdiv,
}
const OPS: [O; 6] = [O::Add, O::Sub, O::Rsub, O::Mul, O::Div, O::Rdiv];
fn go(o: O, a: f64, b: f64) -> f64 {
    match o {
        O::Add => a + b,
        O::Sub => a - b,
        O::Rsub => b - a,
        O::Mul => a * b,
        O::Div => a / b,
        O::Rdiv => b / a,
    }
}
fn say(o: O, a: Expr, b: Expr) -> Expr {
    let (f, a, b) = match o {
        O::Add => (Func::Add, a, b),
        O::Sub => (Func::Sub, a, b),
        O::Rsub => (Func::Sub, b, a),
        O::Mul => (Func::Mul, a, b),
        O::Div => (Func::Div, a, b),
        O::Rdiv => (Func::Div, b, a),
    };
    call(f, vec![a, b])
}
/// A factor a person would use: few digits, or one over few digits.
pub fn nice(r: f64, slack: f64) -> Option<f64> {
    if !r.is_finite() || r == 0.0 || r.abs() > 1e7 || r.abs() < 1e-7 {
        return None;
    }
    let snap = |x: f64, digits: i32| {
        let p = 10f64.powi(digits - 1 - x.abs().log10().floor() as i32);
        (x * p).round() / p
    };
    for d in 1..=4 {
        let s = snap(r, d);
        if (s - r).abs() <= slack {
            return Some(s);
        }
        let i = snap(1.0 / r, d);
        if d <= 3 && (1.0 / i - r).abs() <= slack {
            return Some(1.0 / i);
        }
    }
    None
}

/// Lines to try on, most telling first: large numbers with many digits.
fn probe(g: &Goal, y: &[f64]) -> Vec<usize> {
    let mut p: Vec<usize> = g
        .probe
        .iter()
        .copied()
        .filter(|i| y[*i].is_finite() && y[*i] != 0.0)
        .collect();
    p.sort_by(|a, b| y[*b].abs().total_cmp(&y[*a].abs()));
    // spread: big ones first, then the rest as they came
    let head = p.len().min(6);
    let mut out: Vec<usize> = p[..head].to_vec();
    out.extend(
        g.probe
            .iter()
            .copied()
            .filter(|i| y[*i].is_finite() && !p[..head].contains(i)),
    );
    out
}

struct Test<'g> {
    y: Vec<f64>,
    tol: f64,
    need: usize,
    n: usize,
    _g: &'g [usize],
}
impl Test<'_> {
    fn ok(&self, x: impl Fn(usize) -> f64) -> bool {
        let mut miss = 0;
        for i in 0..self.n {
            let v = x(i);
            if !((v - self.y[i]).abs() <= self.tol + v.abs() * 1e-11) {
                miss += 1;
                if miss > self.n - self.need || (i < 4 && miss > 2) {
                    return false;
                }
            }
        }
        true
    }
    /// Same, for `x * k` with `k` read off one of the first two lines.
    fn ok_scaled(&self, x: impl Fn(usize) -> f64) -> Option<f64> {
        for i in 0..self.n.min(2) {
            let v = x(i);
            // the lines after it must tell of the same factor, before it is looked at closely
            let r = self.y[i] / v;
            let slack = self.tol / v.abs();
            let alike = (0..self.n.min(6))
                .filter(|j| *j != i)
                .filter(|j| {
                    let z = x(*j);
                    (z * r - self.y[*j]).abs() <= self.tol + z.abs() * slack * 1.001
                })
                .count();
            if alike < 2 {
                continue;
            }
            if let Some(k) = nice(self.y[i] / v, self.tol / v.abs()) {
                if k != 1.0 && self.ok(|j| x(j) * k) {
                    return Some(k);
                }
            }
        }
        None
    }
}

/// Combinations that agree on the probe, cheapest first.
pub fn combine(lab: &Lab, g: &Goal, pool: &[Num], three: bool) -> Vec<(Expr, f32)> {
    let dates = g.fld.is == Is::Date;
    let y: Vec<f64> =
        g.y.iter()
            .map(|v| if dates { day_number(v) } else { number(v) }.unwrap_or(f64::NAN))
            .collect();
    let _ = lab;
    let pr = probe(g, &y);
    if pr.len() < 5 {
        return vec![];
    }
    let n = pr.len().min(40);
    let t = Test {
        y: pr[..n].iter().map(|i| y[*i]).collect(),
        tol: if dates {
            0.01
        } else {
            0.5 / pow10(g.fld.dec) * 1.0001
        },
        need: (n * 6).div_ceil(10),
        n,
        _g: &pr,
    };
    let mut seen: Set<u64> = Set::default();
    // the same numbers under two names are one
    let pool: Vec<(&Num, Vec<f64>)> = pool
        .iter()
        .map(|p| (p, pr[..n].iter().map(|i| p.v[*i]).collect::<Vec<f64>>()))
        .filter(|(_, v)| v.iter().filter(|x| x.is_finite()).count() * 2 > n)
        // one on every line, or nought: it changes nothing and says nothing
        .filter(|(p, _)| !(p.v.iter().all(|x| *x == 1.0) || p.v.iter().all(|x| *x == 0.0)))
        .filter(|(p, v)| {
            seen.insert(
                v.iter()
                    .fold(p.date as u64, |h, x| mix(h, (x * 1e4) as i64 as u64)),
            )
        })
        .collect();
    let mut out: Vec<(Expr, f32)> = vec![];
    let konst = |k: f64| Expr::Const(crate::kids::whole(k));
    if dates {
        for (p, v) in pool.iter().filter(|p| p.0.date) {
            let mut c: Map<i64, usize> = Map::default();
            (0..n).for_each(|i| {
                *c.entry((t.y[i] - v[i]) as i64).or_default() += v[i].is_finite() as usize
            });
            if let Some((k, m)) = c.iter().max_by_key(|x| x.1) {
                if *m >= t.need && *k != 0 {
                    out.push((
                        call(Func::AddDays, vec![p.expr.clone(), konst(*k as f64)]),
                        p.cost + 6.0,
                    ));
                }
            }
            for (q, w) in pool.iter().filter(|q| !q.0.date) {
                if t.ok(|i| v[i] + w[i]) {
                    out.push((
                        call(Func::AddDays, vec![p.expr.clone(), q.expr.clone()]),
                        p.cost + q.cost + 3.0,
                    ));
                }
            }
        }
        out.sort_by(|a, b| a.1.total_cmp(&b.1));
        out.truncate(8);
        return out;
    }
    let nums: Vec<&(&Num, Vec<f64>)> = pool.iter().filter(|p| !p.0.date).collect();
    for (p, v) in &nums {
        if let Some(k) = t.ok_scaled(|i| v[i]) {
            out.push((scale(p.expr.clone(), k), p.cost + 4.0));
        }
        if t.ok(|i| -v[i]) {
            out.push((call(Func::Neg, vec![p.expr.clone()]), p.cost + 2.0));
        }
        // a fixed amount apart
        let k = t.y[0] - v[0];
        if k != 0.0
            && (k * 100.0).fract().abs() < 1e-6
            && t.y
                .iter()
                .zip(v)
                .filter(|(a, b)| **a != t.y[0] && **b != v[0])
                .count()
                > 3
            && t.ok(|i| v[i] + k)
        {
            out.push((
                call(Func::Add, vec![p.expr.clone(), konst(k)]),
                p.cost + 8.0,
            ));
        }
    }
    for (i, (p, v)) in pool.iter().enumerate().filter(|p| p.1 .0.date) {
        for (q, w) in pool.iter().skip(i + 1).filter(|q| q.0.date) {
            for (a, x, b, z) in [(p, v, q, w), (q, w, p, v)] {
                for plus in [0.0, 1.0] {
                    if t.ok(|i| x[i] - z[i] + plus) {
                        let e = call(Func::DaysBetween, vec![a.expr.clone(), b.expr.clone()]);
                        out.push((
                            if plus > 0.0 {
                                call(Func::Add, vec![e, konst(1.0)])
                            } else {
                                e
                            },
                            a.cost + b.cost + 3.0 + plus as f32 * 2.0,
                        ));
                    }
                }
            }
        }
    }
    let mut rows: Vec<(Expr, f32)> = crate::base::par(nums.len(), |i| {
        let mut out = vec![];
        if lab.db.time.late() {
            return out;
        }
        let (p, v) = nums[i];
        for (q, w) in &nums[i + 1..] {
            for o in OPS {
                let x = |i: usize| go(o, v[i], w[i]);
                let e = || say(o, p.expr.clone(), q.expr.clone());
                let c = p.cost
                    + q.cost
                    + if matches!(o, O::Div | O::Rdiv) {
                        4.0
                    } else {
                        3.0
                    };
                if t.ok(x) {
                    out.push((e(), c));
                } else if let Some(k) = t.ok_scaled(x) {
                    out.push((scale(e(), k), c + 4.0));
                }
            }
        }
        out
    })
    .into_iter()
    .flatten()
    .collect();
    if rows.is_empty() && three {
        let mut few: Vec<&(&Num, Vec<f64>)> = nums.clone();
        few.sort_by(|a, b| a.0.cost.total_cmp(&b.0.cost));
        few.truncate(64);
        rows = crate::base::par(few.len(), |i| {
            let mut out: Vec<(Expr, f32)> = vec![];
            if lab.db.time.late() {
                return out;
            }
            let (p, v) = few[i];
            for (jj, (q, w)) in few[i + 1..].iter().enumerate() {
                for o in OPS {
                    let two: Vec<f64> = v.iter().zip(w).map(|(a, b)| go(o, *a, *b)).collect();
                    for (kk, (r, u)) in few.iter().enumerate() {
                        let symmetric = matches!(o, O::Add | O::Mul) && kk <= i + 1 + jj;
                        for o2 in OPS {
                            if symmetric
                                && (o2 == O::Add && o == O::Add || o2 == O::Mul && o == O::Mul)
                                || matches!((o, o2), (O::Div | O::Rdiv, O::Rdiv))
                                || kk == i
                                || kk == i + 1 + jj
                            {
                                continue;
                            }
                            let x = |i: usize| go(o2, two[i], u[i]);
                            let c = p.cost + q.cost + r.cost + 6.0;
                            let e =
                                || say(o2, say(o, p.expr.clone(), q.expr.clone()), r.expr.clone());
                            if t.ok(x) {
                                out.push((e(), c));
                            } else if t.n >= 12 {
                                // three factors take only a change of unit
                                let unit = |k: &f64| {
                                    (o, o2) != (O::Mul, O::Mul)
                                        || [1e-3, 1e-6, 1e-2, 1e3].contains(k)
                                };
                                if let Some(k) = t.ok_scaled(x).filter(unit) {
                                    out.push((scale(e(), k), c + 5.0));
                                }
                            }
                            if out.len() > 60 {
                                return out;
                            }
                        }
                    }
                }
            }
            out
        })
        .into_iter()
        .flatten()
        .collect();
    }
    out.extend(rows);
    out.sort_by(|a, b| a.1.total_cmp(&b.1));
    out.truncate(16);
    out
}
fn scale(e: Expr, k: f64) -> Expr {
    let i = 1.0 / k;
    if k.abs() < 1.0 && (i - i.round()).abs() < 1e-9 * i.abs() {
        return call(
            Func::Div,
            vec![e, Expr::Const(crate::kids::whole(i.round()))],
        );
    }
    if (i * 1000.0 - (i * 1000.0).round()).abs() < 1e-9 && decimals(k) >= 6 {
        return call(Func::Div, vec![e, Expr::Const(Value::Num(i))]);
    }
    if k == k.round() {
        return scaled(e, k);
    }
    call(Func::Mul, vec![e, Expr::Const(Value::Num(k))])
}
