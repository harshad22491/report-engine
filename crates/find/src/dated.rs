//! Dates kept as eight figures ("20310402", or "00000000" for none). The search sees them as dates; the rules
//! say so, since the column itself holds text or a number.
use crate::base::Db;
use crate::cell::*;
use crate::scope::call;
use chrono::{Datelike, NaiveDate};
use model::*;

fn day(v: &Value) -> Option<NaiveDate> {
    let n = match v {
        Value::Text(t) => {
            let b = t.trim().as_bytes();
            if b.len() == 10 && b[4] == b'-' && b[7] == b'-' {
                return NaiveDate::parse_from_str(t.trim(), "%Y-%m-%d").ok();
            }
            if b.len() != 8 || !b.iter().all(|c| c.is_ascii_digit()) {
                return None;
            }
            t.trim().parse::<i64>().ok()?
        }
        Value::Int(i) => *i,
        Value::Num(x) if x.fract() == 0.0 && x.abs() < 1e9 => *x as i64,
        _ => return None,
    };
    let (y, m, d) = (n / 10_000, n / 100 % 100, n % 100);
    if !(1900..2100).contains(&y) && y != 9999 {
        return None;
    }
    NaiveDate::from_ymd_opt(y as i32, m as u32, d as u32)
}
fn none(v: &Value) -> bool {
    match v {
        Value::Text(t) => {
            let t = t.trim();
            t.is_empty() || t.bytes().all(|b| b == b'0')
        }
        v => v.is_blank() || number(v) == Some(0.0),
    }
}
/// The different values of a column as dates, when that is what all of them are.
pub fn read(dict: &[Value]) -> Option<Vec<Value>> {
    let mut out = Vec::with_capacity(dict.len());
    let mut seen: std::collections::BTreeSet<NaiveDate> = Default::default();
    for v in dict {
        if none(v) {
            out.push(Value::Null);
            continue;
        }
        let d = day(v)?;
        if d.year() < 9999 {
            seen.insert(d);
        }
        out.push(Value::Date(d));
    }
    // one or two such numbers may as well name something
    (seen.len() >= 3).then_some(out)
}

type Names = Vec<(String, usize)>;
struct Said<'a, 'd>(&'a Db<'d>);
impl Said<'_, '_> {
    fn table(&self, names: &Names, alias: &str) -> Option<usize> {
        let n = names.iter().rev().find(|n| n.0 == alias)?;
        Some(n.1)
    }
    fn written(&self, names: &Names, e: &Expr) -> bool {
        let Expr::Col { alias, column } = e else {
            return false;
        };
        self.table(names, alias).is_some_and(|t| {
            self.0
                .find_col(t, column)
                .is_some_and(|c| self.0.col(t, c).written)
        })
    }
    fn joins(&self, names: &mut Names, joins: &mut [Join]) {
        for j in joins {
            j.on.iter_mut().for_each(|o| self.expr(names, &mut o.1));
            if let Some(t) = self.0.table(&j.table) {
                names.push((j.alias.clone(), t));
            }
            self.pred(names, &mut j.filter);
        }
    }
    fn over(&self, names: &Names, o: &mut Over) -> Names {
        o.on.iter_mut().for_each(|x| self.expr(names, &mut x.1));
        let mut inner = names.clone();
        if let Some(t) = self.0.table(&o.table) {
            inner.push(("child".into(), t));
        }
        self.joins(&mut inner, &mut o.joins);
        o.order_by
            .iter_mut()
            .for_each(|x| self.expr(&inner, &mut x.0));
        inner
    }
    fn expr(&self, names: &Names, e: &mut Expr) {
        if self.written(names, e) {
            let of = std::mem::replace(e, Expr::ReportDate);
            *e = call(Func::DateOnly, vec![of]);
            return;
        }
        match e {
            Expr::Col { .. } | Expr::Const(_) | Expr::ReportDate => {}
            Expr::Call { f, args } => {
                if *f == Func::DateOnly && self.written(names, &args[0]) {
                    return;
                }
                args.iter_mut().for_each(|a| self.expr(names, a));
            }
            Expr::Agg {
                of, filter, over, ..
            } => {
                let inner = match over {
                    Some(o) => self.over(names, o),
                    None => names.clone(),
                };
                self.expr(&inner, of);
                self.pred(&inner, filter);
            }
            Expr::Case { when, otherwise } => {
                for (p, e) in when {
                    self.pred(names, p);
                    self.expr(names, e);
                }
                self.expr(names, otherwise);
            }
            Expr::Map { of, otherwise, .. } => {
                self.expr(names, of);
                otherwise.iter_mut().for_each(|e| self.expr(names, e));
            }
        }
    }
    fn pred(&self, names: &Names, p: &mut Pred) {
        match p {
            Pred::True => {}
            Pred::All(v) | Pred::Any(v) => v.iter_mut().for_each(|p| self.pred(names, p)),
            Pred::Not(p) => self.pred(names, p),
            Pred::Cmp { left, right, .. } => {
                self.expr(names, left);
                self.expr(names, right);
            }
            Pred::In { of, .. }
            | Pred::Blank(of)
            | Pred::StartsWith { of, .. }
            | Pred::Contains { of, .. } => self.expr(names, of),
            Pred::Exists(o, p) => {
                let inner = self.over(names, o);
                self.pred(&inner, p);
            }
        }
    }
}
/// Every use of such a column in a finished answer reads it as a date.
pub fn say(db: &Db, f: &mut Finding) {
    let s = Said(db);
    let mut names: Names = vec![];
    let Some(r) = &mut f.rowset else {
        return;
    };
    if let Some(t) = db.table(&r.table) {
        names.push(("row".into(), t));
    }
    s.joins(&mut names, &mut r.joins);
    s.pred(&names, &mut r.filter);
    r.group_by.iter_mut().for_each(|e| s.expr(&names, e));
    s.pred(&names, &mut r.having);
    r.day.iter_mut().for_each(|d| s.expr(&names, &mut d.date));
    r.order_by.iter_mut().for_each(|e| s.expr(&names, &mut e.0));
    for x in &mut f.fields {
        if let Source::Rule(e) | Source::RuleThenTyped(e) | Source::Unsure { best: Some(e), .. } =
            &mut x.source
        {
            s.expr(&names, e);
        }
    }
}
