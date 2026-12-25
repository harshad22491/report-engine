//! The bench on which rules for one region are tried: the anchored records, what can be reached from
//! them, and how well a list of values fits a column.
use crate::base::*;
use crate::cell::*;
use crate::links;
use crate::reg::*;
use crate::scope::*;
use model::*;

/// How a computed column compares with the workbook's.
#[derive(Clone, Copy, Debug, Default)]
pub struct Fit {
    pub n: usize,
    pub m: usize,
    pub held_n: usize,
    pub held_m: usize,
    /// Bits explained on the dates it was fitted on.
    pub bits: f32,
    pub total: f32,
    /// Different values among the matches.
    pub distinct: usize,
    pub zero_blank: bool,
    pub blank_zero: bool,
}
impl Fit {
    pub fn rate(&self) -> f64 {
        self.m as f64 / (self.n as f64).max(1.0)
    }
    pub fn held(&self) -> f64 {
        self.held_m as f64 / (self.held_n as f64).max(1.0)
    }
    pub fn all(&self) -> f64 {
        (self.m + self.held_m) as f64 / ((self.n + self.held_n) as f64).max(1.0)
    }
}
/// Bits left after paying for the exceptions.
fn padded_text(x: &[Value]) -> bool {
    x.iter()
        .any(|x| matches!(x, Value::Text(t) if t.len() != t.trim().len()))
}
pub fn worth(f: &Fit, cost: f32) -> f32 {
    let p = (f.rate() as f32).clamp(1e-6, 1.0 - 1e-6);
    let h = -(p * p.log2() + (1.0 - p) * (1.0 - p).log2());
    f.bits - f.n as f32 * h.min(if p < 0.5 { 9.0 } else { h }) - cost
}

#[derive(Clone, Debug)]
pub struct Cand {
    pub expr: Expr,
    pub cost: f32,
    pub fit: Fit,
}
impl Cand {
    pub fn worth(&self) -> f32 {
        worth(&self.fit, self.cost)
    }
}
pub fn better(best: &mut Option<Cand>, c: Cand) -> bool {
    if best.as_ref().is_none_or(|b| c.worth() > b.worth()) {
        *best = Some(c);
        return true;
    }
    false
}

/// What is asked of a computed column: the values of one field on the anchored lines.
#[derive(Clone)]
pub struct Goal<'r> {
    pub fld: &'r Fld,
    pub y: Vec<Value>,
    pub keys: Vec<Key>,
    pub bits: Vec<f32>,
    /// Lines the rule sought is for: all, or those a condition left over.
    pub on: Vec<bool>,
    /// Lines to try first: many different values, no kept-aside dates.
    pub probe: Vec<usize>,
}

#[derive(Clone)]
pub struct Lab<'a, 'd> {
    pub db: &'a Db<'d>,
    pub reg: &'a Reg<'a>,
    pub scope: Scope,
    /// Record of each line.
    pub line: Vec<usize>,
    pub held: Vec<bool>,
}

