use crate::frame::{row_keys, Bits, Vector};
use crate::semantics::{compare, fold, Ty};
use model::{Column, Table};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

/// The keys are hashes already.
#[derive(Default)]
pub struct Plain(u64);
impl Hasher for Plain {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, _: &[u8]) {
        unreachable!("only for 128-bit keys")
    }
    fn write_u128(&mut self, x: u128) {
        self.0 = x as u64 ^ (x >> 64) as u64;
    }
}
pub(crate) type KeyMap<T> = HashMap<u128, T, BuildHasherDefault<Plain>>;

/// From the values of some columns to the rows that hold them, in the order of the table
/// (or of a lookup's `pick`). Rows with a blank in the key are left out.
#[derive(Debug, Default)]
pub struct Index {
    slots: HashMap<u128, (u32, u32), BuildHasherDefault<Plain>>,
    rows: Vec<u32>,
}
impl Index {
    pub(crate) fn build(
        table: &Table,
        rows_in: usize,
        cols: &[(usize, Ty)],
        keep: Option<&Bits>,
        pick: &[(usize, bool)],
    ) -> Index {
        let ids: Vec<u32> = match keep {
            Some(b) => b.ones().map(|i| i as u32).collect(),
            None => (0..rows_in as u32).collect(),
        };
        let parts: Vec<Vector> = cols
            .iter()
            .map(|&(c, m)| crate::frame::read_as(&table.columns[c], &ids, m))
            .collect();
        let keys = row_keys(&parts, ids.len());
        let mut slots: KeyMap<(u32, u32)> = KeyMap::default();
        for k in keys.iter().flatten() {
            slots.entry(*k).or_insert((0, 0)).1 += 1;
        }
        let mut at = 0;
        for s in slots.values_mut() {
            s.0 = at;
            at += s.1;
            s.1 = 0;
        }
        let mut rows = vec![0; at as usize];
        for (id, k) in ids.iter().zip(&keys) {
            if let Some(k) = k {
                let s = slots.get_mut(k).unwrap();
                rows[(s.0 + s.1) as usize] = *id;
                s.1 += 1;
            }
        }
        for s in slots.values() {
            if s.1 > 1 {
                sort_rows(table, pick, &mut rows[s.0 as usize..(s.0 + s.1) as usize]);
            }
        }
        Index { slots, rows }
    }
    pub fn get(&self, key: u128) -> &[u32] {
        match self.slots.get(&key) {
            Some(&(a, n)) => &self.rows[a as usize..(a + n) as usize],
            None => &[],
        }
    }
    /// No key stands on two rows.
    pub fn unique(&self) -> bool {
        self.slots.len() == self.rows.len()
    }
    pub fn keys(&self) -> usize {
        self.slots.len()
    }
    pub fn rows(&self) -> usize {
        self.rows.len()
    }
    /// Every key with its rows, in no order.
    pub fn iter(&self) -> impl Iterator<Item = (u128, &[u32])> {
        self.slots
            .iter()
            .map(|(k, &(a, n))| (*k, &self.rows[a as usize..(a + n) as usize]))
    }
}
fn cells(c: &Column, a: u32, b: u32) -> Ordering {
    use model::Value::*;
    let null = &Null;
    let at = |r: u32| c.cells.get(r as usize).unwrap_or(null);
    match (at(a), at(b)) {
        (Int(x), Int(y)) => x.cmp(y),
        (Date(x), Date(y)) => x.cmp(y),
        (DateTime(x), DateTime(y)) => x.cmp(y),
        (Text(x), Text(y)) => fold(x).cmp(&fold(y)),
        (x, y) => compare(x, y).unwrap_or(Ordering::Equal),
    }
}
/// By primary key. Without one all rows tie.
pub(crate) fn by_key(t: &Table, a: u32, b: u32) -> Ordering {
    t.columns
        .iter()
        .filter(|c| c.primary_key)
        .map(|c| cells(c, a, b))
        .find(|o| *o != Ordering::Equal)
        .unwrap_or(Ordering::Equal)
}
/// By the pick order, then primary key, then as stored.
pub(crate) fn by_pick(t: &Table, pick: &[(usize, bool)], a: u32, b: u32) -> Ordering {
    for &(c, desc) in pick {
        let o = cells(&t.columns[c], a, b);
        if o != Ordering::Equal {
            return if desc { o.reverse() } else { o };
        }
    }
    by_key(t, a, b).then(a.cmp(&b))
}
pub(crate) fn sort_rows(t: &Table, pick: &[(usize, bool)], rows: &mut [u32]) {
    if pick.is_empty() && !t.columns.iter().any(|c| c.primary_key) {
        rows.sort_unstable();
    } else {
        rows.sort_unstable_by(|&a, &b| by_pick(t, pick, a, b));
    }
}
