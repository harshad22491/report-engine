//! People give things names of their own: a bank account by three letters, a machine by its nickname. The
//! figures under such a name still belong to one entry of the database; they tell which.
use crate::anchor::Hits;
use crate::base::*;
use crate::cell::*;
use crate::kids;
use crate::reg::*;
use crate::rows;
use crate::weigh;
use model::*;

/// The first column of unknown names whose figures give them away: its place and (database, workbook) pairs.
/// The column then holds the database's words.
pub fn given(db: &Db, reg: &mut Reg, hits: &Hits) -> Option<(usize, Vec<(Value, Value)>)> {
    let unknown: Vec<usize> = (0..reg.f.len())
        .filter(|f| {
            let x = &reg.f[*f];
            let share = hits
                .iter()
                .flatten()
                .filter(|h| h.0 == *f)
                .map(|h| h.2)
                .fold(0f32, f32::max);
            x.is == Is::Text
                && x.known.is_none()
                && (2..=24).contains(&x.distinct)
                && x.filled * 10 >= reg.n() * 9
                && share < 0.6
        })
        .collect();
    for f in unknown {
        // under each date every name once, or it is not a name of a line
        let mut seen: Set<(Key, Option<chrono::NaiveDate>)> = Set::default();
        let twice = (0..reg.n())
            .filter(|r| !seen.insert((reg.f[f].keys[*r], reg.d[*r])))
            .count();
        if reg.day.is_none() || twice * 20 > reg.n() {
            continue;
        }
        if let Some(n) = learn(db, reg, f) {
            let m: Map<Key, Value> = n.iter().map(|(a, b)| (key(b), a.clone())).collect();
            let y = reg.f[f]
                .y
                .iter()
                .map(|v| m.get(&key(v)).cloned().unwrap_or(Value::Null))
                .collect();
            reg.f[f] = Fld::new(reg.f[f].heading.clone(), y, reg.f[f].derived);
            return Some((f, n));
        }
    }
    None
}
const MARKS: [char; 9] = ['/', '-', ' ', '.', '_', '(', ')', '#', ':'];
/// Ways to cut a text: at a mark, counted from either end, or where letters turn into figures.
fn cuts(s: &str) -> Vec<(u8, String)> {
    let s = s.trim();
    let mut out = vec![];
    let p: Vec<&str> = s
        .split(MARKS)
        .map(|x| x.trim())
        .filter(|x| !x.is_empty())
        .collect();
    if (2..=6).contains(&p.len()) {
        for i in 0..p.len().min(4) {
            out.push((i as u8, p[i].to_string()));
            out.push((10 + i as u8, p[p.len() - 1 - i].to_string()));
        }
    }
    // without its first word, without its last word
    if let Some((_, b)) = s.split_once(MARKS) {
        out.push((20, b.trim().to_string()));
    }
    if let Some((a, _)) = s.rsplit_once(MARKS) {
        out.push((21, a.trim().to_string()));
    }
    let figures = s.len() - s.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    if figures >= 2 && figures < s.len() {
        out.push((22, s[s.len() - figures..].to_string()));
        // a figure or two may belong to the letters
        for k in [1, 2] {
            if figures > k + 2 {
                out.push((22 + k as u8, s[s.len() - figures + k..].to_string()));
            }
        }
    }
    out
}
/// Codes and names that carry something extra on one side only: a title, a plant, a year. What the database
/// knows of them is added as a field of its own, to find rows by.
pub fn pieces(db: &Db, reg: &mut Reg, hits: &Hits) -> bool {
    let mut add = vec![];
    for (f, x) in reg.f.iter().enumerate() {
        let share = hits
            .iter()
            .flatten()
            .filter(|h| h.0 == f)
            .map(|h| h.2)
            .fold(0f32, f32::max);
        if x.is == Is::Date || x.known.is_some() || x.distinct < 5 || share >= 0.8 || x.dec > 0 {
            continue;
        }
        let own: Vec<(Key, String)> = x
            .usual()
            .into_iter()
            .map(|(k, i)| (k, show(&x.y[i])))
            .collect();
        let few: Vec<&(Key, String)> = own.iter().step_by((own.len() / 60).max(1)).collect();
        // the workbook has more
        let mut best: Option<(f32, u8)> = None;
        if x.is == Is::Text {
            let mut by: std::collections::BTreeMap<u8, Vec<Key>> = Default::default();
            for (_, s) in &few {
                for (w, p) in cuts(s) {
                    by.entry(w).or_default().push(text_key(&p));
                }
            }
            by.retain(|_, k| {
                let d: Set<Key> = k.iter().copied().collect();
                k.len() * 10 >= few.len() * 9 && d.len() * 10 >= few.len() * 8
            });
            let found = par(db.n(), |t| {
                if db.time.late() {
                    return None;
                }
                let mut b: Option<(f32, u8)> = None;
                for c in (0..db.width(t)).filter(|c| db.keylike(t, *c)) {
                    let h = db.head(t, c);
                    if h.keys.len() * 2 < own.len() {
                        continue;
                    }
                    let k = db.col(t, c);
                    for (w, keys) in &by {
                        let hit = keys.iter().filter(|k| h.has(**k)).count() as f32;
                        // short figures are found anywhere
                        let gaps = !k.numeric
                            || h.keys.len() as f64 * 3.0 < k.max - k.min
                            || k.max - k.min > 1e4 && h.keys.len() < 200_000;
                        let s = hit / few.len() as f32;
                        if s >= 0.9 && gaps && b.is_none_or(|b| s > b.0) {
                            b = Some((s, *w));
                        }
                    }
                }
                b
            });
            for b in found.into_iter().flatten() {
                if best.is_none_or(|x| b.0 > x.0) {
                    best = Some(b);
                }
            }
        }
        if let Some((_, w)) = best {
            let part = |v: &Value| {
                let p = cuts(&show(v)).into_iter().find(|c| c.0 == w);
                p.map_or(Value::Null, |p| Value::text(p.1))
            };
            add.push((f, x.y.iter().map(part).collect::<Vec<Value>>()));
            continue;
        }
        // the database has more
        if x.distinct < 12 || own.iter().filter(|o| o.1.len() >= 3).count() * 10 < own.len() * 7 {
            continue;
        }
        let want: Set<Key> = own.iter().map(|o| o.0).collect();
        let found = par(db.n(), |t| {
            if db.time.late() {
                return None;
            }
            let mut b: Option<(usize, usize, u8)> = None;
            for c in (0..db.width(t)).filter(|c| db.keylike(t, *c) && !db.col(t, *c).numeric) {
                let k = db.col(t, c);
                if k.different().len() > 400_000 || db.distinct(t, c) < own.len() {
                    continue;
                }
                let mut tally: Map<u8, Map<Key, usize>> = Map::default();
                for v in k.values().filter(|v| !v.is_blank()) {
                    for (w, p) in cuts(&show(&v)) {
                        let p = text_key(&p);
                        if want.contains(&p) {
                            *tally.entry(w).or_default().entry(p).or_default() += 1;
                        }
                    }
                }
                for (w, m) in tally {
                    // a piece that two codes share tells nothing
                    let sure = m.values().filter(|n| **n == 1).count();
                    if sure * 10 >= want.len() * 9 && b.is_none_or(|b| sure > b.0) {
                        b = Some((sure, c, w));
                    }
                }
            }
            b.map(|b| (b.0, t, b.1, b.2))
        });
        if let Some((_, t, c, w)) = found.into_iter().flatten().max_by_key(|x| x.0) {
            let mut m: Map<Key, Option<Value>> = Map::default();
            for v in db.col(t, c).values().filter(|v| !v.is_blank()) {
                if let Some(p) = cuts(&show(&v)).into_iter().find(|x| x.0 == w) {
                    m.entry(text_key(&p.1))
                        .and_modify(|x| *x = None)
                        .or_insert(Some(v));
                }
            }
            let whole = |k: &Key| m.get(k).cloned().flatten().unwrap_or(Value::Null);
            add.push((f, x.keys.iter().map(whole).collect()));
        }
    }
    let some = !add.is_empty();
    for (f, y) in add {
        let mut n = Fld::new(format!("piece of {}", reg.f[f].heading), y, false);
        n.helper = true;
        n.of = Some(f);
        reg.f.push(n);
    }
    some
}
fn learn(db: &Db, reg: &Reg, f: usize) -> Option<Vec<(Value, Value)>> {
    let mut nums: Vec<usize> = (0..reg.f.len())
        .filter(|i| {
            reg.f[*i].is == Is::Number && reg.f[*i].distinct > 5 && reg.f[*i].known.is_none()
        })
        .collect();
    nums.sort_by_key(|i| std::cmp::Reverse(reg.f[*i].distinct));
    nums.truncate(4);
    let mut names: Vec<Value> = vec![];
    let mut seen: Set<Key> = Set::default();
    for v in reg.f[f].y.iter().filter(|v| !v.is_blank()) {
        if seen.insert(key(v)) {
            names.push(v.clone());
        }
    }
    let mut plans = rows::plans(db, reg, &[], true);
    plans.truncate(24);
    let got = par(plans.len(), |i| {
        if db.time.late() {
            return None;
        }
        let s = rows::grouped(db, reg, &plans[i], &Pred::True, names.len() * 40)?;
        let set = kids::group_set(db, &s.lab.scope)?;
        let mut tally: Vec<(Expr, Vec<Option<(Value, f64)>>)> = vec![];
        for nf in &nums {
            let g = s.lab.goal(*nf);
            for (ni, name) in names.iter().enumerate() {
                let at: Vec<usize> = (0..s.lab.line.len())
                    .filter(|l| reg.f[f].keys[s.lab.line[*l]] == key(name))
                    .collect();
                for (e, v, share) in weigh::words(db, &set, set.some(db, false), &g, &at) {
                    if !matches!(v, Value::Text(_)) {
                        continue;
                    }
                    let t = match tally.iter().position(|t| t.0 == e) {
                        Some(t) => t,
                        None => {
                            tally.push((e, vec![None; names.len()]));
                            tally.len() - 1
                        }
                    };
                    let b = &mut tally[t].1[ni];
                    if b.as_ref().is_none_or(|b| share > b.1) {
                        *b = Some((v, share));
                    }
                }
            }
        }
        tally
            .into_iter()
            .filter_map(|(_, v)| {
                let found: Option<Vec<(Value, f64)>> = v.into_iter().collect();
                let found = found?;
                let own: Set<Key> = found.iter().map(|x| key(&x.0)).collect();
                (own.len() == names.len()).then(|| {
                    (
                        found.iter().map(|x| x.1).sum::<f64>() / names.len() as f64,
                        found,
                    )
                })
            })
            .max_by(|a, b| a.0.total_cmp(&b.0))
    });
    let best = got
        .into_iter()
        .flatten()
        .max_by(|a, b| a.0.total_cmp(&b.0))?;
    if best.0 < 0.7 {
        return None;
    }
    Some(best.1.into_iter().map(|x| x.0).zip(names).collect())
}