impl<'a, 'd> Lab<'a, 'd> {
    pub fn goal(&self, f: usize) -> Goal<'a> {
        self.goal_on(f, vec![true; self.line.len()])
    }
    pub fn goal_on(&self, f: usize, on: Vec<bool>) -> Goal<'a> {
        let fld = &self.reg.f[f];
        let y: Vec<Value> = self.line.iter().map(|r| fld.y[*r].clone()).collect();
        let keys: Vec<Key> = self.line.iter().map(|r| fld.keys[*r]).collect();
        let bits = self.line.iter().map(|r| fld.bits[*r]).collect();
        // one line per different value first, then repeats
        let mut order: Vec<(u32, usize, usize)> = vec![];
        let mut seen: Map<Key, u32> = Map::default();
        let n = y.len();
        for j in 0..n {
            let i = (j * 7919 + 13) % n.max(1);
            let i = if n % 7919 == 0 { j } else { i };
            if on[i] && !self.held[i] && keys[i] != BLANK {
                let c = seen.entry(keys[i]).or_default();
                order.push((*c, j, i));
                *c += 1;
            }
        }
        order.sort_unstable();
        Goal {
            fld,
            y,
            keys,
            bits,
            on,
            probe: order.iter().take(60).map(|x| x.2).collect(),
        }
    }
    pub fn fit(&self, g: &Goal, x: &[Value]) -> Fit {
        let zero = |v: &Value| number(v) == Some(0.0);
        let (mut yb_x0, mut y0_x0, mut y0_xb, mut yb_xb) = (0, 0, 0, 0);
        for ((y, x), _) in g.y.iter().zip(x).zip(&g.on).filter(|x| *x.1) {
            match (y.is_blank(), x.is_blank()) {
                (true, false) if zero(x) => yb_x0 += 1,
                (false, false) if zero(y) && zero(x) => y0_x0 += 1,
                (false, true) if zero(y) => y0_xb += 1,
                (true, true) => yb_xb += 1,
                _ => {}
            }
        }
        let mut f = Fit {
            zero_blank: yb_x0 > y0_x0,
            blank_zero: y0_xb > yb_xb,
            ..Default::default()
        };
        let mut seen: Set<Key> = Set::default();
        for (i, (y, x)) in g.y.iter().zip(x).enumerate() {
            if !g.on[i] {
                continue;
            }
            let (yb, xb) = (y.is_blank(), x.is_blank());
            let ok = match (yb, xb) {
                (true, true) => !f.blank_zero,
                (true, false) => f.zero_blank && zero(x),
                (false, true) => f.blank_zero && zero(y),
                _ if f.zero_blank && zero(x) => false,
                _ => agree(y, x, g.fld.dec),
            };
            if self.held[i] {
                f.held_n += 1;
                f.held_m += ok as usize;
            } else {
                f.n += 1;
                f.total += g.bits[i];
                if ok {
                    f.m += 1;
                    f.bits += g.bits[i];
                    if !yb {
                        seen.insert(g.keys[i]);
                    }
                }
            }
        }
        f.distinct = seen.len();
        f
    }
    /// Quick look: could these values be the column at all? `need`: share of the probe that must agree.
    pub fn quick(&self, g: &Goal, need: f64, x: impl Fn(usize) -> Value) -> bool {
        let n = g.probe.len();
        let most = n - (n as f64 * need).ceil() as usize;
        let mut miss = 0;
        for &i in &g.probe {
            if !agree(&g.y[i], &x(i), g.fld.dec) {
                miss += 1;
                if miss > most {
                    return false;
                }
            }
        }
        n > 0
    }
    /// The expression as it will be used: rounded and blanked the way the book shows it.
    pub fn dress(&self, g: &Goal, e: Expr, x: &[Value], f: &Fit) -> Expr {
        let mut e = e;
        if g.fld.is == Is::Number {
            let rounded =
                g.y.iter()
                    .zip(x)
                    .zip(&g.on)
                    .filter(|x| *x.1)
                    .any(|((y, x), _)| match (number(y), number(x)) {
                        (Some(a), Some(b)) => {
                            (a - b).abs() > 1e-7 * (1.0 + b.abs()) && near(a, b, g.fld.dec)
                        }
                        _ => false,
                    });
            if rounded && g.fld.dec < 6 && !matches!(&e, Expr::Call { f: Func::Round, .. }) {
                e = call(
                    Func::Round,
                    vec![e, Expr::Const(Value::Int(g.fld.dec as i64))],
                );
            }
        }
        if f.zero_blank {
            e = call(Func::NullIf, vec![e, Expr::Const(Value::Int(0))]);
        }
        if f.blank_zero {
            e = call(Func::Coalesce, vec![e, Expr::Const(Value::Int(0))]);
        }
        if g.fld.is == Is::Text {
            // capitals and spaces do not count in the search; they do in the report
            let (mut n, mut as_is, mut up, mut low, mut tidy) = (0, 0, 0, 0, 0);
            for ((y, x), _) in g.y.iter().zip(x).zip(&g.on).filter(|x| *x.1) {
                if let (Value::Text(a), Value::Text(b)) = (y, x) {
                    let a = a.trim();
                    if a.to_uppercase() == b.trim().to_uppercase()
                        && a.chars().any(|c| c.is_alphabetic())
                    {
                        n += 1;
                        as_is += (a == &**b) as usize;
                        tidy += (a == b.trim()) as usize;
                        up += (a == b.trim().to_uppercase()) as usize;
                        low += (a == b.trim().to_lowercase()) as usize;
                    }
                }
            }
            if n > 0 && as_is * 10 < n * 9 {
                if tidy < n && tidy * 50 < n * 49 && up.max(low) > tidy {
                    e = call(if up >= low { Func::Upper } else { Func::Lower }, vec![e]);
                }
                if as_is < tidy || as_is < up.max(low) && padded_text(x) {
                    e = call(Func::Trim, vec![e]);
                }
            }
        }
        // codes that lost or gained their zeros, and dates that carry a time
        let mut plain = 0;
        let mut padded: Map<usize, usize> = Map::default();
        let (mut both, mut time, mut tonum) = (0, 0, 0);
        for ((y, x), _) in g.y.iter().zip(x).zip(&g.on).filter(|x| *x.1) {
            if y.is_blank() || x.is_blank() || !agree(y, x, g.fld.dec) {
                continue;
            }
            both += 1;
            if matches!(x, Value::DateTime(t) if t.time() != chrono::NaiveTime::MIN)
                && matches!(y, Value::Date(_))
            {
                time += 1;
            }
            match (y, x) {
                (Value::Text(a), _) if text_number(a).is_some() => {
                    let (a, b) = (a.trim(), show(x));
                    if a == b {
                        plain += 1;
                    } else if a.starts_with('0') && a.len() > b.len() {
                        *padded.entry(a.len()).or_default() += 1;
                    }
                }
                (Value::Int(_) | Value::Num(_), Value::Text(b))
                    if b.trim().starts_with('0') && b.trim().len() > 1 =>
                {
                    tonum += 1
                }
                _ => {}
            }
        }
        if time * 10 > both * 9 && both > 0 {
            e = call(Func::DateOnly, vec![e]);
        }
        if tonum * 10 > both {
            e = call(Func::ToNumber, vec![e]);
        }
        if let Some((w, n)) = padded.iter().max_by_key(|x| x.1) {
            if *n > plain && *n * 10 > both {
                e = call(
                    Func::PadLeft,
                    vec![
                        e,
                        Expr::Const(Value::Int(*w as i64)),
                        Expr::Const(Value::text("0")),
                    ],
                );
            }
        }
        e
    }
    /// Values, fit and price of any expression.
    pub fn weigh(&self, g: &Goal, expr: Expr, cost: f32) -> Cand {
        let x = self.scope.eval(self.db, &expr);
        let fit = self.fit(g, &x);
        let expr = self.dress(g, expr, &x, &fit);
        Cand { expr, cost, fit }
    }
    /// Which lines the values agree on, blanks told as `fit` told them.
    pub fn same(&self, g: &Goal, x: &[Value]) -> Vec<bool> {
        let f = self.fit(g, x);
        let zero = |v: &Value| number(v) == Some(0.0);
        g.y.iter()
            .zip(x)
            .map(|(y, x)| match (y.is_blank(), x.is_blank()) {
                (true, true) => !f.blank_zero,
                (true, false) => f.zero_blank && zero(x),
                (false, true) => f.blank_zero && zero(y),
                _ => !(f.zero_blank && zero(x)) && agree(y, x, g.fld.dec),
            })
            .collect()
    }
    /// The same bench with only these lines.
    pub fn cut(&self, at: &[usize]) -> Lab<'a, 'd> {
        let group = self.scope.group.as_ref().map(|k| {
            let mut rows = vec![];
            let mut start = vec![0u32];
            for i in at {
                rows.extend(k.of(*i));
                start.push(rows.len() as u32);
            }
            Kids {
                rest: Pred::True,
                start,
                out: vec![],
                frame: k.frame.pick(&rows),
            }
        });
        Lab {
            db: self.db,
            reg: self.reg,
            scope: Scope {
                frame: self.scope.frame.pick(at),
                group,
            },
            line: at.iter().map(|i| self.line[*i]).collect(),
            held: at.iter().map(|i| self.held[*i]).collect(),
        }
    }
    /// Columns of every row reachable by lookups.
    pub fn direct(
        &self,
        goals: &[Goal],
        best: &mut [Vec<Cand>],
        frame: &Frame,
        base: f32,
        need: f64,
        wrap: &(dyn Fn(Expr) -> Expr + Sync),
    ) {
        let todo: Vec<(usize, usize)> = (0..frame.nodes.len())
            .filter(|i| frame.nodes[*i].depth < 90)
            .flat_map(|i| (0..self.db.width(frame.nodes[i].table)).map(move |c| (i, c)))
            .collect();
        let got = par(todo.len(), |k| {
            let (i, c) = todo[k];
            let node = &frame.nodes[i];
            let col_ = self.db.col(node.table, c);
            let mut out: Vec<(usize, Cand)> = vec![];
            if col_.blanks == col_.len() {
                return out;
            }
            for (gi, g) in goals.iter().enumerate() {
                match g.fld.is {
                    Is::Date if !col_.date => continue,
                    Is::Number if !col_.numeric => continue,
                    Is::Text if col_.date => continue,
                    _ => {}
                }
                if self.quick(g, need, |j| frame.value(self.db, i, c, j).clone()) {
                    let x: Vec<Value> = (0..frame.n)
                        .map(|j| frame.value(self.db, i, c, j).clone())
                        .collect();
                    let fit = self.fit(g, &x);
                    if fit.rate() > need * 0.6 {
                        let e = wrap(col(&node.alias, self.db.name(node.table, c)));
                        out.push((
                            gi,
                            Cand {
                                expr: self.dress(g, e, &x, &fit),
                                cost: base + node.cost + 1.0 + c as f32 * 0.02,
                                fit,
                            },
                        ));
                    }
                }
            }
            out
        });
        for (g, c) in got.into_iter().flatten() {
            best[g].push(c);
        }
    }
}

