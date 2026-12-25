//! The database seen through normalised keys: column profiles, value indexes, unique keys. All worked out on demand.
use crate::cell::*;
pub use crate::store::*;
use model::Value;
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

/// The different keys of a column, in order.
pub struct Head {
    pub keys: Vec<Key>,
    dir: Vec<u32>,
    shift: u32,
}
impl Head {
    fn new(all: impl Iterator<Item = Key>) -> Head {
        let mut keys: Vec<Key> = all.filter(|k| *k != BLANK).collect();
        keys.sort_unstable();
        keys.dedup();
        keys.shrink_to_fit();
        let bits = (usize::BITS - (keys.len() / 4).leading_zeros()).clamp(1, 22);
        let shift = 64 - bits;
        let mut dir = vec![0u32; (1 << bits) + 1];
        for k in &keys {
            dir[(k >> shift) as usize + 1] += 1;
        }
        for i in 1..dir.len() {
            dir[i] += dir[i - 1];
        }
        Head { keys, dir, shift }
    }
    fn at(&self, k: Key) -> Option<usize> {
        let b = (k >> self.shift) as usize;
        let (lo, hi) = (self.dir[b] as usize, self.dir[b + 1] as usize);
        let s = &self.keys[lo..hi];
        let a = if s.len() < 12 {
            s.iter().position(|x| *x >= k).unwrap_or(s.len())
        } else {
            s.partition_point(|x| *x < k)
        };
        (a < s.len() && s[a] == k).then_some(lo + a)
    }
    pub fn has(&self, k: Key) -> bool {
        self.at(k).is_some()
    }
}
/// Rows of a table by key. Blank keys are left out.
pub struct Index {
    head: Arc<Head>,
    start: Vec<u32>,
    rows: Vec<u32>,
}
impl Index {
    pub fn new(col: &[Key]) -> Index {
        let head = Arc::new(Head::new(col.iter().copied()));
        Index::with(head, col.iter().copied())
    }
    fn with(head: Arc<Head>, col: impl Iterator<Item = Key> + Clone) -> Index {
        let mut start = vec![0u32; head.keys.len() + 1];
        let at: Vec<u32> = col.map(|k| head.at(k).map_or(NONE, |a| a as u32)).collect();
        at.iter()
            .filter(|a| **a != NONE)
            .for_each(|a| start[*a as usize + 1] += 1);
        for i in 1..start.len() {
            start[i] += start[i - 1];
        }
        let mut next = start.clone();
        let mut rows = vec![0u32; start[start.len() - 1] as usize];
        for (r, a) in at.iter().enumerate().filter(|x| *x.1 != NONE) {
            rows[next[*a as usize] as usize] = r as u32;
            next[*a as usize] += 1;
        }
        Index { head, start, rows }
    }
    pub fn get(&self, k: Key) -> &[u32] {
        self.head.at(k).map_or(&[], |i| self.group(i))
    }
    pub fn has(&self, k: Key) -> bool {
        self.head.has(k)
    }
    fn group(&self, i: usize) -> &[u32] {
        &self.rows[self.start[i] as usize..self.start[i + 1] as usize]
    }
    /// Distinct keys in hash order, which is as good as random.
    pub fn groups(&self) -> impl Iterator<Item = (Key, &[u32])> {
        self.head
            .keys
            .iter()
            .enumerate()
            .map(|(i, k)| (*k, self.group(i)))
    }
    fn bytes(&self) -> usize {
        (self.start.len() + self.rows.len()) * 4 + self.head.keys.len() * 8
    }
}

/// Rows by a key worked out through lookups, and by date inside a key.
pub struct Keyed(pub Vec<(Key, i32, u32)>);
impl Keyed {
    /// Where the rows of a key start, and the rows.
    pub fn get(&self, k: Key) -> (usize, &[(Key, i32, u32)]) {
        let a = self.0.partition_point(|x| x.0 < k);
        let n = self.0[a..].partition_point(|x| x.0 == k);
        (a, &self.0[a..a + n])
    }
}

/// What was worked out once and may be needed again, thrown away when it grows too large.
struct Shelf<K, T> {
    kept: Map<K, Arc<T>>,
    bytes: usize,
}
impl<K, T> Default for Shelf<K, T> {
    fn default() -> Self {
        Shelf {
            kept: Map::default(),
            bytes: 0,
        }
    }
}
const SHELF: usize = 120 << 20;
fn shelved<K: std::hash::Hash + Eq, T>(
    shelf: &Mutex<Shelf<K, T>>,
    k: K,
    make: impl FnOnce() -> Option<(T, usize)>,
) -> Option<Arc<T>> {
    if let Some(x) = shelf.lock().unwrap().kept.get(&k) {
        return Some(x.clone());
    }
    let (x, bytes) = make()?;
    let x = Arc::new(x);
    let mut s = shelf.lock().unwrap();
    if s.bytes + bytes > SHELF {
        s.kept.clear();
        s.bytes = 0;
    }
    s.bytes += bytes;
    Some(s.kept.entry(k).or_insert(x).clone())
}

