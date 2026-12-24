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
