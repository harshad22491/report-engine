//! Which table one line of the workbook is, and which of its rows: every cell votes for the rows that hold its value.
use crate::base::*;
use crate::cell::*;
use crate::links;
use crate::reg::*;
use crate::scope::*;

/// A field of the region and a column reachable from the row that holds the same values.
#[derive(Clone, Debug)]
pub struct Attr {
    pub f: usize,
    pub node: usize,
    pub col: usize,
    /// Bits one agreement is worth.
    pub w: f32,
    pub rate: f32,
}
pub struct Anchor {
    pub table: usize,
    /// All rows of the table, with the lookups that matter.
    pub frame: Frame,
    /// One per field at most.
    pub attrs: Vec<Attr>,
    /// Best row of each record, and how many rows were as good.
    pub row: Vec<u32>,
    pub ties: Vec<u32>,
    pub bits: f32,
}

/// Per table: (field, column, share of the field's values found there).
pub type Hits = Vec<Vec<(usize, usize, f32)>>;

pub fn hits(db: &Db, reg: &Reg) -> Hits {
    let want: Vec<Vec<Key>> = reg
        .f
        .iter()
        .map(|f| {
            if f.known.is_some() {
                return vec![];
            }
            let k: Vec<Key> = f.usual().into_iter().map(|x| x.0).collect();
            let step = (k.len() / 150).max(1);
            k.into_iter().step_by(step).collect()
        })
        .collect();
    par(db.n(), |t| {
        let mut out = vec![];
        if db.rows(t) == 0 {
            return out;
        }
        for c in 0..db.width(t) {
            let col = db.col(t, c);
            for (f, w) in want.iter().enumerate() {
                let fd = &reg.f[f];
                if w.is_empty()
                    || (fd.is == Is::Date) != col.date
                    || (fd.is == Is::Number && !col.numeric)
                {
                    continue;
                }
                let ix = db.head(t, c);
                let need = w.len() as f32 * 0.4;
                let mut hit = 0;
                for (i, k) in w.iter().enumerate() {
                    hit += ix.has(*k) as usize;
                    if i == 20 && hit < 4 {
                        break;
                    }
                }
                if hit as f32 >= need {
                    out.push((f, c, hit as f32 / w.len() as f32));
                }
            }
        }
        out
    })
}

/// Tables worth a try as "one line is one row of this", best first.
pub fn candidates(db: &Db, reg: &Reg, hits: &Hits) -> Vec<usize> {
    let worth = |t: usize| {
        let mut best = vec![0f32; reg.f.len()];
        for (f, c, s) in &hits[t] {
            // numbers without gaps hold any count one likes
            let k = db.col(t, *c);
            let dense = if k.whole && reg.f[*f].is == Is::Number {
                (db.distinct(t, *c) as f32 / (k.max - k.min + 1.0) as f32).min(1.0)
            } else {
                0.0
            };
            // numbers that go up with the lines name them; a count goes up and down
            let v = s
                * (1.0 - dense * 0.8 * (1.0 - reg.f[*f].climbs()))
                * (reg.f[*f].distinct as f32).log2().clamp(0.3, 8.0)
                * if reg.f[*f].is == Is::Number { 0.6 } else { 1.0 };
            best[*f] = best[*f].max(v);
        }
        best
    };
    let own: Vec<Vec<f32>> = (0..db.n()).map(worth).collect();
    let score = par(db.n(), |t| {
        if hits[t].is_empty() || db.rows(t) < 2 {
            return 0.0;
        }
        let mut best = own[t].clone();
        for l in links::out_of(db, t).iter().filter(|l| l.cost < 14.0) {
            for (b, x) in best.iter_mut().zip(&own[l.to]) {
                *b = b.max(x * 0.7);
            }
        }
        best.iter().sum::<f32>()
    });
    let mut v: Vec<usize> = (0..db.n()).filter(|t| score[*t] > 0.0).collect();
    v.sort_by(|a, b| score[*b].total_cmp(&score[*a]));
    let top = v.first().map_or(0.0, |t| score[*t]);
    v.retain(|t| score[*t] >= top * 0.3);
    v.truncate(14);
    // a list of the people or places the lines are about, though it says nothing of the dates
    let mut lists: Vec<(f32, usize)> = vec![];
    for t in (0..db.n()).filter(|t| !v.contains(t)) {
        for (f, c, s) in &hits[t] {
            let one = db.distinct(t, *c) + db.col(t, *c).blanks == db.rows(t);
            // a code of figures alone says it too, when most of the list is there and it has gaps
            let k = db.col(t, *c);
            let coded = reg.f[*f].is == Is::Number
                && reg.f[*f].dec == 0
                && k.whole
                && reg.f[*f].distinct * 5 >= db.rows(t)
                && db.rows(t) as f64 * 1.5 < k.max - k.min
                && *s > 0.98;
            if (reg.f[*f].is == Is::Text || coded) && *s > 0.9 && one {
                lists.push((reg.f[*f].distinct as f32 - db.rows(t) as f32 * 1e-6, t));
            }
        }
    }
    lists.sort_by(|a, b| b.0.total_cmp(&a.0));
    lists.dedup_by_key(|x| x.1);
    v.extend(lists.into_iter().take(5).map(|x| x.1));
    v
}