/// The time a search may take. Every stage asks now and then whether its share is used up.
pub struct Timer {
    #[cfg(not(target_arch = "wasm32"))]
    start: std::time::Instant,
    until: std::sync::atomic::AtomicU64,
}
impl Timer {
    fn new() -> Timer {
        Timer {
            #[cfg(not(target_arch = "wasm32"))]
            start: std::time::Instant::now(),
            until: std::sync::atomic::AtomicU64::new(u64::MAX),
        }
    }
    pub fn ms(&self) -> u64 {
        #[cfg(not(target_arch = "wasm32"))]
        return self.start.elapsed().as_millis() as u64;
        #[cfg(target_arch = "wasm32")]
        0
    }
    pub fn left(&self) -> u64 {
        let u = self.until.load(std::sync::atomic::Ordering::Relaxed);
        if u == u64::MAX {
            u
        } else {
            u.saturating_sub(self.ms())
        }
    }
    pub fn late(&self) -> bool {
        self.left() == 0
    }
    /// Runs `f` with at most this much time, and never more than is left.
    pub fn within<R>(&self, ms: u64, f: impl FnOnce() -> R) -> R {
        use std::sync::atomic::Ordering::Relaxed;
        let old = self.until.load(Relaxed);
        self.until
            .store(old.min(self.ms().saturating_add(ms)), Relaxed);
        let r = f();
        self.until.store(old, Relaxed);
        r
    }
    /// Runs `f` with this share of the time left.
    pub fn share<R>(&self, part: f64, f: impl FnOnce() -> R) -> R {
        let l = self.left();
        if l == u64::MAX {
            return f();
        }
        self.within((l as f64 * part) as u64, f)
    }
}

pub struct Db<'a> {
    pub raw: &'a Store,
    pub time: Timer,
    /// How much closer a table counts because it holds texts the workbook shows.
    pub(crate) near: std::sync::RwLock<Vec<f32>>,
    /// Bytes held by sets of rows.
    pub(crate) room: Arc<std::sync::atomic::AtomicUsize>,
    heads: Vec<Vec<OnceLock<Arc<Head>>>>,
    multi: Mutex<Shelf<(usize, Vec<usize>), Index>>,
    keyed: Mutex<Shelf<String, Keyed>>,
    unique: Vec<OnceLock<Vec<Vec<usize>>>>,
    pub(crate) links: Vec<OnceLock<Vec<crate::links::Link>>>,
    pub(crate) kids: Vec<OnceLock<Vec<crate::links::Link>>>,
}

impl<'a> Db<'a> {
    pub fn new(raw: &'a Store) -> Self {
        Db {
            raw,
            time: Timer::new(),
            room: Default::default(),
            near: Default::default(),
            heads: raw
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
    /// Gives back what only one report needed.
    pub fn tidy(&self) {
        *self.multi.lock().unwrap() = Default::default();
        *self.keyed.lock().unwrap() = Default::default();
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
    pub fn cell(&self, t: usize, c: usize, r: usize) -> Value {
        self.raw.tables[t].cols[c].cell(r)
    }
    pub fn col(&self, t: usize, c: usize) -> &'a Col {
        &self.raw.tables[t].cols[c]
    }
    pub fn keyed(
        &self,
        name: String,
        make: impl Fn() -> Option<Vec<(Key, i32, u32)>>,
    ) -> Option<Arc<Keyed>> {
        shelved(&self.keyed, name, || {
            let mut v = make()?;
            v.sort_unstable();
            let n = v.len() * 16;
            Some((Keyed(v), n))
        })
    }
    /// The different keys of a column.
    pub fn head(&self, t: usize, c: usize) -> &Arc<Head> {
        self.heads[t][c].get_or_init(|| Arc::new(Head::new(self.col(t, c).different())))
    }
    pub fn distinct(&self, t: usize, c: usize) -> usize {
        self.head(t, c).keys.len()
    }
    /// One key out of several columns; blank when any part is.
    pub fn joint(&self, t: usize, cs: &[usize]) -> Vec<Key> {
        let cols: Vec<&Col> = cs.iter().map(|c| self.col(t, *c)).collect();
        (0..self.rows(t))
            .map(|i| joint(cols.iter().map(|c| c.key(i))))
            .collect()
    }
    pub fn index(&self, t: usize, c: usize) -> Arc<Index> {
        self.multi_index(t, &[c])
    }
    pub fn multi_index(&self, t: usize, cs: &[usize]) -> Arc<Index> {
        shelved(&self.multi, (t, cs.to_vec()), || {
            let ix = if let [c] = cs {
                let col = self.col(t, *c);
                Index::with(self.head(t, *c).clone(), (0..col.len()).map(|r| col.key(r)))
            } else {
                Index::new(&self.joint(t, cs))
            };
            let n = ix.bytes();
            Some((ix, n))
        })
        .unwrap()
    }
    /// Could tell rows apart: whole numbers or text, not measures.
    pub fn keylike(&self, t: usize, c: usize) -> bool {
        let k = self.col(t, c);
        !k.date && (!k.numeric || k.whole) && k.blanks < k.len()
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
                (0..n).all(|i| seen.insert(joint(k.iter().map(|c| c.key(i)))))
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
