//! Writes the typed tree of `eval::typed` as SQL. The one aim: the same answer as `eval`.
use crate::dialect::Dialect::{self, *};
use crate::dialect::LONG;
use crate::{Opts, Query};
use chrono::{NaiveDate, Weekday};
use eval::semantics::{blank, fold, num_key, parse_date, Clock, Ty};
use eval::typed::{Node, TExpr, TJoin, TOver, TPred, TRule};
use eval::Ctx;
use model::{AggFunc, Func, Kind, Op, Value, Window};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};

pub type Res<T> = Result<T, String>;

/// A piece of SQL and how tightly it holds together: 9 atom, 7 times, 6 plus, 4 compare, 2 and, 1 or.
#[derive(Clone, Debug, PartialEq)]
pub struct S {
    pub s: String,
    pub p: u8,
}
impl S {
    pub fn new(p: u8, s: impl Into<String>) -> S {
        S { s: s.into(), p }
    }
    pub fn atom(s: impl Into<String>) -> S {
        S::new(9, s)
    }
    /// In brackets unless it holds at least this tightly.
    pub fn wrap(&self, p: u8) -> String {
        if self.p >= p {
            self.s.clone()
        } else {
            format!("({})", self.s)
        }
    }
}
/// What the database makes of a number.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Num {
    Int,
    /// Exact: digits, and digits after the point.
    Dec(u32, u32),
    /// Binary. `clean`: as stored, each value the nearest to six decimals.
    Float {
        clean: bool,
    },
}
const FLOAT: Num = Num::Float { clean: false };

#[derive(Clone, Copy)]
struct Facts {
    /// Everything of the column was read, so what was not seen is not there.
    tail: bool,
    empties: bool,
    clean: bool,
    forms: [bool; 3],
    /// Texts: some of them are more than a day in one of the forms.
    loose: bool,
}
enum Slot {
    /// A table in the FROM: alias, and whether it may be missing.
    Table(String, bool),
    /// No way to join one row: every column is its own small query. Holds the text after `SELECT x.col`.
    Inline { alias: String, tail: String },
}
struct Fr<'f> {
    slots: Vec<(usize, Slot)>,
    /// The report date, in the outermost frame.
    date: Option<S>,
    parent: Option<&'f Fr<'f>>,
    groups: Option<GroupSql>,
}
#[derive(Default)]
struct GroupSql {
    /// Column, kind of number, may be blank.
    keys: Vec<(S, Num)>,
    folds: Vec<(TExpr, S, Num)>,
}

pub struct Writer<'c, 'a> {
    pub ctx: &'c Ctx<'a>,
    pub d: Dialect,
    pub opts: &'c Opts,
    facts: RefCell<HashMap<(usize, usize), Facts>>,
    used: RefCell<HashSet<String>>,
    pub notes: RefCell<BTreeSet<String>>,
}

fn indent(s: &str, by: &str) -> String {
    s.replace('\n', &format!("\n{by}"))
}
fn short(table: &str) -> &str {
    table.rsplit('.').next().unwrap_or(table)
}
fn declared_num(declared: &str, d: Dialect) -> Num {
    let l = declared.to_ascii_lowercase();
    let args: Vec<u32> = l
        .split_once('(')
        .map(|(_, r)| {
            r.trim_end_matches(|c| c != ')')
                .trim_end_matches(')')
                .split(',')
                .filter_map(|x| x.trim().parse().ok())
                .collect()
        })
        .unwrap_or_default();
    if d == Sqlite {
        return FLOAT;
    }
    if l.starts_with("smallmoney") {
        return Num::Dec(10, 4);
    }
    if l.starts_with("money") && d == SqlServer {
        return Num::Dec(19, 4);
    }
    if l.starts_with("dec") || l.starts_with("num") {
        return match (args.as_slice(), d) {
            ([p, s, ..], _) => Num::Dec(*p, *s),
            ([p], _) => Num::Dec(*p, 0),
            // Without a size PostgreSQL keeps whatever was written.
            (_, Postgres) => Num::Dec(1000, 99),
            (_, SqlServer) => Num::Dec(18, 0),
            _ => Num::Dec(10, 0),
        };
    }
    FLOAT
}

impl<'c, 'a> Writer<'c, 'a> {
    pub fn new(ctx: &'c Ctx<'a>, d: Dialect, opts: &'c Opts) -> Self {
        Writer {
            ctx,
            d,
            opts,
            facts: RefCell::default(),
            used: RefCell::default(),
            notes: RefCell::default(),
        }
    }
    fn note(&self, s: String) {
        self.notes.borrow_mut().insert(s);
    }
    /// A name nobody has used yet in this statement.
    fn unique(&self, want: &str) -> String {
        unique_in(&mut self.used.borrow_mut(), want)
    }
    fn complete(&self, t: usize) -> bool {
        let table = &self.ctx.db.tables[t];
        self.opts.trust_data
            && table.rows > 0
            && table.columns.iter().all(|c| c.cells.len() == table.rows)
    }
    fn facts(&self, t: usize, c: usize) -> Facts {
        if let Some(f) = self.facts.borrow().get(&(t, c)) {
            return *f;
        }
        let col = &self.ctx.db.tables[t].columns[c];
        let mut f = Facts {
            tail: true,
            empties: true,
            clean: false,
            forms: [true; 3],
            loose: true,
        };
        if self.complete(t) {
            f = Facts {
                tail: false,
                empties: false,
                clean: true,
                forms: [false; 3],
                loose: false,
            };
            for v in &col.cells {
                match v {
                    Value::Text(s) => {
                        f.tail |= s.ends_with(' ');
                        f.empties |= blank(v);
                        f.loose |= !blank(v) && parse_date(s).is_none() || s.starts_with(' ');
                        if parse_date(s).is_some() {
                            let s = s.trim_matches(' ').as_bytes();
                            let k = if s.len() == 8 {
                                1
                            } else if s[4] == b'-' && s.len() >= 10 && s[2] != b'-' {
                                0
                            } else {
                                2
                            };
                            f.forms[k] = true;
                        }
                    }
                    Value::Num(x) => f.clean &= num_key(*x) / 1e6 == *x && x.abs() < 1e9,
                    _ => {}
                }
            }
            let l = col.declared.to_ascii_lowercase();
            // Fixed width: the database fills up with spaces even where they were cut when read.
            f.tail |= l.starts_with("char") && !l.contains("var") || l.starts_with("nchar");
            f.tail |= l.starts_with("character(") || l.starts_with("bpchar");
        }
        self.facts.borrow_mut().insert((t, c), f);
        f
    }

    // ---- what is known about an expression before it is written ----
    fn nullable(&self, e: &TExpr, fr: &Fr) -> bool {
        match &e.node {
            Node::Const(v) => blank(v),
            Node::ReportDate => false,
            Node::Col { slot, col } => {
                let (t, s) = &fr.slots[*slot];
                !self.ctx.db.tables[*t].columns[*col].primary_key
                    || !matches!(s, Slot::Table(_, false))
            }
            Node::Outer(x) => self.nullable(x, fr.parent.expect("a frame around")),
            Node::Call { f, args } => match f {
                Func::Len | Func::Concat => false,
                Func::Div => true,
                Func::Coalesce => args.iter().all(|a| self.nullable(a, fr)),
                Func::Before | Func::Left | Func::Upper | Func::Lower | Func::Trim => {
                    self.nullable(&args[0], fr) || self.empties(&args[0], fr)
                }
                Func::Add | Func::Sub | Func::Mul | Func::Neg | Func::Abs | Func::Round => {
                    args.iter().any(|a| self.nullable(a, fr))
                }
                _ => true,
            },
            Node::Fold { f, .. } | Node::Child { f, .. } => {
                !matches!(f, AggFunc::Count | AggFunc::CountDistinct)
            }
            _ => true,
        }
    }
    /// Text only: may be '' or spaces without being NULL.
    fn empties(&self, e: &TExpr, fr: &Fr) -> bool {
        match &e.node {
            Node::Const(v) => blank(v) && *v != Value::Null,
            Node::Col { slot, col } => self.facts(fr.slots[*slot].0, *col).empties,
            Node::Outer(x) => self.empties(x, fr.parent.expect("a frame around")),
            Node::Cast(_) | Node::Key(_) => false,
            Node::Call { f, args } => match f {
                Func::PadLeft | Func::Coalesce | Func::MonthName | Func::TimeText => false,
                // A column is written with its empty texts taken out.
                Func::Upper | Func::Lower => {
                    !matches!(args[0].node, Node::Col { .. }) && self.empties(&args[0], fr)
                }
                _ => !args.is_empty(),
            },
            Node::Case { when, otherwise } => {
                when.iter().any(|(_, x)| self.empties(x, fr)) || self.empties(otherwise, fr)
            }
            Node::Map {
                pairs, otherwise, ..
            } => {
                pairs.iter().any(|(_, v)| blank(v) && *v != Value::Null)
                    || self.empties(otherwise, fr)
            }
            Node::Fold { .. } | Node::Child { .. } => false,
            Node::ReportDate => false,
        }
    }
    /// Text only: may end with spaces.
    fn tail(&self, e: &TExpr, fr: &Fr) -> bool {
        match &e.node {
            Node::Const(Value::Text(t)) => t.ends_with(' '),
            Node::Const(_) => false,
            Node::Col { slot, col } => self.facts(fr.slots[*slot].0, *col).tail,
            Node::Outer(x) => self.tail(x, fr.parent.expect("a frame around")),
            Node::Call { f, args } => match f {
                Func::Trim | Func::PadLeft | Func::Coalesce | Func::MonthName | Func::TimeText => {
                    false
                }
                Func::Concat => true,
                Func::Upper | Func::Lower | Func::Right | Func::After => match &args[0].node {
                    Node::Col { .. } => false,
                    _ => self.tail(&args[0], fr),
                },
                _ => true,
            },
            Node::Case { when, otherwise } => {
                when.iter().any(|(_, x)| self.tail(x, fr)) || self.tail(otherwise, fr)
            }
            Node::Map {
                pairs, otherwise, ..
            } => {
                pairs
                    .iter()
                    .any(|(_, v)| matches!(v, Value::Text(t) if t.ends_with(' ')))
                    || self.tail(otherwise, fr)
            }
            _ => false,
        }
    }
    fn has_query(&self, e: &TExpr, fr: &Fr) -> bool {
        let mut found = false;
        walk(e, &mut |n| match n {
            Node::Child { .. } => found = true,
            Node::Col { slot, .. } => {
                found |= matches!(fr.slots.get(*slot), Some((_, Slot::Inline { .. })))
            }
            _ => {}
        });
        found
    }

