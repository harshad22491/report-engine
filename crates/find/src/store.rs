//! The tables as the search keeps them: each column a short list of different values and one small number per
//! row. Tables can be added one after another, so that the copy is never in memory as a whole.
use crate::cell::*;
use model::{Column, Database, Kind, Link, Table, Value};

/// Which of the different values a row holds.
enum Ids {
    One(usize),
    Byte(Vec<u8>),
    Word(Vec<u16>),
    Long(Vec<u32>),
}
/// The different values. Where nearly every row has its own they are kept as bare numbers or in one text.
enum Dict {
    Any(Vec<Value>),
    Int(Vec<i64>),
    Num(Vec<f64>),
    Text(String, Vec<u32>),
}
impl Dict {
    fn packed(v: Vec<Value>) -> Dict {
        if v.len() <= 20_000 {
            return Dict::Any(v);
        }
        let all = |f: &dyn Fn(&Value) -> bool| v.iter().all(f);
        if all(&|v| matches!(v, Value::Int(_))) {
            return Dict::Int(
                v.iter()
                    .map(|v| if let Value::Int(i) = v { *i } else { 0 })
                    .collect(),
            );
        }
        if all(&|v| matches!(v, Value::Num(_))) {
            return Dict::Num(v.iter().map(|v| v.as_f64().unwrap_or(0.0)).collect());
        }
        let mut size = 0;
        let texts = all(&|v| matches!(v, Value::Text(_)));
        if texts {
            size = v
                .iter()
                .map(|v| if let Value::Text(t) = v { t.len() } else { 0 })
                .sum();
        }
        if !texts || size > u32::MAX as usize {
            return Dict::Any(v);
        }
        let mut all = String::with_capacity(size);
        let mut at = Vec::with_capacity(v.len() + 1);
        at.push(0);
        for v in v {
            if let Value::Text(t) = v {
                all.push_str(&t);
            }
            at.push(all.len() as u32);
        }
        Dict::Text(all, at)
    }
    fn len(&self) -> usize {
        match self {
            Dict::Any(v) => v.len(),
            Dict::Int(v) => v.len(),
            Dict::Num(v) => v.len(),
            Dict::Text(_, at) => at.len() - 1,
        }
    }
    fn get(&self, i: usize) -> Value {
        match self {
            Dict::Any(v) => v[i].clone(),
            Dict::Int(v) => Value::Int(v[i]),
            Dict::Num(v) => Value::Num(v[i]),
            Dict::Text(s, at) => Value::text(&s[at[i] as usize..at[i + 1] as usize]),
        }
    }
    fn bytes(&self) -> usize {
        match self {
            Dict::Any(v) => {
                let text = |v: &Value| {
                    if let Value::Text(t) = v {
                        t.len() + 16
                    } else {
                        0
                    }
                };
                v.iter().map(|v| 24 + text(v)).sum()
            }
            Dict::Int(v) => v.len() * 8,
            Dict::Num(v) => v.len() * 8,
            Dict::Text(s, at) => s.len() + at.len() * 4,
        }
    }
}
pub struct Col {
    ids: Ids,
    dict: Dict,
    /// Keys of the different values; of bare numbers they are worked out when asked for.
    keys: Vec<Key>,
    pub blanks: usize,
    pub numeric: bool,
    pub whole: bool,
    pub min: f64,
    pub max: f64,
    pub date: bool,
    /// Dates that the database keeps as text or as a number.
    pub written: bool,
    /// Some of the dates have a time of day.
    pub time: bool,
    /// Names a thing ("007", a running number): never a quantity to add up.
    pub code: bool,
}
impl Col {
    fn id(&self, r: usize) -> usize {
        match &self.ids {
            Ids::One(_) => 0,
            Ids::Byte(v) => v[r] as usize,
            Ids::Word(v) => v[r] as usize,
            Ids::Long(v) => v[r] as usize,
        }
    }
    pub fn len(&self) -> usize {
        match &self.ids {
            Ids::One(n) => *n,
            Ids::Byte(v) => v.len(),
            Ids::Word(v) => v.len(),
            Ids::Long(v) => v.len(),
        }
    }
    pub fn key(&self, r: usize) -> Key {
        let i = self.id(r);
        match self.keys.get(i) {
            Some(k) => *k,
            None => key(&self.dict.get(i)),
        }
    }
    pub fn cell(&self, r: usize) -> Value {
        self.dict.get(self.id(r))
    }
    /// The key of every row.
    pub fn keys(&self) -> impl Iterator<Item = Key> + '_ {
        (0..self.len()).map(|r| self.key(r))
    }
    pub fn values(&self) -> impl Iterator<Item = Value> + '_ {
        (0..self.dict.len()).map(|i| self.dict.get(i))
    }
    /// The key of every different value; two values may share one.
    pub fn different(&self) -> impl ExactSizeIterator<Item = Key> + '_ {
        (0..self.dict.len()).map(|i| match self.keys.get(i) {
            Some(k) => *k,
            None => key(&self.dict.get(i)),
        })
    }
    fn new(raw: Column) -> Col {
        let n = raw.cells.len();
        let mut seen: Map<Key, u32> = Map::default();
        let mut long: Vec<u32> = Vec::with_capacity(n);
        let mut dict: Vec<Value> = vec![];
        for v in raw.cells {
            if long.last().is_some_and(|l| same(&dict[*l as usize], &v)) {
                long.push(long[long.len() - 1]);
                continue;
            }
            let id = *seen.entry(exact(&v)).or_insert(dict.len() as u32);
            if id as usize == dict.len() {
                dict.push(v);
            }
            long.push(id);
        }
        drop(seen);
        dict.shrink_to_fit();
        let ids = match dict.len() {
            0 | 1 => Ids::One(n),
            2..=256 => Ids::Byte(long.into_iter().map(|x| x as u8).collect()),
            257..=65536 => Ids::Word(long.into_iter().map(|x| x as u16).collect()),
            _ => Ids::Long(long),
        };
        let as_dates = match raw.kind {
            Kind::Text | Kind::Int | Kind::Num => crate::dated::read(&dict),
            _ => None,
        };
        let written = as_dates.is_some();
        let dict = as_dates.unwrap_or(dict);
        let mut col = Col {
            ids,
            written,
            keys: dict.iter().map(key).collect(),
            dict: Dict::Any(vec![]),
            blanks: 0,
            numeric: true,
            whole: true,
            min: f64::MAX,
            max: f64::MIN,
            date: written || matches!(raw.kind, Kind::Date | Kind::DateTime),
            time: false,
            code: false,
        };
        let mut times = vec![0u32; dict.len()];
        (0..n).for_each(|r| times[col.id(r)] += 1);
        let (mut filled, mut dates) = (0usize, 0usize);
        for (i, v) in dict.iter().enumerate() {
            let times = times[i] as usize;
            if let Value::Text(t) = v {
                // "007" or "01  ": nobody writes a quantity so
                let b = t.as_bytes();
                col.code |= b.len() > 1 && b[0] == b'0' && b[1].is_ascii_digit()
                    || b.last() == Some(&b' ') && b[0].is_ascii_digit();
            }
            if col.keys[i] == BLANK {
                col.blanks += times;
                continue;
            }
            filled += times;
            match v {
                Value::Date(_) | Value::DateTime(_) => {
                    dates += times;
                    if let Value::DateTime(t) = v {
                        col.time |= t.time() != chrono::NaiveTime::MIN;
                    }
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
        col.date = dates * 2 > filled;
        col.numeric &= filled > 0;
        col.whole &= col.numeric;
        if col.whole && !col.code && filled > 30 && col.blanks == 0 && col.keys.len() == filled {
            // each number once, with few gaps: a running number
            col.code = col.max - col.min < filled as f64 * 3.0;
        }
        col.dict = Dict::packed(dict);
        if matches!(col.dict, Dict::Int(_) | Dict::Num(_)) {
            col.keys = vec![];
        }
        col
    }
}
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Text(a), Value::Text(b)) => std::sync::Arc::ptr_eq(a, b) || a == b,
        (Value::Num(a), Value::Num(b)) => a.to_bits() == b.to_bits(),
        _ => a == b,
    }
}
/// Tells values apart that `key` holds for the same: case, spaces, 1 and 1.0.
fn exact(v: &Value) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    match v {
        Value::Null => 0u8.hash(&mut h),
        Value::Bool(b) => (1u8, b).hash(&mut h),
        Value::Int(i) => (2u8, i).hash(&mut h),
        Value::Num(x) => (3u8, x.to_bits()).hash(&mut h),
        Value::Text(t) => (4u8, t).hash(&mut h),
        Value::Date(d) => (5u8, d).hash(&mut h),
        Value::DateTime(d) => (6u8, d).hash(&mut h),
    }
    h.finish()
}