/// Tables that hold texts and codes of the workbook, and those one step before them.
pub fn near(db: &Db, reg: &Reg, hits: &Hits) -> Vec<f32> {
    let own: Vec<bool> = (0..db.n())
        .map(|t| {
            hits[t]
                .iter()
                .any(|(f, _, s)| reg.f[*f].is == Is::Text && *s > 0.6 && reg.f[*f].distinct > 3)
        })
        .collect();
    (0..db.n())
        .map(|t| match own[t] {
            true => 9.0,
            false
                if links::out_of(db, t)
                    .iter()
                    .any(|l| l.cost < 12.0 && own[l.to]) =>
            {
                5.0
            }
            _ => 0.0,
        })
        .collect()
}

fn useful(db: &Db, reg: &Reg, hits: &Hits, t: usize, depth: usize) -> bool {
    hits[t].iter().any(|(f, _, s)| {
        reg.f[*f].is != Is::Number && *s > 0.5
            || reg.f[*f].is == Is::Number && *s >= 0.85 && reg.f[*f].distinct > 12
    }) || depth > 0
        && links::out_of(db, t)
            .iter()
            .filter(|l| l.cost < 12.0)
            .any(|l| useful(db, reg, hits, l.to, depth - 1))
}

pub fn anchor(db: &Db, reg: &Reg, hits: &Hits, t: usize) -> Option<Anchor> {
    let a = anchor_but(db, reg, hits, t, None);
    // fewer rows than half the lines: its rows come back on many dates, so no date of theirs is the line's
    let Some(day) = reg.day.filter(|_| db.rows(t) * 2 < reg.n()) else {
        return a;
    };
    if a.as_ref()
        .is_some_and(|a| !a.attrs.iter().any(|x| x.f == day))
    {
        return a;
    }
    let b = anchor_but(db, reg, hits, t, Some(day));
    let good = |a: &Option<Anchor>| {
        a.as_ref().map_or(0.0, |a| {
            let one = a.ties.iter().filter(|t| **t == 1).count() as f32 / reg.n().max(1) as f32;
            if one < 0.5 || a.own(reg) < 0.9 {
                0.0
            } else {
                a.bits * one
            }
        })
    };
    if good(&a) == 0.0 && good(&b) > 0.0 {
        b
    } else {
        a
    }
}
fn anchor_but(db: &Db, reg: &Reg, hits: &Hits, t: usize, but: Option<usize>) -> Option<Anchor> {
    let n = db.rows(t);
    let mut frame = Frame::new("row", t, (0..n as u32).collect(), vec![None; n]);
    // lookups that lead to a column we know from the workbook
    let mut at = 0;
    while at < frame.nodes.len() {
        let (table, depth) = (frame.nodes[at].table, frame.nodes[at].depth);
        let most = [3, 2, 1][depth.min(2)];
        if depth < 3 {
            let mut per: Map<usize, usize> = Map::default();
            for l in links::out_of(db, table) {
                if frame.nodes.len() > 36 || frame.nodes[at].cost + l.cost > 22.0 {
                    break;
                }
                let first =
                    l.on.iter()
                        .find_map(|x| {
                            if let links::Src::Col(a) = x.1 {
                                Some(a)
                            } else {
                                None
                            }
                        })
                        .unwrap_or(0);
                if *per.get(&first).unwrap_or(&0) < most
                    && l.to != t
                    && useful(db, reg, hits, l.to, 2usize.saturating_sub(depth))
                {
                    *per.entry(first).or_default() += 1;
                    frame.follow(db, at, l);
                }
            }
        }
        at += 1;
    }
    let step = (n / 4000).max(1);
    let freq: Vec<Map<Key, f32>> = reg
        .f
        .iter()
        .map(|f| {
            let mut m: Map<Key, f32> = Map::default();
            f.keys
                .iter()
                .filter(|k| **k != BLANK)
                .for_each(|k| *m.entry(*k).or_default() += 1.0 / f.filled as f32);
            m
        })
        .collect();
    let says: Vec<f32> = freq
        .iter()
        .map(|m| m.values().map(|p| -p * p.log2()).sum::<f32>())
        .collect();
    let mut attrs: Vec<Attr> = vec![];
    for (i, node) in frame.nodes.iter().enumerate() {
        for (f, c, share) in hits[node.table].iter().filter(|h| Some(h.0) != but) {
            let keys = &db.col(node.table, *c);
            let (mut p, mut m) = (0f32, 0f32);
            for r in frame.rows[i].iter().step_by(step) {
                m += 1.0;
                if *r != NONE {
                    p += freq[*f].get(&keys.key(*r as usize)).unwrap_or(&0.0);
                }
            }
            let p = (p / m).max(0.5 / m).max(1e-5);
            // an agreement tells no more than the column itself has to say
            attrs.push(Attr {
                f: *f,
                node: i,
                col: *c,
                w: (-p.log2()).min(says[*f]).clamp(0.05, 14.0),
                rate: *share,
            });
        }
    }
    if attrs.is_empty() {
        return None;
    }
    let keys_of = |a: &Attr| -> Vec<Key> {
        let k = db.col(frame.nodes[a.node].table, a.col);
        frame.rows[a.node]
            .iter()
            .map(|r| {
                if *r == NONE {
                    BLANK
                } else {
                    k.key(*r as usize)
                }
            })
            .collect()
    };
    let probes = |list: &[Attr], most: usize| -> Vec<(usize, Index)> {
        let mut o: Vec<&Attr> = list.iter().collect();
        o.sort_by(|a, b| (b.w * b.rate).total_cmp(&(a.w * a.rate)));
        let mut seen: Map<usize, usize> = Map::default();
        let mut out = vec![];
        for a in o {
            let s = seen.entry(a.f).or_default();
            if *s >= 2 || out.len() >= most || a.w < if out.is_empty() { 0.5 } else { 1.5 } {
                continue;
            }
            *s += 1;
            let mut k = keys_of(a);
            k.iter_mut().for_each(|k| {
                if !freq[a.f].contains_key(k) {
                    *k = BLANK
                }
            });
            out.push((a.f, Index::new(&k)));
        }
        out
    };
    let vote = |r: usize,
                probes: &[(usize, Index)],
                by: &[Vec<(Vec<Key>, f32)>],
                out: &mut Vec<u32>|
     -> f32 {
        let mut cand: Vec<u32> = vec![];
        for (f, ix) in probes {
            let k = reg.f[*f].keys[r];
            if k != BLANK {
                let p = ix.get(k);
                if p.len() <= 6000 {
                    cand.extend_from_slice(p);
                }
            }
        }
        cand.sort_unstable();
        cand.dedup();
        let mut best = 0f32;
        out.clear();
        let y: Vec<Key> = reg.f.iter().map(|f| f.keys[r]).collect();
        for c in cand {
            let mut s = 0f32;
            for (f, a) in by.iter().enumerate() {
                if y[f] != BLANK {
                    let mut m = 0f32;
                    for (k, w) in a {
                        if k[c as usize] == y[f] {
                            m = m.max(*w);
                        }
                    }
                    s += m;
                }
            }
            if s > best + 1e-3 {
                best = s;
                out.clear();
            }
            if s >= best - 1e-3 && s > 0.0 {
                out.push(c);
            }
        }
        best
    };
    // first round: any column may stand for a field; second: the one that agreed most
    let sample: Vec<usize> = {
        let all: Vec<usize> = (0..reg.n()).collect();
        let step = (all.len() / 240).max(1);
        all.into_iter().step_by(step).collect()
    };
    for round in 0..2 {
        let pr = probes(&attrs, if round == 0 { 6 } else { 5 });
        if pr.is_empty() {
            return None;
        }
        let cols: Vec<Vec<Key>> = attrs.iter().map(&keys_of).collect();
        let mut by: Vec<Vec<(Vec<Key>, f32)>> = vec![vec![]; reg.f.len()];
        for (a, k) in attrs.iter().zip(&cols) {
            by[a.f].push((k.clone(), a.w));
        }
        let mut hit = vec![0f32; attrs.len()];
        let mut seen = vec![0f32; attrs.len()];
        let mut out = vec![];
        for r in &sample {
            if vote(*r, &pr, &by, &mut out) <= 0.0 {
                continue;
            }
            for (i, a) in attrs.iter().enumerate() {
                let y = reg.f[a.f].keys[*r];
                if y != BLANK {
                    seen[i] += 1.0;
                    hit[i] += out.iter().filter(|c| cols[i][**c as usize] == y).count() as f32
                        / out.len() as f32;
                }
            }
        }
        let mut best: Vec<Option<(f32, usize)>> = vec![None; reg.f.len()];
        for (i, a) in attrs.iter_mut().enumerate() {
            a.rate = hit[i] / seen[i].max(1.0);
            let s = a.rate - frame.nodes[a.node].cost * 0.002 - a.col as f32 * 1e-5;
            if a.rate > 0.35 && best[a.f].is_none_or(|b| s > b.0) {
                best[a.f] = Some((s, i));
            }
        }
        let keep: Vec<usize> = best.iter().flatten().map(|x| x.1).collect();
        if keep.is_empty() {
            return None;
        }
        attrs = keep.into_iter().map(|i| attrs[i].clone()).collect();
    }
    let pr = probes(&attrs, 4);
    if pr.is_empty() {
        return None;
    }
    let mut by: Vec<Vec<(Vec<Key>, f32)>> = vec![vec![]; reg.f.len()];
    attrs
        .iter()
        .for_each(|a| by[a.f].push((keys_of(a), a.w * a.rate)));
    let got = par(reg.n(), |r| {
        let mut out = vec![];
        let b = vote(r, &pr, &by, &mut out);
        // a line written by hand always resembles some row a little: it must agree with a good part of
        // what it could agree with
        let reach: f32 = by
            .iter()
            .enumerate()
            .filter(|(f, a)| !a.is_empty() && reg.f[*f].keys[r] != BLANK)
            .map(|(_, a)| a.iter().map(|x| x.1).fold(0.0, f32::max))
            .sum();
        // and with more than the best of so many rows would by luck
        let luck = (frame.n.max(2) as f32).log2() + 4.0;
        if b < reach * 0.4 || b < reach * 0.85 && b < luck {
            return (NONE, 0, 0.0);
        }
        (out.first().copied().unwrap_or(NONE), out.len() as u32, b)
    });
    let bits = got.iter().map(|x| x.2).sum::<f32>() / reg.n().max(1) as f32;
    Some(Anchor {
        table: t,
        frame,
        attrs,
        row: got.iter().map(|x| x.0).collect(),
        ties: got.iter().map(|x| x.1).collect(),
        bits,
    })
}

impl Anchor {
    /// Share of the lines with a row to themselves on their date.
    pub fn own(&self, reg: &Reg) -> f32 {
        let mut pair: Vec<(u32, Option<chrono::NaiveDate>)> = (0..reg.n())
            .filter(|r| self.ties[*r] == 1)
            .map(|r| (self.row[r], reg.d[r]))
            .collect();
        let have = pair.len().max(1);
        pair.sort();
        pair.dedup();
        pair.len() as f32 / have as f32
    }
}
