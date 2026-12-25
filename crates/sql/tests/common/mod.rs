//! Random small databases and random rules over the whole rule language. Everything is made when the
//! tests run, from a seed.
#![allow(dead_code)]
use chrono::{Days, NaiveDate};
use eval::semantics::{cast, fold, num_key, Ty};
use eval::{Ctx, Row};
use model::*;
use sql::{Dialect, Opts};

pub struct Rng(pub u64);
impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed.wrapping_mul(0x9E3779B97F4A7C15) ^ 0xD1B54A32D192ED03)
    }
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E3779B97F4A7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
        z ^ (z >> 31)
    }
    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    pub fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }
    pub fn pick<'t, T>(&mut self, v: &'t [T]) -> &'t T {
        &v[self.below(v.len())]
    }
    fn letter(&mut self, from: &str) -> char {
        let c: Vec<char> = from.chars().collect();
        *self.pick(&c)
    }
}

/// Few enough different ones that keys meet, in the spellings that ought to be the same.
fn random_code(r: &mut Rng) -> String {
    let n = r.below(6);
    let mut s = match r.below(6) {
        0 => format!("{:03}", n + 5),
        1 => format!("{}", n + 5),
        2 => format!("{}-{n}", (b'A' + n as u8) as char),
        _ => format!("{}{n}", (b'a' + n as u8) as char),
    };
    if r.one_in(3) {
        s = s.to_uppercase();
    }
    if r.one_in(5) {
        s += "  ";
    }
    if r.one_in(9) {
        s = " ".repeat(r.below(3));
    }
    s
}
/// Words, numbers, dates, and near misses of each, with the characters SQL trips over.
fn random_text(r: &mut Rng) -> String {
    let mut s = match r.below(8) {
        0 => random_code(r),
        1 => {
            let sign = *r.pick(&["", "-", "+", "--"]);
            let point = *r.pick(&["", ".", ",", ".."]);
            format!(
                "{sign}{}{point}{}",
                r.below(130),
                r.pick(&["", "5", "50", "125"])
            )
        }
        2 | 3 => {
            let (y, m, d) = (2024 + r.below(2), 1 + r.below(3), 1 + r.below(31));
            match r.below(6) {
                0 => format!("{y}{m:02}{d:02}"),
                1 => format!("{d:02}/{m:02}/{y}"),
                2 => format!("{d:02}.{m:02}.{y}"),
                3 => format!("{y}-{m:02}-{d:02} 10:00"),
                4 => format!("{d}/{m}/{y}"),
                _ => format!("{y}-{m:02}-{d:02}"),
            }
        }
        _ => {
            let n = 1 + r.below(7);
            (0..n)
                .map(|_| r.letter("aAbBxo01 -/%_'[]\\!?\"`."))
                .collect()
        }
    };
    match r.below(12) {
        0 => s += " ",
        1 => s.insert(0, ' '),
        _ => {}
    }
    s
}
fn day0() -> NaiveDate {
    NaiveDate::from_ymd_opt(2024, 1, 25).unwrap()
}
fn random_day(r: &mut Rng) -> NaiveDate {
    day0() + Days::new(r.below(16) as u64)
}
fn random_value(r: &mut Rng, c: &Column) -> Value {
    match c.kind {
        Kind::Bool => Value::Bool(r.one_in(2)),
        Kind::Int if c.name.contains("ymd") => {
            if r.one_in(8) {
                Value::Int(*r.pick(&[0, 20240231, 2024, 99999999]))
            } else {
                Value::Int(random_day(r).format("%Y%m%d").to_string().parse().unwrap())
            }
        }
        Kind::Int => Value::Int(r.below(14) as i64 - 1),
        Kind::Num => {
            let places = if c.declared.ends_with(",2)") {
                100.0
            } else {
                1000.0
            };
            let coarse = [1.0, 10.0, 100.0, 1000.0][r.below(4)];
            Value::Num(((r.below(60_000) as f64 - 8_000.0) / coarse).round() / places)
        }
        Kind::Text if c.name.contains("code") => Value::text(random_code(r)),
        Kind::Text => Value::text(random_text(r)),
        Kind::Date => Value::Date(random_day(r)),
        Kind::DateTime => Value::DateTime(
            random_day(r)
                .and_hms_opt(
                    *r.pick(&[0, 0, 0, 9, 11, 12, 12, 13, 23]),
                    *r.pick(&[0, 0, 30, 59]),
                    *r.pick(&[0, 0, 0, 7, 59]),
                )
                .unwrap(),
        ),
    }
}
/// `keys`: every table has a primary key, so that no tie is left open.
pub fn random_db(r: &mut Rng, keys: bool) -> Database {
    let kinds: &[(&str, Kind, &str)] = &[
        ("code", Kind::Text, "varchar(20)"),
        ("text", Kind::Text, "varchar(40)"),
        ("no", Kind::Int, "int"),
        ("ref no", Kind::Int, "bigint"),
        ("qty", Kind::Num, "decimal(18,3)"),
        ("rate", Kind::Num, "decimal(10,2)"),
        ("weight", Kind::Num, "float"),
        ("on day", Kind::Date, "date"),
        ("made", Kind::DateTime, "datetime"),
        ("ymd", Kind::Int, "int"),
        ("ok", Kind::Bool, "bit"),
        ("fix code", Kind::Text, "char(10)"),
        ("no]te", Kind::Text, "nvarchar(50)"),
        ("se\"lect", Kind::Text, "varchar(30)"),
    ];
    let names = ["orders", "order lines", "kinds", "co]de`s", "\"odd\""];
    let n = 3 + r.below(3);
    let tables = names[..n]
        .iter()
        .map(|name| {
            let rows = *r.pick(&[0, 3, 8, 15, 30]);
            let mut columns = vec![];
            if keys || !r.one_in(4) {
                let two = r.one_in(3);
                let mut order: Vec<usize> = (0..rows).collect();
                for i in (1..rows).rev() {
                    order.swap(i, r.below(i + 1));
                }
                let key = |name: &str, of: &dyn Fn(usize) -> usize| Column {
                    name: name.into(),
                    kind: Kind::Int,
                    declared: "int".into(),
                    primary_key: true,
                    cells: order.iter().map(|&i| Value::Int(of(i) as i64)).collect(),
                };
                if two {
                    columns.push(key("id", &|i| i / 3));
                    columns.push(key("part", &|i| i % 3));
                } else {
                    columns.push(key("id", &|i| i));
                }
            }
            for (name, kind, declared) in kinds {
                if r.one_in(5) && *name != "code" && *name != "made" {
                    continue;
                }
                let mut c = Column {
                    name: name.to_string(),
                    kind: *kind,
                    declared: declared.to_string(),
                    primary_key: false,
                    cells: vec![],
                };
                // Days kept with a time, and texts that are all days of one form.
                if c.kind == Kind::Date && r.one_in(2) {
                    c.declared = "datetime".into();
                }
                let form = match c.name.as_str() {
                    "text" | "se\"lect" if r.one_in(3) => 1 + r.below(3),
                    _ => 0,
                };
                let full = r.one_in(3);
                let tidy = r.one_in(3);
                c.cells = (0..rows)
                    .map(|_| {
                        let v = match form {
                            0 => random_value(r, &c),
                            1 => Value::text(random_day(r).to_string()),
                            2 => Value::text(random_day(r).format("%Y%m%d").to_string()),
                            _ => {
                                let end = ["", " 00:00:00", "T10:30:00", " 23:59:59"];
                                Value::text(format!("{}{}", random_day(r), r.pick(&end)))
                            }
                        };
                        match &v {
                            _ if !full && r.one_in(6) => Value::Null,
                            Value::Text(t) if tidy => {
                                let t = t.trim();
                                Value::text(if t.is_empty() { "tidy" } else { t })
                            }
                            _ => v,
                        }
                    })
                    .collect();
                columns.push(c);
            }
            Table {
                name: name.to_string(),
                columns,
                rows,
            }
        })
        .collect();
    Database {
        tables,
        declared_links: vec![],
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Want {
    Num,
    Text,
    Date,
}
struct Gen<'d> {
    r: Rng,
    db: &'d Database,
    dialect: Dialect,
    joins_made: usize,
    /// More rows matched by conditions alone.
    held: bool,
}
#[derive(Clone)]
struct Scope {
    aliases: Vec<(String, usize)>,
    keys: Vec<Expr>,
    /// Set in the frame of groups: the scope of the rows.
    lines: Option<Box<Scope>>,
    date: bool,
}
fn call(f: Func, args: Vec<Expr>) -> Expr {
    Expr::Call { f, args }
}
fn int(i: i64) -> Expr {
    Expr::Const(Value::Int(i))
}
impl Gen<'_> {
    fn column(&mut self, s: &Scope, want: Option<Want>) -> Option<Expr> {
        if s.aliases.is_empty() {
            return None;
        }
        let (alias, t) = self.r.pick(&s.aliases).clone();
        let cols: Vec<&Column> = self.db.tables[t]
            .columns
            .iter()
            .filter(|c| match want {
                None => true,
                Some(Want::Num) => matches!(c.kind, Kind::Int | Kind::Num | Kind::Bool),
                Some(Want::Text) => c.kind == Kind::Text,
                Some(Want::Date) => matches!(c.kind, Kind::Date | Kind::DateTime),
            })
            .collect();
        if cols.is_empty() {
            return None;
        }
        Some(Expr::Col {
            alias,
            column: self.r.pick(&cols).name.clone(),
        })
    }
    /// Something with a time of day; now and then a mere day, which rules are refused for.
    fn moment(&mut self, s: &Scope, d: usize) -> Expr {
        let made = |alias: &str| Expr::Col {
            alias: alias.into(),
            column: "made".into(),
        };
        let constant = |r: &mut Rng| {
            let h = *r.pick(&[0, 1, 11, 12, 13, 23]);
            let (m, sec) = (*r.pick(&[0, 5, 59]), *r.pick(&[0, 9, 59]));
            let t = random_day(r).and_hms_opt(h, m, sec).unwrap();
            Expr::Const(Value::DateTime(t))
        };
        if s.aliases.is_empty() {
            return constant(&mut self.r);
        }
        let x = made(&self.r.pick(&s.aliases).0);
        match self.r.below(12) {
            0 => constant(&mut self.r),
            1 => Expr::Const(Value::Null),
            2 => self.expr(s, Want::Date, d),
            3 | 4 => {
                let n = self.leaf(s, Want::Num);
                call(Func::AddDays, vec![x, n])
            }
            5 | 6 => {
                let other = constant(&mut self.r);
                call(Func::Coalesce, vec![x, other])
            }
            _ => x,
        }
    }
    fn constant(&mut self, want: Want) -> Value {
        if self.r.one_in(25) {
            return Value::Null;
        }
        match want {
            Want::Num => match self.r.below(3) {
                0 => Value::Int(self.r.below(14) as i64 - 1),
                1 => Value::Num((self.r.below(4000) as f64 - 500.0) / 100.0),
                _ => Value::Num(self.r.below(100) as f64),
            },
            Want::Text => Value::text(if self.r.one_in(2) {
                random_code(&mut self.r)
            } else {
                random_text(&mut self.r)
            }),
            Want::Date => {
                let d = random_day(&mut self.r);
                if self.r.one_in(4) {
                    Value::DateTime(d.and_hms_opt(9, 30, 0).unwrap())
                } else {
                    Value::Date(d)
                }
            }
        }
    }
    fn want(&mut self) -> Want {
        *self
            .r
            .pick(&[Want::Num, Want::Num, Want::Text, Want::Text, Want::Date])
    }
    fn leaf(&mut self, s: &Scope, w: Want) -> Expr {
        // Sometimes another type, so that every reading of one type as another is met.
        let col = if self.r.one_in(12) { None } else { Some(w) };
        if s.lines.is_some() && !s.keys.is_empty() && !self.r.one_in(4) {
            return self.r.pick(&s.keys).clone();
        }
        if s.date && w == Want::Date && self.r.one_in(6) {
            return Expr::ReportDate;
        }
        if !self.r.one_in(8) {
            if let Some(c) = self.column(s, col).or_else(|| self.column(s, None)) {
                return c;
            }
        }
        if s.lines.is_some() && self.r.one_in(2) {
            return self.fold(s, w, 1);
        }
        Expr::Const(self.constant(w))
    }
    fn expr(&mut self, s: &Scope, w: Want, depth: usize) -> Expr {
        if depth == 0 || self.r.one_in(3) {
            return self.leaf(s, w);
        }
        let d = depth - 1;
        match self.r.below(12) {
            0 | 1 => return self.fold(s, w, d),
            2 => {
                let n = 1 + self.r.below(2);
                let when = (0..n)
                    .map(|_| (self.pred(s, d), self.expr(s, w, d)))
                    .collect();
                return Expr::Case {
                    when,
                    otherwise: Box::new(self.expr(s, w, d)),
                };
            }
            3 => {
                let of_w = self.want();
                let n = 1 + self.r.below(4);
                let out = self.want();
                return Expr::Map {
                    of: Box::new(self.expr(s, of_w, d)),
                    pairs: (0..n)
                        .map(|_| (self.constant(of_w), self.constant(out)))
                        .collect(),
                    otherwise: match self.r.below(3) {
                        0 => Some(Box::new(self.expr(s, out, d))),
                        _ => None,
                    },
                };
            }
            4 => {
                let n = 2 + self.r.below(2);
                return call(Func::Coalesce, (0..n).map(|_| self.expr(s, w, d)).collect());
            }
            5 => return call(Func::NullIf, vec![self.expr(s, w, d), self.leaf(s, w)]),
            _ => {}
        }
        match w {
            Want::Num => match self.r.below(13) {
                0 | 1 => call(Func::Add, vec![self.expr(s, w, d), self.expr(s, w, d)]),
                2 | 3 => call(Func::Sub, vec![self.expr(s, w, d), self.expr(s, w, d)]),
                4 => call(Func::Mul, vec![self.expr(s, w, d), self.leaf(s, w)]),
                5 | 6 => call(Func::Div, vec![self.expr(s, w, d), self.expr(s, w, d)]),
                7 => call(Func::Neg, vec![self.expr(s, w, d)]),
                8 => call(Func::Abs, vec![self.expr(s, w, d)]),
                9 => {
                    let p = self.r.below(6) as i64 - 2;
                    call(Func::Round, vec![self.expr(s, w, d), int(p)])
                }
                10 => {
                    let f = *self.r.pick(&[Func::Year, Func::Month, Func::Day]);
                    call(f, vec![self.expr(s, Want::Date, d)])
                }
                11 => match self.r.below(3) {
                    0 => call(Func::Len, vec![self.expr(s, Want::Text, d)]),
                    _ => call(Func::ToNumber, vec![self.expr(s, Want::Text, d)]),
                },
                _ => call(
                    Func::DaysBetween,
                    vec![self.expr(s, Want::Date, d), self.expr(s, Want::Date, d)],
                ),
            },
            Want::Text => match self.r.below(14) {
                13 => {
                    let form = *self.r.pick(&TIME_FORMS);
                    let x = self.moment(s, d);
                    call(Func::TimeText, vec![x, Expr::Const(Value::text(form))])
                }
                0 => call(Func::Trim, vec![self.expr(s, w, d)]),
                1 => call(Func::Upper, vec![self.expr(s, w, d)]),
                2 => call(Func::Lower, vec![self.expr(s, w, d)]),
                3 | 4 => {
                    let n = 1 + self.r.below(3);
                    let mut a: Vec<Expr> = (0..n).map(|_| self.expr(s, w, d)).collect();
                    if self.r.one_in(2) {
                        a.insert(1, Expr::Const(Value::text(self.r.pick(&[" ", "-", "/ "]))));
                    }
                    call(Func::Concat, a)
                }
                5 | 6 => {
                    let f = *self.r.pick(&[Func::Left, Func::Right]);
                    let n = if self.r.one_in(5) {
                        call(
                            Func::Sub,
                            vec![call(Func::Len, vec![self.leaf(s, w)]), int(2)],
                        )
                    } else {
                        int(self.r.below(6) as i64)
                    };
                    call(f, vec![self.expr(s, w, d), n])
                }
                7 => {
                    let (a, b) = (self.r.below(5) as i64, self.r.below(5) as i64);
                    call(Func::Mid, vec![self.expr(s, w, d), int(a), int(b)])
                }
                8 | 9 => {
                    let f = *self.r.pick(&[Func::Before, Func::After]);
                    let sep = *self.r.pick(&["-", "/", " ", "--", "b", "'"]);
                    call(f, vec![self.expr(s, w, d), Expr::Const(Value::text(sep))])
                }
                10 => {
                    let n = self.r.below(8) as i64;
                    let c = *self.r.pick(&["0", "*", " "]);
                    call(
                        Func::PadLeft,
                        vec![self.expr(s, w, d), int(n), Expr::Const(Value::text(c))],
                    )
                }
                11 => {
                    let k = self.want();
                    call(Func::ToText, vec![self.expr(s, k, d)])
                }
                _ => call(Func::MonthName, vec![self.expr(s, Want::Date, d)]),
            },
            Want::Date => match self.r.below(4) {
                0 => call(Func::DateOnly, vec![self.expr(s, w, d)]),
                1 | 2 => {
                    let n = if self.r.one_in(4) {
                        self.leaf(s, Want::Num)
                    } else {
                        int(self.r.below(40) as i64 - 20)
                    };
                    call(Func::AddDays, vec![self.expr(s, w, d), n])
                }
                _ => self.leaf(s, w),
            },
        }
    }
    fn fold(&mut self, s: &Scope, w: Want, d: usize) -> Expr {
        let f = match w {
            Want::Num => *self.r.pick(&[
                AggFunc::Sum,
                AggFunc::Sum,
                AggFunc::Count,
                AggFunc::CountDistinct,
                AggFunc::Avg,
                AggFunc::Min,
                AggFunc::Max,
                AggFunc::First,
                AggFunc::Last,
            ]),
            Want::Text => *self.r.pick(&[
                AggFunc::JoinText,
                AggFunc::First,
                AggFunc::Last,
                AggFunc::Min,
                AggFunc::Max,
            ]),
            Want::Date => {
                *self
                    .r
                    .pick(&[AggFunc::Min, AggFunc::Max, AggFunc::First, AggFunc::Last])
            }
        };
        let of_w = match f {
            AggFunc::Count | AggFunc::CountDistinct => self.want(),
            _ => w,
        };
        let group = match &s.lines {
            Some(l) if !self.r.one_in(4) => Some((**l).clone()),
            _ => None,
        };
        let (scope, over, held) = match group {
            Some(l) => (l, None, Pred::True),
            None => {
                let (mut over, inner, held) = self.over(s);
                let ordered = matches!(f, AggFunc::First | AggFunc::Last)
                    || f == AggFunc::JoinText && self.dialect != Dialect::MySql57;
                if ordered && self.r.one_in(2) {
                    for _ in 0..1 + self.r.below(2) {
                        let k = self.want();
                        let by = self.expr(&inner, k, 1);
                        over.order_by.push((by, self.r.one_in(2)));
                    }
                }
                (inner, Some(Box::new(over)), held)
            }
        };
        let of = if f == AggFunc::Count && self.r.one_in(2) {
            int(1)
        } else {
            self.expr(&scope, of_w, d.min(1))
        };
        let filter = if self.r.one_in(3) {
            self.pred(&scope, 1)
        } else {
            Pred::True
        };
        let filter = match (held, filter) {
            (Pred::True, p) | (p, Pred::True) => p,
            (a, b) => Pred::All(vec![a, b]),
        };
        Expr::Agg {
            f,
            of: Box::new(of),
            filter,
            over,
        }
    }
    /// `column = expression` pairs that have a chance to match.
    fn on(&mut self, t: usize, s: &Scope) -> Vec<(String, Expr)> {
        let n = if self.r.one_in(4) { 2 } else { 1 };
        (0..n)
            .map(|_| {
                let table = &self.db.tables[t];
                let c = self.r.pick(&table.columns);
                let w = match c.kind {
                    Kind::Text => Want::Text,
                    Kind::Date | Kind::DateTime => Want::Date,
                    _ => Want::Num,
                };
                let w = if self.r.one_in(10) { self.want() } else { w };
                let e = if self.r.one_in(5) {
                    self.expr(s, w, 1)
                } else {
                    self.leaf(s, w)
                };
                (c.name.clone(), e)
            })
            .collect()
    }
    fn join(&mut self, s: &mut Scope) -> Join {
        let table = self.r.below(self.db.tables.len());
        self.joins_made += 1;
        let alias = format!("j{}", self.joins_made);
        // Now and then the last row before a day.
        let (on, held) = match self.r.below(8) {
            0 | 1 if self.held => (vec![], self.so_far(&alias, table, s, false)),
            2 => (self.on(table, s), self.so_far(&alias, table, s, false)),
            _ => (self.on(table, s), Pred::True),
        };
        let own = Scope {
            aliases: vec![(alias.clone(), table)],
            keys: vec![],
            lines: None,
            date: false,
        };
        s.aliases.push((alias.clone(), table));
        let filter = match self.r.below(6) {
            0 | 1 => self.pred(&own, 1),
            2 if self.r.one_in(2) => self.pred(&s.clone(), 1),
            _ => Pred::True,
        };
        let filter = match held {
            Pred::True => filter,
            held => held,
        };
        let cols = &self.db.tables[table].columns;
        Join {
            alias,
            table: self.db.tables[table].name.clone(),
            on,
            filter,
            pick: (0..self.r.below(3))
                .map(|_| (self.r.pick(cols).name.clone(), self.r.one_in(2)))
                .collect(),
            required: self.r.one_in(4),
        }
    }
    /// Rows matched by conditions alone: the same person, the same month, up to a day, since the last one.
    fn so_far(&mut self, alias: &str, t: usize, s: &Scope, deep: bool) -> Pred {
        let own = |c: &str| Expr::Col {
            alias: alias.into(),
            column: c.into(),
        };
        let cmp = |r: &mut Rng, left: Expr, op: Op, right: Expr| {
            let back = match op {
                Op::Lt => Op::Gt,
                Op::Le => Op::Ge,
                Op::Gt => Op::Lt,
                Op::Ge => Op::Le,
                op => op,
            };
            let (left, op, right) = if r.one_in(3) {
                (right, back, left)
            } else {
                (left, op, right)
            };
            Pred::Cmp {
                left: Box::new(left),
                op,
                right: Box::new(right),
            }
        };
        let mut all = vec![];
        for _ in 0..self.r.below(3) {
            let c = self.r.pick(&self.db.tables[t].columns).clone();
            // The column of the same name, when the row outside has it.
            let there = s.aliases.first().filter(|(_, t)| {
                let columns = &self.db.tables[*t].columns;
                columns.iter().any(|x| x.name == c.name)
            });
            let other = match there {
                Some((a, _)) if !self.r.one_in(4) => Expr::Col {
                    alias: a.clone(),
                    column: c.name.clone(),
                },
                _ => match c.kind {
                    Kind::Text => self.leaf(s, Want::Text),
                    Kind::Date | Kind::DateTime => self.leaf(s, Want::Date),
                    _ => self.leaf(s, Want::Num),
                },
            };
            all.push(cmp(&mut self.r, own(&c.name), Op::Eq, other));
        }
        let days = self.db.tables[t].columns.iter().any(|c| c.name == "on day");
        let day = if days && self.r.one_in(2) {
            own("on day")
        } else {
            own("made")
        };
        let until = self.leaf(s, Want::Date);
        for f in [Func::Year, Func::Month] {
            if self.r.one_in(3) {
                let (a, b) = (call(f, vec![day.clone()]), call(f, vec![until.clone()]));
                all.push(cmp(&mut self.r, a, Op::Eq, b));
            }
        }
        if !self.r.one_in(6) {
            let op = *self.r.pick(&[Op::Le, Op::Le, Op::Lt]);
            all.push(cmp(&mut self.r, day.clone(), op, until.clone()));
        }
        let op = *self.r.pick(&[Op::Gt, Op::Ge]);
        match self.r.below(8) {
            0 | 1 => {
                let n = int(-(self.r.below(9) as i64));
                let from = call(Func::AddDays, vec![until, n]);
                all.push(cmp(&mut self.r, day, op, from));
            }
            2 if deep && s.lines.is_none() => {
                let u = self.r.below(self.db.tables.len());
                let filter = self.so_far("child", u, s, false);
                let last = Expr::Agg {
                    f: AggFunc::Max,
                    of: Box::new(Expr::Col {
                        alias: "child".into(),
                        column: "made".into(),
                    }),
                    filter,
                    over: Some(Box::new(Over {
                        table: self.db.tables[u].name.clone(),
                        on: vec![],
                        joins: vec![],
                        order_by: vec![],
                    })),
                };
                all.push(cmp(&mut self.r, day, op, last));
            }
            3 => {
                let mut inner = s.clone();
                inner.lines = None;
                inner.aliases.push((alias.into(), t));
                all.push(self.pred(&inner, 0));
            }
            _ => {}
        }
        for i in (1..all.len()).rev() {
            all.swap(i, self.r.below(i + 1));
        }
        Pred::All(all)
    }
    fn over(&mut self, s: &Scope) -> (Over, Scope, Pred) {
        let table = self.r.below(self.db.tables.len());
        let (on, held) = match self.r.below(if self.held { 3 } else { 10 }) {
            0 | 1 => (vec![], self.so_far("child", table, s, true)),
            2 => (self.on(table, s), self.so_far("child", table, s, true)),
            _ => (self.on(table, s), Pred::True),
        };
        let mut own = Scope {
            aliases: vec![("child".into(), table)],
            keys: vec![],
            lines: None,
            date: s.date,
        };
        let joins = if self.r.one_in(4) {
            vec![self.join(&mut own)]
        } else {
            vec![]
        };
        // Now and then the row outside is used inside.
        if self.r.one_in(4) {
            let outer = s.aliases.iter().filter(|a| a.0 != "child").take(1);
            own.aliases.extend(outer.cloned());
        }
        (
            Over {
                table: self.db.tables[table].name.clone(),
                on,
                joins,
                order_by: vec![],
            },
            own,
            held,
        )
    }
    fn pred(&mut self, s: &Scope, depth: usize) -> Pred {
        let d = depth.saturating_sub(1);
        if depth > 0 && self.r.one_in(3) {
            return match self.r.below(4) {
                0 => Pred::All((0..2).map(|_| self.pred(s, d)).collect()),
                1 => Pred::Any((0..2).map(|_| self.pred(s, d)).collect()),
                2 => Pred::Not(Box::new(self.pred(s, d))),
                _ => {
                    let (o, inner, held) = self.over(s);
                    let filter = match held {
                        Pred::True => self.pred(&inner, 0),
                        held => held,
                    };
                    Pred::Exists(Box::new(o), Box::new(filter))
                }
            };
        }
        let w = self.want();
        let of = Box::new(self.expr(s, w, d));
        let p = match self.r.below(9) {
            0..=3 => {
                let op = *self
                    .r
                    .pick(&[Op::Eq, Op::Eq, Op::Ne, Op::Lt, Op::Le, Op::Gt, Op::Ge]);
                let w = if self.r.one_in(10) { self.want() } else { w };
                let right = if self.r.one_in(2) {
                    Expr::Const(self.constant(w))
                } else {
                    self.leaf(s, w)
                };
                Pred::Cmp {
                    left: of,
                    op,
                    right: Box::new(right),
                }
            }
            4 | 5 => {
                let n = 1 + self.r.below(4);
                Pred::In {
                    of,
                    values: (0..n).map(|_| self.constant(w)).collect(),
                }
            }
            6 => Pred::Blank(of),
            k => {
                let n = 1 + self.r.below(2);
                let part: String = (0..n)
                    .map(|_| self.r.letter("aAbBxo012 -/%_'[]\\!"))
                    .collect();
                if k == 7 {
                    Pred::StartsWith { of, prefix: part }
                } else {
                    Pred::Contains { of, part }
                }
            }
        };
        if self.r.one_in(6) {
            Pred::Not(Box::new(p))
        } else {
            p
        }
    }
    fn rule(&mut self) -> (RowRule, Vec<(String, Expr)>) {
        self.joins_made = 0;
        let table = self.r.below(self.db.tables.len());
        let mut s = Scope {
            aliases: vec![("row".into(), table)],
            keys: vec![],
            lines: None,
            date: false,
        };
        let joins: Vec<Join> = (0..self.r.below(3)).map(|_| self.join(&mut s)).collect();
        let row = |column: &str| Expr::Col {
            alias: "row".into(),
            column: column.into(),
        };
        let day = if self.r.one_in(if self.held { 2 } else { 8 }) {
            None
        } else {
            let date = match self.r.below(10) {
                0 => self.expr(&s, Want::Date, 1),
                1 => row("ymd"),
                2 => self.column(&s, Some(Want::Text)).unwrap(),
                3 => self.column(&s, Some(Want::Date)).unwrap_or(row("made")),
                _ => row("made"),
            };
            let window = match self.r.below(9) {
                0..=2 => Window::Same,
                3 => Window::Offset(self.r.below(5) as i32 - 3),
                4 | 5 => Window::PreviousWorkingDays,
                6 => Window::SameMonth,
                7 => Window::MonthToDate,
                _ => Window::UpTo,
            };
            Some(DayRule { date, window })
        };
        s.date = true;
        let filter = if self.r.one_in(2) {
            self.pred(&s, 2)
        } else {
            Pred::True
        };
        let grouped = self.r.one_in(3);
        let group_by: Vec<Expr> = if grouped {
            (0..1 + self.r.below(2))
                .map(|_| {
                    let w = self.want();
                    self.expr(&s, w, 1)
                })
                .collect()
        } else {
            vec![]
        };
        let g = if grouped {
            Scope {
                aliases: vec![],
                keys: group_by.clone(),
                lines: Some(Box::new(s)),
                date: true,
            }
        } else {
            s
        };
        let having = if grouped && self.r.one_in(3) || self.r.one_in(12) {
            self.pred(&g, 1)
        } else {
            Pred::True
        };
        // Headings with every quote there is, and one that comes twice.
        let fields = (0..1 + self.r.below(4))
            .map(|i| {
                let w = self.want();
                let h = ["a / b", "it's [c]", "d\"e", "f?`g", "a / b"][i];
                (h.to_string(), self.expr(&g, w, 2))
            })
            .collect();
        let order_by = (0..self.r.below(3))
            .map(|_| {
                let w = self.want();
                (self.expr(&g, w, 1), self.r.one_in(2))
            })
            .collect();
        (
            RowRule {
                table: self.db.tables[table].name.clone(),
                joins,
                filter,
                group_by,
                having,
                day,
                order_by,
            },
            fields,
        )
    }
}

