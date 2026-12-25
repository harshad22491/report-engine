//! Totals in which rows count differently: only the rows of one account out of thousands, returns taken
//! off, grams among kilos. Rows fall into cells by one, two or three columns of few words; the weight of
//! every cell is read off the lines, by votes or as an exact system of equations.
use crate::arith::nice;
use crate::base::*;
use crate::cell::*;
use crate::kids::*;
use crate::lab::*;
use crate::scope::*;
use model::*;

/// Rule, price, share of the lines with a figure it is right on.
pub type Way = (Expr, f32, f64);
const FACTORS: [f64; 6] = [1.0, -1.0, 1e-3, -1e-3, 1e3, 1e-2];

struct Lines<'k> {
    k: &'k KidSet,
    at: Vec<usize>,
    y: Vec<f64>,
    filled: usize,
    tol: f64,
    /// Only rows with this word in this column.
    only: Option<(&'k Cat, u8)>,
}
impl<'k> Lines<'k> {
    fn new(k: &'k KidSet, g: &Goal, at: &[usize]) -> Option<Lines<'k>> {
        let at: Vec<usize> = at.iter().copied().filter(|l| k.kids.has(*l)).collect();
        let y: Vec<f64> = at.iter().map(|l| number(&g.y[*l]).unwrap_or(0.0)).collect();
        let filled = y.iter().filter(|v| **v != 0.0).count();
        let tol = 0.5 / pow10(g.fld.dec) * 1.0001;
        (filled >= 5).then(|| Lines {
            only: None,
            k,
            at,
            filled,
            y,
            tol,
        })
    }
    /// One row to a line: nothing to add up.
    fn dull(&self) -> bool {
        let many = self
            .at
            .iter()
            .filter(|i| self.k.kids.of(**i).len() > 1)
            .count();
        many * 20 < self.at.len()
    }
    fn hit(&self, x: f64, i: usize) -> bool {
        (x - self.y[i]).abs() <= self.tol + self.y[i].abs() * 1e-10
    }
    fn rows(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        self.k
            .kids
            .of(self.at[i])
            .filter(|j| self.k.ok[*j] && self.only.is_none_or(|(c, w)| c.ids[*j] == w))
    }
}
/// A long list, to find one word in.
pub struct Long {
    pub expr: Expr,
    pub ids: Vec<u32>,
    pub values: Vec<Value>,
    pub cost: f32,
}
pub fn long(db: &Db, fr: &Frame) -> Vec<Long> {
    let mut out: Vec<Long> = vec![];
    for (i, node) in fr.nodes.iter().enumerate() {
        if node.depth > 2 || node.cost > 9.0 {
            continue;
        }
        for c in 0..db.width(node.table) {
            let x = db.col(node.table, c);
            let d = db.distinct(node.table, c);
            if x.date
                || x.numeric && !x.whole
                || !(8..=20_000).contains(&d)
                || d * 10 > x.len() * 9 && node.depth == 0
            {
                continue;
            }
            let mut seen: Map<Key, u32> = Map::default();
            let mut values = vec![];
            let ids: Vec<u32> = (0..fr.n)
                .map(|j| {
                    let v = fr.value(db, i, c, j);
                    *seen.entry(key(&v)).or_insert_with(|| {
                        values.push(v.clone());
                        values.len() as u32 - 1
                    })
                })
                .collect();
            if values.len() < 8 || out.iter().any(|o| o.ids == ids) {
                continue;
            }
            // a word people read says more than the code beside it
            let word = values
                .iter()
                .take(20)
                .any(|v| matches!(v, Value::Text(t) if t.trim().len() > 5));
            let cost = node.cost + 1.0 + c as f32 * 0.02 + if word { 0.0 } else { 0.4 };
            out.push(Long {
                expr: col(&node.alias, db.name(node.table, c)),
                ids,
                values,
                cost,
            });
        }
    }
    out.sort_by(|a, b| a.cost.total_cmp(&b.cost));
    out.truncate(14);
    out
}

/// Words under which the rows of a line add up to its figure, and on what share of the lines.
pub fn words(
    db: &Db,
    k: &KidSet,
    ms: &[Measure],
    g: &Goal,
    at: &[usize],
) -> Vec<(Expr, Value, f64)> {
    let Some(l) = Lines::new(k, g, at) else {
        return vec![];
    };
    let short: Vec<Long> = k
        .cats
        .iter()
        .filter(|c| matches!(c.expr, Expr::Col { .. }))
        .map(|c| Long {
            expr: c.expr.clone(),
            ids: c.ids.iter().map(|i| *i as u32).collect(),
            values: c.values.clone(),
            cost: c.cost,
        })
        .collect();
    let cols: Vec<&Long> = k.long(db).iter().chain(&short).collect();
    let mut out = vec![];
    for m in ms.iter().filter(|m| !m.count).take(8) {
        let signs = m.v.iter().any(|v| *v < 0.0) && m.v.iter().any(|v| *v > 0.0);
        for c in &cols {
            for s in [None, Some(Op::Lt), Some(Op::Gt)] {
                if s.is_none() || signs {
                    votes(&l, m, c, s)
                        .into_iter()
                        .take(2)
                        .filter(|v| v.2 > 0.5 && !c.values[v.0 as usize].is_blank())
                        .for_each(|v| {
                            out.push((c.expr.clone(), c.values[v.0 as usize].clone(), v.2))
                        });
                }
            }
        }
    }
    out
}

/// One kind of thing out of many, whose rows then count differently: kilos of one group, returns taken off.
fn within(l: &Lines, ms: &[&Measure], out: &mut Vec<Way>) {
    // the word must be there on every line with a figure, and say more than most
    let mut words: Vec<(f64, &Cat, u8)> = vec![];
    for c in l.k.cats.iter().filter(|c| c.values.len() > 2) {
        let mut on = vec![0usize; c.values.len()];
        let mut rows = vec![0usize; c.values.len()];
        for i in (0..l.y.len()).filter(|i| l.y[*i] != 0.0) {
            let mut seen = vec![false; c.values.len()];
            for j in l.rows(i) {
                let w = c.ids[j] as usize;
                rows[w] += 1;
                on[w] += !std::mem::replace(&mut seen[w], true) as usize;
            }
        }
        let all = rows.iter().sum::<usize>().max(1) as f64;
        for w in 0..c.values.len() {
            let share = rows[w] as f64 / all;
            if on[w] * 100 >= l.filled * 96 && share < 0.6 && !c.values[w].is_blank() {
                words.push((share + c.cost as f64 * 0.01, c, w as u8));
            }
        }
    }
    words.sort_by(|a, b| a.0.total_cmp(&b.0));
    // a code, its name and its price single out the same rows: one of them is enough
    let mut seen: Set<u64> = Set::default();
    words.retain(|(_, c, w)| {
        let rows = (0..l.y.len()).flat_map(|i| l.rows(i)).enumerate();
        let same = rows
            .filter(|x| c.ids[x.1] == *w)
            .fold(7u64, |h, x| mix(h, x.0 as u64));
        seen.insert(same)
    });
    // and no column with many words keeps the others from their turn
    let mut nth: Map<usize, usize> = Map::default();
    let turn: Vec<usize> = words
        .iter()
        .map(|w| {
            let n = nth.entry(w.1 as *const Cat as usize).or_default();
            *n += 1;
            *n / 3
        })
        .collect();
    let mut order: Vec<usize> = (0..words.len()).collect();
    order.sort_by_key(|i| turn[*i]);
    let words: Vec<(f64, &Cat, u8)> = order.into_iter().map(|i| words[i]).collect();
    let ms: Vec<&Measure> = ms.iter().filter(|m| !m.count).take(4).copied().collect();
    for (_, c, w) in words.into_iter().take(30) {
        let part = Lines {
            k: l.k,
            at: l.at.clone(),
            y: l.y.clone(),
            filled: l.filled,
            tol: l.tol,
            only: Some((c, w)),
        };
        let rows: Vec<usize> = (0..l.y.len()).flat_map(|i| part.rows(i)).collect();
        // columns that still tell these rows apart, each split once
        let mut few: Vec<&Cat> = vec![];
        for x in l.k.cats.iter().filter(|x| x.values.len() <= 30) {
            let split = |x: &Cat| {
                let mut m: Map<u32, u32> = Map::default();
                rows.iter().fold(0u64, |h, j| {
                    let n = m.len() as u32;
                    h.rotate_left(7) ^ mix(3, *m.entry(x.ids[*j] as u32).or_insert(n) as u64)
                })
            };
            let first = rows.first().map(|j| x.ids[*j]);
            if rows.iter().any(|j| Some(x.ids[*j]) != first)
                && !few.iter().any(|f| split(f) == split(x))
            {
                few.push(x);
            }
            if few.len() == 7 {
                break;
            }
        }
        if few.is_empty() {
            continue;
        }
        let small = Small::new(&part, &ms, &few);
        for mi in 0..ms.len() {
            let mut one = |p: &[usize]| {
                let cs: Vec<&Cat> = p.iter().map(|i| few[*i]).collect();
                match solve(&part, &small, mi, ms[mi], p, few.len(), &cs) {
                    Ok(Some(w)) => {
                        let good = w.2 > 0.93;
                        out.push(w);
                        good
                    }
                    _ => false,
                }
            };
            let n = few.len();
            let mut done = (0..n).any(|i| one(&[i]));
            done = done || (0..n).any(|i| (i + 1..n).any(|j| one(&[i, j])));
            if done || (0..n).any(|i| (i + 1..n).any(|j| (j + 1..n).any(|h| one(&[i, j, h])))) {
                return;
            }
        }
    }
}

pub fn weights(db: &Db, k: &KidSet, ms: &[Measure], g: &Goal, at: &[usize]) -> Vec<Way> {
    let Some(l) = Lines::new(k, g, at) else {
        return vec![];
    };
    let mut out: Vec<Way> = vec![];
    if l.dull() {
        return out;
    }
    let long = k.long(db);
    let ms: Vec<&Measure> = ms
        .iter()
        .filter(|m| !(m.count && g.fld.dec > 0))
        .take(10)
        .collect();
    for m in &ms {
        // money that came in and money that went out, told apart by the sign
        let signs = m.v.iter().any(|v| *v < 0.0) && m.v.iter().any(|v| *v > 0.0) && !m.count;
        for c in long {
            vote(&l, m, c, None, &mut out);
            if signs {
                vote(&l, m, c, Some(Op::Lt), &mut out);
                vote(&l, m, c, Some(Op::Gt), &mut out);
            }
        }
    }
    if out.iter().any(|o| o.2 > 0.93) {
        return best(out);
    }
    // rows of a line that agree in every short column are one from here on
    let few: Vec<&Cat> = k
        .cats
        .iter()
        .filter(|c| c.values.len() <= 14)
        .take(8)
        .collect();
    let small = Small::new(&l, &ms, &few);
    // a finer split can say all a coarser one can: three columns first, two where three are too fine
    let n = few.len();
    let mut picks: Vec<Vec<usize>> = vec![];
    for i in 0..n {
        for j in i + 1..n {
            for h in j + 1..n {
                picks.push(vec![i, j, h]);
            }
        }
    }
    if n < 3 {
        picks.push((0..n).collect());
    }
    for (mi, m) in ms.iter().enumerate() {
        if db.time.late() {
            break;
        }
        let mut pairs: Vec<Vec<usize>> = vec![];
        for p in &picks {
            let cs: Vec<&Cat> = p.iter().map(|i| few[*i]).collect();
            match solve(&l, &small, mi, m, p, few.len(), &cs) {
                Ok(Some(w)) => out.push(w),
                Ok(None) => {}
                Err(()) => {
                    for q in [[0, 1], [0, 2], [1, 2]] {
                        if p.len() == 3 && !pairs.iter().any(|x| *x == [p[q[0]], p[q[1]]]) {
                            pairs.push(vec![p[q[0]], p[q[1]]]);
                        }
                    }
                }
            }
        }
        for p in &pairs {
            let cs: Vec<&Cat> = p.iter().map(|i| few[*i]).collect();
            if let Ok(Some(w)) = solve(&l, &small, mi, m, p, few.len(), &cs) {
                out.push(w);
            }
        }
        if out.iter().filter(|o| o.2 > 0.93).count() > 2 {
            break;
        }
    }
    if !out.iter().any(|o| o.2 > 0.93) && !db.time.late() {
        within(&l, &ms, &mut out);
    }
    best(out)
}
fn best(mut out: Vec<Way>) -> Vec<Way> {
    out.sort_by(|a, b| (b.2 - b.1 as f64 * 0.003).total_cmp(&(a.2 - a.1 as f64 * 0.003)));
    out.truncate(5);
    out
}
fn times(e: Expr, w: f64) -> Expr {
    match w {
        1.0 => e,
        -1.0 => call(Func::Neg, vec![e]),
        w => scaled(e, w),
    }
}

/// Which one word of a long list gives the figure on most lines?
fn votes(l: &Lines, m: &Measure, c: &Long, sign: Option<Op>) -> Vec<(u32, usize, f64)> {
    let mut votes: Map<(u32, usize), usize> = Map::default();
    let mut sum = vec![0.0f64; c.values.len()];
    let mut on = vec![false; c.values.len()];
    let mut touched: Vec<u32> = vec![];
    let filled: Vec<usize> = (0..l.y.len()).filter(|i| l.y[*i] != 0.0).collect();
    // a word that is right on every other line shows itself on a few
    let step = (filled.len() / 24).max(1);
    let first = filled.iter().step_by(step);
    let then = (0..filled.len())
        .filter(|i| i % step != 0)
        .map(|i| &filled[i]);
    for (seen, i) in first.chain(then).enumerate() {
        if seen == 24 && votes.values().max().is_none_or(|v| *v < 5) {
            return vec![];
        }
        for j in l.rows(*i) {
            let v = m.v[j];
            let side = match sign {
                None => true,
                Some(Op::Lt) => v < 0.0,
                _ => v > 0.0,
            };
            if !v.is_nan() && side {
                let id = c.ids[j] as usize;
                if !on[id] {
                    on[id] = true;
                    touched.push(id as u32);
                }
                sum[id] += v;
            }
        }
        for v in touched.drain(..) {
            let s = std::mem::take(&mut sum[v as usize]);
            on[v as usize] = false;
            for (fi, f) in FACTORS.iter().enumerate() {
                if l.hit(s * f, *i) && !(m.count && *f != 1.0) {
                    *votes.entry((v, fi)).or_default() += 1;
                    break;
                }
            }
        }
    }
    let mut v: Vec<((u32, usize), usize)> = votes.into_iter().filter(|v| v.1 >= 4).collect();
    v.sort_by_key(|v| (std::cmp::Reverse(v.1), v.0));
    v.into_iter()
        .map(|((id, fi), n)| (id, fi, n as f64 / l.filled as f64))
        .collect()
}
fn vote(l: &Lines, m: &Measure, c: &Long, sign: Option<Op>, out: &mut Vec<Way>) {
    for (id, fi, share) in votes(l, m, c, sign).into_iter().take(2) {
        let value = &c.values[id as usize];
        if share < 0.3 || value.is_blank() {
            continue;
        }
        let f = if m.count {
            AggFunc::Count
        } else {
            AggFunc::Sum
        };
        let mut p = cmp_pred(c.expr.clone(), Op::Eq, Expr::Const(value.clone()));
        if let Some(op) = sign {
            p = and(vec![
                p,
                cmp_pred(m.expr.clone(), op, Expr::Const(Value::Int(0))),
            ]);
        }
        let e = times(l.k.agg(f, m.expr.clone(), p, vec![]), FACTORS[fi]);
        // one word out of so many
        let price = l.k.cost + m.cost + c.cost + 2.0 + (c.values.len() as f32).log2() * 0.5;
        out.push((
            e,
            price + if fi > 0 { 2.0 } else { 0.0 } + if sign.is_some() { 3.0 } else { 0.0 },
            share,
        ));
    }
}

/// The rows of the lines, taken together where every short column agrees.
struct Small {
    /// Per line: the words of its short columns, and what each measure adds up to under them.
    rows: Vec<Vec<(u64, Vec<f64>)>>,
}
impl Small {
    fn new(l: &Lines, ms: &[&Measure], few: &[&Cat]) -> Small {
        let mut at: Map<u64, usize> = Map::default();
        let rows = (0..l.y.len())
            .map(|i| {
                at.clear();
                let mut out: Vec<(u64, Vec<f64>)> = vec![];
                for j in l.rows(i) {
                    let id = few.iter().fold(0u64, |h, c| h << 5 | c.ids[j] as u64);
                    let x = *at.entry(id).or_insert_with(|| {
                        out.push((id, vec![0.0; ms.len()]));
                        out.len() - 1
                    });
                    for (s, m) in out[x].1.iter_mut().zip(ms) {
                        if !m.v[j].is_nan() {
                            *s += m.v[j];
                        }
                    }
                }
                out
            })
            .collect();
        Small { rows }
    }
}

/// The weight of every cell, as the solution of as many lines as there are cells. An error: too many cells.
fn solve(
    l: &Lines,
    small: &Small,
    mi: usize,
    m: &Measure,
    pick: &[usize],
    all: usize,
    cs: &[&Cat],
) -> Result<Option<Way>, ()> {
    let mut cells: Map<u32, usize> = Map::default();
    let mut names: Vec<u32> = vec![];
    let mut a: Vec<Vec<(usize, f64)>> = Vec::with_capacity(l.y.len());
    for r in &small.rows {
        let mut row: Vec<(usize, f64)> = vec![];
        for (id, s) in r.iter().filter(|r| r.1[mi] != 0.0) {
            let id = pick.iter().fold(0u32, |h, c| {
                h * 32 + ((id >> (5 * (all - 1 - c))) & 31) as u32
            });
            let c = *cells.entry(id).or_insert_with(|| {
                names.push(id);
                names.len() - 1
            });
            match row.iter_mut().find(|r| r.0 == c) {
                Some(r) => r.1 += s[mi],
                None => row.push((c, s[mi])),
            }
        }
        a.push(row);
        if names.len() > 40 {
            return Err(());
        }
    }
    Ok(weigh(l, m, cs, &names, &a))
}
fn weigh(
    l: &Lines,
    m: &Measure,
    cs: &[&Cat],
    names: &[u32],
    a: &[Vec<(usize, f64)>],
) -> Option<Way> {
    let n = names.len();
    if n < 2 || l.filled < n + 4 {
        return None;
    }
    let mut seed = 0x9E37_79B9u64;
    let mut best: Option<(usize, Vec<f64>)> = None;
    for turn in 0..5 {
        // another order of the lines each time: a line the book has wrong must not be in every try
        let mut order: Vec<usize> = (0..l.y.len()).collect();
        for i in (1..order.len()).rev() {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            order.swap(i, (seed % (i as u64 + 1)) as usize);
        }
        let Some(w) = gauss(a, &l.y, n, &order) else {
            continue;
        };
        let near: Vec<f64> = w
            .iter()
            .map(|w| {
                if w.abs() < 2e-4 {
                    return 0.0;
                }
                nice(*w, (w.abs() * 0.02).min(0.05)).unwrap_or(f64::NAN)
            })
            .collect();
        if near.iter().filter(|w| w.is_nan()).count() * 3 > n {
            // figures that hang on nothing here give wild weights at once
            return None;
        }
        if near.iter().any(|w| w.is_nan()) {
            if turn >= 2 && best.is_none() {
                return None;
            }
            continue;
        }
        let hits = (0..l.y.len())
            .filter(|i| l.y[*i] != 0.0)
            .filter(|i| l.hit(a[*i].iter().map(|(c, v)| v * near[*c]).sum(), *i))
            .count();
        if best.as_ref().is_none_or(|b| hits > b.0) {
            best = Some((hits, near));
        }
        if hits * 100 >= l.filled * 97 {
            break;
        }
        if turn >= 1 && best.as_ref().is_some_and(|b| b.0 * 5 < l.filled) {
            return None;
        }
    }
    let (hits, w) = best?;
    if hits * 10 < l.filled * 6 {
        return None;
    }
    let share = hits as f64 / l.filled as f64;
    say(l, m, cs, names, &w).map(|(e, c)| (e, c, share))
}
/// Solves for the weights with the first lines of `order` that say something new.
fn gauss(a: &[Vec<(usize, f64)>], y: &[f64], n: usize, order: &[usize]) -> Option<Vec<f64>> {
    let mut rows: Vec<(usize, Vec<f64>)> = vec![];
    let mut has = vec![false; n];
    for i in order {
        let mut r = vec![0.0; n + 1];
        a[*i].iter().for_each(|(c, v)| r[*c] = *v);
        r[n] = y[*i];
        let size = r[..n].iter().fold(0f64, |a, b| a.max(b.abs()));
        if size == 0.0 {
            continue;
        }
        for (p, q) in &rows {
            let f = r[*p];
            if f != 0.0 {
                r.iter_mut().zip(q).for_each(|(a, b)| *a -= f * b);
            }
        }
        let (p, v) = r[..n]
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
            .map(|x| (x.0, *x.1))?;
        if v.abs() < size * 0.02 {
            continue;
        }
        r.iter_mut().for_each(|x| *x /= v);
        for (_, q) in rows.iter_mut() {
            let f = q[p];
            if f != 0.0 {
                q.iter_mut().zip(&r).for_each(|(a, b)| *a -= f * b);
            }
        }
        has[p] = true;
        rows.push((p, r));
        if rows.len() == n {
            break;
        }
    }
    if rows.len() * 10 < n * 7 {
        return None;
    }
    let mut w = vec![0.0; n];
    rows.iter().for_each(|(p, r)| w[*p] = r[n]);
    Some(w)
}
/// The weights in words: which rows count at all, and how much each kind counts.
fn say(l: &Lines, m: &Measure, cs: &[&Cat], names: &[u32], w: &[f64]) -> Option<(Expr, f32)> {
    let k = cs.len();
    let part = |id: u32, c: usize| ((id >> (5 * (k - 1 - c))) & 31) as usize;
    let live: Vec<usize> = (0..w.len()).filter(|i| w[*i] != 0.0).collect();
    if live.is_empty() {
        return None;
    }
    // which words of each column take part
    let keep: Vec<Vec<bool>> = (0..k)
        .map(|c| {
            let mut v = vec![false; cs[c].values.len()];
            live.iter().for_each(|i| v[part(names[*i], c)] = true);
            v
        })
        .collect();
    if (0..w.len()).any(|i| w[i] == 0.0 && (0..k).all(|c| keep[c][part(names[i], c)])) {
        return None;
    }
    // weight of a cell = weight of its first word x weight of its second ...
    let mut u: Vec<Vec<Option<f64>>> = cs.iter().map(|c| vec![None; c.values.len()]).collect();
    u[0][part(names[live[0]], 0)] = Some(w[live[0]]);
    for c in 1..k {
        u[c][part(names[live[0]], c)] = Some(1.0);
    }
    for _ in 0..live.len() + 1 {
        for i in &live {
            let open: Vec<usize> = (0..k)
                .filter(|c| u[*c][part(names[*i], *c)].is_none())
                .collect();
            let known: f64 = (0..k).filter_map(|c| u[c][part(names[*i], c)]).product();
            match open.len() {
                0 if (known - w[*i]).abs() > w[*i].abs() * 1e-6 => return None,
                1 => u[open[0]][part(names[*i], open[0])] = Some(w[*i] / known),
                _ => {}
            }
        }
    }
    let mut preds = vec![];
    let mut of = m.expr.clone();
    let mut cost = l.k.cost + m.cost + 3.0;
    if let Some((c, w)) = l.only {
        let keep: Vec<bool> = (0..c.values.len()).map(|i| i == w as usize).collect();
        preds.push(one_of(c, &keep));
        cost += c.cost + 2.0;
    }
    let mut whole = 1.0;
    for c in 0..k {
        let mut kinds: Vec<f64> = u[c].iter().flatten().copied().collect();
        let n = kinds.len();
        kinds.sort_by(|a, b| a.total_cmp(b));
        kinds.dedup_by(|a, b| (*a - *b).abs() < 1e-9 * a.abs().max(1.0));
        if keep[c].iter().any(|k| !k) {
            preds.push(one_of(cs[c], &keep[c]));
            cost += cs[c].cost + 1.0 + n as f32 * 1.5;
        }
        if kinds.len() == 1 {
            whole *= kinds[0];
            continue;
        }
        if m.count {
            return None;
        }
        // the commonest weight is what everything else is measured by
        let base = if kinds.contains(&1.0) {
            1.0
        } else {
            kinds[kinds.len() - 1]
        };
        whole *= base;
        let pairs: Vec<(Value, Value)> = u[c]
            .iter()
            .enumerate()
            .filter_map(|(v, x)| Some((cs[c].values[v].clone(), whole_or(x.as_ref()? / base))))
            .collect();
        if pairs.iter().any(|p| p.0.is_blank()) {
            return None;
        }
        // each counts for what it says itself, such as 1 and -1
        if pairs
            .iter()
            .all(|(v, x)| number(v).is_some() && number(v) == number(x))
        {
            cost += cs[c].cost + 2.0;
            of = call(Func::Mul, vec![of, cs[c].expr.clone()]);
            continue;
        }
        cost += cs[c].cost + 2.0 + n as f32 * 1.5;
        let by = Expr::Map {
            of: Box::new(cs[c].expr.clone()),
            pairs,
            otherwise: None,
        };
        of = call(Func::Mul, vec![of, by]);
    }
    if m.count && whole != 1.0 {
        return None;
    }
    if whole != 1.0 {
        cost += 2.0;
    }
    let f = if m.count {
        AggFunc::Count
    } else {
        AggFunc::Sum
    };
    Some((times(l.k.agg(f, of, and(preds), vec![]), whole), cost))
}
fn whole_or(x: f64) -> Value {
    whole(nice(x, x.abs() * 1e-6).unwrap_or(x))
}

/// Texts of several rows, joined with commas.
pub fn joined(db: &Db, k: &KidSet, g: &Goal, at: &[usize]) -> Vec<Way> {
    let split = |v: &Value| -> Vec<Key> {
        show(v)
            .split(',')
            .map(|p| text_key(p.trim()))
            .filter(|k| *k != BLANK)
            .collect()
    };
    let y: Vec<(usize, Vec<Key>)> = at
        .iter()
        .map(|i| (*i, split(&g.y[*i])))
        .filter(|x| !x.1.is_empty())
        .collect();
    let many = y.iter().filter(|x| x.1.len() > 1).count();
    if many < 4 || many * 20 < y.len() {
        return vec![];
    }
    let fr = &k.kids.frame;
    let mut out: Vec<Way> = vec![];
    for (ni, node) in fr.nodes.iter().enumerate().filter(|n| n.1.depth <= 2) {
        for c in 0..db.width(node.table) {
            let x = db.col(node.table, c);
            if x.date || x.numeric && !x.whole || db.distinct(node.table, c) < 3 {
                continue;
            }
            let keys = |i: usize, on: &dyn Fn(usize) -> bool| -> Vec<Key> {
                let mut v: Vec<Key> = k
                    .kids
                    .of(i)
                    .filter(|j| k.ok[*j] && on(*j) && fr.rows[ni][*j] != NONE)
                    .map(|j| x.key(fr.rows[ni][j] as usize))
                    .filter(|k| *k != BLANK)
                    .collect();
                v.sort_unstable();
                v.dedup();
                v
            };
            let want: Vec<Vec<Key>> = y
                .iter()
                .map(|x| {
                    let mut v = x.1.clone();
                    v.sort_unstable();
                    v.dedup();
                    v
                })
                .collect();
            let all = |_: usize| true;
            // every word asked for must be there, else no filter helps
            let there = y
                .iter()
                .zip(&want)
                .take(60)
                .filter(|(l, w)| {
                    let h = keys(l.0, &all);
                    w.iter().all(|k| h.binary_search(k).is_ok())
                })
                .count();
            if there * 10 < y.len().min(60) * 7 {
                continue;
            }
            let score = |on: &dyn Fn(usize) -> bool| {
                y.iter()
                    .zip(&want)
                    .filter(|(l, w)| keys(l.0, on) == **w)
                    .count() as f64
                    / y.len() as f64
            };
            let of = col(&node.alias, db.name(node.table, c));
            let mut best = (score(&all), Pred::True, 0.0);
            for cat in k.cats.iter().take(14) {
                for v in 0..cat.values.len().min(14) {
                    let s = score(&|j| cat.ids[j] as usize == v);
                    if s > best.0 + 0.03 {
                        let keep: Vec<bool> = (0..cat.values.len()).map(|x| x == v).collect();
                        best = (s, one_of(cat, &keep), cat.cost + 3.0);
                    }
                }
            }
            if best.0 > 0.4 {
                let cost = k.cost + node.cost + 4.0 + best.2;
                out.push((
                    k.agg(AggFunc::JoinText, of.clone(), best.1.clone(), vec![]),
                    cost,
                    best.0,
                ));
                // or in the order the rows were entered
                if let Some(o) =
                    (0..db.width(fr.nodes[0].table)).find(|c| db.col(fr.nodes[0].table, *c).code)
                {
                    let o = vec![(
                        col(&fr.nodes[0].alias, db.name(fr.nodes[0].table, o)),
                        false,
                    )];
                    out.push((k.agg(AggFunc::JoinText, of, best.1, o), cost + 2.0, best.0));
                }
            }
        }
    }
    best(out)
}
