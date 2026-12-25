//! Which table a column points at, told from the values: every code of one side is found on the other.
use crate::base::*;
use crate::cell::*;
use model::Value;

#[derive(Clone, Debug)]
pub enum Src {
    /// A column of the table the link starts from.
    Col(usize),
    /// Always this value: one list out of a table that holds many.
    Const(Value),
}
/// Many rows of `from` point at one row of `to`.
#[derive(Clone, Debug)]
pub struct Link {
    pub from: usize,
    pub to: usize,
    pub on: Vec<(usize, Src)>,
    /// How unlikely the link looked before any report proved it, in bits.
    pub cost: f32,
}

fn words(s: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut cur = String::new();
    let mut low = false;
    for c in s.chars() {
        if !c.is_alphanumeric() || (c.is_uppercase() && low) {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
        }
        if c.is_alphanumeric() {
            cur.push(c.to_ascii_lowercase());
        }
        low = c.is_lowercase();
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}
/// 0..1: how much two names look alike. Only breaks ties.
pub fn alike(a: &str, b: &str) -> f32 {
    let bigrams = |s: &str| -> Vec<(u8, u8)> {
        let b: Vec<u8> = words(s).concat().into_bytes();
        b.windows(2).map(|w| (w[0], w[1])).collect()
    };
    let (x, y) = (bigrams(a), bigrams(b));
    if x.is_empty() || y.is_empty() {
        return if words(a) == words(b) { 1.0 } else { 0.0 };
    }
    let mut left = y.clone();
    let mut hit = 0;
    for p in &x {
        if let Some(i) = left.iter().position(|q| q == p) {
            left.swap_remove(i);
            hit += 1;
        }
    }
    2.0 * hit as f32 / (x.len() + y.len()) as f32
}

/// Share of the values of `a` that are found in `b`, on a sample.
fn inside(db: &Db, a: (usize, usize), b: (usize, usize), most: usize) -> f64 {
    let (ia, ib) = (db.head(a.0, a.1), db.head(b.0, b.1));
    let (mut n, mut hit) = (0, 0);
    for &k in ia.keys.iter().take(most) {
        n += 1;
        hit += ib.has(k) as usize;
        if n >= 12 && hit * 2 < n {
            break;
        }
    }
    hit as f64 / (n as f64).max(1.0)
}

fn compatible(db: &Db, a: (usize, usize), b: (usize, usize)) -> bool {
    let (x, y) = (db.col(a.0, a.1), db.col(b.0, b.1));
    x.blanks < x.len()
        && y.blanks < y.len()
        && x.date == y.date
        && !(x.numeric && !x.whole)
        && !(x.numeric && y.numeric && (x.max > y.max || x.min < y.min) && {
            // a few dangling codes are allowed, wholly other ranges are not
            x.min > y.max || x.max < y.min || (x.max - x.min) > 4.0 * (y.max - y.min + 1.0)
        })
}

fn price(db: &Db, a: (usize, usize), b: (usize, usize), found: f64) -> f32 {
    let (na, nb) = (db.distinct(a.0, a.1) as f32, db.distinct(b.0, b.1) as f32);
    let x = db.col(a.0, a.1);
    let table = &db.raw.tables[b.0].name;
    let table = table.rsplit('.').next().unwrap_or(table);
    let (ca, cb) = (db.name(a.0, a.1), db.name(b.0, b.1));
    let name = alike(ca, cb)
        .max(alike(ca, table) * 0.9)
        .max(alike(ca, &format!("{table}{cb}")));
    let cover = (nb / na).max(1.0).log2();
    let mut c = if x.numeric {
        2.0 + cover.min(8.0)
    } else {
        cover.min(8.0) * 0.4
    };
    c += (1.0 - found as f32) * 20.0;
    c + (1.0 - name) * if x.numeric { 6.0 } else { 3.0 }
}

const PER_COLUMN: usize = 6;

/// Links that start from table `t`, or from any table when only those into `into` are wanted.
fn search(db: &Db, t: usize, into: Option<usize>) -> Vec<Link> {
    let mut out: Vec<Link> = vec![];
    if db.rows(t) == 0 {
        return out;
    }
    let from: Vec<usize> = (0..db.width(t)).filter(|c| db.keylike(t, *c)).collect();
    let mut per: Vec<Vec<Link>> = vec![vec![]; db.width(t)];
    let targets: Vec<usize> = into.map_or((0..db.n()).collect(), |x| vec![x]);
    for p in targets {
        for u in db.unique(p) {
            if u.len() == 1 {
                let b = (p, u[0]);
                for &a in &from {
                    if p == t && a == u[0] || !compatible(db, (t, a), b) {
                        continue;
                    }
                    // one table's key into another's of the same kind says little unless it is the smaller side
                    let f = inside(db, (t, a), b, 60);
                    if f >= 0.9 && (db.distinct(t, a) > 1 || db.rows(p) < 50) {
                        per[a].push(Link {
                            from: t,
                            to: p,
                            on: vec![(u[0], Src::Col(a))],
                            cost: price(db, (t, a), b, f),
                        });
                    }
                }
                continue;
            }
            if p == t && into.is_none() {
                continue;
            }
            // several columns: which of ours could stand for each of theirs?
            let mut choice: Vec<Vec<(Src, f32)>> = vec![];
            for &c in u {
                let mut o: Vec<(Src, f32)> = (0..db.width(t))
                    .filter(|a| !(p == t && *a == c) && compatible(db, (t, *a), (p, c)))
                    .filter_map(|a| {
                        let f = inside(db, (t, a), (p, c), 40);
                        (f >= 0.8).then(|| (Src::Col(a), price(db, (t, a), (p, c), f)))
                    })
                    .collect();
                o.sort_by(|x, y| x.1.total_cmp(&y.1));
                o.truncate(4);
                if o.is_empty() && db.distinct(p, c) <= 40 {
                    // a company or list code our table does not carry
                    o = db
                        .index(p, c)
                        .groups()
                        .map(|(_, r)| (Src::Const(db.cell(p, c, r[0] as usize).clone()), 4.0))
                        .collect();
                }
                choice.push(o);
            }
            combos(db, t, p, u, &choice, &mut out);
            if db.rows(p) <= 200_000 {
                lists(db, t, p, u, &from, &mut per);
            }
        }
    }
    for mut l in per {
        l.sort_by(|x, y| x.cost.total_cmp(&y.cost));
        l.truncate(PER_COLUMN);
        out.extend(l);
    }
    for l in &mut out {
        let (f, to) = (&db.raw.tables[l.from], &db.raw.tables[l.to]);
        let declared = db.raw.declared_links.iter().any(|d| {
            d.from_table == f.name
                && d.to_table == to.name
                && l.on.iter().all(|(c, s)| match s {
                    Src::Col(a) => d
                        .to_columns
                        .iter()
                        .zip(&d.from_columns)
                        .any(|(x, y)| *x == to.columns[*c].name && *y == f.columns[*a].name),
                    _ => true,
                })
        });
        if declared {
            l.cost = 0.0;
        }
    }
    out.sort_by(|x, y| x.cost.total_cmp(&y.cost));
    out
}

/// A key of two or three columns: test the likeliest pairings on whole rows.
fn combos(
    db: &Db,
    t: usize,
    p: usize,
    u: &[usize],
    choice: &[Vec<(Src, f32)>],
    out: &mut Vec<Link>,
) {
    if choice.iter().any(|c| c.is_empty()) {
        return;
    }
    let ix = db.multi_index(p, u);
    let mut found: Vec<Link> = vec![];
    let mut at = vec![0usize; u.len()];
    loop {
        let on: Vec<(usize, Src)> = u
            .iter()
            .zip(&at)
            .zip(choice)
            .map(|((c, i), o)| (*c, o[*i].0.clone()))
            .collect();
        let ours: Vec<usize> = on
            .iter()
            .filter_map(|x| if let Src::Col(a) = x.1 { Some(a) } else { None })
            .collect();
        let twice = ours.iter().enumerate().any(|(i, a)| ours[..i].contains(a));
        if !twice && !ours.is_empty() {
            let part = |i: usize| {
                joint(on.iter().map(|x| match &x.1 {
                    Src::Col(a) => db.col(t, *a).key(i),
                    Src::Const(v) => key(v),
                }))
            };
            let step = (db.rows(t) / 80).max(1);
            let (mut n, mut hit) = (0, 0);
            for i in (0..db.rows(t)).step_by(step) {
                let k = part(i);
                if k != BLANK {
                    n += 1;
                    hit += ix.has(k) as usize;
                }
            }
            if n >= 2 && hit * 10 >= n * 9 {
                let cost: f32 =
                    at.iter().zip(choice).map(|(i, o)| o[*i].1).sum::<f32>() / u.len() as f32;
                // each code alone may be found by chance; that they always are there as a pair is no chance
                let cross: f64 = u.iter().map(|c| db.distinct(p, *c) as f64).product();
                let luck = (db.rows(p) as f64 / cross.max(1.0)).clamp(1e-6, 1.0);
                let bits =
                    -luck.log2() * hit as f64 + (1.0 - luck).max(1e-9).log2() * (n - hit) as f64;
                let known = (bits / 8.0).clamp(0.0, 5.0) as f32;
                let cost = (cost - known).max(cost * 0.3);
                found.push(Link {
                    from: t,
                    to: p,
                    on,
                    cost,
                });
            }
        }
        let mut i = 0;
        while i < at.len() {
            at[i] += 1;
            if at[i] < choice[i].len() {
                break;
            }
            at[i] = 0;
            i += 1;
        }
        if i == at.len() {
            break;
        }
    }
    found.sort_by(|x, y| x.cost.total_cmp(&y.cost));
    found.truncate(2);
    out.extend(found);
}

/// A table that holds several lists, told apart by a column of few values: one link per list that fits.
fn lists(db: &Db, t: usize, p: usize, u: &[usize], from: &[usize], per: &mut [Vec<Link>]) {
    if u.len() != 2 {
        return;
    }
    for (kind, code) in [(u[0], u[1]), (u[1], u[0])] {
        let few = db.distinct(p, kind);
        if few > 80 || few * 2 > db.rows(p) || !db.keylike(p, code) {
            continue;
        }
        let ix = db.multi_index(p, &[kind, code]);
        let tcol = db.col(p, code);
        for &a in from {
            if t == p || !compatible(db, (t, a), (p, code)) {
                continue;
            }
            let ia = db.head(t, a);
            if inside(db, (t, a), (p, code), 40) < 0.9 {
                continue;
            }
            for (v, rows) in db.index(p, kind).groups() {
                let (mut n, mut hit) = (0, 0);
                for &k in ia.keys.iter().take(60) {
                    n += 1;
                    hit += ix.has(joint([v, k].into_iter())) as usize;
                }
                if hit * 10 < n * 9 || rows.len() < 2 && n > 1 {
                    continue;
                }
                let cover = (rows.len() as f32 / ia.keys.len() as f32).max(1.0).log2();
                let what = db.cell(p, kind, rows[0] as usize);
                let name = alike(db.name(t, a), &show(&what))
                    .max(alike(db.name(t, a), db.name(p, code)) * 0.7);
                let cost = 2.0
                    + cover.min(8.0) * if tcol.numeric { 1.0 } else { 0.5 }
                    + (1.0 - name) * 4.0;
                per[a].push(Link {
                    from: t,
                    to: p,
                    on: vec![(kind, Src::Const(what.clone())), (code, Src::Col(a))],
                    cost,
                });
            }
        }
    }
}

/// Links from `t` to tables where its codes are explained, likeliest first.
pub fn out_of<'d>(db: &'d Db, t: usize) -> &'d Vec<Link> {
    db.links[t].get_or_init(|| search(db, t, None))
}
/// Whether a column says which row is meant, of this table or another: a code, never a quantity.
pub fn refers(db: &Db, t: usize, c: usize) -> bool {
    let of = |l: &Link, own: bool| {
        l.cost < 5.0
            && l.on.len() == 1
            && if own {
                matches!(l.on[0].1, Src::Col(a) if a == c)
            } else {
                l.on[0].0 == c
            }
    };
    let x = db.col(t, c);
    out_of(db, t).iter().any(|l| of(l, true))
        || x.numeric
            && x.whole
            && db.rows(t) > 4
            && db.distinct(t, c) == db.rows(t)
            && into(db, t).iter().any(|l| of(l, false))
}
/// Links from other tables into `t`.
pub fn into<'d>(db: &'d Db, t: usize) -> &'d Vec<Link> {
    db.kids[t].get_or_init(|| {
        let mut v: Vec<Link> = par(db.n(), |c| {
            if c == t {
                vec![]
            } else {
                search(db, c, Some(t))
            }
        })
        .into_iter()
        .flatten()
        .collect();
        v.sort_by(|x, y| x.cost.total_cmp(&y.cost));
        v
    })
}
