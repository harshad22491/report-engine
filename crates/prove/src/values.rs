//! Which column holds which value: every distinct value of the database as a number, with its count.
use crate::{text, Res};
use find::cell::{key, Key, BLANK};
use model::{Database, Region};
use std::collections::HashMap;

#[derive(Clone, Debug, Default)]
pub struct Col {
    pub table: String,
    pub column: String,
    pub rows: u32,
    /// Sorted by key; the count tells how often the value stands in the column.
    pub keys: Vec<(Key, u32)>,
}
#[derive(Default)]
pub struct Values {
    pub cols: Vec<Col>,
}

impl Values {
    pub fn new(db: &Database) -> Values {
        let mut cols = vec![];
        for t in &db.tables {
            for c in &t.columns {
                let mut k: Vec<Key> = c.cells.iter().map(key).filter(|k| *k != BLANK).collect();
                k.sort_unstable();
                let mut keys: Vec<(Key, u32)> = vec![];
                for x in k {
                    match keys.last_mut() {
                        Some(l) if l.0 == x => l.1 += 1,
                        _ => keys.push((x, 1)),
                    }
                }
                cols.push(Col {
                    table: t.name.clone(),
                    column: c.name.clone(),
                    rows: t.rows as u32,
                    keys,
                });
            }
        }
        Values { cols }
    }
    pub fn save(&self) -> Vec<u8> {
        let mut b = vec![];
        let mut put = |x: &[u8]| b.extend_from_slice(x);
        put(&(self.cols.len() as u32).to_le_bytes());
        for c in &self.cols {
            for s in [&c.table, &c.column] {
                put(&(s.len() as u32).to_le_bytes());
                put(s.as_bytes());
            }
            put(&c.rows.to_le_bytes());
            put(&(c.keys.len() as u32).to_le_bytes());
            for (k, n) in &c.keys {
                put(&k.to_le_bytes());
                put(&n.to_le_bytes());
            }
        }
        b
    }
    pub fn load(b: &[u8]) -> Res<Values> {
        struct R<'a>(&'a [u8]);
        impl<'a> R<'a> {
            fn take(&mut self, n: usize) -> Res<&'a [u8]> {
                if n > self.0.len() {
                    return Err("the value index is damaged; run `engine open` again".into());
                }
                let (a, z) = self.0.split_at(n);
                self.0 = z;
                Ok(a)
            }
            fn int(&mut self) -> Res<u32> {
                Ok(u32::from_le_bytes(self.take(4)?.try_into().map_err(text)?))
            }
            fn text(&mut self) -> Res<String> {
                let n = self.int()? as usize;
                Ok(String::from_utf8_lossy(self.take(n)?).to_string())
            }
        }
        let mut r = R(b);
        let mut v = Values::default();
        for _ in 0..r.int()? {
            let (table, column, rows, n) = (r.text()?, r.text()?, r.int()?, r.int()? as usize);
            let keys = r
                .take(n.saturating_mul(12))?
                .chunks_exact(12)
                .map(|c| {
                    (
                        u64::from_le_bytes(c[..8].try_into().unwrap()),
                        u32::from_le_bytes(c[8..].try_into().unwrap()),
                    )
                })
                .collect();
            v.cols.push(Col {
                table,
                column,
                rows,
                keys,
            });
        }
        Ok(v)
    }
    /// Columns that hold at least one of `want`: (column, values found, rows with them), best first.
    pub fn find(&self, want: &[Key]) -> Vec<(&Col, usize, u32)> {
        let mut out: Vec<(&Col, usize, u32)> = self
            .cols
            .iter()
            .filter_map(|c| {
                let hits: Vec<u32> = want
                    .iter()
                    .filter_map(|k| Some(c.keys[c.keys.binary_search_by_key(k, |x| x.0).ok()?].1))
                    .collect();
                (!hits.is_empty()).then(|| (c, hits.len(), hits.iter().sum()))
            })
            .collect();
        // many of the values, then the list that holds little else
        out.sort_by_key(|(c, n, _)| (std::cmp::Reverse(*n), c.keys.len()));
        out
    }
}

/// Distinct values of one heading, over the given lines.
pub fn of_field(reg: &find::reg::Reg, f: usize, lines: impl Fn(usize) -> bool) -> Vec<Key> {
    let mut n: HashMap<Key, u32> = HashMap::new();
    (0..reg.n())
        .filter(|i| lines(*i))
        .map(|i| reg.f[f].keys[i])
        .filter(|k| *k != BLANK)
        .for_each(|k| *n.entry(k).or_default() += 1);
    n.into_keys().collect()
}

/// The part of the database that is read: all of a small one, of a big one what the workbooks point to.
/// Returns also what was left out, in words.
pub fn read(place: &str, regions: &[Region]) -> Res<(Database, Vec<String>)> {
    use source::plan;
    let mut s = source::open(place).map_err(text)?;
    let cat = s.catalog().map_err(text)?;
    let rows: u64 = cat.tables.iter().filter_map(|t| t.rows).sum();
    let known = cat.tables.iter().all(|t| t.view || t.rows.is_some());
    if known && rows <= 1_500_000 {
        return Ok((
            s.load_all(&source::Limits::default()).map_err(text)?,
            vec![],
        ));
    }
    let hints = plan::Hints::from_regions(regions);
    let mut tell = |p: &plan::Progress| {
        eprintln!("  {} ({} of {})", p.doing, p.done, p.of);
        true
    };
    let plan = plan::plan_copy(s.as_mut(), &cat, &hints, &mut tell).map_err(text)?;
    let c = plan::copy(s.as_mut(), &cat, &plan, &[], &mut tell).map_err(text)?;
    let mut left: Vec<String> = plan
        .skipped
        .iter()
        .chain(&c.left)
        .map(|(t, why)| format!("{t}: {why}"))
        .collect();
    left.dedup();
    Ok((c.database, left))
}
