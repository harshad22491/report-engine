//! The database seen through normalised keys: column profiles, value indexes, unique keys. All worked out on demand.
use crate::cell::*;
use model::{Database, Kind, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

pub const NONE: u32 = u32::MAX;

/// Runs `f(0..n)`, on several threads where there are any. Results in order.
pub fn par<T: Send + Sync, F: Fn(usize) -> T + Sync>(n: usize, f: F) -> Vec<T> {
    #[cfg(all(feature = "threads", not(target_arch = "wasm32")))]
    {
        let k = std::thread::available_parallelism()
            .map_or(1, |x| x.get())
            .min(4)
            .min(n);
        if k > 1 {
            let next = std::sync::atomic::AtomicUsize::new(0);
            let out: Vec<OnceLock<T>> = (0..n).map(|_| OnceLock::new()).collect();
            std::thread::scope(|s| {
                for _ in 0..k {
                    s.spawn(|| loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if i >= n {
                            break;
                        }
                        let _ = out[i].set(f(i));
                    });
                }
            });
            return out.into_iter().map(|x| x.into_inner().unwrap()).collect();
        }
    }
    (0..n).map(f).collect()
}

/// Rows of a table by key. Blank keys are left out.
pub struct Index {
    pub keys: Vec<Key>,
    pub rows: Vec<u32>,
    dir: Vec<u32>,
    shift: u32,
    pub distinct: usize,
}
impl Index {
    pub fn new(col: &[Key]) -> Index {
        let mut p: Vec<(Key, u32)> = col
            .iter()
            .enumerate()
            .filter(|(_, k)| **k != BLANK)
            .map(|(i, k)| (*k, i as u32))
            .collect();
        p.sort_unstable();
        let bits = (usize::BITS - (p.len() / 2).leading_zeros()).clamp(1, 22);
        let shift = 64 - bits;
        let mut dir = vec![0u32; (1 << bits) + 1];
        for (k, _) in &p {
            dir[(k >> shift) as usize + 1] += 1;
        }
        for i in 1..dir.len() {
            dir[i] += dir[i - 1];
        }
        let distinct = p.windows(2).filter(|w| w[0].0 != w[1].0).count() + (!p.is_empty()) as usize;
        Index {
            keys: p.iter().map(|x| x.0).collect(),
            rows: p.iter().map(|x| x.1).collect(),
            dir,
            shift,
            distinct,
        }
    }
    pub fn get(&self, k: Key) -> &[u32] {
        let b = (k >> self.shift) as usize;
        let (lo, hi) = (self.dir[b] as usize, self.dir[b + 1] as usize);
        let s = &self.keys[lo..hi];
        let a = if s.len() < 12 {
            s.iter().position(|x| *x >= k).unwrap_or(s.len())
        } else {
            s.partition_point(|x| *x < k)
        };
        if a == s.len() || s[a] != k {
            return &[];
        }
        let rest = &self.keys[lo + a..];
        let n = if rest.len() > 1 && rest[1] != k {
            1
        } else {
            rest.partition_point(|x| *x <= k)
        };
        &self.rows[lo + a..lo + a + n]
    }
    pub fn has(&self, k: Key) -> bool {
        !self.get(k).is_empty()
    }
    /// Distinct keys in hash order, which is as good as random.
    pub fn groups(&self) -> impl Iterator<Item = (Key, &[u32])> {
        let mut i = 0;
        std::iter::from_fn(move || {
            let k = *self.keys.get(i)?;
            let mut j = i + 1;
            while j < self.keys.len() && self.keys[j] == k {
                j += 1;
            }
            let r = &self.rows[i..j];
            i = j;
            Some((k, r))
        })
    }
}

pub struct Col {
    pub keys: Vec<Key>,
    pub blanks: usize,
    pub numeric: bool,
    pub whole: bool,
    pub min: f64,
    pub max: f64,
    pub date: bool,
    pub time: bool,
    /// Names a thing ("007", a running number): never a quantity to add up.
    pub code: bool,
    index: OnceLock<Index>,
}

/// Rows by a key worked out through lookups, and by date inside a key.
pub struct Keyed(Vec<(Key, i32, u32)>);
impl Keyed {
    pub fn get(&self, k: Key) -> &[(Key, i32, u32)] {
        let a = self.0.partition_point(|x| x.0 < k);
        let n = self.0[a..].partition_point(|x| x.0 == k);
        &self.0[a..a + n]
    }
}