/// Lookups from every node, wide this time: the anchored lines are few.
pub fn widen(db: &Db, frame: &mut Frame, depth: usize, most: usize, dear: f32) {
    // the cheapest way on first, and tables that hold what the workbook shows before others
    let near = db.near.read().unwrap();
    let bonus = |t: usize| near.get(t).copied().unwrap_or(0.0);
    let mut open: Vec<(f32, usize, &links::Link)> = vec![];
    let mut at = 0;
    loop {
        while at < frame.nodes.len() {
            let x = &frame.nodes[at];
            if x.depth < depth {
                let back = x.link.as_ref().map(|l| l.from);
                for l in links::out_of(db, x.table) {
                    if x.cost + l.cost > dear {
                        break;
                    }
                    if Some(l.to) != back || x.depth == 0 {
                        let step = x.depth as f32 * 6.0;
                        open.push((x.cost + l.cost + step - bonus(l.to), at, l));
                    }
                }
            }
            at += 1;
        }
        if frame.nodes.len() >= most {
            break;
        }
        let Some(i) =
            (0..open.len()).min_by(|a, b| open[*a].0.total_cmp(&open[*b].0).then(a.cmp(b)))
        else {
            break;
        };
        let (_, from, l) = open.remove(i);
        frame.follow(db, from, l);
    }
}
