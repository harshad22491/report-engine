//! Works out beforehand what does not depend on any row. The statement gets shorter, and SQL Server
//! refuses some of it: ORDER BY a constant, or the same column twice once a CASE falls away.
use eval::frame::{Frame, Vector};
use eval::typed::*;
use eval::{
    semantics::{blank, rtrim, Ty},
    Ctx,
};
use model::{Func, Op, Value};

pub fn rule(ctx: &Ctx, r: &mut TRule, fields: &mut [TExpr]) {
    let s = Simple { ctx };
    s.joins(&mut r.joins);
    s.pred(&mut r.filter);
    s.pred(&mut r.having);
    let exprs = r.group_by.iter_mut().chain(fields);
    exprs.for_each(|e| s.expr(e));
    if let Some((e, _)) = &mut r.day {
        s.expr(e);
    }
    r.order_by.iter_mut().for_each(|(e, _)| s.expr(e));
}
struct Simple<'c, 'a> {
    ctx: &'c Ctx<'a>,
}
impl Simple<'_, '_> {
    fn frame(&self) -> Frame<'_, '_> {
        Frame {
            ctx: self.ctx,
            n: 1,
            slots: vec![],
            dates: None,
            parent: None,
            groups: None,
        }
    }
    /// The value, with the spaces at its end, of an expression without columns.
    fn known(&self, e: &TExpr) -> Option<Value> {
        if e.constant().is_some() || !fixed(e) {
            return None;
        }
        let v = match self.frame().expr(e) {
            Vector::Text(mut v) => v.remove(0).map_or(Value::Null, Value::text),
            v => v.value_at(0, e.ty),
        };
        match v {
            // Digits the database would work out in its own way stay with it.
            Value::Num(x) if x.abs() >= 1e12 || (x * 1e6).round() / 1e6 != x => None,
            Value::Int(x) if x.abs() >= 1 << 53 => None,
            v => Some(v),
        }
    }
    fn holds(&self, p: &TPred) -> Option<bool> {
        let known = match p {
            TPred::Cmp { left, right, .. } => fixed(left) && fixed(right),
            TPred::In { of, .. }
            | TPred::Blank(of)
            | TPred::StartsWith { of, .. }
            | TPred::Contains { of, .. } => fixed(of),
            _ => false,
        };
        known.then(|| self.frame().pred(p).get(0))
    }
    fn joins(&self, joins: &mut [TJoin]) {
        for j in joins {
            j.on.iter_mut().for_each(|(_, _, e)| self.expr(e));
            self.pred(&mut j.filter);
        }
    }
    fn over(&self, o: &mut TOver) {
        o.on.iter_mut().for_each(|(_, _, e)| self.expr(e));
        self.joins(&mut o.joins);
        o.order_by.iter_mut().for_each(|(e, _)| self.expr(e));
    }
    fn pred(&self, p: &mut TPred) {
        match p {
            TPred::True | TPred::False => {}
            TPred::All(v) | TPred::Any(v) => v.iter_mut().for_each(|p| self.pred(p)),
            TPred::Not(x) => self.pred(x),
            TPred::Cmp { left, right, .. } => {
                self.expr(left);
                self.expr(right);
            }
            TPred::In { of, .. }
            | TPred::Blank(of)
            | TPred::StartsWith { of, .. }
            | TPred::Contains { of, .. } => self.expr(of),
            TPred::Exists { over, filter } => {
                self.over(over);
                self.pred(filter);
            }
        }
        let truth = |b| if b { TPred::True } else { TPred::False };
        let is_blank = |a: &TExpr| a.constant().is_some_and(blank);
        let new = match p {
            TPred::Cmp { left, op, right } if is_blank(left) || is_blank(right) => {
                let other = if is_blank(left) { right } else { left };
                let is = if fixed(other) {
                    truth(is_blank(other))
                } else {
                    TPred::Blank(other.clone())
                };
                match (op, is) {
                    (Op::Eq, is) => Some(is),
                    (Op::Ne, TPred::True) => Some(TPred::False),
                    (Op::Ne, TPred::False) => Some(TPred::True),
                    (Op::Ne, is) => Some(TPred::Not(Box::new(is))),
                    _ => Some(TPred::False),
                }
            }
            TPred::All(v) if v.contains(&TPred::False) => Some(TPred::False),
            TPred::Any(v) if v.contains(&TPred::True) => Some(TPred::True),
            TPred::All(v) => {
                v.retain(|p| *p != TPred::True);
                match v.len() {
                    0 => Some(TPred::True),
                    1 => v.pop(),
                    _ => None,
                }
            }
            TPred::Any(v) => {
                v.retain(|p| *p != TPred::False);
                match v.len() {
                    0 => Some(TPred::False),
                    1 => v.pop(),
                    _ => None,
                }
            }
            TPred::Not(x) => match **x {
                TPred::True => Some(TPred::False),
                TPred::False => Some(TPred::True),
                _ => None,
            },
            TPred::Exists { filter, .. } if **filter == TPred::False => Some(TPred::False),
            TPred::Blank(e) if e.node == Node::ReportDate => Some(TPred::False),
            _ => self.holds(p).map(truth),
        };
        if let Some(n) = new {
            *p = n;
        }
    }
    fn expr(&self, e: &mut TExpr) {
        match &mut e.node {
            Node::Col { .. } | Node::Const(_) | Node::ReportDate | Node::Key(_) => return,
            Node::Outer(x) | Node::Cast(x) => self.expr(x),
            Node::Call { args, .. } => args.iter_mut().for_each(|a| self.expr(a)),
            Node::Fold { of, filter, .. } => {
                self.expr(of);
                self.pred(filter);
            }
            Node::Child {
                of, filter, over, ..
            } => {
                self.expr(of);
                self.pred(filter);
                self.over(over);
            }
            Node::Case { when, otherwise } => {
                for (p, x) in when.iter_mut() {
                    self.pred(p);
                    self.expr(x);
                }
                self.expr(otherwise);
            }
            Node::Map { of, otherwise, .. } => {
                self.expr(of);
                self.expr(otherwise);
            }
        }
        if let Some(v) = self.known(e) {
            e.node = Node::Const(v);
            return;
        }
        let null = || Node::Const(Value::Null);
        let is_blank = |a: &TExpr| a.constant().is_some_and(blank);
        let new = match &mut e.node {
            // A constant read in the frame around is the same here.
            Node::Outer(x) => match &x.node {
                Node::Const(v) => Some(Node::Const(v.clone())),
                _ => None,
            },
            Node::Case { when, otherwise } => {
                when.retain(|(p, x)| {
                    let same = matches!(p, TPred::Blank(of) if *of == **otherwise) && is_blank(x);
                    *p != TPred::False && !same
                });
                if let Some(i) = when.iter().position(|(p, _)| *p == TPred::True) {
                    **otherwise = when.swap_remove(i).1;
                    when.truncate(i);
                }
                (when.iter().all(|(_, x)| x == &**otherwise)).then(|| otherwise.node.clone())
            }
            Node::Map {
                pairs, otherwise, ..
            } if pairs.iter().all(|(_, v)| {
                blank(v) && is_blank(otherwise) || Some(v) == otherwise.constant()
            }) =>
            {
                Some(otherwise.node.clone())
            }
            Node::Map {
                of,
                pairs,
                otherwise,
            } if fixed(of) => {
                let hit = pairs.iter().find(|(k, _)| {
                    let one = TExpr {
                        ty: Ty::Int,
                        node: Node::Map {
                            of: of.clone(),
                            pairs: vec![(k.clone(), Value::Int(1))],
                            otherwise: Box::new(konst(Value::Int(0))),
                        },
                    };
                    self.frame().expr(&one).value_at(0, Ty::Int) == Value::Int(1)
                });
                Some(match hit {
                    Some((_, v)) => Node::Const(v.clone()),
                    None => otherwise.node.clone(),
                })
            }
            Node::Call {
                f: Func::Coalesce,
                args,
            } => {
                args.retain(|a| !is_blank(a));
                if let Some(i) = args.iter().position(|a| a.constant().is_some()) {
                    args.truncate(i + 1);
                }
                match args.len() {
                    0 => Some(null()),
                    1 => match &args[0].node {
                        // COALESCE takes the spaces at the end away.
                        Node::Const(Value::Text(t)) => Some(Node::Const(Value::text(rtrim(t)))),
                        n @ (Node::Col { .. } | Node::Key(_) | Node::Const(_)) => Some(n.clone()),
                        _ => {
                            args.push(TExpr {
                                ty: e.ty,
                                node: null(),
                            });
                            None
                        }
                    },
                    _ => None,
                }
            }
            Node::Call {
                f: Func::Add | Func::Sub | Func::Mul | Func::Div | Func::AddDays | Func::DaysBetween,
                args,
            } if args.iter().any(is_blank) => Some(null()),
            _ => None,
        };
        if let Some(n) = new {
            e.node = n;
        }
    }
}
/// No row, group or report date in it.
fn fixed(e: &TExpr) -> bool {
    match &e.node {
        Node::Const(_) => true,
        Node::Cast(x) => fixed(x),
        Node::Call { args, .. } => args.iter().all(fixed),
        Node::Map { of, otherwise, .. } => fixed(of) && fixed(otherwise),
        _ => false,
    }
}
