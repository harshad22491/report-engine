//! Column-wise evaluation: a frame is a set of rows (one row id per table in reach), an expression
//! becomes a whole column at once, a condition becomes bits.
use crate::index::{sort_rows, Index};
use crate::semantics::*;
use crate::typed::{Node, TExpr, TJoin, TOver, TPred};
use crate::Ctx;
use chrono::Datelike;
use model::{AggFunc, Column, Func, Op, Value};
use std::borrow::Cow;
use std::cmp::Ordering;
use std::sync::Arc;

pub const NO_ROW: u32 = u32::MAX;

/// One column of results. Blank: NaN, None, or the smallest number.
#[derive(Clone, Debug)]
pub enum Vector<'a> {
    Num(Vec<f64>),
    Text(Vec<Option<Cow<'a, str>>>),
    Day(Vec<i32>),
    Time(Vec<i64>),
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bits {
    words: Vec<u64>,
    len: usize,
}
impl Bits {
    pub fn all(len: usize, on: bool) -> Self {
        let mut b = Bits {
            words: vec![if on { !0 } else { 0 }; len.div_ceil(64)],
            len,
        };
        b.trim();
        b
    }
    pub fn from_fn(len: usize, mut f: impl FnMut(usize) -> bool) -> Self {
        let mut b = Bits::all(len, false);
        for i in 0..len {
            b.words[i / 64] |= (f(i) as u64) << (i % 64);
        }
        b
    }
    fn trim(&mut self) {
        if self.len % 64 != 0 {
            if let Some(w) = self.words.last_mut() {
                *w &= (1 << (self.len % 64)) - 1;
            }
        }
    }
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    pub fn get(&self, i: usize) -> bool {
        self.words[i / 64] >> (i % 64) & 1 == 1
    }
    pub fn set(&mut self, i: usize) {
        self.words[i / 64] |= 1 << (i % 64);
    }
    pub fn count(&self) -> usize {
        self.words.iter().map(|w| w.count_ones() as usize).sum()
    }
    pub fn and(&mut self, o: &Bits) {
        self.words
            .iter_mut()
            .zip(&o.words)
            .for_each(|(a, b)| *a &= b);
    }
    pub fn or(&mut self, o: &Bits) {
        self.words
            .iter_mut()
            .zip(&o.words)
            .for_each(|(a, b)| *a |= b);
    }
    pub fn not(&mut self) {
        self.words.iter_mut().for_each(|w| *w = !*w);
        self.trim();
    }
    /// How many are set in both.
    pub fn count_and(&self, o: &Bits) -> usize {
        self.words
            .iter()
            .zip(&o.words)
            .map(|(a, b)| (a & b).count_ones() as usize)
            .sum()
    }
    pub fn ones(&self) -> impl Iterator<Item = usize> + '_ {
        self.words.iter().enumerate().flat_map(|(k, w)| {
            let mut w = *w;
            std::iter::from_fn(move || {
                (w != 0).then(|| {
                    let i = w.trailing_zeros() as usize;
                    w &= w - 1;
                    k * 64 + i
                })
            })
        })
    }
}