pub struct ColName {
    pub name: String,
    pub primary_key: bool,
}
pub struct Rows {
    pub name: String,
    pub rows: usize,
    pub columns: Vec<ColName>,
    pub(crate) cols: Vec<Col>,
}
#[derive(Default)]
pub struct Store {
    pub tables: Vec<Rows>,
    pub declared_links: Vec<Link>,
}
impl Store {
    pub fn new(declared_links: Vec<Link>) -> Store {
        Store {
            tables: vec![],
            declared_links,
        }
    }
    /// Takes a table; its cells are given back as each column is packed.
    pub fn add(&mut self, t: Table) {
        let columns = t
            .columns
            .iter()
            .map(|c| ColName {
                name: c.name.clone(),
                primary_key: c.primary_key,
            })
            .collect();
        let raw: Vec<std::sync::Mutex<Option<Column>>> = t
            .columns
            .into_iter()
            .map(|c| std::sync::Mutex::new(Some(c)))
            .collect();
        let cols = crate::base::par(raw.len(), |i| {
            let mut c = raw[i].lock().unwrap().take().unwrap();
            // a column that was not copied is an empty one
            c.cells.resize(t.rows, Value::Null);
            Col::new(c)
        });
        self.tables.push(Rows {
            name: t.name,
            rows: t.rows,
            columns,
            cols,
        });
    }
    /// Bytes held, about.
    pub fn bytes(&self) -> usize {
        let col = |c: &Col| {
            let n = c.len()
                * match &c.ids {
                    Ids::One(_) => 0,
                    Ids::Byte(_) => 1,
                    Ids::Word(_) => 2,
                    Ids::Long(_) => 4,
                };
            n + c.dict.bytes() + c.keys.len() * 8
        };
        self.tables.iter().flat_map(|t| &t.cols).map(col).sum()
    }
    /// A packed copy of a database that stays where it is.
    pub fn of(db: &Database) -> Store {
        let mut s = Store::new(db.declared_links.clone());
        db.tables.iter().for_each(|t| s.add(t.clone()));
        s
    }
}