    // ---- columns ----
    fn raw(&self, slot: usize, col: usize, fr: &Fr) -> S {
        let (t, s) = &fr.slots[slot];
        let c = self.d.name(&self.ctx.db.tables[*t].columns[col].name);
        match s {
            Slot::Table(a, _) => S::atom(format!("{a}.{c}")),
            Slot::Inline { alias, tail } => S::atom(format!("(SELECT {alias}.{c}{tail})")),
        }
    }
    /// A column of days that may hold more than the day: SQLite keeps `2026-06-01`,
    /// `2026-06-01 00:00:00` and `2026-06-01T10:30` as they came, whatever the column is declared.
    fn timed(&self, t: usize, c: usize) -> bool {
        let col = &self.ctx.db.tables[t].columns[c];
        match col.kind {
            Kind::DateTime => true,
            Kind::Date => self.d == Sqlite || !col.declared.eq_ignore_ascii_case("date"),
            _ => false,
        }
    }
    /// The moment to take the day of: a column as it is stored, which an index can serve.
    fn moment(&self, e: &TExpr, fr: &Fr) -> Res<S> {
        match &e.node {
            Node::Col { slot, col } if e.ty.is_date() => Ok(self.raw(*slot, *col, fr)),
            Node::Cast(x) if e.ty == Ty::Date && x.ty == Ty::DateTime => self.moment(x, fr),
            _ => self.val(e, fr),
        }
    }
    /// The value as people should see it; texts may still end with spaces only when `tail` says so.
    fn val(&self, e: &TExpr, fr: &Fr) -> Res<S> {
        if e.ty == Ty::Bool {
            return match &e.node {
                Node::Col { slot, col } => Ok(self.raw(*slot, *col, fr)),
                // PostgreSQL has truth values of its own; elsewhere they are 0 and 1.
                Node::Fold { .. } | Node::Child { .. } if self.d == Postgres => {
                    Ok(S::new(4, format!("{} <> 0", self.num(e, fr)?.0.wrap(6))))
                }
                _ if self.d == Postgres => self.other(e, fr),
                _ => Ok(self.num(e, fr)?.0),
            };
        }
        if e.ty.is_number() {
            return Ok(self.num(e, fr)?.0);
        }
        self.other(e, fr)
    }
    /// Everything but the numbers.
    fn other(&self, e: &TExpr, fr: &Fr) -> Res<S> {
        Ok(match &e.node {
            Node::Col { slot, col } => {
                let raw = self.raw(*slot, *col, fr);
                match e.ty {
                    Ty::Date if self.timed(fr.slots[*slot].0, *col) => return Ok(self.d.day(&raw)),
                    Ty::DateTime if self.d == Sqlite => return Ok(self.d.midnight(&raw)),
                    Ty::Text => {}
                    _ => return Ok(raw),
                }
                let f = self.facts(fr.slots[*slot].0, *col);
                let t = if f.tail {
                    S::atom(format!("RTRIM({})", raw.s))
                } else {
                    raw
                };
                if f.empties {
                    S::atom(format!("NULLIF({}, '')", t.s))
                } else {
                    t
                }
            }
            Node::Const(v) => self.literal(v, e.ty)?,
            Node::ReportDate => fr.date.clone().ok_or("no report date here")?,
            Node::Outer(x) => self.val(x, fr.parent.expect("a frame around"))?,
            Node::Key(i) => fr.groups.as_ref().expect("a group").keys[*i].0.clone(),
            Node::Fold { .. } => {
                let g = fr.groups.as_ref().expect("a group");
                g.folds
                    .iter()
                    .find(|f| f.0 == *e)
                    .expect("collected before")
                    .1
                    .clone()
            }
            Node::Cast(x) => self.cast(x, e.ty, fr)?,
            Node::Call { f, args } => self.call(*f, args, e.ty, fr)?,
            Node::Child {
                f,
                of,
                filter,
                over,
            } => self.child(*f, of, filter, over, fr)?.0,
            Node::Case { when, otherwise } => {
                let whens = when
                    .iter()
                    .map(|(p, x)| Ok((self.pred(p, true, fr)?.s, self.val(x, fr)?.s)))
                    .collect::<Res<Vec<_>>>()?;
                self.case(whens, otherwise, self.val(otherwise, fr)?)
            }
            Node::Map {
                of,
                pairs,
                otherwise,
            } => {
                let whens = pairs
                    .iter()
                    .map(|(k, v)| {
                        let test = self.pred(&map_test(of, k), true, fr)?.s;
                        Ok((test, self.literal(v, e.ty)?.s))
                    })
                    .collect::<Res<Vec<_>>>()?;
                self.case(whens, otherwise, self.val(otherwise, fr)?)
            }
        })
    }
    fn case(&self, whens: Vec<(String, String)>, otherwise: &TExpr, other: S) -> S {
        let (never, always) = (truth(false).s, truth(true).s);
        let mut whens: Vec<_> = whens.into_iter().filter(|(p, _)| *p != never).collect();
        if let Some(i) = whens.iter().position(|(p, _)| *p == always) {
            whens.truncate(i + 1);
        }
        while whens.last().is_some_and(|(_, v)| *v == other.s) {
            whens.pop();
        }
        if whens.is_empty() {
            return other;
        }
        let mut s = "CASE".to_string();
        for (p, v) in &whens {
            s += &format!(" WHEN {p} THEN {v}");
        }
        if otherwise.constant() != Some(&Value::Null) {
            s += &format!(" ELSE {}", other.s);
        }
        S::atom(s + " END")
    }
    fn literal(&self, v: &Value, ty: Ty) -> Res<S> {
        Ok(match v {
            Value::Null => S::atom(self.d.null(ty)),
            Value::Text(t) => {
                if t.contains('\0') {
                    return Err("a text with a zero character cannot be written".into());
                }
                S::atom(self.d.text(t))
            }
            Value::Date(d) => S::atom(self.d.date(*d)),
            Value::DateTime(t) => S::atom(self.d.time(*t)),
            Value::Bool(b) if self.d == Postgres && ty == Ty::Bool => {
                S::atom(if *b { "TRUE" } else { "FALSE" })
            }
            _ => number_literal(v)?.0,
        })
    }
    fn cast(&self, x: &TExpr, to: Ty, fr: &Fr) -> Res<S> {
        let d = self.d;
        if nothing(&self.val(x, fr)?) || x.ty == Ty::Text && self.forms(x, fr) == [false; 3] {
            return Ok(S::atom(d.null(to)));
        }
        Ok(match (x.ty, to) {
            (Ty::Text, Ty::Date) => d.text_day(&self.val(x, fr)?, self.forms(x, fr)),
            (Ty::Text, Ty::DateTime) => {
                d.midnight(&d.text_day(&self.val(x, fr)?, self.forms(x, fr)))
            }
            (a, Ty::Date | Ty::DateTime) if a.is_number() => {
                let (n, k) = self.num(x, fr)?;
                let day = d.number_day(&n, k == Num::Int);
                if to == Ty::Date {
                    day
                } else {
                    d.midnight(&day)
                }
            }
            (Ty::DateTime, Ty::Date) => d.day(&self.moment(x, fr)?),
            (Ty::Date, Ty::DateTime) => d.midnight(&self.val(x, fr)?),
            (Ty::Date | Ty::DateTime, _) => d.day_text(&self.moment(x, fr)?),
            (a, Ty::Text) if a.is_number() => {
                let (n, k) = self.num(x, fr)?;
                d.number_text(&n, k)
            }
            _ => self.val(x, fr)?,
        })
    }
    fn forms(&self, x: &TExpr, fr: &Fr) -> [bool; 3] {
        match &x.node {
            Node::Col { slot, col } => self.facts(fr.slots[*slot].0, *col).forms,
            Node::Outer(x) => self.forms(x, fr.parent.expect("a frame around")),
            _ => [true; 3],
        }
    }
    /// Text without spaces at the end, NULL when blank.
    fn clean(&self, e: &TExpr, fr: &Fr) -> Res<S> {
        let mut s = self.val(e, fr)?;
        if e.ty != Ty::Text || matches!(e.node, Node::Col { .. }) {
            return Ok(s);
        }
        if let Node::Outer(x) = &e.node {
            return self.clean(x, fr.parent.expect("a frame around"));
        }
        if self.tail(e, fr) {
            s = S::atom(format!("RTRIM({})", s.s));
        }
        if self.empties(e, fr) {
            s = S::atom(format!("NULLIF({}, '')", s.s));
        }
        Ok(s)
    }

    // ---- numbers ----
    fn to_float(&self, x: (S, Num)) -> S {
        // SQLite keeps 5.0 in a decimal column as the whole number 5, and 5 / 2 is 2 there.
        // PostgreSQL divides exactly, and a float beside an exact number would make it a float.
        if matches!(x.1, Num::Float { .. }) && !matches!(self.d, Sqlite | Postgres) {
            return x.0;
        }
        match self.d {
            SqlServer => S::atom(format!("CAST({} AS float)", x.0.s)),
            Postgres => S::atom(format!("CAST({} AS numeric)", x.0.s)),
            Sqlite => S::atom(format!("CAST({} AS REAL)", x.0.s)),
            _ => S::new(7, format!("{} * 1e0", x.0.wrap(7))),
        }
    }
    /// Something ROUND takes exactly.
    fn to_exact(&self, x: (S, Num)) -> (S, Num) {
        match (self.d, x.1) {
            (_, Num::Int | Num::Dec(..)) => x,
            (SqlServer | MySql8 | MySql57, _) => (
                S::atom(format!("CAST({} AS decimal(38, 10))", x.0.s)),
                Num::Dec(38, 6),
            ),
            (Postgres, _) => (
                S::atom(format!("CAST({} AS numeric)", x.0.s)),
                Num::Dec(1000, 99),
            ),
            _ => x,
        }
    }
    fn num(&self, e: &TExpr, fr: &Fr) -> Res<(S, Num)> {
        Ok(match &e.node {
            Node::Col { slot, col } => {
                let t = fr.slots[*slot].0;
                let c = &self.ctx.db.tables[t].columns[*col];
                let raw = self.raw(*slot, *col, fr);
                match c.kind {
                    Kind::Bool if matches!(self.d, Postgres | SqlServer) => {
                        (S::atom(format!("CAST({} AS int)", raw.s)), Num::Int)
                    }
                    Kind::Num => {
                        let n = match declared_num(&c.declared, self.d) {
                            Num::Float { .. } => Num::Float {
                                clean: self.facts(t, *col).clean,
                            },
                            n => n,
                        };
                        (raw, n)
                    }
                    _ if self.d.mysql() && c.declared.to_ascii_lowercase().contains("unsigned") => {
                        (S::atom(format!("CAST({} AS SIGNED)", raw.s)), Num::Int)
                    }
                    _ => (raw, Num::Int),
                }
            }
            Node::Const(Value::Null) => (
                // As whole number it changes the type of nothing around it.
                S::atom(self.d.null(Ty::Int)),
                Num::Int,
            ),
            Node::Const(v) => number_literal(v)?,
            Node::Outer(x) => self.num(x, fr.parent.expect("a frame around"))?,
            Node::Key(i) => {
                let k = &fr.groups.as_ref().expect("a group").keys[*i];
                if e.ty == Ty::Bool && matches!(self.d, Postgres | SqlServer) {
                    (S::atom(format!("CAST({} AS int)", k.0.s)), Num::Int)
                } else {
                    k.clone()
                }
            }
            Node::Fold { .. } => {
                let g = fr.groups.as_ref().expect("a group");
                let f = g
                    .folds
                    .iter()
                    .find(|f| f.0 == *e)
                    .expect("collected before");
                (f.1.clone(), f.2)
            }
            Node::Child {
                f,
                of,
                filter,
                over,
            } => self.child(*f, of, filter, over, fr)?,
            Node::Cast(x) => match (x.ty, e.ty) {
                (Ty::Text, Ty::Num) => self.d.text_number(&self.val(x, fr)?),
                (Ty::Text, _) => {
                    let n = self.d.text_number(&self.val(x, fr)?);
                    self.whole(n)
                }
                (a, Ty::Int) if a == Ty::Num => {
                    let n = self.num(x, fr)?;
                    self.whole(n)
                }
                _ => self.num(x, fr)?,
            },
            Node::Case { when, otherwise } => {
                let mut kind = None;
                let whens = when
                    .iter()
                    .map(|(p, x)| {
                        let (s, k) = self.num(x, fr)?;
                        kind = Some(widest(kind, k));
                        Ok((self.pred(p, true, fr)?.s, s.s))
                    })
                    .collect::<Res<Vec<_>>>()?;
                let (o, k) = self.num(otherwise, fr)?;
                (self.case(whens, otherwise, o), widest(kind, k))
            }
            Node::Map {
                of,
                pairs,
                otherwise,
            } => {
                let mut kind = None;
                let whens = pairs
                    .iter()
                    .map(|(k, v)| {
                        let (s, n) = match v {
                            Value::Null => (S::atom(self.d.null(Ty::Int)), Num::Int),
                            v => number_literal(v)?,
                        };
                        kind = Some(widest(kind, n));
                        Ok((self.pred(&map_test(of, k), true, fr)?.s, s.s))
                    })
                    .collect::<Res<Vec<_>>>()?;
                let (o, k) = self.num(otherwise, fr)?;
                (self.case(whens, otherwise, o), widest(kind, k))
            }
            Node::Call { f, args } => self.num_call(*f, args, e.ty, fr)?,
            Node::ReportDate => return Err("a date is no number".into()),
        })
    }
    fn whole(&self, n: (S, Num)) -> (S, Num) {
        let (x, _) = self.round(n, 0);
        (
            S::atom(format!(
                "CAST({} AS {})",
                x.s,
                if self.d == SqlServer {
                    "bigint"
                } else {
                    self.d.int()
                }
            )),
            Num::Int,
        )
    }
    fn round(&self, n: (S, Num), places: i64) -> (S, Num) {
        if n.1 == Num::Int && places >= 0 {
            return n;
        }
        if self.d == Sqlite {
            // SQLite rounds the binary number; a nudge makes it round the number people read.
            let x = n.0;
            let nudged = format!(
                "{} + CASE WHEN {} < 0 THEN -1e-9 ELSE 1e-9 END",
                x.wrap(6),
                x.wrap(5)
            );
            let s = if places == 0 {
                format!("ROUND({nudged})")
            } else if places > 0 {
                let p = 10i64.pow(places.min(15) as u32);
                return (
                    S::new(7, format!("ROUND(({nudged}) * {p}) / {p}.0")),
                    Num::Float { clean: places <= 6 },
                );
            } else {
                let p = 10i64.pow(places.unsigned_abs() as u32);
                return (
                    S::new(7, format!("ROUND(({nudged}) / {p}.0) * {p}")),
                    Num::Float { clean: true },
                );
            };
            return (S::atom(s), Num::Float { clean: places <= 6 });
        }
        let (x, k) = self.to_exact(n);
        let k = match k {
            Num::Dec(p, s) => Num::Dec(p, s.min(places.max(0) as u32)),
            k => k,
        };
        (S::atom(format!("ROUND({}, {places})", x.s)), k)
    }
    fn num_call(&self, f: Func, args: &[TExpr], ty: Ty, fr: &Fr) -> Res<(S, Num)> {
        Ok(match f {
            Func::Add | Func::Sub | Func::Mul => {
                let mut it = args.iter();
                let mut acc = self.num(it.next().unwrap(), fr)?;
                for a in it {
                    let b = self.num(a, fr)?;
                    acc = self.arith(f, acc, b);
                }
                acc
            }
            Func::Div => {
                let a = self.num(&args[0], fr)?;
                let mut b = self.num(&args[1], fr)?;
                if self.d == Postgres && matches!(b.1, Num::Float { .. }) {
                    b = self.to_exact(b);
                }
                let zero = self.num_key(b.clone());
                let top = self.to_float(a);
                let kind = if self.d == Postgres {
                    Num::Dec(1000, 99)
                } else {
                    FLOAT
                };
                let s = if zero == b.0 {
                    let safe = match args[1].constant().and_then(|v| v.as_f64()) {
                        Some(x) if num_key(x) != 0.0 => b.0.wrap(8),
                        _ => format!("NULLIF({}, 0)", b.0.s),
                    };
                    S::new(7, format!("{} / {safe}", top.wrap(7)))
                } else {
                    S::atom(format!(
                        "CASE WHEN {} <> 0 THEN {} / {} END",
                        zero.wrap(5),
                        top.wrap(7),
                        b.0.wrap(8)
                    ))
                };
                (s, kind)
            }
            Func::Neg => {
                let (x, k) = self.num(&args[0], fr)?;
                (S::new(6, format!("0 - {}", x.wrap(7))), k)
            }
            Func::Abs => {
                let (x, k) = self.num(&args[0], fr)?;
                (S::atom(format!("ABS({})", x.s)), k)
            }
            Func::Round => {
                let n = self.num(&args[0], fr)?;
                let Some(Value::Int(p)) = args[1].constant() else {
                    return Err("Round needs a fixed number of decimals".into());
                };
                let (s, k) = self.round(n, *p);
                (s, k)
            }
            Func::Len => {
                let x = &args[0];
                let s = self.val(x, fr)?;
                let s = if self.d != SqlServer
                    && self.tail(x, fr)
                    && !matches!(x.node, Node::Col { .. })
                {
                    S::atom(format!("RTRIM({})", s.s))
                } else {
                    s
                };
                (
                    S::atom(format!("COALESCE({}, 0)", self.d.len(&s))),
                    Num::Int,
                )
            }
            Func::DaysBetween => (
                self.d
                    .days_between(&self.val(&args[0], fr)?, &self.val(&args[1], fr)?),
                Num::Int,
            ),
            Func::Year | Func::Month | Func::Day => {
                let part = match f {
                    Func::Year => "year",
                    Func::Month => "month",
                    _ => "day",
                };
                let x = match &args[0].node {
                    // The day of a date with a time needs no cut first.
                    Node::Cast(x) if x.ty == Ty::DateTime => self.val(x, fr)?,
                    _ => self.val(&args[0], fr)?,
                };
                (self.d.date_part(part, &x), Num::Int)
            }
            Func::Coalesce => {
                let mut kind = None;
                let mut parts = vec![];
                for a in args {
                    let (s, k) = self.num(a, fr)?;
                    kind = Some(widest(kind, k));
                    parts.push(s.s);
                }
                let _ = ty;
                (
                    S::atom(format!("COALESCE({})", parts.join(", "))),
                    kind.unwrap(),
                )
            }
            _ => return Err(format!("{f:?} is no number")),
        })
    }
    fn arith(&self, f: Func, a: (S, Num), b: (S, Num)) -> (S, Num) {
        let digits = |n: Num| match n {
            Num::Int => (10, 0),
            Num::Dec(p, s) => (p, s),
            _ => (0, 0),
        };
        let (op, prec) = match f {
            Func::Add => ("+", 6),
            Func::Sub => ("-", 6),
            _ => ("*", 7),
        };
        let ((p1, s1), (p2, s2)) = (digits(a.1), digits(b.1));
        let floaty = matches!(a.1, Num::Float { .. }) || matches!(b.1, Num::Float { .. });
        let (mut a, mut b) = (a, b);
        // A round decimal constant is written, and read, as a whole number.
        let whole = |n: &(S, Num)| n.1 == Num::Int || n.0.s.parse::<i64>().is_ok();
        if f == Func::Mul && whole(&a) && whole(&b) && matches!(self.d, SqlServer | Postgres) {
            a.0 = S::atom(format!("CAST({} AS bigint)", a.0.s));
        }
        let kind = if floaty {
            FLOAT
        } else if a.1 == Num::Int && b.1 == Num::Int {
            Num::Int
        } else {
            let (p, s) = if f == Func::Mul {
                (p1 + p2 + 1, s1 + s2)
            } else {
                let s = s1.max(s2);
                (p1.saturating_sub(s1).max(p2.saturating_sub(s2)) + s + 1, s)
            };
            if self.d == SqlServer && p > 38 {
                // Exact numbers of this size would silently lose decimals.
                a = (self.to_float(a), FLOAT);
                b = (self.to_float(b), FLOAT);
                FLOAT
            } else {
                Num::Dec(p.min(1000), s.min(99))
            }
        };
        (
            S::new(
                prec,
                format!("{} {op} {}", a.0.wrap(prec), b.0.wrap(prec + 1)),
            ),
            kind,
        )
    }
    /// The number as it is compared: to six decimals.
    fn num_key(&self, n: (S, Num)) -> S {
        match n.1 {
            Num::Int | Num::Float { clean: true } => n.0,
            Num::Dec(_, s) if s <= 6 => n.0,
            Num::Float { .. } if self.d == Postgres => {
                S::atom(format!("ROUND(CAST({} AS numeric), 6)", n.0.s))
            }
            _ => S::atom(format!("ROUND({}, 6)", n.0.s)),
        }
    }