impl<'a> Vector<'a> {
    pub fn len(&self) -> usize {
        match self {
            Vector::Num(v) => v.len(),
            Vector::Text(v) => v.len(),
            Vector::Day(v) => v.len(),
            Vector::Time(v) => v.len(),
        }
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn blank_at(&self, i: usize) -> bool {
        match self {
            Vector::Num(v) => v[i].is_nan(),
            Vector::Text(v) => v[i].as_deref().is_none_or(blank_text),
            Vector::Day(v) => v[i] == NO_DAY,
            Vector::Time(v) => v[i] == NO_TIME,
        }
    }
    /// 128 bits that are equal exactly when the values are the same. None: blank.
    pub fn key_at(&self, i: usize) -> Option<u128> {
        if self.blank_at(i) {
            return None;
        }
        Some(match self {
            Vector::Num(v) => hash_word(num_key(v[i]).to_bits()),
            Vector::Text(v) => hash_text(&fold(v[i].as_deref().unwrap())),
            Vector::Day(v) => hash_word(v[i] as u64),
            Vector::Time(v) => hash_word(v[i] as u64),
        })
    }
    /// Blanks first, then by the meaning of the type.
    pub fn cmp_at(&self, i: usize, j: usize) -> Ordering {
        match (self.blank_at(i), self.blank_at(j)) {
            (true, true) => return Ordering::Equal,
            (true, false) => return Ordering::Less,
            (false, true) => return Ordering::Greater,
            _ => {}
        }
        match self {
            Vector::Num(v) => num_key(v[i]).partial_cmp(&num_key(v[j])).unwrap(),
            Vector::Text(v) => fold(v[i].as_deref().unwrap()).cmp(&fold(v[j].as_deref().unwrap())),
            Vector::Day(v) => v[i].cmp(&v[j]),
            Vector::Time(v) => v[i].cmp(&v[j]),
        }
    }
    pub fn gather(&self, at: &[u32]) -> Vector<'a> {
        match self {
            Vector::Num(v) => Vector::Num(at.iter().map(|&i| v[i as usize]).collect()),
            Vector::Text(v) => Vector::Text(at.iter().map(|&i| v[i as usize].clone()).collect()),
            Vector::Day(v) => Vector::Day(at.iter().map(|&i| v[i as usize]).collect()),
            Vector::Time(v) => Vector::Time(at.iter().map(|&i| v[i as usize]).collect()),
        }
    }
    /// The value people see: texts without spaces at the end, blanks as Null.
    pub fn value_at(&self, i: usize, ty: Ty) -> Value {
        if self.blank_at(i) {
            return Value::Null;
        }
        match self {
            Vector::Num(v) => match ty {
                Ty::Bool => Value::Bool(v[i] != 0.0),
                Ty::Int if v[i].abs() < 9.2e18 => Value::Int(v[i] as i64),
                _ => Value::Num(v[i]),
            },
            Vector::Text(v) => Value::text(rtrim(v[i].as_deref().unwrap())),
            Vector::Day(v) => no_day(v[i]).map_or(Value::Null, Value::Date),
            Vector::Time(v) => no_time(v[i]).map_or(Value::Null, Value::DateTime),
        }
    }
    pub fn values(&self, ty: Ty) -> Vec<Value> {
        (0..self.len()).map(|i| self.value_at(i, ty)).collect()
    }
    fn blanks(ty: Ty, n: usize) -> Self {
        match ty {
            Ty::Bool | Ty::Int | Ty::Num => Vector::Num(vec![f64::NAN; n]),
            Ty::Text | Ty::Null => Vector::Text(vec![None; n]),
            Ty::Date => Vector::Day(vec![NO_DAY; n]),
            Ty::DateTime => Vector::Time(vec![NO_TIME; n]),
        }
    }
    /// The value a group goes by: numbers to six decimals, texts without the spaces at their end.
    pub(crate) fn as_group(self) -> Self {
        match self {
            Vector::Num(v) => Vector::Num(
                v.into_iter()
                    .map(|x| if x.abs() < 1e9 { num_key(x) / 1e6 } else { x })
                    .collect(),
            ),
            v => v.trimmed(),
        }
    }
    /// Texts without the spaces at their end.
    pub(crate) fn trimmed(self) -> Self {
        match self {
            Vector::Text(v) => Vector::Text(
                v.into_iter()
                    .map(|s| {
                        s.map(|s| {
                            let n = rtrim(&s).len();
                            if n == s.len() {
                                s
                            } else {
                                part(s, 0..n)
                            }
                        })
                    })
                    .collect(),
            ),
            v => v,
        }
    }
    fn copy(&mut self, to: usize, from: &Vector<'a>, at: usize) {
        match (self, from) {
            (Vector::Num(a), Vector::Num(b)) => a[to] = b[at],
            (Vector::Text(a), Vector::Text(b)) => a[to] = b[at].clone(),
            (Vector::Day(a), Vector::Day(b)) => a[to] = b[at],
            (Vector::Time(a), Vector::Time(b)) => a[to] = b[at],
            _ => unreachable!("branches of one type"),
        }
    }
    pub(crate) fn constant(v: &Value, ty: Ty, n: usize) -> Self {
        match (ty, v) {
            (_, Value::Null) => Self::blanks(ty, n),
            (Ty::Text, Value::Text(t)) => Vector::Text(vec![Some(Cow::Owned(t.to_string())); n]),
            (Ty::Date, _) => Vector::Day(vec![v.as_date().map_or(NO_DAY, day_no); n]),
            (Ty::DateTime, Value::DateTime(t)) => Vector::Time(vec![time_no(*t); n]),
            _ => Vector::Num(vec![v.as_f64().unwrap_or(f64::NAN); n]),
        }
    }
    /// Cells of a column at these rows, read as the type of the column.
    pub fn read(c: &'a Column, rows: &[u32]) -> Self {
        let cell = |r: u32| {
            if r == NO_ROW {
                &Value::Null
            } else {
                c.cells.get(r as usize).unwrap_or(&Value::Null)
            }
        };
        match Ty::of_kind(c.kind) {
            Ty::Bool | Ty::Int | Ty::Num | Ty::Null => Vector::Num(
                rows.iter()
                    .map(|&r| match cell(r) {
                        Value::Num(x) => *x,
                        Value::Int(x) => *x as f64,
                        Value::Bool(b) => *b as u8 as f64,
                        Value::Text(t) => parse_num(t).unwrap_or(f64::NAN),
                        _ => f64::NAN,
                    })
                    .collect(),
            ),
            Ty::Text => Vector::Text(
                rows.iter()
                    .map(|&r| match cell(r) {
                        Value::Null => None,
                        Value::Text(t) => {
                            let t = rtrim(t);
                            (!t.is_empty()).then_some(Cow::Borrowed(t))
                        }
                        v => match cast(v, Ty::Text) {
                            Value::Text(t) => Some(Cow::Owned(t.to_string())),
                            _ => None,
                        },
                    })
                    .collect(),
            ),
            Ty::Date => Vector::Day(
                rows.iter()
                    .map(|&r| match cell(r) {
                        Value::Date(d) => day_no(*d),
                        Value::DateTime(t) => day_no(t.date()),
                        v => cast(v, Ty::Date).as_date().map_or(NO_DAY, day_no),
                    })
                    .collect(),
            ),
            Ty::DateTime => Vector::Time(
                rows.iter()
                    .map(|&r| match cell(r) {
                        Value::DateTime(t) => time_no(*t),
                        Value::Date(d) => day_time(day_no(*d)),
                        v => cast(v, Ty::Date)
                            .as_date()
                            .map_or(NO_TIME, |d| day_time(day_no(d))),
                    })
                    .collect(),
            ),
        }
    }
}
fn mix(a: u64, b: u64) -> u64 {
    let m = (a ^ 0x9E37_79B9_7F4A_7C15) as u128 * (b ^ 0xE703_7ED1_A0B4_28DB) as u128;
    (m as u64) ^ (m >> 64) as u64
}
fn hash_word(x: u64) -> u128 {
    // Two different one-to-one scrambles, so equal keys mean equal words.
    let y = x.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    (x as u128) << 64 | (y ^ (y >> 32)) as u128
}
fn hash_text(s: &str) -> u128 {
    let (mut a, mut b) = (
        s.len() as u64 ^ 0x51ED,
        s.len() as u64 ^ 0xA3B1_9535_4A39_B70D,
    );
    for c in s.as_bytes().chunks(8) {
        let mut w = [0u8; 8];
        w[..c.len()].copy_from_slice(c);
        let w = u64::from_le_bytes(w);
        a = mix(a, w);
        b = mix(b.rotate_left(23), w ^ 0xD6E8_FEB8_6659_FD93);
    }
    (a as u128) << 64 | b as u128
}
fn join_keys(a: u128, b: u128) -> u128 {
    let (ah, al, bh, bl) = ((a >> 64) as u64, a as u64, (b >> 64) as u64, b as u64);
    (mix(mix(ah, bh), al) as u128) << 64 | mix(mix(al.rotate_left(17), bl), bh) as u128
}
/// One key per row over several columns; None when any part is blank.
pub fn row_keys(parts: &[Vector], n: usize) -> Vec<Option<u128>> {
    (0..n)
        .map(|i| {
            let mut key = 7u128;
            for (k, p) in parts.iter().enumerate() {
                let v = p.key_at(i)?;
                key = if k == 0 { v } else { join_keys(key, v) };
            }
            Some(key)
        })
        .collect()
}
/// As `row_keys`, but a blank is a value like any other (for groups).
pub fn group_keys(parts: &[Vector], n: usize) -> Vec<u128> {
    (0..n)
        .map(|i| {
            parts
                .iter()
                .fold(7, |k, p| join_keys(k, p.key_at(i).unwrap_or(3)))
        })
        .collect()
}