pub struct Db<'a> {
    pub raw: &'a Database,
    cols: Vec<Vec<OnceLock<Col>>>,
    multi: Mutex<Map<(usize, Vec<usize>), Arc<Index>>>,
    keyed: Mutex<HashMap<String, Arc<Keyed>>>,
    unique: Vec<OnceLock<Vec<Vec<usize>>>>,
    pub(crate) links: Vec<OnceLock<Vec<crate::links::Link>>>,
    pub(crate) kids: Vec<OnceLock<Vec<crate::links::Link>>>,
}

impl<'a> Db<'a> {
    pub fn new(raw: &'a Database) -> Self {
        Db {
            raw,
            cols: raw
                .tables
                .iter()
                .map(|t| t.columns.iter().map(|_| OnceLock::new()).collect())
                .collect(),
            multi: Default::default(),
            keyed: Default::default(),
            unique: raw.tables.iter().map(|_| OnceLock::new()).collect(),
            links: raw.tables.iter().map(|_| OnceLock::new()).collect(),
            kids: raw.tables.iter().map(|_| OnceLock::new()).collect(),
        }
    }
    pub fn n(&self) -> usize {
        self.raw.tables.len()
    }
    pub fn rows(&self, t: usize) -> usize {
        self.raw.tables[t].rows
    }
    pub fn width(&self, t: usize) -> usize {
        self.raw.tables[t].columns.len()
    }
    pub fn table(&self, name: &str) -> Option<usize> {
        self.raw.tables.iter().position(|t| t.name == name)
    }
    pub fn find_col(&self, t: usize, name: &str) -> Option<usize> {
        self.raw.tables[t]
            .columns
            .iter()
            .position(|c| c.name == name)
    }
    pub fn name(&self, t: usize, c: usize) -> &str {
        &self.raw.tables[t].columns[c].name
    }
    pub fn cells(&self, t: usize, c: usize) -> &'a [Value] {
        &self.raw.tables[t].columns[c].cells
    }
    pub fn col(&self, t: usize, c: usize) -> &Col {
        self.cols[t][c].get_or_init(|| {
            let raw = &self.raw.tables[t].columns[c];
            let mut col = Col {
                keys: Vec::with_capacity(raw.cells.len()),
                blanks: 0,
                numeric: true,
                whole: true,
                min: f64::MAX,
                max: f64::MIN,
                date: matches!(raw.kind, Kind::Date | Kind::DateTime),
                time: false,
                code: false,
                index: OnceLock::new(),
            };
            let (mut filled, mut dates) = (0usize, 0usize);
            for v in &raw.cells {
                if let Value::Text(t) = v {
                    // "007" or "01  ": nobody writes a quantity so
                    let b = t.as_bytes();
                    col.code |= b.len() > 1 && b[0] == b'0' && b[1].is_ascii_digit()
                        || b.last() == Some(&b' ') && b[0].is_ascii_digit();
                }
                let k = key(v);
                if k == BLANK {
                    col.blanks += 1;
                } else {
                    filled += 1;
                    match v {
                        Value::DateTime(t) => {
                            dates += 1;
                            col.numeric = false;
                            col.time |= t.time() != chrono::NaiveTime::MIN;
                        }
                        Value::Date(_) => {
                            dates += 1;
                            col.numeric = false;
                        }
                        v => match if col.numeric { number(v) } else { None } {
                            Some(x) => {
                                col.min = col.min.min(x);
                                col.max = col.max.max(x);
                                col.whole &= x == x.trunc();
                            }
                            None => col.numeric = false,
                        },
                    }
                }
                col.keys.push(k);
            }
            col.date = dates * 2 > filled;
            col.numeric &= filled > 0;
            col.whole &= col.numeric;
            if col.whole && !col.code && filled > 30 && col.blanks == 0 {
                // each number once, with few gaps: a running number
                let near = col.max - col.min < filled as f64 * 3.0;
                col.code = near && col.keys.iter().collect::<Set<_>>().len() == filled;
            }
            col
        })
    }
    pub fn keyed(&self, name: String, make: impl Fn() -> Vec<(Key, i32, u32)>) -> Arc<Keyed> {
        if let Some(x) = self.keyed.lock().unwrap().get(&name) {
            return x.clone();
        }
        let mut v = make();
        v.sort_unstable();
        let k = Arc::new(Keyed(v));
        self.keyed.lock().unwrap().entry(name).or_insert(k).clone()
    }
    pub fn index(&self, t: usize, c: usize) -> &Index {
        let col = self.col(t, c);
        col.index.get_or_init(|| Index::new(&col.keys))
    }
    pub fn distinct(&self, t: usize, c: usize) -> usize {
        self.index(t, c).distinct
    }
    /// One key out of several columns; blank when any part is.
    pub fn joint(&self, t: usize, cs: &[usize]) -> Vec<Key> {
        let cols: Vec<&Col> = cs.iter().map(|c| self.col(t, *c)).collect();
        (0..self.rows(t))
            .map(|i| joint(cols.iter().map(|c| c.keys[i])))
            .collect()
    }
    pub fn multi_index(&self, t: usize, cs: &[usize]) -> Arc<Index> {
        let k = (t, cs.to_vec());
        if let Some(x) = self.multi.lock().unwrap().get(&k) {
            return x.clone();
        }
        let ix = Arc::new(if cs.len() == 1 {
            Index::new(&self.col(t, cs[0]).keys)
        } else {
            Index::new(&self.joint(t, cs))
        });
        self.multi.lock().unwrap().entry(k).or_insert(ix).clone()
    }
    /// Could tell rows apart: whole numbers or text, not measures.
    pub fn keylike(&self, t: usize, c: usize) -> bool {
        let k = self.col(t, c);
        !k.date && (!k.numeric || k.whole) && k.blanks < k.keys.len()
    }
    /// Sets of columns whose values never repeat, simplest first.
    pub fn unique(&self, t: usize) -> &Vec<Vec<usize>> {
        self.unique[t].get_or_init(|| {
            let n = self.rows(t);
            let mut out: Vec<Vec<usize>> = vec![];
            if n < 2 {
                return out;
            }
            let w = self.width(t);
            for c in 0..w {
                if self.keylike(t, c)
                    && self.col(t, c).blanks * 50 <= n
                    && self.distinct(t, c) == n - self.col(t, c).blanks
                {
                    out.push(vec![c]);
                }
            }
            let pk: Vec<usize> = (0..w)
                .filter(|c| self.raw.tables[t].columns[*c].primary_key)
                .collect();
            if pk.len() > 1 {
                out.push(pk);
            }
            // pairs, then triples, among columns that are filled and not measures
            let c: Vec<usize> = (0..w.min(40))
                .filter(|c| {
                    let k = self.col(t, *c);
                    k.blanks == 0
                        && (k.date || self.keylike(t, *c))
                        && !out.iter().any(|u| u == &vec![*c])
                })
                .take(14)
                .collect();
            let mut found = 0;
            let ok = |cs: &[usize]| {
                let d: f64 = cs.iter().map(|c| self.distinct(t, *c) as f64).product();
                if d < n as f64 {
                    return false;
                }
                let mut seen: Set<Key> = Set::default();
                let k: Vec<&Col> = cs.iter().map(|c| self.col(t, *c)).collect();
                (0..n).all(|i| seen.insert(joint(k.iter().map(|c| c.keys[i]))))
            };
            for i in 0..c.len() {
                for j in i + 1..c.len() {
                    let p = vec![c[i], c[j]];
                    if found < 8 && !out.contains(&p) && ok(&p) {
                        out.push(p);
                        found += 1;
                    }
                }
            }
            if found == 0 && out.is_empty() {
                'o: for i in 0..c.len().min(8) {
                    for j in i + 1..c.len().min(8) {
                        for k in j + 1..c.len().min(8) {
                            if ok(&[c[i], c[j], c[k]]) {
                                out.push(vec![c[i], c[j], c[k]]);
                                found += 1;
                                if found >= 3 {
                                    break 'o;
                                }
                            }
                        }
                    }
                }
            }
            out
        })
    }
}

pub fn joint(ks: impl Iterator<Item = Key>) -> Key {
    let mut h = 77;
    let mut n = 0;
    let mut last = 0;
    for k in ks {
        if k == BLANK {
            return BLANK;
        }
        h = mix(h, k);
        last = k;
        n += 1;
    }
    if n == 1 {
        last
    } else {
        h
    }
}