pub struct Case {
    pub rule: RowRule,
    pub fields: Vec<(String, Expr)>,
    pub period: Period,
    pub opts: Opts,
    pub sql: String,
    pub want: Vec<Row>,
    pub types: Vec<Ty>,
}
/// A random rule the language allows, with what `eval` makes of it. Err: the rule makes no sense.
pub fn random_case(ctx: &Ctx, dialect: Dialect, seed: u64) -> Result<Case, String> {
    let mut g = Gen {
        r: Rng::new(seed),
        db: ctx.db,
        dialect,
        joins_made: 0,
        held: seed / 1000 % 2 == 1,
    };
    let (rule, fields) = g.rule();
    let r = &mut g.r;
    let from = random_day(r);
    let period = Period {
        from,
        to: from + Days::new(*r.pick(&[0, 0, 1, 6, 30]) as u64),
    };
    let mut opts = Opts {
        trust_data: !r.one_in(3),
        ..Opts::default()
    };
    if r.one_in(3) {
        opts.holidays = (0..1 + r.below(3)).map(|_| random_day(r)).collect();
    }
    if r.one_in(3) {
        opts.weekly_off = match r.below(3) {
            0 => vec![],
            1 => vec![chrono::Weekday::Sat, chrono::Weekday::Sun],
            _ => vec![chrono::Weekday::Fri],
        };
    }
    let exprs: Vec<Expr> = fields.iter().map(|f| f.1.clone()).collect();
    let types = eval::typed::compile(ctx.db, &rule, &exprs)?
        .1
        .iter()
        .map(|t| t.ty)
        .collect();
    let q = sql::select_with(ctx, &rule, &fields, dialect, &opts)?;
    let days = eval::Opts {
        weekly_off: opts.weekly_off.clone(),
        holidays: opts.holidays.clone(),
        dates: None,
    };
    let want = ctx.rows(&rule, &exprs, period, &days)?;
    // However many pairs are held at a time, the answer is the same to the letter.
    for pairs_at_once in [0, 7] {
        let mut other = Ctx::new(ctx.db);
        other.pairs_at_once = pairs_at_once;
        let got = other.rows(&rule, &exprs, period, &days)?;
        assert_eq!(
            format!("{want:?}"),
            format!("{got:?}"),
            "{pairs_at_once} pairs at once, seed {seed}: {rule:?} {exprs:?}"
        );
    }
    Ok(Case {
        rule,
        fields,
        period,
        opts,
        sql: q.sql,
        want,
        types,
    })
}
fn show(v: &Value, ty: Ty) -> String {
    let v = match (ty, v) {
        (Ty::DateTime, Value::Text(t)) => {
            chrono::NaiveDateTime::parse_from_str(&t.replace('T', " "), "%Y-%m-%d %H:%M:%S%.f")
                .map(Value::DateTime)
                .unwrap_or_else(|_| cast(v, ty))
        }
        // A day shown with its time is wrong.
        (Ty::Date, Value::Text(t)) if t.trim_end_matches(" 00:00:00").len() != 10 => v.clone(),
        (Ty::Date, Value::DateTime(t)) if t.time() != chrono::NaiveTime::MIN => v.clone(),
        (Ty::Int | Ty::Num | Ty::Bool, Value::Text(t)) => match &t[..] {
            "t" => Value::Int(1),
            "f" => Value::Int(0),
            t => t.trim().parse().map(Value::Num).unwrap_or(Value::Null),
        },
        (Ty::Int | Ty::Num | Ty::Bool, _) => v.clone(),
        _ => cast(v, if ty == Ty::Null { Ty::Text } else { ty }),
    };
    match &v {
        Value::Null => "-".into(),
        Value::Text(t) => format!("'{}'", fold(t)),
        Value::Date(d) => d.to_string(),
        Value::DateTime(t) => t.to_string(),
        v => format!("#{}", v.as_f64().unwrap() + 0.0),
    }
}
fn alike(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    match (a.strip_prefix('#'), b.strip_prefix('#')) {
        (Some(a), Some(b)) => {
            let (a, b): (f64, f64) = (a.parse().unwrap(), b.parse().unwrap());
            num_key(a) == num_key(b) || (a - b).abs() <= 1.01e-6 * 1f64.max(a.abs() / 1e4)
        }
        _ => false,
    }
}
/// None: the same. Some: where they differ. The first column of `got` is the report date.
pub fn difference(case: &Case, got: &[Vec<Value>], ordered: bool) -> Option<String> {
    let line = |date: String, v: &[Value]| -> Vec<String> {
        std::iter::once(date)
            .chain(v.iter().zip(&case.types).map(|(v, t)| show(v, *t)))
            .collect()
    };
    let mut want: Vec<Vec<String>> = case
        .want
        .iter()
        .map(|r| line(r.date.to_string(), &r.values))
        .collect();
    let mut have: Vec<Vec<String>> = got
        .iter()
        .map(|r| line(show(&r[0], Ty::Date), &r[1..]))
        .collect();
    if want.len() != have.len() {
        return Some(format!(
            "eval has {} rows, the database {}\n  eval {:?}\n  db   {:?}",
            want.len(),
            have.len(),
            want.iter().take(5).collect::<Vec<_>>(),
            have.iter().take(5).collect::<Vec<_>>()
        ));
    }
    if !ordered {
        // Numbers that differ in the last bits must still stand side by side.
        let key = |r: &Vec<String>| -> Vec<String> {
            r.iter()
                .map(|s| match s.strip_prefix('#') {
                    Some(x) => format!("{:.4}", x.parse::<f64>().unwrap() + 1e-7),
                    None => s.clone(),
                })
                .collect()
        };
        want.sort_by_cached_key(key);
        have.sort_by_cached_key(key);
    }
    want.iter().zip(&have).enumerate().find_map(|(i, (w, h))| {
        (!w.iter().zip(h).all(|(a, b)| alike(a, b)))
            .then(|| format!("row {i}\n  eval {w:?}\n  db   {h:?}"))
    })
}
pub fn describe(case: &Case, seed: (u64, u64), why: &str) -> String {
    format!(
        "seed {seed:?}, period {} to {}, off {:?} {:?}\n{why}\nrule {:?}\nfields {:?}\n{}\n",
        case.period.from,
        case.period.to,
        case.opts.weekly_off,
        case.opts.holidays,
        case.rule,
        case.fields,
        case.sql
    )
}
/// CREATE TABLE and INSERTs.
pub fn script(db: &Database, d: Dialect) -> Vec<String> {
    let (day, time) = if d == Dialect::SqlServer {
        ("%Y%m%d", "%Y%m%d %H:%M:%S")
    } else {
        ("%Y-%m-%d", "%Y-%m-%d %H:%M:%S")
    };
    let mut out = vec![];
    for t in &db.tables {
        let cols: Vec<String> = t
            .columns
            .iter()
            .map(|c| {
                let ty = match (d, &c.declared[..]) {
                    (Dialect::Postgres, "datetime") => "timestamp",
                    (Dialect::Postgres, "bit") => "boolean",
                    (Dialect::Postgres, "float") => "double precision",
                    (Dialect::Postgres, "nvarchar(50)") => "text",
                    (Dialect::MySql8 | Dialect::MySql57, "bit") => "tinyint(1)",
                    (Dialect::MySql8 | Dialect::MySql57, "float") => "double",
                    // NVARCHAR is another character set there, which texts cannot be compared across.
                    (Dialect::MySql8 | Dialect::MySql57, "nvarchar(50)") => "varchar(50)",
                    (_, t) => t,
                };
                format!("{} {ty}", d.name(&c.name))
            })
            .collect();
        let pk: Vec<String> = t
            .columns
            .iter()
            .filter(|c| c.primary_key)
            .map(|c| d.name(&c.name))
            .collect();
        let pk = if pk.is_empty() {
            String::new()
        } else {
            format!(", PRIMARY KEY ({})", pk.join(", "))
        };
        out.push(format!(
            "CREATE TABLE {} ({}{pk})",
            d.table(&t.name),
            cols.join(", ")
        ));
        for i in 0..t.rows {
            let v: Vec<String> = t
                .columns
                .iter()
                .map(|c| match &c.cells[i] {
                    Value::Null => "NULL".into(),
                    Value::Bool(b) if d == Dialect::Postgres => b.to_string(),
                    Value::Bool(b) => (*b as u8).to_string(),
                    Value::Int(i) => i.to_string(),
                    Value::Num(x) => x.to_string(),
                    Value::Text(s) => d.text(s),
                    // Read as a day, stored with a time: SQLite takes any text, in any column.
                    Value::Date(x) if d == Dialect::Sqlite || c.declared == "datetime" => {
                        let ends = ["", " 00:00:00", "T10:30:00", " 23:59:59.500"];
                        let end = match (i + t.columns.len()) % 4 {
                            k if d == Dialect::Sqlite => ends[k],
                            k => ["", " 00:00:00", " 10:30:00", " 23:59:59"][k],
                        };
                        format!("'{}{end}'", x.format(day))
                    }
                    Value::Date(x) => format!("'{}'", x.format(day)),
                    Value::DateTime(x) if d == Dialect::Sqlite => {
                        let midnight = x.time() == chrono::NaiveTime::MIN;
                        match i % 3 {
                            0 if midnight => format!("'{}'", x.format(day)),
                            1 => format!("'{}'", x.format("%Y-%m-%dT%H:%M:%S")),
                            _ => format!("'{}'", x.format(time)),
                        }
                    }
                    Value::DateTime(x) => format!("'{}'", x.format(time)),
                })
                .collect();
            out.push(format!(
                "INSERT INTO {} VALUES ({})",
                d.table(&t.name),
                v.join(", ")
            ));
        }
    }
    out
}
/// Is the order of rows fixed by the rule?
pub fn ordered(db: &Database, rule: &RowRule) -> bool {
    let t = eval::typed::table_index(db, &rule.table).unwrap();
    !rule.group_by.is_empty() || db.tables[t].columns.iter().any(|c| c.primary_key)
}
/// What servers say about a statement beyond their limits.
const TOO_LARGE: [&str; 2] = ["too many CTEs", "Packet is larger"];
/// Runs many cases. `load` puts a database in place, `ask` runs one statement on it.
pub fn compare<C>(
    dialect: Dialect,
    keys: bool,
    mut load: impl FnMut(&Database) -> C,
    mut ask: impl FnMut(&mut C, &Case) -> Result<Vec<Vec<Value>>, String>,
) {
    let env = |name: &str, or: u64| -> u64 {
        std::env::var(name)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(or)
    };
    let (cases, most) = (env("RE_CASES", 4000), env("RE_SHOW", 3) as usize);
    let mut seed = env("RE_SEED", 1);
    let (mut run, mut skipped, mut rows, mut full, mut large) = (0, 0, 0, 0, 0);
    let mut wrong = 0;
    while run < cases && wrong < most {
        seed += 1;
        let db = random_db(&mut Rng::new(seed), keys);
        let ctx = Ctx::new(&db);
        let mut con = load(&db);
        if seed % 25 == 0 {
            println!("seed {seed}: {run} cases, {wrong} differ");
        }
        for k in 0..40 {
            let case_seed = seed * 1000 + k;
            let Ok(case) = random_case(&ctx, dialect, case_seed) else {
                skipped += 1;
                continue;
            };
            run += 1;
            rows += case.want.len();
            full += !case.want.is_empty() as usize;
            let why = match ask(&mut con, &case) {
                // A limit of the server on the size of a statement: nothing wrong is shown.
                Err(e) if TOO_LARGE.iter().any(|t| e.contains(t)) => {
                    large += 1;
                    None
                }
                Err(e) => Some(format!("the database says: {e}")),
                Ok(g) => difference(&case, &g, ordered(&db, &case.rule)),
            };
            if let Some(w) = why {
                println!("{}\n", describe(&case, (seed, case_seed), &w));
                wrong += 1;
            }
        }
    }
    println!(
        "{dialect:?}: {run} cases ({full} with rows, {rows} rows), {wrong} differ; {skipped} rules made no sense, {large} too large for the server"
    );
    assert_eq!(wrong, 0, "cases that differ");
}