    // ---- texts and dates ----
    fn call(&self, f: Func, args: &[TExpr], ty: Ty, fr: &Fr) -> Res<S> {
        let d = self.d;
        let x = |i: usize| self.val(&args[i], fr);
        // SQL Server works constants out beforehand, and stops at LEFT of nothing.
        let strict = matches!(
            f,
            Func::Trim
                | Func::Upper
                | Func::Lower
                | Func::Left
                | Func::Right
                | Func::Mid
                | Func::Before
                | Func::After
                | Func::PadLeft
        );
        if strict && nothing(&x(0)?) {
            return Ok(S::atom(d.null(Ty::Text)));
        }
        let count = |i: usize| -> Res<(S, Option<i64>)> {
            if let Some(Value::Int(n)) = args[i].constant() {
                return Ok((S::atom(n.max(&0).to_string()), Some(*n)));
            }
            let s = self.num(&args[i], fr)?.0;
            Ok((
                S::atom(format!("CASE WHEN {0} > 0 THEN {0} ELSE 0 END", s.wrap(5))),
                None,
            ))
        };
        let sub = if d == Sqlite { "SUBSTR" } else { "SUBSTRING" };
        Ok(match f {
            Func::Trim if d == SqlServer => S::atom(format!("LTRIM(RTRIM({}))", x(0)?.s)),
            Func::Trim => S::atom(format!("TRIM({})", x(0)?.s)),
            Func::Upper | Func::Lower => {
                let name = if f == Func::Upper { "UPPER" } else { "LOWER" };
                S::atom(format!("{name}({})", x(0)?.s))
            }
            Func::Concat => {
                let parts = args
                    .iter()
                    .map(|a| {
                        let s = self.val(a, fr)?;
                        Ok(if d == Sqlite && self.nullable(a, fr) {
                            S::atom(format!("COALESCE({}, '')", s.s))
                        } else {
                            s
                        })
                    })
                    .collect::<Res<Vec<_>>>()?;
                let list = parts
                    .iter()
                    .map(|p| p.s.clone())
                    .collect::<Vec<_>>()
                    .join(", ");
                match d {
                    Sqlite => S::new(
                        6,
                        parts
                            .iter()
                            .map(|p| p.wrap(6))
                            .collect::<Vec<_>>()
                            .join(" || "),
                    ),
                    SqlServer if parts.len() == 1 => S::atom(format!("CONCAT({list}, '')")),
                    SqlServer | Postgres => S::atom(format!("CONCAT({list})")),
                    _ => S::atom(format!("CONCAT_WS('', {list})")),
                }
            }
            Func::Left => {
                let n = count(1)?.0;
                S::atom(match d {
                    Sqlite => format!("SUBSTR({}, 1, {})", x(0)?.s, n.s),
                    _ => format!("LEFT({}, {})", x(0)?.s, n.s),
                })
            }
            Func::Right => {
                let (n, fixed) = count(1)?;
                let x = x(0)?;
                S::atom(match (d, fixed) {
                    (Sqlite, Some(k)) if k <= 0 => format!("SUBSTR({}, 1, 0)", x.s),
                    (Sqlite, Some(k)) => format!("SUBSTR({}, -{k})", x.s),
                    (Sqlite, None) => {
                        let k = self.num(&args[1], fr)?.0;
                        format!(
                            "CASE WHEN {} > 0 THEN SUBSTR({}, 0 - {}) END",
                            k.wrap(5),
                            x.s,
                            k.wrap(7)
                        )
                    }
                    _ => format!("RIGHT({}, {})", x.s, n.s),
                })
            }
            Func::Mid => {
                let (n, _) = count(2)?;
                let x = x(0)?;
                match args[1].constant() {
                    Some(Value::Int(a)) if *a < 1 => S::atom(d.null(Ty::Text)),
                    Some(Value::Int(a)) => S::atom(format!("{sub}({}, {a}, {})", x.s, n.s)),
                    _ => {
                        let a = self.num(&args[1], fr)?.0;
                        S::atom(format!(
                            "CASE WHEN {} >= 1 THEN {sub}({}, {}, {}) END",
                            a.wrap(5),
                            x.s,
                            a.s,
                            n.s
                        ))
                    }
                }
            }
            Func::Before | Func::After => {
                let Some(Value::Text(sep)) = args[1].constant() else {
                    return Err("a fixed separator is needed".into());
                };
                let x = x(0)?;
                let letters = fold(sep) != sep.to_uppercase().as_str();
                let lit = d.text(sep);
                let low = |s: &str| {
                    if letters {
                        format!("LOWER({s})")
                    } else {
                        s.to_string()
                    }
                };
                d.once(&x, x.s.len() > LONG, |x| {
                    let at = match d {
                        SqlServer if self.opts.case_sensitive => {
                            format!("CHARINDEX({}, {})", low(&lit), low(&x.s))
                        }
                        SqlServer => format!("CHARINDEX({lit}, {})", x.s),
                        Postgres => format!("STRPOS({}, {})", low(&x.s), low(&lit)),
                        Sqlite => format!("INSTR({}, {})", low(&x.s), low(&lit)),
                        _ => format!("LOCATE({lit}, {})", x.s),
                    };
                    let n = sep.chars().count();
                    S::atom(if f == Func::Before && d == SqlServer {
                        // No CASE: SQL Server works out LEFT(x, -1) of constants, and stops.
                        if n == 1 && !(self.opts.case_sensitive && letters) {
                            format!("LEFT({}, CHARINDEX({lit}, {} + {lit}) - 1)", x.s, x.wrap(7))
                        } else {
                            format!("LEFT({}, ISNULL(NULLIF({at}, 0) - 1, LEN({})))", x.s, x.s)
                        }
                    } else if f == Func::Before {
                        let cut = match d {
                            Sqlite => format!("SUBSTR({}, 1, {at} - 1)", x.s),
                            _ => format!("LEFT({}, {at} - 1)", x.s),
                        };
                        format!("CASE WHEN {at} > 0 THEN {cut} ELSE {} END", x.s)
                    } else {
                        let cut = match d {
                            SqlServer => format!("SUBSTRING({}, {at} + {n}, 8000)", x.s),
                            _ => format!("{sub}({}, {at} + {n})", x.s),
                        };
                        format!("CASE WHEN {at} > 0 THEN {cut} END")
                    })
                })
            }
            Func::PadLeft => {
                let (Some(Value::Int(w)), Some(Value::Text(c))) =
                    (args[1].constant(), args[2].constant())
                else {
                    return Err("a fixed width and character are needed".into());
                };
                let x = self.clean(&args[0], fr)?;
                d.once(&x, x.s.len() > LONG, |x| {
                    let len = d.len(x);
                    let c1 = d.text(c);
                    let padded = match d {
                        SqlServer => format!("REPLICATE({c1}, {w} - {len}) + {}", x.wrap(7)),
                        Sqlite => format!(
                            "SUBSTR({}, 1, {w} - {len}) || {}",
                            d.text(&c.repeat(*w as usize)),
                            x.wrap(7)
                        ),
                        _ => format!("LPAD({}, {w}, {c1})", x.s),
                    };
                    S::atom(format!(
                        "CASE WHEN {len} < {w} THEN {padded} ELSE {} END",
                        x.s
                    ))
                })
            }
            Func::AddDays => {
                let most = eval::semantics::MOST_DAYS as i64;
                match args[1].constant() {
                    Some(Value::Int(n)) if n.abs() > most => S::atom(d.null(ty)),
                    Some(Value::Int(n)) => {
                        let n = S::new(if *n < 0 { 7 } else { 9 }, n.to_string());
                        d.add_days(&x(0)?, &n, ty == Ty::DateTime)
                    }
                    // Too far, and SQL Server would stop with an error.
                    _ => {
                        let n = self.num(&args[1], fr)?.0;
                        S::atom(format!(
                            "CASE WHEN {} BETWEEN -{most} AND {most} THEN {} END",
                            n.wrap(6),
                            d.add_days(&x(0)?, &n, ty == Ty::DateTime).s
                        ))
                    }
                }
            }
            Func::MonthName => {
                let m = d.date_part("month", &x(0)?);
                S::atom(format!(
                    "{sub}('{}', {} * 3 - 2, 3)",
                    eval::semantics::MONTHS,
                    m.s
                ))
            }
            Func::TimeText => {
                let form = match args[1].constant() {
                    Some(Value::Text(t)) => Clock::of(t),
                    _ => None,
                };
                let x = self.moment(&args[0], fr)?;
                if nothing(&x) {
                    return Ok(S::atom(d.null(Ty::Text)));
                }
                let form = form.ok_or("a time is written in a fixed form")?;
                d.once(&x, x.s.len() > LONG, |x| d.time_text(x, form))
            }
            Func::Coalesce => {
                let parts = args
                    .iter()
                    .map(|a| Ok(self.clean(a, fr)?.s))
                    .collect::<Res<Vec<_>>>()?;
                S::atom(format!("COALESCE({})", parts.join(", ")))
            }
            _ => return Err(format!("{f:?} cannot be written")),
        })
    }