/// Rows in reach of an expression.
pub struct Frame<'f, 'a> {
    pub ctx: &'f Ctx<'a>,
    pub n: usize,
    /// Per table in reach: its index and the row ids.
    pub slots: Vec<(usize, Cow<'f, [u32]>)>,
    pub dates: Option<&'f [i32]>,
    pub parent: Option<(&'f Frame<'f, 'a>, Vec<u32>)>,
    pub groups: Option<GroupView<'f, 'a>>,
}
pub struct GroupView<'f, 'a> {
    pub keys: &'f [Vector<'a>],
    /// The rows inside the groups and the group of each.
    pub lines: &'f Frame<'f, 'a>,
    pub group_of: &'f [u32],
}

impl<'f, 'a> Frame<'f, 'a> {
    pub fn expr(&self, e: &TExpr) -> Vector<'a> {
        let n = self.n;
        match &e.node {
            Node::Col { slot, col } => {
                let (t, rows) = &self.slots[*slot];
                Vector::read(&self.ctx.db.tables[*t].columns[*col], rows)
            }
            Node::Const(v) => Vector::constant(v, e.ty, n),
            Node::ReportDate => Vector::Day(self.dates.map_or(vec![NO_DAY; n], |d| d.to_vec())),
            Node::Outer(x) => {
                let (p, at) = self.parent.as_ref().expect("a frame around the fold");
                p.expr(x).gather(at)
            }
            Node::Key(i) => self.groups.as_ref().expect("a group").keys[*i].clone(),
            Node::Cast(x) => cast_vector(self.expr(x), e.ty),
            Node::Call { f, args } => {
                let args = args.iter().map(|a| self.expr(a)).collect();
                call(*f, args, n, e.ty)
            }
            Node::Fold { f, of, filter } => {
                let g = self.groups.as_ref().expect("a group");
                let keep = g.lines.pred(filter);
                let of_v = g.lines.expr(of);
                let mut at: Vec<u32> = keep.ones().map(|i| i as u32).collect();
                if matches!(f, AggFunc::First | AggFunc::Last) {
                    let (t, rows) = &g.lines.slots[0];
                    let mut order: Vec<(u32, u32)> =
                        at.iter().map(|&i| (rows[i as usize], i)).collect();
                    order.sort_by_key(|p| p.0);
                    let table = &self.ctx.db.tables[*t];
                    if table.columns.iter().any(|c| c.primary_key) {
                        order.sort_by(|a, b| crate::index::by_key(table, a.0, b.0));
                    }
                    at = order.into_iter().map(|p| p.1).collect();
                }
                fold_rows(*f, &of_v, &at, |i| g.group_of[i as usize], n, e.ty, false).trimmed()
            }
            Node::Child {
                f,
                of,
                filter,
                over,
            } => {
                let child = self.expand(over);
                let keep = child.pred(filter);
                let of_v = child.expr(of);
                let mut at: Vec<u32> = keep.ones().map(|i| i as u32).collect();
                let ordered = matches!(f, AggFunc::First | AggFunc::Last | AggFunc::JoinText)
                    && !over.order_by.is_empty();
                if ordered {
                    let keys: Vec<(Vector, bool)> = over
                        .order_by
                        .iter()
                        .map(|(e, d)| (child.expr(e), *d))
                        .collect();
                    at.sort_by(|&a, &b| cmp_keys(&keys, a, b));
                }
                let parents = &child.parent.as_ref().unwrap().1;
                fold_rows(*f, &of_v, &at, |i| parents[i as usize], n, e.ty, ordered).trimmed()
            }
            Node::Case { when, otherwise } => {
                let mut out = self.expr(otherwise);
                let mut open = Bits::all(n, true);
                for (p, x) in when {
                    let mut hit = self.pred(p);
                    hit.and(&open);
                    if hit.count() > 0 {
                        let v = self.expr(x);
                        for i in hit.ones() {
                            out.copy(i, &v, i);
                        }
                        hit.not();
                        open.and(&hit);
                    }
                }
                out
            }
            Node::Map {
                of,
                pairs,
                otherwise,
            } => {
                let v = self.expr(of);
                let mut out = self.expr(otherwise);
                let ks: Vec<Vector> = pairs
                    .iter()
                    .map(|(k, _)| Vector::constant(k, of.ty, 1))
                    .collect();
                let vs: Vec<Vector> = pairs
                    .iter()
                    .map(|(_, v)| Vector::constant(v, e.ty, 1))
                    .collect();
                let mut find = std::collections::HashMap::new();
                for (i, k) in ks.iter().enumerate() {
                    find.entry(k.key_at(0)).or_insert(i);
                }
                for i in 0..n {
                    if let Some(&p) = find.get(&v.key_at(i)) {
                        out.copy(i, &vs[p], 0);
                    }
                }
                out
            }
        }
    }
    pub fn pred(&self, p: &TPred) -> Bits {
        let n = self.n;
        match p {
            TPred::True => Bits::all(n, true),
            TPred::False => Bits::all(n, false),
            TPred::All(v) => {
                let mut b = Bits::all(n, true);
                for p in v {
                    b.and(&self.pred(p));
                }
                b
            }
            TPred::Any(v) => {
                let mut b = Bits::all(n, false);
                for p in v {
                    b.or(&self.pred(p));
                }
                b
            }
            TPred::Not(p) => {
                let mut b = self.pred(p);
                b.not();
                b
            }
            TPred::Cmp { left, op, right } => {
                compare_columns(&self.expr(left), *op, &self.expr(right))
            }
            TPred::In { of, values } => {
                let v = self.expr(of);
                let keys: std::collections::HashSet<u128> = values
                    .iter()
                    .filter_map(|x| Vector::constant(x, of.ty, 1).key_at(0))
                    .collect();
                Bits::from_fn(n, |i| v.key_at(i).is_some_and(|k| keys.contains(&k)))
            }
            TPred::Blank(e) => {
                let v = self.expr(e);
                Bits::from_fn(n, |i| v.blank_at(i))
            }
            TPred::StartsWith { of, prefix } => {
                let v = self.expr(of);
                let p = prefix.to_lowercase();
                match &v {
                    Vector::Text(t) => Bits::from_fn(n, |i| {
                        !v.blank_at(i) && fold(t[i].as_deref().unwrap()).starts_with(&p)
                    }),
                    _ => Bits::all(n, false),
                }
            }
            TPred::Contains { of, part } => {
                let v = self.expr(of);
                let p = part.to_lowercase();
                match &v {
                    Vector::Text(t) => Bits::from_fn(n, |i| {
                        !v.blank_at(i) && fold(t[i].as_deref().unwrap()).contains(&p)
                    }),
                    _ => Bits::all(n, false),
                }
            }
            TPred::Exists { over, filter } => {
                let child = self.expand(over);
                let parents = &child.parent.as_ref().unwrap().1;
                let mut b = Bits::all(n, false);
                for i in child.pred(filter).ones() {
                    b.set(parents[i] as usize);
                }
                b
            }
        }
    }
    /// The rows of the other table that belong to each row here, with their own lookups made.
    fn expand<'s>(&'s self, o: &TOver) -> Frame<'s, 'a> {
        let (parents, rows) = self.pairs(o.table, &o.on);
        let mut child = Frame {
            ctx: self.ctx,
            n: rows.len(),
            slots: vec![(o.table, Cow::Owned(rows))],
            dates: None,
            parent: Some((self, parents)),
            groups: None,
        };
        for j in &o.joins {
            child.add_join(j);
        }
        child
    }
    fn pairs(&self, table: usize, on: &[(usize, Ty, TExpr)]) -> (Vec<u32>, Vec<u32>) {
        let (mut parents, mut rows) = (vec![], vec![]);
        if on.is_empty() {
            let m = self.ctx.rows_of(table) as u32;
            for p in 0..self.n as u32 {
                parents.extend(std::iter::repeat_n(p, m as usize));
                rows.extend(0..m);
            }
            return (parents, rows);
        }
        let index = self.index(table, on);
        let keys: Vec<Vector> = on.iter().map(|(_, _, e)| self.expr(e)).collect();
        for (p, k) in row_keys(&keys, self.n).into_iter().enumerate() {
            if let Some(k) = k {
                let hit = index.get(k);
                parents.extend(std::iter::repeat_n(p as u32, hit.len()));
                rows.extend_from_slice(hit);
            }
        }
        (parents, rows)
    }
    fn index(&self, table: usize, on: &[(usize, Ty, TExpr)]) -> Arc<Index> {
        let cols: Vec<(usize, Ty)> = on.iter().map(|(c, m, _)| (*c, *m)).collect();
        self.ctx.index_of(table, &cols)
    }
    /// Find the one row of a joined table for every row; drop rows without one when it is required.
    pub fn add_join(&mut self, j: &TJoin) {
        let simple = !j.on.is_empty() && (j.own_filter || j.filter == TPred::True);
        let found: Vec<u32> = if simple {
            let cols: Vec<(usize, Ty)> = j.on.iter().map(|(c, m, _)| (*c, *m)).collect();
            let index = self.ctx.lookup_of(j, &cols, self.slots.len());
            let keys: Vec<Vector> = j.on.iter().map(|(_, _, e)| self.expr(e)).collect();
            row_keys(&keys, self.n)
                .into_iter()
                .map(|k| {
                    k.and_then(|k| index.get(k).first().copied())
                        .unwrap_or(NO_ROW)
                })
                .collect()
        } else {
            let (at, rows) = self.pairs(j.table, &j.on);
            let mut found = vec![NO_ROW; self.n];
            let mut slots: Vec<(usize, Cow<[u32]>)> = self
                .slots
                .iter()
                .map(|(t, r)| {
                    (
                        *t,
                        Cow::Owned(at.iter().map(|&i| r[i as usize]).collect::<Vec<u32>>()),
                    )
                })
                .collect();
            slots.push((j.table, Cow::Borrowed(&rows)));
            let dates: Option<Vec<i32>> = self
                .dates
                .map(|d| at.iter().map(|&i| d[i as usize]).collect());
            let pairs = Frame {
                ctx: self.ctx,
                n: rows.len(),
                slots,
                dates: dates.as_deref(),
                parent: self
                    .parent
                    .as_ref()
                    .map(|(p, up)| (*p, at.iter().map(|&i| up[i as usize]).collect())),
                groups: None,
            };
            let keep = pairs.pred(&j.filter);
            let table = &self.ctx.db.tables[j.table];
            for i in keep.ones() {
                let best = &mut found[at[i] as usize];
                if *best == NO_ROW
                    || crate::index::by_pick(table, &j.pick, rows[i], *best) == Ordering::Less
                {
                    *best = rows[i];
                }
            }
            found
        };
        self.slots.push((j.table, Cow::Owned(found)));
        if j.required {
            let last = self.slots.len() - 1;
            let keep: Vec<u32> = (0..self.n as u32)
                .filter(|&i| self.slots[last].1[i as usize] != NO_ROW)
                .collect();
            if keep.len() < self.n {
                self.keep(&keep);
            }
        }
    }
    /// Only for frames that hold no borrowed dates.
    fn keep(&mut self, at: &[u32]) {
        for (_, r) in &mut self.slots {
            *r = Cow::Owned(at.iter().map(|&i| r[i as usize]).collect());
        }
        if let Some((_, up)) = &mut self.parent {
            *up = at.iter().map(|&i| up[i as usize]).collect();
        }
        self.n = at.len();
    }
}
pub(crate) fn cmp_keys(keys: &[(Vector, bool)], a: u32, b: u32) -> Ordering {
    for (k, desc) in keys {
        let o = k.cmp_at(a as usize, b as usize);
        if o != Ordering::Equal {
            return if *desc { o.reverse() } else { o };
        }
    }
    Ordering::Equal
}
fn compare_columns(a: &Vector, op: Op, b: &Vector) -> Bits {
    let n = a.len();
    let ok = |o: Ordering| match op {
        Op::Eq => o == Ordering::Equal,
        Op::Ne => o != Ordering::Equal,
        Op::Lt => o == Ordering::Less,
        Op::Le => o != Ordering::Greater,
        Op::Gt => o == Ordering::Greater,
        Op::Ge => o != Ordering::Less,
    };
    Bits::from_fn(n, |i| match (a.blank_at(i), b.blank_at(i)) {
        (true, true) => op == Op::Eq,
        (true, false) | (false, true) => op == Op::Ne,
        _ => ok(match (a, b) {
            (Vector::Num(a), Vector::Num(b)) => num_key(a[i]).partial_cmp(&num_key(b[i])).unwrap(),
            (Vector::Text(a), Vector::Text(b)) => {
                fold(a[i].as_deref().unwrap()).cmp(&fold(b[i].as_deref().unwrap()))
            }
            (Vector::Day(a), Vector::Day(b)) => a[i].cmp(&b[i]),
            (Vector::Time(a), Vector::Time(b)) => a[i].cmp(&b[i]),
            _ => unreachable!("sides of one type"),
        }),
    })
}
fn fold_rows<'a>(
    f: AggFunc,
    of: &Vector<'a>,
    at: &[u32],
    group: impl Fn(u32) -> u32,
    n: usize,
    ty: Ty,
    ordered: bool,
) -> Vector<'a> {
    match f {
        AggFunc::Count => {
            let mut c = vec![0f64; n];
            for &i in at {
                c[group(i) as usize] += !of.blank_at(i as usize) as u8 as f64;
            }
            Vector::Num(c)
        }
        AggFunc::CountDistinct => {
            let mut keys: Vec<(u32, u128)> = at
                .iter()
                .filter_map(|&i| Some((group(i), of.key_at(i as usize)?)))
                .collect();
            keys.sort_unstable();
            keys.dedup();
            let mut c = vec![0f64; n];
            keys.iter().for_each(|k| c[k.0 as usize] += 1.0);
            Vector::Num(c)
        }
        AggFunc::Sum | AggFunc::Avg => {
            let Vector::Num(x) = of else {
                unreachable!("sums are over numbers")
            };
            let mut s = vec![0f64; n];
            let mut c = vec![0u32; n];
            for &i in at {
                let v = x[i as usize];
                if !v.is_nan() {
                    let g = group(i) as usize;
                    s[g] += v;
                    c[g] += 1;
                }
            }
            for g in 0..n {
                s[g] = match (c[g], f) {
                    (0, _) => f64::NAN,
                    (_, AggFunc::Sum) => s[g],
                    (c, _) => s[g] / c as f64,
                };
            }
            Vector::Num(s)
        }
        AggFunc::Min | AggFunc::Max | AggFunc::First | AggFunc::Last => {
            let mut best = vec![NO_ROW; n];
            for &i in at {
                let b = &mut best[group(i) as usize];
                let better = match f {
                    AggFunc::First => *b == NO_ROW,
                    AggFunc::Last => true,
                    _ if of.blank_at(i as usize) => false,
                    _ if *b == NO_ROW => true,
                    AggFunc::Min => of.cmp_at(i as usize, *b as usize) == Ordering::Less,
                    _ => of.cmp_at(i as usize, *b as usize) == Ordering::Greater,
                };
                if better {
                    *b = i;
                }
            }
            let mut out = Vector::blanks(ty, n);
            for (g, &b) in best.iter().enumerate() {
                if b != NO_ROW {
                    out.copy(g, of, b as usize);
                }
            }
            out
        }
        AggFunc::JoinText => {
            let mut parts: Vec<Vec<u32>> = vec![vec![]; n];
            for &i in at {
                if !of.blank_at(i as usize) {
                    parts[group(i) as usize].push(i);
                }
            }
            let Vector::Text(t) = of else {
                unreachable!("joined values are text")
            };
            Vector::Text(
                parts
                    .into_iter()
                    .map(|mut p| {
                        if !ordered {
                            p.sort_by(|&a, &b| of.cmp_at(a as usize, b as usize));
                        }
                        let mut seen = std::collections::HashSet::new();
                        let words: Vec<&str> = p
                            .iter()
                            .filter(|&&i| seen.insert(of.key_at(i as usize)))
                            .map(|&i| rtrim(t[i as usize].as_deref().unwrap()))
                            .collect();
                        (!words.is_empty()).then(|| Cow::Owned(words.join(", ")))
                    })
                    .collect(),
            )
        }
    }
}
fn days_to_text<'a>(d: i32) -> Option<Cow<'a, str>> {
    no_day(d).map(|d| Cow::Owned(d.format("%Y-%m-%d").to_string()))
}
fn cast_vector(v: Vector<'_>, to: Ty) -> Vector<'_> {
    match (v, to) {
        (Vector::Num(v), Ty::Int) => Vector::Num(
            v.into_iter()
                .map(|x| if x.is_nan() { x } else { round(x, 0) })
                .collect(),
        ),
        (Vector::Num(v), Ty::Num | Ty::Bool) => Vector::Num(v),
        (Vector::Num(v), Ty::Text | Ty::Null) => Vector::Text(
            v.into_iter()
                .map(|x| (!x.is_nan()).then(|| Cow::Owned(num_text(x))))
                .collect(),
        ),
        (Vector::Num(v), Ty::Date) => Vector::Day(
            v.into_iter()
                .map(|x| number_date(x).map_or(NO_DAY, day_no))
                .collect(),
        ),
        (Vector::Num(v), Ty::DateTime) => Vector::Time(
            v.into_iter()
                .map(|x| number_date(x).map_or(NO_TIME, |d| day_time(day_no(d))))
                .collect(),
        ),
        (Vector::Text(v), Ty::Num | Ty::Bool | Ty::Int) => Vector::Num(
            v.into_iter()
                .map(|x| {
                    let x = x.as_deref().and_then(parse_num).unwrap_or(f64::NAN);
                    if to == Ty::Int && !x.is_nan() {
                        round(x, 0)
                    } else {
                        x
                    }
                })
                .collect(),
        ),
        (Vector::Text(v), Ty::Date) => Vector::Day(
            v.into_iter()
                .map(|x| x.as_deref().and_then(parse_date).map_or(NO_DAY, day_no))
                .collect(),
        ),
        (Vector::Text(v), Ty::DateTime) => Vector::Time(
            v.into_iter()
                .map(|x| {
                    x.as_deref()
                        .and_then(parse_date)
                        .map_or(NO_TIME, |d| day_time(day_no(d)))
                })
                .collect(),
        ),
        (Vector::Text(v), _) => Vector::Text(v),
        (Vector::Day(v), Ty::Text) => Vector::Text(v.into_iter().map(days_to_text).collect()),
        (Vector::Day(v), Ty::DateTime) => Vector::Time(v.into_iter().map(day_time).collect()),
        (Vector::Day(v), _) => Vector::Day(v),
        (Vector::Time(v), Ty::Text) => {
            Vector::Text(v.into_iter().map(|t| days_to_text(time_day(t))).collect())
        }
        (Vector::Time(v), Ty::Date) => Vector::Day(v.into_iter().map(time_day).collect()),
        (Vector::Time(v), _) => Vector::Time(v),
    }
}
fn char_cut(s: &str, from: usize, count: usize) -> &str {
    let mut at = s.char_indices().map(|(i, _)| i).chain([s.len()]);
    let Some(a) = at.nth(from) else {
        return &s[s.len()..];
    };
    let b = if count == 0 {
        a
    } else {
        at.nth(count - 1).unwrap_or(s.len())
    };
    &s[a..b]
}
fn part<'a>(s: Cow<'a, str>, r: std::ops::Range<usize>) -> Cow<'a, str> {
    match s {
        Cow::Borrowed(s) => Cow::Borrowed(&s[r]),
        Cow::Owned(s) => Cow::Owned(s[r].to_string()),
    }
}
fn cut<'a>(s: Cow<'a, str>, from: usize, count: usize) -> Cow<'a, str> {
    let p = char_cut(&s, from, count);
    let a = p.as_ptr() as usize - s.as_ptr() as usize;
    let r = a..a + p.len();
    part(s, r)
}
/// Where the separator stands in the text, upper and lower case alike: byte range.
fn find_sep(s: &str, sep: &str) -> Option<(usize, usize)> {
    if s.is_ascii() && sep.is_ascii() {
        let (s, p) = (s.as_bytes(), sep.as_bytes());
        return s
            .windows(p.len())
            .position(|w| w.eq_ignore_ascii_case(p))
            .map(|i| (i, i + p.len()));
    }
    let want = sep.to_lowercase();
    s.char_indices().find_map(|(i, _)| {
        let p = char_cut(&s[i..], 0, sep.chars().count());
        (p.to_lowercase() == want).then_some((i, i + p.len()))
    })
}
/// A number of days a date can sensibly be moved by.
fn near(days: f64) -> bool {
    days.abs() <= MOST_DAYS
}
fn call<'a>(f: Func, args: Vec<Vector<'a>>, n: usize, ty: Ty) -> Vector<'a> {
    use Vector::*;
    let mut a = args.into_iter();
    let num2 = |a: &mut std::vec::IntoIter<Vector<'a>>, g: &dyn Fn(f64, f64) -> f64| match (
        a.next(),
        a.next(),
    ) {
        (Some(Num(mut x)), Some(Num(y))) => {
            x.iter_mut().zip(y).for_each(|(x, y)| *x = g(*x, y));
            Num(x)
        }
        _ => unreachable!("numbers"),
    };
    match f {
        Func::Add | Func::Mul => {
            let Some(Num(mut s)) = a.next() else {
                unreachable!("numbers")
            };
            for v in a {
                let Num(v) = v else { unreachable!("numbers") };
                for (s, v) in s.iter_mut().zip(v) {
                    if f == Func::Add {
                        *s += v
                    } else {
                        *s *= v
                    }
                }
            }
            Num(s)
        }
        Func::Sub => num2(&mut a, &|x, y| x - y),
        Func::Div => num2(&mut a, &|x, y| {
            if num_key(y) == 0.0 {
                f64::NAN
            } else {
                x / y
            }
        }),
        Func::Round => num2(&mut a, &|x, d| {
            if x.is_nan() {
                x
            } else {
                round(x, d as i32)
            }
        }),
        Func::Neg | Func::Abs => {
            let Some(Num(mut x)) = a.next() else {
                unreachable!("numbers")
            };
            x.iter_mut()
                .for_each(|x| *x = if f == Func::Neg { 0.0 - *x } else { x.abs() });
            Num(x)
        }
        Func::Trim | Func::Upper | Func::Lower => {
            let Some(Text(mut x)) = a.next() else {
                unreachable!("text")
            };
            for s in x.iter_mut() {
                if let Some(v) = s.take() {
                    *s = Some(match f {
                        Func::Trim => {
                            let l = v.len() - v.trim_start_matches(' ').len();
                            let r = v.trim_matches(' ').len();
                            part(v, l..l + r)
                        }
                        Func::Upper => Cow::Owned(v.to_uppercase()),
                        _ => Cow::Owned(v.to_lowercase()),
                    });
                }
            }
            Text(x)
        }
        Func::Concat => {
            let mut out = vec![String::new(); n];
            for v in a {
                let Text(v) = v else { unreachable!("text") };
                for (o, v) in out.iter_mut().zip(v) {
                    o.push_str(v.as_deref().unwrap_or(""));
                }
            }
            Text(out.into_iter().map(|s| Some(Cow::Owned(s))).collect())
        }
        Func::Left | Func::Right | Func::Mid => {
            let (Some(Text(x)), Some(Num(p)), c) = (a.next(), a.next(), a.next()) else {
                unreachable!("text and numbers")
            };
            let c = match c {
                Some(Num(c)) => c,
                _ => vec![0.0; n],
            };
            let size = |x: f64| if x > 0.0 { x.min(1e9) as usize } else { 0 };
            Text(
                x.into_iter()
                    .enumerate()
                    .map(|(i, s)| {
                        let s = s?;
                        Some(match f {
                            Func::Left => cut(s, 0, size(p[i])),
                            Func::Right => {
                                let l = s.chars().count();
                                let k = size(p[i]).min(l);
                                cut(s, l - k, k)
                            }
                            _ if p[i] >= 1.0 => cut(s, size(p[i]) - 1, size(c[i])),
                            _ => return None,
                        })
                    })
                    .collect(),
            )
        }
        Func::Before | Func::After => {
            let (Some(Text(x)), Some(Text(sep))) = (a.next(), a.next()) else {
                unreachable!("text")
            };
            Text(
                x.into_iter()
                    .zip(sep)
                    .map(|(s, sep)| {
                        let s = s?;
                        match find_sep(&s, sep.as_deref()?) {
                            Some((i, _)) if f == Func::Before => Some(part(s, 0..i)),
                            Some((_, j)) => {
                                let l = s.len();
                                Some(part(s, j..l))
                            }
                            None if f == Func::Before => Some(s),
                            None => None,
                        }
                    })
                    .collect(),
            )
        }
        Func::PadLeft => {
            let (Some(Text(x)), Some(Num(w)), Some(Text(c))) = (a.next(), a.next(), a.next())
            else {
                unreachable!("text")
            };
            Text(
                x.into_iter()
                    .enumerate()
                    .map(|(i, s)| {
                        let s = s?;
                        let t = rtrim(&s);
                        if t.is_empty() {
                            return None;
                        }
                        let (w, l) = (w[i] as usize, t.chars().count());
                        if l >= w {
                            let end = t.len();
                            return Some(part(s, 0..end));
                        }
                        Some(Cow::Owned(c[i].as_deref().unwrap_or("").repeat(w - l) + t))
                    })
                    .collect(),
            )
        }
        Func::Len => {
            let Some(Text(x)) = a.next() else {
                unreachable!("text")
            };
            Num(x
                .iter()
                .map(|s| s.as_deref().map_or(0, |s| rtrim(s).chars().count()) as f64)
                .collect())
        }
        Func::AddDays => match (a.next(), a.next()) {
            (Some(Day(mut d)), Some(Num(k))) => {
                for (d, k) in d.iter_mut().zip(k) {
                    *d = if *d == NO_DAY || !near(k) {
                        NO_DAY
                    } else {
                        *d + k as i32
                    };
                }
                Day(d)
            }
            (Some(Time(mut d)), Some(Num(k))) => {
                for (d, k) in d.iter_mut().zip(k) {
                    *d = if *d == NO_TIME || !near(k) {
                        NO_TIME
                    } else {
                        *d + day_time(k as i32)
                    };
                }
                Time(d)
            }
            _ => unreachable!("a date and a number"),
        },
        Func::DaysBetween => match (a.next(), a.next()) {
            (Some(Day(x)), Some(Day(y))) => Num(x
                .iter()
                .zip(&y)
                .map(|(&x, &y)| {
                    if x == NO_DAY || y == NO_DAY {
                        f64::NAN
                    } else {
                        (x - y) as f64
                    }
                })
                .collect()),
            _ => unreachable!("dates"),
        },
        Func::Year | Func::Month | Func::Day | Func::MonthName => {
            let Some(Day(d)) = a.next() else {
                unreachable!("a date")
            };
            if f == Func::MonthName {
                return Text(
                    d.into_iter()
                        .map(|d| no_day(d).map(|d| Cow::Borrowed(month_name(d.month()))))
                        .collect(),
                );
            }
            Num(d
                .into_iter()
                .map(|d| {
                    no_day(d).map_or(f64::NAN, |d| match f {
                        Func::Year => d.year() as f64,
                        Func::Month => d.month() as f64,
                        _ => d.day() as f64,
                    })
                })
                .collect())
        }
        Func::TimeText => {
            let (Some(Time(t)), Some(Text(form))) = (a.next(), a.next()) else {
                unreachable!("a moment and a form")
            };
            // The form is the same for every row.
            let form = form.first().and_then(|f| Clock::of(f.as_deref()?));
            Text(
                t.into_iter()
                    .map(|t| Some(Cow::Owned(form?.write(no_time(t)?))))
                    .collect(),
            )
        }
        Func::Coalesce => {
            let mut out = a.next().unwrap_or_else(|| Vector::blanks(ty, n));
            for v in a {
                for i in 0..n {
                    if out.blank_at(i) {
                        out.copy(i, &v, i);
                    }
                }
            }
            out.trimmed()
        }
        Func::NullIf | Func::ToText | Func::ToNumber | Func::DateOnly => {
            unreachable!("written as other nodes")
        }
    }
}
pub(crate) fn sorted_by_table_order(ctx: &Ctx, table: usize, rows: &mut [u32]) {
    sort_rows(&ctx.db.tables[table], &[], rows)
}
/// A column read as the type it is compared in.
pub(crate) fn read_as<'a>(c: &'a Column, rows: &[u32], mode: Ty) -> Vector<'a> {
    let v = Vector::read(c, rows);
    let own = Ty::of_kind(c.kind);
    if own == mode || own.is_number() && mode == Ty::Num {
        v
    } else {
        cast_vector(v, mode)
    }
}
