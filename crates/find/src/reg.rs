//! A region made ready for comparison: clean values, kinds, what is settled without the database.
use crate::cell::*;
use chrono::{Datelike, NaiveDate};
use model::{Region, Source, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Is {
    Number,
    Text,
    Date,
}
pub struct Fld {
    pub heading: String,
    pub is: Is,
    pub y: Vec<Value>,
    pub keys: Vec<Key>,
    pub dec: u8,
    pub filled: usize,
    pub distinct: usize,
    pub derived: bool,
    /// Not a column of the workbook but a piece of one, to find rows by.
    pub helper: bool,
    /// The column it is a piece of.
    pub of: Option<usize>,
    /// Bits a value of this column carries.
    pub bits: Vec<f32>,
    /// Settled without looking at the database.
    pub known: Option<Source>,
}
pub struct Reg<'a> {
    pub raw: &'a Region,
    /// Index into `raw.rows` of each record kept.
    pub rec: Vec<usize>,
    pub f: Vec<Fld>,
    /// The field that says which report date a record belongs to.
    pub day: Option<usize>,
    pub d: Vec<Option<NaiveDate>>,
    /// Records of the dates kept aside.
    pub held: Vec<bool>,
}

impl Fld {
    /// The different values, without those written so seldom that they are likely slips.
    pub fn usual(&self) -> Vec<(Key, usize)> {
        let mut n: std::collections::BTreeMap<Key, (usize, usize)> = Default::default();
        for (i, k) in self.keys.iter().enumerate().filter(|k| *k.1 != BLANK) {
            n.entry(*k).or_insert((0, i)).0 += 1;
        }
        let least = self.filled / n.len().max(1) / 8;
        n.into_iter()
            .filter(|x| x.1 .0 > least)
            .map(|x| (x.0, x.1 .1))
            .collect()
    }
    /// 1 for numbers that differ from line to line and grow down the sheet.
    pub fn climbs(&self) -> f32 {
        let x: Vec<f64> = self.y.iter().filter_map(number).collect();
        if x.len() < 8 || self.distinct * 10 < x.len() * 3 {
            return 0.0;
        }
        let up = x.windows(2).filter(|w| w[0] <= w[1]).count() as f32 / (x.len() - 1) as f32;
        ((up - 0.7) * 5.0).clamp(0.0, 1.0)
    }
}
impl<'a> Reg<'a> {
    pub fn n(&self) -> usize {
        self.rec.len()
    }
    pub fn at(&self, f: usize, r: usize) -> &str {
        self.raw.rows[self.rec[r]]
            .cells
            .get(f)
            .map_or("", |c| &c.at)
    }
    pub fn sheet(&self, r: usize) -> &str {
        self.raw.rows[self.rec[r]]
            .cells
            .iter()
            .find(|c| !c.at.is_empty())
            .map_or("", |c| c.at.rsplit_once('!').map_or("", |x| x.0))
    }
    pub fn new(raw: &'a Region) -> Reg<'a> {
        let own = |i: usize| !raw.fields[i].derived;
        let rec: Vec<usize> = (0..raw.rows.len())
            .filter(|r| {
                raw.rows[*r]
                    .cells
                    .iter()
                    .enumerate()
                    .any(|(i, c)| own(i) && !clean(&c.value).is_blank())
            })
            .collect();
        let mut f: Vec<Fld> = vec![];
        for (i, fl) in raw.fields.iter().enumerate() {
            let y: Vec<Value> = rec
                .iter()
                .map(|r| {
                    raw.rows[*r]
                        .cells
                        .get(i)
                        .map_or(Value::Null, |c| clean(&c.value))
                })
                .collect();
            f.push(Fld::new(fl.heading.clone(), y, fl.derived));
            let n = f[i].filled;
            let with = rec
                .iter()
                .filter(|r| raw.rows[**r].cells.get(i).is_some_and(|c| c.formula))
                .count();
            if !fl.derived {
                if let Some((t, _)) = fl.formula.as_ref().filter(|x| x.1 >= 0.5 || with * 2 > n) {
                    f[i].known = Some(Source::Formula(t.clone()));
                } else if n == 0 {
                    f[i].known = Some(Source::Blank);
                }
            }
        }
        let mut s = Reg {
            raw,
            d: vec![None; rec.len()],
            held: vec![false; rec.len()],
            rec,
            f,
            day: None,
        };
        s.day = s.days().first().copied();
        s.set_day(s.day);
        s
    }
    /// Fields that could be the report date, likeliest first.
    pub fn days(&self) -> Vec<usize> {
        let mut c: Vec<(f64, usize)> = (0..self.f.len())
            .filter(|i| self.f[*i].is == Is::Date && self.f[*i].filled * 10 >= self.n() * 8)
            .map(|i| {
                let d: Vec<NaiveDate> = self.f[i].y.iter().filter_map(|v| v.as_date()).collect();
                let up = d.windows(2).filter(|w| w[0] <= w[1]).count() as f64
                    / (d.len() as f64 - 1.0).max(1.0);
                let first_of_month = d.iter().all(|x| x.day() == 1) && self.f[i].derived;
                (
                    up + if self.f[i].derived && !first_of_month {
                        1.0
                    } else {
                        0.0
                    } - i as f64 * 0.004,
                    i,
                )
            })
            .collect();
        c.sort_by(|a, b| b.0.total_cmp(&a.0));
        c.into_iter().map(|x| x.1).collect()
    }
    pub fn set_day(&mut self, f: Option<usize>) {
        self.day = f;
        self.d = match f {
            Some(f) => self.f[f].y.iter().map(|v| v.as_date()).collect(),
            None => vec![None; self.n()],
        };
        let mut days: Vec<NaiveDate> = self.d.iter().flatten().copied().collect();
        days.sort();
        days.dedup();
        self.held = vec![false; self.n()];
        if days.len() >= 4 {
            let cut = days[days.len() - (days.len() / 4).max(1)];
            self.held = self.d.iter().map(|d| d.is_some_and(|d| d >= cut)).collect();
        } else {
            // no dates to go by: every fourth record
            (0..self.n()).for_each(|i| self.held[i] = i % 4 == 3);
        }
    }
    pub fn name(&self) -> &str {
        &self.raw.id
    }
}

impl Fld {
    pub fn new(heading: String, mut y: Vec<Value>, derived: bool) -> Fld {
        let mut filled = y.iter().filter(|v| !v.is_blank()).count();
        let texts = y
            .iter()
            .filter(|v| matches!(v, Value::Text(_)) && !v.is_blank())
            .count();
        let mut dates = y.iter().filter(|v| v.as_date().is_some()).count();
        // dates typed as text
        if texts > 0 && dates + texts > filled / 2 {
            let read = |mf: bool| {
                y.iter()
                    .filter(|v| matches!(v, Value::Text(t) if text_date(t, mf).is_some()))
                    .count()
            };
            let (a, b) = (read(false), read(true));
            if (a.max(b) + dates) * 10 >= filled * 8 {
                for v in &mut y {
                    if let Value::Text(t) = v {
                        if let Some(d) = text_date(t, b > a) {
                            *v = Value::Date(d);
                        }
                    }
                }
                dates = y.iter().filter(|v| v.as_date().is_some()).count();
            }
        }
        let numbers = y
            .iter()
            .filter(|v| v.as_date().is_none() && number(v).is_some())
            .count();
        let is = if dates * 2 > filled {
            Is::Date
        } else if numbers * 10 >= filled * 8 && filled > 0 {
            Is::Number
        } else {
            Is::Text
        };
        // the few words in a column of numbers, or numbers among dates, are left as they are: they match nothing
        let mut dec = 0;
        if is == Is::Number {
            let mut c = [0usize; 7];
            y.iter()
                .filter_map(number)
                .for_each(|x| c[decimals(x) as usize] += 1);
            let all: usize = c.iter().sum();
            let mut s = 0;
            for (d, k) in c.iter().enumerate() {
                s += k;
                if s * 100 >= all * 97 {
                    dec = d as u8;
                    break;
                }
            }
        }
        let keys: Vec<Key> = y.iter().map(key).collect();
        let mut count: Map<Key, u32> = Map::default();
        keys.iter()
            .filter(|k| **k != BLANK)
            .for_each(|k| *count.entry(*k).or_default() += 1);
        filled = filled.max(1);
        let bits = keys
            .iter()
            .map(|k| {
                if *k == BLANK {
                    0.3
                } else {
                    (filled as f32 / count[k] as f32).log2().clamp(0.05, 14.0)
                }
            })
            .collect();
        let distinct = count.len();
        Fld {
            heading,
            is,
            filled: y.iter().filter(|v| !v.is_blank()).count(),
            y,
            keys,
            dec,
            distinct,
            derived,
            helper: false,
            of: None,
            bits,
            known: None,
        }
    }
}