    // ---- comparing ----
    /// What stands on a side of `=`: equal here means the same in `eval::semantics`.
    fn key(&self, e: &TExpr, fr: &Fr) -> Res<S> {
        match e.ty {
            Ty::Text | Ty::Null => {
                if let Node::Const(Value::Text(t)) = &e.node {
                    let t = eval::semantics::rtrim(t);
                    return Ok(S::atom(match self.d {
                        Postgres => self.d.text(&fold(t)),
                        SqlServer if self.opts.case_sensitive => self.d.text(&fold(t)),
                        _ => self.d.text(t),
                    }));
                }
                if let Node::Outer(x) = &e.node {
                    return self.key(x, fr.parent.expect("a frame around"));
                }
                let s = match &e.node {
                    Node::Col { slot, col } => self.raw(*slot, *col, fr),
                    _ => self.val(e, fr)?,
                };
                // SQL Server skips the spaces itself, which leaves an index on the column of use.
                let s = if self.d != SqlServer && self.tail(e, fr) {
                    S::atom(format!("RTRIM({})", s.s))
                } else {
                    s
                };
                Ok(self.lower(s))
            }
            Ty::DateTime if self.d == Sqlite => Ok(self.distinct_key(self.val(e, fr)?, e.ty)),
            Ty::Date | Ty::DateTime => self.val(e, fr),
            _ => Ok(self.num_key(self.num(e, fr)?)),
        }
    }
    fn lower(&self, s: S) -> S {
        if self.d == Postgres || self.d == SqlServer && self.opts.case_sensitive {
            S::atom(format!("LOWER({})", s.s))
        } else {
            s
        }
    }
    /// Said after an `=` between texts.
    fn alike(&self, ty: Ty) -> &'static str {
        if self.d == Sqlite && matches!(ty, Ty::Text) {
            " COLLATE NOCASE"
        } else {
            ""
        }
    }
    /// What rows are ordered by, and what `<` compares.
    fn order_key(&self, e: &TExpr, fr: &Fr) -> Res<S> {
        Ok(match e.ty {
            Ty::Text => self.d.text_order(&self.clean(e, fr)?),
            _ => self.key(e, fr)?,
        })
    }
    fn is_null(&self, e: &TExpr, fr: &Fr) -> Res<S> {
        Ok(match (&e.node, e.ty) {
            (Node::Outer(x), _) => self.is_null(x, fr.parent.expect("a frame around"))?,
            // An empty text is no date.
            (Node::Col { .. }, Ty::Date | Ty::DateTime) if self.d == Sqlite => self.val(e, fr)?,
            (Node::Col { slot, col }, _) => self.raw(*slot, *col, fr),
            (_, Ty::Text) => self.val(e, fr)?,
            _ => self.val(e, fr)?,
        })
    }
    fn blank(&self, e: &TExpr, want: bool, fr: &Fr) -> Res<S> {
        if let Some(v) = e.constant() {
            return Ok(truth(blank(v) == want));
        }
        let e = match &e.node {
            Node::Outer(x) => return self.blank(x, want, fr.parent.expect("a frame around")),
            _ => e,
        };
        let x = self.is_null(e, fr)?;
        let text = e.ty == Ty::Text && (matches!(e.node, Node::Col { .. }) || self.empties(e, fr));
        if !text {
            if !self.nullable(e, fr) {
                return Ok(truth(!want));
            }
            return Ok(S::new(
                4,
                format!("{} IS {}NULL", x.wrap(6), if want { "" } else { "NOT " }),
            ));
        }
        let t = if self.d != SqlServer && self.tail(e, fr) {
            S::atom(format!("RTRIM({})", x.s))
        } else {
            x.clone()
        };
        Ok(if want {
            if self.nullable(e, fr) {
                S::new(1, format!("{} IS NULL OR {} = ''", x.wrap(6), t.wrap(6)))
            } else {
                S::new(4, format!("{} = ''", t.wrap(6)))
            }
        } else {
            S::new(4, format!("{} <> ''", t.wrap(6)))
        })
    }
    /// SQL that is true exactly when the condition is (or, with `want` false, is not) met.
    /// Otherwise it may be false or unknown, which every place it is used in takes as no.
    fn pred(&self, p: &TPred, want: bool, fr: &Fr) -> Res<S> {
        Ok(match p {
            TPred::True => truth(want),
            TPred::False => truth(!want),
            TPred::Not(p) => self.pred(p, !want, fr)?,
            TPred::All(v) | TPred::Any(v) => {
                let and = matches!(p, TPred::All(_)) == want;
                let mut parts: Vec<S> = vec![];
                for p in v {
                    let s = self.pred(p, want, fr)?;
                    if s == truth(and) || parts.contains(&s) {
                        continue;
                    }
                    if s == truth(!and) {
                        return Ok(s);
                    }
                    parts.push(s);
                }
                match parts.len() {
                    0 => truth(and),
                    1 => parts.remove(0),
                    _ => {
                        let (word, prec) = if and { (" AND ", 2) } else { (" OR ", 1) };
                        S::new(
                            prec,
                            parts
                                .iter()
                                .map(|p| p.wrap(prec))
                                .collect::<Vec<_>>()
                                .join(word),
                        )
                    }
                }
            }
            TPred::Cmp { left, op, right } => self.compare(left, *op, right, want, fr)?,
            TPred::In { of, .. } | TPred::StartsWith { of, .. } | TPred::Contains { of, .. }
                if of.constant().is_some_and(blank) =>
            {
                truth(!want)
            }
            TPred::In { of, values } => {
                let k = self.key(of, fr)?;
                let list = values
                    .iter()
                    .map(|v| Ok(self.key(&eval::typed::konst(v.clone()), fr)?.s))
                    .collect::<Res<Vec<_>>>()?;
                let c = self.alike(of.ty);
                let (l, not) = (list.join(", "), if want { "" } else { "NOT " });
                let s = if list.len() == 1 {
                    let op = if want { "=" } else { "<>" };
                    format!("{} {op} {l}{c}", k.wrap(6))
                } else {
                    format!("{}{c} {not}IN ({l})", k.wrap(9))
                };
                self.or_null(s, &[of], false, want, fr)?
            }
            TPred::Blank(e) => self.blank(e, want, fr)?,
            TPred::StartsWith { of, prefix: part } | TPred::Contains { of, part } => {
                let begins = matches!(p, TPred::StartsWith { .. });
                if part.is_empty() {
                    return self.blank(of, !want, fr);
                }
                let col = match &of.node {
                    Node::Outer(x) => matches!(x.node, Node::Col { .. }),
                    n => matches!(n, Node::Col { .. }),
                };
                let cleaned = part.ends_with(' ') || !col;
                let x = if cleaned {
                    self.clean(of, fr)?
                } else {
                    self.is_null(of, fr)?
                };
                let part = if self.opts.case_sensitive && self.d == SqlServer {
                    part.to_lowercase()
                } else {
                    part.clone()
                };
                let x = if self.d == Postgres { x } else { self.lower(x) };
                let s = self.d.like(&x, !begins, &part, !want);
                self.or_null(s, &[of], cleaned, want, fr)?
            }
            TPred::Exists { over, filter } => {
                let (from, child) = self.over(over, fr)?;
                let wheres = self.wheres(from.1, filter, &child)?;
                let not = if want { "" } else { "NOT " };
                S::new(4, format!("{not}EXISTS (SELECT 1{}{wheres})", from.0))
            }
        })
    }
    /// The opposite of a comparison also holds when a side is blank.
    fn or_null(&self, s: String, sides: &[&TExpr], cleaned: bool, want: bool, fr: &Fr) -> Res<S> {
        if want {
            return Ok(S::new(4, s));
        }
        let mut parts = vec![s];
        for e in sides {
            // Written cleaned, an empty text is NULL as well.
            if e.constant().is_none() && (self.nullable(e, fr) || cleaned && self.empties(e, fr)) {
                let x = if cleaned && e.ty == Ty::Text {
                    self.clean(e, fr)?
                } else {
                    self.is_null(e, fr)?
                };
                let n = format!("{} IS NULL", x.wrap(6));
                if !parts.contains(&n) {
                    parts.push(n);
                }
            }
        }
        Ok(S::new(
            if parts.len() > 1 { 1 } else { 4 },
            parts.join(" OR "),
        ))
    }
    fn compare(&self, a: &TExpr, op: Op, b: &TExpr, want: bool, fr: &Fr) -> Res<S> {
        match (nothing(&self.val(a, fr)?), nothing(&self.val(b, fr)?)) {
            (false, false) => {}
            (true, true) => return Ok(truth((op == Op::Eq) == want)),
            (gone, _) => {
                let other = if gone { b } else { a };
                return match op {
                    Op::Eq => self.blank(other, want, fr),
                    Op::Ne => self.blank(other, !want, fr),
                    _ => Ok(truth(!want)),
                };
            }
        }
        let op = if want {
            op
        } else {
            match op {
                Op::Eq => Op::Ne,
                Op::Ne => Op::Eq,
                Op::Lt => Op::Ge,
                Op::Le => Op::Gt,
                Op::Gt => Op::Le,
                Op::Ge => Op::Lt,
            }
        };
        let sign = match op {
            Op::Eq => "=",
            Op::Ne => "<>",
            Op::Lt => "<",
            Op::Le => "<=",
            Op::Gt => ">",
            Op::Ge => ">=",
        };
        let maybe = |e: &TExpr| self.nullable(e, fr) || e.ty == Ty::Text && self.empties(e, fr);
        let ty = if a.ty == Ty::Text { Ty::Text } else { b.ty };
        if !matches!(op, Op::Eq | Op::Ne) {
            // Days against days with a time: keep the column bare, so an index can be used.
            let mirrored = match sign {
                "<" => ">",
                "<=" => ">=",
                ">" => "<",
                _ => "<=",
            };
            let range = match self.day_range(a, sign, b, fr)? {
                None => self.day_range(b, mirrored, a, fr)?,
                r => r,
            };
            if let Some(s) = range {
                return self.or_null(s, &[a, b], true, want, fr);
            }
            let s = format!(
                "{} {sign} {}",
                self.order_key(a, fr)?.wrap(6),
                self.order_key(b, fr)?.wrap(6)
            );
            return self.or_null(s, &[a, b], true, want, fr);
        }
        let s = format!(
            "{} {sign} {}{}",
            self.key(a, fr)?.wrap(6),
            self.key(b, fr)?.wrap(if self.d == Sqlite { 9 } else { 6 }),
            self.alike(ty)
        );
        Ok(match (op, maybe(a), maybe(b)) {
            (Op::Eq, true, true) => {
                let both = [self.blank(a, true, fr)?, self.blank(b, true, fr)?];
                S::new(
                    1,
                    format!("{s} OR {} AND {}", both[0].wrap(2), both[1].wrap(2)),
                )
            }
            (Op::Eq, ..) => S::new(4, s),
            (_, x, y) => {
                let mut parts = vec![s];
                for (on, e, o, other) in [(x, a, b, y), (y, b, a, x)] {
                    if !on {
                        continue;
                    }
                    let n = self.blank(e, true, fr)?;
                    parts.push(if other {
                        format!("{} AND {}", n.wrap(2), self.blank(o, false, fr)?.wrap(2))
                    } else if e.ty == Ty::Text {
                        // An empty text already differs from the other side.
                        format!("{} IS NULL", self.is_null(e, fr)?.wrap(6))
                    } else {
                        n.s
                    });
                }
                S::new(if parts.len() > 1 { 1 } else { 4 }, parts.join(" OR "))
            }
        })
    }
    /// `CAST(x AS date) >= day` as `x >= day`, and `<= day` as `< day + 1`.
    fn day_range(&self, a: &TExpr, sign: &str, b: &TExpr, fr: &Fr) -> Res<Option<String>> {
        let bare = |e: &TExpr| match &e.node {
            Node::Cast(x) => {
                e.ty == Ty::Date && x.ty == Ty::DateTime && matches!(x.node, Node::Col { .. })
            }
            Node::Col { slot, col } => e.ty == Ty::Date && self.timed(fr.slots[*slot].0, *col),
            _ => false,
        };
        if !bare(a) || bare(b) || b.ty != Ty::Date {
            return Ok(None);
        }
        let x = self.moment(a, fr)?;
        let day = self.val(b, fr)?;
        let next = || self.d.add_days(&day, &S::atom("1"), false).wrap(6);
        Ok(Some(match sign {
            "<" | ">=" => format!("{} {sign} {}", x.s, day.wrap(6)),
            "<=" => format!("{} < {}", x.s, next()),
            _ => format!("{} >= {}", x.s, next()),
        }))
    }

    // ---- tables ----
    /// `column = other side` for the links of a table. A blank matches nothing.
    fn links(
        &self,
        table: usize,
        alias: &str,
        on: &[(usize, Ty, TExpr)],
        outer: &Fr,
    ) -> Res<Vec<String>> {
        let own = Fr {
            slots: vec![(table, Slot::Table(alias.into(), false))],
            date: None,
            parent: None,
            groups: None,
        };
        on.iter()
            .map(|(c, mode, e)| {
                let kind = Ty::of_kind(self.ctx.db.tables[table].columns[*c].kind);
                let col = TExpr {
                    ty: kind,
                    node: Node::Col { slot: 0, col: *c },
                };
                // MySQL cuts 6.05 down to 6 where it looks a whole number up by its key.
                let part = |v: &Value| matches!(v, Value::Num(x) if x.fract() != 0.0);
                if e.constant()
                    .is_some_and(|v| blank(v) || kind == Ty::Int && part(v))
                {
                    return Ok(truth(false).s);
                }
                let read = if kind == *mode || kind.is_number() && mode.is_number() {
                    col.clone()
                } else {
                    col.clone().to(*mode)?
                };
                let mut right = self.key(e, outer)?;
                if *mode == Ty::Text && self.empties(e, outer) && self.empties(&col, &own) {
                    right = S::atom(format!("NULLIF({}, '')", right.s));
                }
                // A day against a column with a time.
                if *mode == Ty::Date && kind.is_date() && self.timed(table, *c) {
                    let x = self.raw_of(alias, table, *c);
                    let next = self.d.add_days(&right, &S::atom("1"), false);
                    return Ok(format!(
                        "{x} >= {} AND {x} < {}",
                        right.wrap(6),
                        next.wrap(6)
                    ));
                }
                Ok(format!(
                    "{} = {}{}",
                    self.key(&read, &own)?.wrap(6),
                    right.wrap(if self.d == Sqlite { 9 } else { 6 }),
                    self.alike(*mode)
                ))
            })
            .collect()
    }
    fn raw_of(&self, alias: &str, table: usize, col: usize) -> String {
        format!(
            "{alias}.{}",
            self.d.name(&self.ctx.db.tables[table].columns[col].name)
        )
    }
    /// The order among several matches: the rule's, then the primary key.
    fn pick_order(&self, table: usize, alias: &str, pick: &[(usize, bool)]) -> Res<Vec<(S, bool)>> {
        let own = Fr {
            slots: vec![(table, Slot::Table(alias.into(), false))],
            date: None,
            parent: None,
            groups: None,
        };
        let t = &self.ctx.db.tables[table];
        let keys = t
            .columns
            .iter()
            .enumerate()
            .filter(|(_, c)| c.primary_key)
            .map(|(i, _)| (i, false));
        let mut out = vec![];
        for (c, desc) in pick.iter().copied().chain(keys) {
            let e = TExpr {
                ty: Ty::of_kind(t.columns[c].kind),
                node: Node::Col { slot: 0, col: c },
            };
            out.push((self.order_key(&e, &own)?, desc));
        }
        if !t.columns.iter().any(|c| c.primary_key) {
            if self.d == Sqlite {
                out.push((S::atom(format!("{alias}.rowid")), false));
            } else {
                self.note(format!(
                    "`{}` has no primary key: where several rows tie, the database may take any of them.",
                    t.name
                ));
            }
        }
        Ok(out)
    }
    /// ` ORDER BY ...`, or nothing when no key changes from row to row.
    fn order_clause(&self, keys: &[(S, bool)]) -> String {
        let o = self.order_by(keys);
        if o.is_empty() {
            o
        } else {
            format!(" ORDER BY {o}")
        }
    }
    fn order_by(&self, keys: &[(S, bool)]) -> String {
        let mut seen = HashSet::new();
        let list: Vec<String> = keys
            .iter()
            .filter(|(k, _)| seen.insert(k.s.clone()) && !fixed(&k.s))
            .map(|(k, desc)| match (self.d, desc) {
                (Postgres, false) => format!("{} NULLS FIRST", k.s),
                (Postgres, true) => format!("{} DESC NULLS LAST", k.s),
                (_, false) => k.s.clone(),
                (_, true) => format!("{} DESC", k.s),
            })
            .collect();
        list.join(", ")
    }
    fn unique_match(&self, j: &TJoin) -> bool {
        let t = &self.ctx.db.tables[j.table];
        let keys: Vec<usize> = (0..t.columns.len())
            .filter(|&c| t.columns[c].primary_key)
            .collect();
        let covered = !keys.is_empty()
            && keys.iter().all(|k| {
                j.on.iter().any(|(c, m, _)| {
                    let own = Ty::of_kind(t.columns[*k].kind);
                    c == k
                        && (*m == own || own.is_number() && m.is_number())
                        && (own != Ty::Text || self.d == SqlServer && !self.opts.case_sensitive)
                })
            });
        if covered {
            return true;
        }
        if !self.complete(j.table) || j.on.is_empty() {
            return false;
        }
        let cols: Vec<(usize, Ty)> = j.on.iter().map(|(c, m, _)| (*c, *m)).collect();
        if self.ctx.index_of(j.table, &cols).unique() {
            let names: Vec<&str> = cols.iter().map(|(c, _)| &t.columns[*c].name[..]).collect();
            self.note(format!(
                "Relies on `{}` having one row per {} (true for all {} rows read).",
                t.name,
                names.join(" + "),
                t.rows
            ));
            return true;
        }
        false
    }
    /// One more table in the FROM of `fr`; returns its text and conditions for the WHERE.
    fn join(&self, j: &TJoin, fr: &mut Fr) -> Res<(String, Vec<String>)> {
        let d = self.d;
        let name = &self.ctx.db.tables[j.table].name;
        let alias = d.name(&self.unique(&j.alias));
        let table = d.table(name);
        let links = self.links(j.table, &alias, &j.on, fr)?;
        fr.slots
            .push((j.table, Slot::Table(alias.clone(), !j.required)));
        // Inside the lookup itself the row is there.
        let last = fr.slots.len() - 1;
        fr.slots[last].1 = Slot::Table(alias.clone(), false);
        let filter = self.pred(&j.filter, true, fr)?;
        let mut conds = links;
        if filter != truth(true) {
            conds.push(filter.wrap(2));
        }
        if conds.is_empty() {
            conds.push(truth(true).s);
        }
        let conds = conds.join(" AND ");
        fr.slots[last].1 = Slot::Table(alias.clone(), !j.required);
        let kind = if j.required { "JOIN" } else { "LEFT JOIN" };
        // MySQL 5.7 often does not find the row around a query from an ON inside it.
        let mut lost = false;
        if d == MySql57 && fr.parent.is_some() {
            let mut look = |e: &TExpr| {
                walk(e, &mut |n| {
                    lost |= matches!(n, Node::Outer(_) | Node::ReportDate)
                })
            };
            j.on.iter().for_each(|(_, _, e)| look(e));
            walk_pred(&j.filter, &mut look);
        }
        if !lost && self.unique_match(j) {
            return Ok((format!("\n{kind} {table} AS {alias} ON {conds}"), vec![]));
        }
        let order = self.order_clause(&self.pick_order(j.table, &alias, &j.pick)?);
        let inner = format!("FROM {table} AS {alias} WHERE {conds}{order}");
        Ok(match d {
            SqlServer => {
                let kind = if j.required { "CROSS" } else { "OUTER" };
                (
                    format!("\n{kind} APPLY (SELECT TOP 1 * {inner}) AS {alias}"),
                    vec![],
                )
            }
            Postgres | MySql8 => (
                format!("\n{kind} LATERAL (SELECT * {inner} LIMIT 1) AS {alias} ON TRUE"),
                vec![],
            ),
            Sqlite => (
                format!(
                    "\n{kind} {table} AS {alias} ON {alias}.rowid = (SELECT {alias}.rowid {inner} LIMIT 1)"
                ),
                vec![],
            ),
            MySql57 => {
                let tail = format!(" {inner} LIMIT 1");
                let need = if j.required {
                    vec![format!("EXISTS (SELECT 1 FROM {table} AS {alias} WHERE {conds})")]
                } else {
                    vec![]
                };
                fr.slots[last].1 = Slot::Inline { alias, tail };
                (String::new(), need)
            }
        })
    }
    /// FROM of a fold, its conditions so far, and the frame inside.
    fn over<'f>(&self, o: &TOver, outer: &'f Fr<'f>) -> Res<((String, Vec<String>), Fr<'f>)> {
        let name = &self.ctx.db.tables[o.table].name;
        let alias = self.d.name(&self.unique(short(name)));
        let mut wheres = self.links(o.table, &alias, &o.on, outer)?;
        let mut from = format!(" FROM {} AS {alias}", self.d.table(name));
        let mut child = Fr {
            slots: vec![(o.table, Slot::Table(alias, false))],
            date: None,
            parent: Some(outer),
            groups: None,
        };
        for j in &o.joins {
            let (s, w) = self.join(j, &mut child)?;
            from += &s.replace('\n', " ");
            wheres.extend(w);
        }
        Ok(((from, wheres), child))
    }
    fn wheres(&self, mut have: Vec<String>, filter: &TPred, fr: &Fr) -> Res<String> {
        let f = self.pred(filter, true, fr)?;
        if f != truth(true) {
            have.push(f.wrap(2));
        }
        Ok(if have.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", have.join(" AND "))
        })
    }
    /// A fold over rows of another table, as a query in brackets.
    fn child(
        &self,
        f: AggFunc,
        of: &TExpr,
        filter: &TPred,
        over: &TOver,
        fr: &Fr,
    ) -> Res<(S, Num)> {
        let d = self.d;
        let ((from, have), child) = self.over(over, fr)?;
        let counted = matches!(f, AggFunc::Count) && of.constant().is_some_and(|v| !blank(v));
        let (value, kind) = if counted {
            (S::atom("*"), Num::Int)
        } else if of.ty.is_number() {
            let (s, k) = self.num(of, &child)?;
            match f {
                AggFunc::CountDistinct => (self.num_key((s, k)), Num::Int),
                _ => (s, k),
            }
        } else {
            (
                match f {
                    AggFunc::CountDistinct => self.distinct_key(self.clean(of, &child)?, of.ty),
                    _ => self.clean(of, &child)?,
                },
                Num::Int,
            )
        };
        let text_ends = matches!(f, AggFunc::Min | AggFunc::Max) && of.ty == Ty::Text;
        let (top, limit) = if d == SqlServer {
            ("TOP 1 ", "")
        } else {
            ("", " LIMIT 1")
        };
        if text_ends {
            let mut have = have;
            have.push(self.blank(of, false, &child)?.wrap(2));
            let w = self.wheres(have, filter, &child)?;
            let o = self.order_clause(&[(self.order_key(of, &child)?, f == AggFunc::Max)]);
            return Ok((
                S::atom(format!("(SELECT {top}{}{from}{w}{o}{limit})", value.s)),
                kind,
            ));
        }
        let w = self.wheres(have, filter, &child)?;
        let order = |reverse: bool| -> Res<Vec<(S, bool)>> {
            let mut keys = vec![];
            for (e, desc) in &over.order_by {
                if e.constant().is_none() {
                    keys.push((self.order_key(e, &child)?, *desc != reverse));
                }
            }
            let (t, s) = &child.slots[0];
            let Slot::Table(alias, _) = s else {
                unreachable!("the child is a table")
            };
            for (k, desc) in self.pick_order(*t, alias, &[])? {
                keys.push((k, desc != reverse));
            }
            Ok(keys)
        };
        match f {
            AggFunc::First | AggFunc::Last => {
                let o = self.order_clause(&order(f == AggFunc::Last)?);
                Ok((
                    S::atom(format!("(SELECT {top}{}{from}{w}{o}{limit})", value.s)),
                    kind,
                ))
            }
            AggFunc::JoinText => {
                let ordered = !over.order_by.is_empty();
                if d == MySql57 {
                    if foreign(&value.s, &child) {
                        return Err(
                            "MySQL 5.7 cannot join texts that are not of the folded table".into(),
                        );
                    }
                    let outer = ["`input`.", "`groups`."]
                        .iter()
                        .any(|o| value.s.contains(o));
                    if value.s.contains("(SELECT ") && outer {
                        return Err("MySQL 5.7 cannot fold a value that is looked up".into());
                    }
                    if ordered {
                        return Err("MySQL 5.7 cannot join texts in an order of their own".into());
                    }
                    let o = self.d.text_order(&value);
                    return Ok((
                        S::atom(format!(
                            "(SELECT GROUP_CONCAT(DISTINCT {} ORDER BY {} SEPARATOR ', '){from}{w})",
                            value.s, o.s
                        )),
                        kind,
                    ));
                }
                let place = if ordered {
                    let o = match self.order_by(&order(false)?) {
                        o if o.is_empty() => "(SELECT NULL)".to_string(),
                        o => o,
                    };
                    format!(", ROW_NUMBER() OVER (ORDER BY {o}) AS place")
                } else {
                    String::new()
                };
                let list = self.unique("list");
                let l = d.name(&list);
                let inner = format!(
                    "(SELECT {} AS item{place}{from}{w}) AS {l} WHERE {l}.item IS NOT NULL",
                    value.s
                );
                let item = S::atom(format!("{l}.item"));
                Ok((
                    self.join_text(&inner, &item, ordered.then(|| format!("{l}.place"))),
                    kind,
                ))
            }
            _ => {
                let word = match f {
                    AggFunc::Sum => "SUM",
                    AggFunc::Avg => "AVG",
                    AggFunc::Min => "MIN",
                    AggFunc::Max => "MAX",
                    _ => "COUNT",
                };
                let distinct = if f == AggFunc::CountDistinct {
                    "DISTINCT "
                } else {
                    ""
                };
                let (value, kind) = self.fold_value(f, value, kind);
                // SQL Server takes neither a query nor columns of both rows inside an aggregate.
                let mut mixed = self.has_query(of, &child) || value.s.contains("(SELECT ");
                if mixed && d == MySql57 {
                    let mut own = false;
                    walk(of, &mut |n| {
                        if let Node::Col { slot, .. } = n {
                            own |= matches!(child.slots.get(*slot), Some((_, Slot::Table(..))));
                        }
                    });
                    if !own || value.s.contains("`input`.") || value.s.contains("`groups`.") {
                        return Err("MySQL 5.7 cannot fold a value that is looked up".into());
                    }
                }
                walk(of, &mut |n| mixed |= matches!(n, Node::Outer(_)));
                let s = if foreign(&value.s, &child) || mixed && d == SqlServer {
                    if d == MySql57 {
                        return Err(
                            "MySQL 5.7 cannot fold a value that is not of the folded table".into(),
                        );
                    }
                    let l = d.name(&self.unique("list"));
                    format!(
                        "(SELECT {word}({distinct}{l}.item) FROM (SELECT {} AS item{from}{w}) AS {l})",
                        value.s
                    )
                } else {
                    format!("(SELECT {word}({distinct}{}){from}{w})", value.s)
                };
                Ok((S::atom(s), kind))
            }
        }
    }
    /// What goes inside SUM, AVG, COUNT, and the kind of number that comes out.
    fn fold_value(&self, f: AggFunc, v: S, k: Num) -> (S, Num) {
        match f {
            AggFunc::Count | AggFunc::CountDistinct => (v, Num::Int),
            AggFunc::Sum => match (self.d, k) {
                (SqlServer, Num::Int) => (S::atom(format!("CAST({} AS bigint)", v.s)), Num::Int),
                (SqlServer, Num::Dec(_, s)) => (v, Num::Dec(38, s)),
                (_, Num::Dec(_, s)) => (v, Num::Dec(65, s)),
                (_, k) => (v, unclean(k)),
            },
            AggFunc::Avg => {
                let k2 = if self.d == Postgres && !matches!(k, Num::Float { .. }) {
                    Num::Dec(1000, 99)
                } else {
                    FLOAT
                };
                (self.to_float((v, k)), k2)
            }
            _ => (v, k),
        }
    }
    fn distinct_key(&self, s: S, ty: Ty) -> S {
        match (ty, self.d) {
            (Ty::Text, Sqlite) => S::atom(format!("LOWER({})", s.s)),
            (Ty::Text, _) => self.lower(s),
            (Ty::DateTime, Sqlite) if s.s.starts_with("datetime(") => s,
            (Ty::DateTime, Sqlite) => S::atom(format!("datetime({})", s.s)),
            _ => s,
        }
    }
    /// Distinct items joined with ", ". `inner` is what follows FROM; `place` orders them, else the items do.
    fn join_text(&self, inner: &str, item: &S, place: Option<String>) -> S {
        let d = self.d;
        let by = self.distinct_key(item.clone(), Ty::Text).s;
        let show = if by == item.s {
            item.s.clone()
        } else {
            format!("MIN({})", item.s)
        };
        let order = match place {
            Some(p) => format!("MIN({p})"),
            None if d == SqlServer && !self.opts.case_sensitive => d.text_order(item).s,
            None => d.text_order(&S::atom(format!("MIN({})", item.s))).s,
        };
        let l = d.name(&self.unique("items"));
        S::atom(match d {
            SqlServer => format!(
                "STUFF((SELECT ', ' + {show} FROM {inner} GROUP BY {by} ORDER BY {order} \
                 FOR XML PATH(''), TYPE).value('.', 'nvarchar(max)'), 1, 2, '')"
            ),
            Postgres => format!(
                "(SELECT STRING_AGG({l}.item, ', ' ORDER BY {l}.place) FROM (SELECT {show} AS item, \
                 {order} AS place FROM {inner} GROUP BY {by}) AS {l})"
            ),
            Sqlite => format!(
                "(SELECT GROUP_CONCAT({l}.item, ', ' ORDER BY {l}.place) FROM (SELECT {show} AS item, \
                 {order} AS place FROM {inner} GROUP BY {by}) AS {l})"
            ),
            _ => format!(
                "(SELECT GROUP_CONCAT({l}.item ORDER BY {l}.place SEPARATOR ', ') FROM (SELECT MIN({}) AS item, \
                 {order} AS place FROM {inner} GROUP BY {by}) AS {l})",
                item.s
            ),
        })
    }

    // ---- the statement ----
    fn from_param(&self) -> S {
        S::atom(match self.d {
            SqlServer => "@P1".into(),
            Postgres => "CAST($1 AS date)".into(),
            Sqlite => "?1".into(),
            _ => format!("{}.from_date", self.d.name("input")),
        })
    }
    fn to_param(&self) -> S {
        S::atom(match self.d {
            SqlServer => "@P2".into(),
            Postgres => "CAST($2 AS date)".into(),
            Sqlite => "?2".into(),
            _ => format!("{}.to_date", self.d.name("input")),
        })
    }
    /// The days asked for, as a table with `report_date`.
    fn days_table(&self) -> String {
        let (f, t) = (self.from_param(), self.to_param());
        match self.d {
            Sqlite => format!(
                "report_days(report_date) AS (\n    SELECT date({0}) WHERE date({0}) <= date({1})\n    UNION ALL\n    \
                 SELECT date(report_date, '+1 day') FROM report_days WHERE report_date < date({1})\n)",
                f.s, t.s
            ),
            Postgres => format!(
                "report_days AS (\n    SELECT CAST(GENERATE_SERIES({}, {}, INTERVAL '1 day') AS date) AS report_date\n)",
                f.s, t.s
            ),
            SqlServer => {
                // TOP stops counting at the last day.
                format!(
                    "digits AS (\n    SELECT n FROM (VALUES (0), (1), (2), (3), (4), (5), (6), (7), (8), (9)) AS v(n)\n),\n\
                     report_days AS (\n    SELECT TOP (CASE WHEN {0} <= {1} THEN DATEDIFF(day, {0}, {1}) + 1 ELSE 0 END)\n        \
                     DATEADD(day, ROW_NUMBER() OVER (ORDER BY (SELECT NULL)) - 1, {0}) AS report_date\n    \
                     FROM digits AS a CROSS JOIN digits AS b CROSS JOIN digits AS c CROSS JOIN digits AS d\n)",
                    f.s, t.s
                )
            }
            _ => {
                let digits = "(SELECT 0 AS n UNION ALL SELECT 1 UNION ALL SELECT 2 UNION ALL SELECT 3 UNION ALL SELECT 4 \
                              UNION ALL SELECT 5 UNION ALL SELECT 6 UNION ALL SELECT 7 UNION ALL SELECT 8 UNION ALL SELECT 9)";
                format!(
                    "(\n    SELECT a.n + 10 * b.n + 100 * c.n + 1000 * d.n AS n\n    FROM {digits} AS a\n    CROSS JOIN {digits} AS b\n    \
                     CROSS JOIN {digits} AS c\n    CROSS JOIN {digits} AS d\n)"
                )
            }
        }
    }
    /// Conditions for the days nobody works, and the last working day before `d`.
    fn working(&self, day: &S) -> Res<(Option<String>, S)> {
        let off = &self.opts.weekly_off;
        let all = [
            Weekday::Mon,
            Weekday::Tue,
            Weekday::Wed,
            Weekday::Thu,
            Weekday::Fri,
            Weekday::Sat,
            Weekday::Sun,
        ];
        if all.iter().all(|w| off.contains(w)) {
            return Err("every day of the week is a day off".into());
        }
        let wd = self.d.weekday(day);
        // How far back the last working day lies, by the weekday of the report date.
        let back = |w: usize| {
            (1..=7)
                .find(|k| !off.contains(&all[(w + 7 - k) % 7]))
                .unwrap()
        };
        let mut whens = String::new();
        for w in 0..7 {
            if !off.contains(&all[w]) && back(w) != 1 {
                let to = self
                    .d
                    .add_days(day, &S::new(7, format!("-{}", back(w))), false);
                whens += &format!(" WHEN {} = {w} THEN {}", wd.wrap(5), to.s);
            }
        }
        // Holidays: the working days after them, one by one.
        let e = eval::Opts {
            weekly_off: off.clone(),
            holidays: self.opts.holidays.clone(),
            dates: None,
        };
        let mut special: Vec<(NaiveDate, NaiveDate)> = vec![];
        for h in &self.opts.holidays {
            if let Some(next) = h.iter_days().skip(1).take(800).find(|d| e.works(*d)) {
                if let Some(prev) = e.day_before(next) {
                    if !special.iter().any(|s| s.0 == next) {
                        special.push((next, prev));
                    }
                }
            }
        }
        special.sort();
        let holiday: String = special
            .iter()
            .map(|(n, p)| {
                format!(
                    " WHEN {} = {} THEN {}",
                    day.wrap(5),
                    self.d.date(*n),
                    self.d.date(*p)
                )
            })
            .collect();
        let yesterday = self.d.add_days(day, &S::new(7, "-1"), false);
        let whens = holiday + &whens;
        let first = if whens.is_empty() {
            yesterday
        } else {
            S::atom(format!("CASE{whens} ELSE {} END", yesterday.s))
        };
        let mut works = vec![];
        let days_off: Vec<String> = (0..7)
            .filter(|&w| off.contains(&all[w]))
            .map(|w| w.to_string())
            .collect();
        if !days_off.is_empty() {
            works.push(format!("{} NOT IN ({})", wd.wrap(5), days_off.join(", ")));
        }
        if !self.opts.holidays.is_empty() {
            let mut h = self.opts.holidays.clone();
            h.sort();
            h.dedup();
            let l: Vec<String> = h.iter().map(|d| self.d.date(*d)).collect();
            works.push(format!("{} NOT IN ({})", day.wrap(5), l.join(", ")));
        }
        Ok(((!works.is_empty()).then(|| works.join(" AND ")), first))
    }

    pub fn statement(
        &self,
        rule: &TRule,
        fields: &[TExpr],
        headings: &[String],
        about: &[String],
    ) -> Res<Query> {
        let d = self.d;
        let mut ctes: Vec<String> = vec![];
        for n in [
            "l",
            "input",
            "report_days",
            "nums",
            "lines",
            "numbered",
            "groups",
            "digits",
            "place",
            "item",
        ] {
            self.used.borrow_mut().insert(n.into());
        }
        // FROM, joins, days.
        let base_name = &self.ctx.db.tables[rule.table].name;
        let base = d.name(&self.unique(short(base_name)));
        let mut fr = Fr {
            slots: vec![(rule.table, Slot::Table(base.clone(), false))],
            date: None,
            parent: None,
            groups: None,
        };
        let mut from = String::new();
        if d.mysql() {
            from += "\nFROM (SELECT CAST(? AS DATE) AS from_date, CAST(? AS DATE) AS to_date) AS `input`";
            from += &format!("\nJOIN {} AS {base}", d.table(base_name));
        } else {
            from += &format!("\nFROM {} AS {base}", d.table(base_name));
        }
        let mut wheres: Vec<String> = vec![];
        let calendar = rule
            .day
            .as_ref()
            .is_some_and(|(_, w)| !matches!(w, Window::Same | Window::Offset(_)));
        // The report date is known once the tables its date needs are there. A calendar comes as late
        // as it can, so that lookups are made once per row and not once per day.
        let mut place_at = rule.day.as_ref().map(|(e, _)| highest_slot(e));
        let first_use = rule.joins.iter().position(join_uses_date);
        if let Some(at) = &mut place_at {
            if first_use.is_some_and(|u| u < *at) {
                return Err("a lookup needs the report date before it is known".into());
            }
            if calendar {
                *at = first_use.unwrap_or(rule.joins.len());
            }
        } else {
            fr.date = Some(self.to_param());
            if d == Postgres {
                // It must know the type of every parameter, so every parameter has to be used.
                wheres.push(format!("{} IS NOT NULL", self.from_param().s));
            }
        }
        for k in 0..=rule.joins.len() {
            if place_at == Some(k) {
                let (date, window) = rule.day.as_ref().unwrap();
                let (table, w) = self.window(date, window, &mut fr, &mut ctes)?;
                from += &table;
                wheres.extend(w);
            }
            if let Some(j) = rule.joins.get(k) {
                let (s, w) = self.join(j, &mut fr)?;
                from += &s;
                wheres.extend(w);
            }
        }
        let f = self.pred(&rule.filter, true, &fr)?;
        if f != truth(true) {
            // One condition per line reads better.
            if let (TPred::All(v), true) = (&rule.filter, f.p == 2) {
                for p in v {
                    let s = self.pred(p, true, &fr)?;
                    if s != truth(true) {
                        wheres.push(s.wrap(2));
                    }
                }
            } else {
                wheres.push(f.wrap(2));
            }
        }
        let mut columns: Vec<String> = vec![];
        let mut seen = HashSet::new();
        let mut heading = |want: &str| {
            let base = want
                .chars()
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect::<String>();
            let base = if base.trim().is_empty() {
                "column".into()
            } else {
                base
            };
            let mut n = base.clone();
            let mut i = 1;
            while !seen.insert(n.to_lowercase()) {
                i += 1;
                n = format!("{base} ({i})");
            }
            n
        };
        if self.opts.report_date {
            columns.push(heading("report date"));
        }
        for h in headings {
            columns.push(heading(h));
        }

        let out;
        let body;
        if rule.group_by.is_empty() {
            let h = self.pred(&rule.having, true, &fr)?;
            if h != truth(true) {
                wheres.push(h.wrap(2));
            }
            out = fr;
            body = from + &where_lines(&wheres, "");
        } else {
            let (g, b) = self.group(rule, fields, headings, &fr, from, wheres, &mut ctes)?;
            out = g;
            let h = self.pred(&rule.having, true, &out)?;
            body = b + &where_lines(&if h == truth(true) { vec![] } else { vec![h.s] }, "");
        }
        let date = out.date.clone().unwrap();
        let mut list = vec![];
        if self.opts.report_date {
            list.push(date.clone());
        }
        for e in fields {
            list.push(self.clean(e, &out)?);
        }
        if list.is_empty() {
            list.push(S::atom("1"));
            columns.push("column".into());
        }
        let list: Vec<String> = list
            .iter()
            .zip(&columns)
            .map(|(s, c)| format!("    {} AS {}", s.s, d.name(c)))
            .collect();
        let mut order = vec![];
        if rule.day.is_some() {
            order.push((date, false));
        }
        for (e, desc) in &rule.order_by {
            if !no_columns(e) && !(rule.day.is_none() && only_report_date(e)) {
                order.push((self.order_key(e, &out)?, *desc));
            }
        }
        if rule.group_by.is_empty() {
            let notes = self.notes.borrow().clone();
            order.extend(self.pick_order(rule.table, &base, &[])?);
            *self.notes.borrow_mut() = notes;
        } else {
            for (i, e) in rule.group_by.iter().enumerate() {
                if !no_columns(e) {
                    let k = TExpr {
                        ty: e.ty,
                        node: Node::Key(i),
                    };
                    order.push((self.order_key(&k, &out)?, false));
                }
            }
        }
        let order = self.order_by(&order);
        let mut sql = String::new();
        for a in about {
            for line in a.lines() {
                let clean: String = line
                    .chars()
                    .map(|c| if c.is_control() || c == '?' { ' ' } else { c })
                    .collect();
                sql += &format!("-- {}\n", clean.trim_end_matches('\\'));
            }
        }
        if !ctes.is_empty() {
            let rec = if d == Sqlite && calendar {
                " RECURSIVE"
            } else {
                ""
            };
            sql += &format!("WITH{rec} {}\n", ctes.join(",\n"));
        }
        sql += &format!("SELECT\n{}{body}", list.join(",\n"));
        if !order.is_empty() {
            sql += &format!("\nORDER BY {order}");
        }
        Ok(Query {
            sql,
            columns,
            notes: self.notes.borrow().iter().cloned().collect(),
        })
    }
    /// The column a day is worked out of, and how a day looks in it: `20260601` as a number, or a text
    /// when all texts read are days of one form.
    #[allow(clippy::type_complexity)]
    fn stored_day(&self, date: &TExpr, fr: &Fr) -> Res<Option<(S, fn(Dialect, &S) -> S)>> {
        let mut e = date;
        while let Node::Cast(x) = &e.node {
            e = x;
        }
        let Node::Col { slot, col } = &e.node else {
            return Ok(None);
        };
        let table = fr.slots[*slot].0;
        let write: fn(Dialect, &S) -> S = match e.ty {
            Ty::Int | Ty::Num => Dialect::day_number,
            Ty::Text => {
                let f = self.facts(table, *col);
                let write: fn(Dialect, &S) -> S = match f.forms {
                    [true, false, false] => Dialect::day_text,
                    [false, true, false] => Dialect::day_digits,
                    _ => return Ok(None),
                };
                if f.loose {
                    return Ok(None);
                }
                let t = &self.ctx.db.tables[table];
                self.note(format!(
                    "Relies on `{}` of `{}` being written like {} (true for all {} rows read).",
                    t.columns[*col].name,
                    t.name,
                    if f.forms[0] { "2026-06-01" } else { "20260601" },
                    t.rows
                ));
                write
            }
            _ => return Ok(None),
        };
        Ok(Some((self.raw(*slot, *col, fr), write)))
    }
    /// Which rows belong to which report date. Sets the frame's date; returns a join and conditions.
    fn window(
        &self,
        date: &TExpr,
        w: &Window,
        fr: &mut Fr,
        ctes: &mut Vec<String>,
    ) -> Res<(String, Vec<String>)> {
        let d = self.d;
        let x = self.moment(date, fr)?;
        if nothing(&x) {
            return Err("no date was read in the column the report date comes from".into());
        }
        let (from, to) = (self.from_param(), self.to_param());
        let plus =
            |s: &S, k: i32| d.add_days(s, &S::new(if k < 0 { 7 } else { 9 }, k.to_string()), false);
        // Always up to the start of the day after: a day may be stored with a time.
        let until = |s: &S| format!("{} < {}", x.wrap(6), plus(s, 1).wrap(6));
        let since = |s: &S| format!("{} >= {}", x.wrap(6), s.wrap(6));
        // Where the day is worked out of the column, the column itself is held to the period too,
        // so that an index on it is of use.
        let stored = self.stored_day(date, fr)?;
        let near = |sign: &str, s: &S| {
            stored
                .iter()
                .map(|(col, write)| format!("{} {sign} {}", col.s, write(d, s).s))
                .collect::<Vec<_>>()
        };
        let all_since = |s: &S| [near(">=", s), vec![since(s)]].concat();
        let all_until = |s: &S| [near("<", &plus(s, 1)), vec![until(s)]].concat();
        if let Window::Same | Window::Offset(_) = w {
            let k = if let Window::Offset(k) = w { *k } else { 0 };
            let timed = match &date.node {
                Node::Col { slot, col } => self.timed(fr.slots[*slot].0, *col),
                Node::Cast(x) if x.ty == Ty::DateTime => true,
                _ => date.ty == Ty::DateTime,
            };
            let day = if timed { d.day(&x) } else { x.clone() };
            fr.date = Some(plus(&day, -k));
            return Ok((
                String::new(),
                [all_since(&plus(&from, k)), all_until(&plus(&to, k))].concat(),
            ));
        }
        let (table, day) = if d.mysql() {
            (
                format!("\nJOIN {} AS `nums` ON", self.days_table()),
                S::atom("DATE_ADD(`input`.from_date, INTERVAL `nums`.n DAY)"),
            )
        } else {
            ctes.push(self.days_table());
            (
                "\nJOIN report_days ON".into(),
                S::atom("report_days.report_date"),
            )
        };
        let mut on: Vec<String> = vec![];
        if d.mysql() {
            on.push("`nums`.n <= DATEDIFF(`input`.to_date, `input`.from_date)".into());
        }
        let mut wheres: Vec<String> = vec![];
        let month_end = |s: &S| format!("{} < {}", x.wrap(6), d.next_month_start(s).wrap(6));
        match w {
            Window::SameMonth => {
                on.push(since(&d.month_start(&day)));
                on.push(month_end(&day));
                wheres.extend(all_since(&d.month_start(&from)));
                wheres.extend(near("<", &d.next_month_start(&to)));
                wheres.push(month_end(&to));
            }
            Window::MonthToDate => {
                on.push(since(&d.month_start(&day)));
                on.push(until(&day));
                wheres.extend(all_since(&d.month_start(&from)));
                wheres.extend(all_until(&to));
            }
            Window::UpTo => {
                on.push(until(&day));
                wheres.extend(all_until(&to));
            }
            Window::PreviousWorkingDays => {
                let (works, first) = self.working(&day)?;
                on.extend(works);
                on.push(since(&first));
                on.push(until(&plus(&day, -1)));
                let back = 7 * (self.opts.holidays.len() as i32 + 1);
                wheres.extend(all_since(&plus(&from, -back)));
                wheres.extend(all_until(&plus(&to, -1)));
            }
            _ => unreachable!("handled above"),
        }
        fr.date = Some(day);
        Ok((format!("{table} {}", on.join("\n  AND ")), wheres))
    }
    /// Rows first (`lines`), then one row per group (`groups`).
    #[allow(clippy::too_many_arguments)]
    fn group(
        &self,
        rule: &TRule,
        fields: &[TExpr],
        headings: &[String],
        fr: &Fr,
        from: String,
        wheres: Vec<String>,
        ctes: &mut Vec<String>,
    ) -> Res<(Fr<'static>, String)> {
        let d = self.d;
        let mut taken: HashSet<String> = ["report_date", "row_no"].map(String::from).into();
        let mut names: Vec<String> = vec![];
        let mut lines: Vec<String> =
            vec![format!("    {} AS report_date", fr.date.clone().unwrap().s)];
        let mut groups = vec!["report_date".to_string()];
        let mut by = vec!["report_date".to_string()];
        let mut sql = GroupSql::default();
        for (i, k) in rule.group_by.iter().enumerate() {
            let want = fields
                .iter()
                .position(|f| f.node == Node::Key(i))
                .map(|p| headings[p].clone())
                .or_else(|| self.column_name(k, fr))
                .unwrap_or_else(|| format!("key {}", i + 1));
            let name = d.name(&unique_in(&mut taken, &want));
            let (v, kind) = match k.ty {
                Ty::Text | Ty::Null | Ty::Date => (self.clean(k, fr)?, Num::Int),
                Ty::DateTime => (self.key(k, fr)?, Num::Int),
                Ty::Bool => (self.val(k, fr)?, Num::Int),
                _ => {
                    let (s, n) = self.num(k, fr)?;
                    let kind = match n {
                        Num::Dec(p, s) => Num::Dec(p, s.min(6)),
                        Num::Float { .. } => Num::Float { clean: true },
                        n => n,
                    };
                    let key = self.num_key((s, n));
                    // MySQL makes two groups of 0 and -0.
                    match n {
                        Num::Float { .. } if d.mysql() => {
                            (S::new(6, format!("{} + 0", key.wrap(6))), kind)
                        }
                        _ => (key, kind),
                    }
                }
            };
            lines.push(format!("    {} AS {name}", v.s));
            let key = self.distinct_key(S::atom(name.clone()), k.ty).s;
            if key == name {
                groups.push(name.clone());
            } else {
                groups.push(format!("MIN({name}) AS {name}"));
            }
            by.push(key);
            names.push(name.clone());
            sql.keys
                .push((S::atom(format!("{}.{name}", d.name("groups"))), kind));
        }
        // Every different fold becomes one column.
        let mut folds: Vec<TExpr> = vec![];
        let mut collect = |e: &TExpr| {
            walk_expr(e, &mut |x| {
                if matches!(x.node, Node::Fold { .. }) && !folds.contains(x) {
                    folds.push(x.clone());
                }
            })
        };
        fields.iter().for_each(&mut collect);
        rule.order_by.iter().for_each(|(e, _)| collect(e));
        walk_pred(&rule.having, &mut collect);
        let mut numbered: Vec<String> = vec![];
        let mut row_no = false;
        for e in folds {
            let Node::Fold { f, of, filter } = &e.node else {
                unreachable!("only folds were kept")
            };
            let word = match f {
                AggFunc::Sum => "total",
                AggFunc::Count | AggFunc::CountDistinct => "count",
                AggFunc::Min => "least",
                AggFunc::Max => "most",
                AggFunc::Avg => "average",
                AggFunc::First => "first",
                AggFunc::Last => "last",
                AggFunc::JoinText => "all",
            };
            let col = self.column_name(of, fr).unwrap_or_else(|| "rows".into());
            let raw_name = d.name(&unique_in(&mut taken, &col));
            let name = d.name(&unique_in(&mut taken, &format!("{word} {col}")));
            let counted = *f == AggFunc::Count && of.constant().is_some_and(|v| !blank(v));
            let (v, k) = if counted {
                (S::atom("1"), Num::Int)
            } else if of.ty.is_number() {
                self.num(of, fr)?
            } else {
                (self.clean(of, fr)?, Num::Int)
            };
            let test = self.pred(filter, true, fr)?;
            let cased = if test == truth(true) {
                v.s
            } else {
                format!("CASE WHEN {} THEN {} END", test.s, v.s)
            };
            lines.push(format!("    {cased} AS {raw_name}"));
            let x = S::atom(raw_name.clone());
            let ordered_text = matches!(f, AggFunc::Min | AggFunc::Max) && of.ty == Ty::Text;
            let kind = match f {
                AggFunc::JoinText if !d.mysql() => {
                    let g = d.name("groups");
                    let mut same = vec!["l.report_date = ".to_string() + &g + ".report_date"];
                    for ((s, _), (k, col)) in sql.keys.iter().zip(rule.group_by.iter().zip(&names))
                    {
                        let l = self.distinct_key(S::atom(format!("l.{col}")), k.ty).s;
                        let r = self.distinct_key(s.clone(), k.ty).s;
                        same.push(format!(
                            "({l} = {r} OR l.{col} IS NULL AND {} IS NULL)",
                            s.s
                        ));
                    }
                    same.push(format!("l.{raw_name} IS NOT NULL"));
                    let inner = format!("lines AS l WHERE {}", same.join(" AND "));
                    let s = self.join_text(&inner, &S::atom(format!("l.{raw_name}")), None);
                    sql.folds.push((e.clone(), s, Num::Int));
                    continue;
                }
                AggFunc::JoinText => {
                    groups.push(format!(
                        "GROUP_CONCAT(DISTINCT {} ORDER BY {} SEPARATOR ', ') AS {name}",
                        x.s,
                        d.text_order(&x).s
                    ));
                    Num::Int
                }
                AggFunc::Min | AggFunc::Max if ordered_text && d == MySql57 => {
                    let m = if *f == AggFunc::Min { "MIN" } else { "MAX" };
                    groups.push(format!(
                        "CONVERT({m}({}) USING utf8mb4) AS {name}",
                        d.text_order(&x).s
                    ));
                    Num::Int
                }
                AggFunc::First | AggFunc::Last if d == MySql57 => {
                    return Err("MySQL 5.7 cannot take the first or last row of a group".into())
                }
                AggFunc::First | AggFunc::Last | AggFunc::Min | AggFunc::Max
                    if ordered_text || matches!(f, AggFunc::First | AggFunc::Last) =>
                {
                    let place = d.name(&unique_in(
                        &mut taken,
                        &format!("place {}", numbered.len() + 1),
                    ));
                    let mut order = vec![];
                    if ordered_text {
                        order.push((
                            S::atom(format!("CASE WHEN {} IS NULL THEN 1 ELSE 0 END", x.s)),
                            false,
                        ));
                        order.push((d.text_order(&x), *f == AggFunc::Max));
                    } else {
                        row_no = true;
                        if test != truth(true) {
                            let skip = d.name(&unique_in(&mut taken, "skip"));
                            lines.push(format!(
                                "    CASE WHEN {} THEN 0 ELSE 1 END AS {skip}",
                                test.s
                            ));
                            order.push((S::atom(skip), false));
                        }
                        order.push((S::atom("row_no"), *f == AggFunc::Last));
                    }
                    numbered.push(format!(
                        "ROW_NUMBER() OVER (PARTITION BY {} ORDER BY {}) AS {place}",
                        by.join(", "),
                        self.order_by(&order)
                    ));
                    groups.push(format!(
                        "MAX(CASE WHEN {place} = 1 THEN {} END) AS {name}",
                        x.s
                    ));
                    k
                }
                AggFunc::Count | AggFunc::CountDistinct => {
                    let distinct = if *f == AggFunc::Count {
                        x.s.clone()
                    } else if of.ty.is_number() {
                        format!("DISTINCT {}", self.num_key((x, k)).s)
                    } else {
                        format!("DISTINCT {}", self.distinct_key(x, of.ty).s)
                    };
                    groups.push(format!("COUNT({distinct}) AS {name}"));
                    Num::Int
                }
                _ => {
                    let m = match f {
                        AggFunc::Sum => "SUM",
                        AggFunc::Avg => "AVG",
                        AggFunc::Min => "MIN",
                        _ => "MAX",
                    };
                    let (x, k) = self.fold_value(*f, x, k);
                    groups.push(format!("{m}({}) AS {name}", x.s));
                    k
                }
            };
            sql.folds.push((
                e.clone(),
                S::atom(format!("{}.{name}", d.name("groups"))),
                kind,
            ));
        }
        if row_no {
            let Slot::Table(base, _) = &fr.slots[0].1 else {
                unreachable!("the rule's table")
            };
            let o = self.order_by(&self.pick_order(rule.table, base, &[])?);
            let o = match (o.is_empty(), d) {
                (true, SqlServer) => "ORDER BY (SELECT NULL)".into(),
                (true, _) => String::new(),
                _ => format!("ORDER BY {o}"),
            };
            lines.push(format!("    ROW_NUMBER() OVER ({o}) AS row_no"));
        }
        let lines_sql = format!(
            "SELECT\n{}{}{}",
            lines.join(",\n"),
            from,
            where_lines(&wheres, "")
        );
        let source = |t: &str| {
            if numbered.is_empty() {
                t.to_string()
            } else {
                format!("(SELECT *, {} FROM {t}) AS numbered", numbered.join(", "))
            }
        };
        let groups_sql = |t: String| {
            format!(
                "SELECT\n    {}\nFROM {t}\nGROUP BY {}",
                groups.join(",\n    "),
                by.join(", ")
            )
        };
        let mut g = Fr {
            slots: vec![],
            date: Some(S::atom(format!("{}.report_date", d.name("groups")))),
            parent: None,
            groups: None,
        };
        g.groups = Some(sql);
        let body = if d.mysql() {
            let lines = format!("(\n    {}\n) AS `lines`", indent(&lines_sql, "    "));
            format!(
                "\nFROM (\n    {}\n) AS `groups`",
                indent(&groups_sql(source(&lines)), "    ")
            )
        } else {
            ctes.push(format!("lines AS (\n    {}\n)", indent(&lines_sql, "    ")));
            ctes.push(format!(
                "{} AS (\n    {}\n)",
                d.name("groups"),
                indent(&groups_sql(source("lines")), "    ")
            ));
            format!("\nFROM {}", d.name("groups"))
        };
        Ok((g, body))
    }
    fn column_name(&self, e: &TExpr, fr: &Fr) -> Option<String> {
        let mut name = None;
        walk(e, &mut |n| {
            if let (Node::Col { slot, col }, None) = (n, &name) {
                if let Some((t, _)) = fr.slots.get(*slot) {
                    name = Some(self.ctx.db.tables[*t].columns[*col].name.clone());
                }
            }
        });
        name
    }
}

fn where_lines(w: &[String], ind: &str) -> String {
    let mut seen = HashSet::new();
    let w: Vec<&String> = w.iter().filter(|s| seen.insert(s.as_str())).collect();
    if w.is_empty() {
        return String::new();
    }
    format!(
        "\n{ind}WHERE {}",
        w.iter()
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join(&format!("\n{ind}  AND "))
    )
}
/// Nothing in it changes from row to row, which ORDER BY does not take.
fn fixed(s: &str) -> bool {
    let bare: String = s.split('\'').step_by(2).collect();
    !bare.contains(['[', '"', '`']) && !bare.contains("report_date") && !bare.contains("row_no")
}
/// An aggregate of nothing but the outer row's columns belongs to the outer query in SQL, and would
/// make one row of it. Asked of the text, because writing can drop a column that cannot matter.
fn foreign(value: &str, child: &Fr) -> bool {
    !fixed(value)
        && !child.slots.iter().any(|(_, s)| match s {
            Slot::Table(alias, _) | Slot::Inline { alias, .. } => {
                value.contains(&format!("{alias}."))
            }
        })
}
/// `NULL` or `CAST(NULL AS ...)`.
fn nothing(s: &S) -> bool {
    s.s == "NULL"
        || s.s
            .strip_prefix("CAST(NULL AS ")
            .is_some_and(|t| !t.contains([' ', '|', '=']))
}
fn truth(b: bool) -> S {
    S::new(4, if b { "1 = 1" } else { "1 = 0" })
}
fn unclean(k: Num) -> Num {
    match k {
        Num::Float { .. } => FLOAT,
        k => k,
    }
}
fn widest(a: Option<Num>, b: Num) -> Num {
    match (a, b) {
        (None, b) => b,
        (Some(Num::Float { clean: a }), Num::Float { clean: b }) => Num::Float { clean: a && b },
        // An exact number in a column of binary ones becomes the nearest binary one.
        (Some(Num::Float { clean }), Num::Dec(_, s))
        | (Some(Num::Dec(_, s)), Num::Float { clean }) => Num::Float {
            clean: clean && s <= 6,
        },
        (Some(Num::Float { clean }), _) | (Some(_), Num::Float { clean }) => Num::Float { clean },
        (Some(Num::Dec(p1, s1)), Num::Dec(p2, s2)) => {
            let s = s1.max(s2);
            Num::Dec((p1 - s1.min(p1)).max(p2 - s2.min(p2)) + s, s)
        }
        (Some(Num::Dec(p, s)), Num::Int) | (Some(Num::Int), Num::Dec(p, s)) => {
            Num::Dec((p - s.min(p)).max(10) + s, s)
        }
        (Some(Num::Int), Num::Int) => Num::Int,
    }
}
fn number_literal(v: &Value) -> Res<(S, Num)> {
    let text = match v {
        Value::Bool(b) => (*b as u8).to_string(),
        Value::Int(i) => i.to_string(),
        Value::Num(x) if x.is_finite() => format!("{x}"),
        _ => return Err("no such number".into()),
    };
    let digits = text.trim_start_matches('-');
    let kind = match (v, digits.split_once('.')) {
        (Value::Num(x), None) if x.abs() < 1e9 => Num::Dec(10, 0),
        (Value::Num(_), None) => Num::Dec(digits.len() as u32, 0),
        (_, Some((a, b))) => {
            if a.len() + b.len() > 38 {
                return Err("a number with too many digits".into());
            }
            Num::Dec(
                (a.trim_start_matches('0').len() + b.len()) as u32,
                b.len() as u32,
            )
        }
        _ => Num::Int,
    };
    Ok((
        S::new(if text.starts_with('-') { 7 } else { 9 }, text),
        kind,
    ))
}
fn map_test(of: &TExpr, k: &Value) -> TPred {
    if blank(k) {
        TPred::Blank(of.clone())
    } else {
        TPred::In {
            of: of.clone(),
            values: vec![k.clone()],
        }
    }
}
/// Every node that is read in the frame the expression stands in; inside a fold, only what is
/// read from outside it.
fn walk<'e>(e: &'e TExpr, f: &mut dyn FnMut(&'e Node)) {
    walk_expr(e, &mut |x| f(&x.node))
}
fn walk_expr<'e>(e: &'e TExpr, f: &mut dyn FnMut(&'e TExpr)) {
    f(e);
    match &e.node {
        Node::Cast(x) => walk_expr(x, f),
        Node::Call { args, .. } => args.iter().for_each(|a| walk_expr(a, f)),
        Node::Child {
            of, filter, over, ..
        } => {
            outer_parts(of, f);
            walk_pred_outer(filter, f);
            walk_over(over, f);
        }
        Node::Case { when, otherwise } => {
            for (p, x) in when {
                walk_pred(p, f);
                walk_expr(x, f);
            }
            walk_expr(otherwise, f);
        }
        Node::Map { of, otherwise, .. } => {
            walk_expr(of, f);
            walk_expr(otherwise, f);
        }
        Node::Fold { .. } | Node::Outer(_) | Node::Col { .. } => {}
        Node::Const(_) | Node::ReportDate | Node::Key(_) => {}
    }
}
fn walk_over<'e>(o: &'e TOver, f: &mut dyn FnMut(&'e TExpr)) {
    o.on.iter().for_each(|(_, _, e)| walk_expr(e, f));
    for j in &o.joins {
        j.on.iter().for_each(|(_, _, e)| outer_parts(e, f));
        walk_pred_outer(&j.filter, f);
    }
    o.order_by.iter().for_each(|(e, _)| outer_parts(e, f));
}
/// The parts of an inner expression that belong to the frame around it.
fn outer_parts<'e>(e: &'e TExpr, f: &mut dyn FnMut(&'e TExpr)) {
    let mut found = vec![];
    walk_expr(e, &mut |x| {
        if let Node::Outer(y) = &x.node {
            found.push(&**y);
        }
    });
    found.into_iter().for_each(|x| walk_expr(x, f));
}
fn walk_pred_outer<'e>(p: &'e TPred, f: &mut dyn FnMut(&'e TExpr)) {
    let mut found = vec![];
    walk_pred(p, &mut |x| {
        if let Node::Outer(y) = &x.node {
            found.push(&**y);
        }
    });
    found.into_iter().for_each(|x| walk_expr(x, f));
}
fn walk_pred<'e>(p: &'e TPred, f: &mut dyn FnMut(&'e TExpr)) {
    match p {
        TPred::True | TPred::False => {}
        TPred::All(v) | TPred::Any(v) => v.iter().for_each(|p| walk_pred(p, f)),
        TPred::Not(p) => walk_pred(p, f),
        TPred::Cmp { left, right, .. } => {
            walk_expr(left, f);
            walk_expr(right, f);
        }
        TPred::In { of, .. } | TPred::StartsWith { of, .. } | TPred::Contains { of, .. } => {
            walk_expr(of, f)
        }
        TPred::Blank(e) => walk_expr(e, f),
        TPred::Exists { over, filter } => {
            walk_over(over, f);
            walk_pred_outer(filter, f);
        }
    }
}
/// How many joins must be there before the expression can be read.
fn highest_slot(e: &TExpr) -> usize {
    let mut n = 0;
    walk(e, &mut |x| {
        if let Node::Col { slot, .. } = x {
            n = n.max(*slot);
        }
    });
    n
}
/// Nothing but the report date and constants.
fn only_report_date(e: &TExpr) -> bool {
    let mut only = true;
    walk(e, &mut |x| {
        only &= matches!(
            x,
            Node::Const(_) | Node::Call { .. } | Node::Cast(_) | Node::ReportDate
        )
    });
    only
}
fn no_columns(e: &TExpr) -> bool {
    let mut none = true;
    walk(e, &mut |x| {
        if !matches!(x, Node::Const(_) | Node::Call { .. } | Node::Cast(_)) {
            none = false;
        }
    });
    none
}
fn join_uses_date(j: &TJoin) -> bool {
    let mut yes = false;
    let mut look = |e: &TExpr| yes |= matches!(e.node, Node::ReportDate);
    j.on.iter().for_each(|(_, _, e)| walk_expr(e, &mut look));
    walk_pred(&j.filter, &mut look);
    yes
}
fn unique_in(used: &mut HashSet<String>, want: &str) -> String {
    let base: String = want
        .chars()
        .map(|c| if c.is_control() || c == '.' { ' ' } else { c })
        .take(50)
        .collect();
    let base = if base.trim().is_empty() {
        "x"
    } else {
        base.trim()
    };
    let mut name = base.to_string();
    let mut n = 1;
    while !used.insert(name.to_lowercase()) {
        n += 1;
        name = format!("{base} {n}");
    }
    name
}
