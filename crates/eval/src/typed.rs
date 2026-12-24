//! A rule with every name looked up and every type decided. `eval` runs this tree and `sql` writes it,
//! so both read a rule the same way.
use crate::semantics::{blank, cast, Clock, Ty};
use model::{AggFunc, Database, Expr, Func, Join, Op, Over, Pred, RowRule, Value, Window};
use std::collections::HashSet;

pub type Res<T> = Result<T, String>;

#[derive(Clone, Debug, PartialEq)]
pub struct TExpr {
    pub ty: Ty,
    pub node: Node,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    /// A column of the table in this slot of the frame.
    Col {
        slot: usize,
        col: usize,
    },
    Const(Value),
    ReportDate,
    /// Read in the frame around a fold.
    Outer(Box<TExpr>),
    /// The n-th `group_by` value of the group.
    Key(usize),
    Cast(Box<TExpr>),
    Call {
        f: Func,
        args: Vec<TExpr>,
    },
    /// Fold the rows of the group; `of` and `filter` are read in the row frame.
    Fold {
        f: AggFunc,
        of: Box<TExpr>,
        filter: Box<TPred>,
    },
    /// Fold rows of another table.
    Child {
        f: AggFunc,
        of: Box<TExpr>,
        filter: Box<TPred>,
        over: Box<TOver>,
    },
    Case {
        when: Vec<(TPred, TExpr)>,
        otherwise: Box<TExpr>,
    },
    /// Keys have the type of `of` once compared (`mode`); values have the type of the node.
    Map {
        of: Box<TExpr>,
        pairs: Vec<(Value, Value)>,
        otherwise: Box<TExpr>,
    },
}
#[derive(Clone, Debug, PartialEq)]
pub enum TPred {
    True,
    False,
    All(Vec<TPred>),
    Any(Vec<TPred>),
    Not(Box<TPred>),
    /// Both sides already have the same type (or are both numbers).
    Cmp {
        left: TExpr,
        op: Op,
        right: TExpr,
    },
    /// No blank among the values; they have the type of `of`.
    In {
        of: TExpr,
        values: Vec<Value>,
    },
    Blank(TExpr),
    StartsWith {
        of: TExpr,
        prefix: String,
    },
    Contains {
        of: TExpr,
        part: String,
    },
    Exists {
        over: Box<TOver>,
        filter: Box<TPred>,
    },
}
/// The frame of a fold: slot 0 is the child, the joins follow.
#[derive(Clone, Debug, PartialEq)]
pub struct TOver {
    pub table: usize,
    /// Column, the type both sides are read as, and the other side in the outer frame, already cast.
    pub on: Vec<(usize, Ty, TExpr)>,
    pub joins: Vec<TJoin>,
    pub order_by: Vec<(TExpr, bool)>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct TJoin {
    pub alias: String,
    pub table: usize,
    pub on: Vec<(usize, Ty, TExpr)>,
    /// Read in the frame with this table already in its slot.
    pub filter: TPred,
    /// The filter looks at this table alone.
    pub own_filter: bool,
    pub pick: Vec<(usize, bool)>,
    pub required: bool,
}
#[derive(Clone, Debug)]
pub struct TRule {
    pub table: usize,
    pub joins: Vec<TJoin>,
    pub filter: TPred,
    pub group_by: Vec<TExpr>,
    /// Read in the group frame when there are groups, else in the row frame.
    pub having: TPred,
    /// The date, cast to a date unless it is one with a time.
    pub day: Option<(TExpr, Window)>,
    pub order_by: Vec<(TExpr, bool)>,
}

pub fn konst(v: Value) -> TExpr {
    TExpr {
        ty: Ty::of(&v),
        node: Node::Const(v),
    }
}
impl TExpr {
    pub fn to(self, ty: Ty) -> Res<TExpr> {
        if self.ty == ty {
            return Ok(self);
        }
        if let Node::Const(v) = &self.node {
            return Ok(TExpr {
                ty,
                node: Node::Const(cast(v, ty)),
            });
        }
        if self.ty == Ty::Null {
            return Ok(TExpr {
                ty,
                node: Node::Const(Value::Null),
            });
        }
        if self.ty.is_date() && ty.is_number() || self.ty == Ty::Bool && ty.is_date() {
            return Err(format!("{:?} cannot be read as {ty:?}", self.ty));
        }
        Ok(TExpr {
            ty,
            node: Node::Cast(Box::new(self)),
        })
    }
    pub fn constant(&self) -> Option<&Value> {
        match &self.node {
            Node::Const(v) => Some(v),
            _ => None,
        }
    }
}

#[derive(Default)]
struct Free<'e> {
    aliases: HashSet<&'e str>,
    /// Uses the report date or the rows of the group, which belong to the outermost frame.
    outermost: bool,
}
fn free_expr<'e>(e: &'e Expr, hidden: &mut Vec<&'e str>, out: &mut Free<'e>) {
    match e {
        Expr::Col { alias, .. } => {
            if !hidden.iter().any(|h| h.eq_ignore_ascii_case(alias)) {
                out.aliases.insert(alias);
            }
        }
        Expr::Const(_) => {}
        Expr::ReportDate => out.outermost = true,
        Expr::Call { args, .. } => args.iter().for_each(|a| free_expr(a, hidden, out)),
        Expr::Agg {
            of, filter, over, ..
        } => match over {
            None => {
                out.outermost = true;
                free_expr(of, hidden, out);
                free_pred(filter, hidden, out);
            }
            Some(o) => {
                let n = hidden.len();
                free_over(o, hidden, out);
                free_expr(of, hidden, out);
                free_pred(filter, hidden, out);
                hidden.truncate(n);
            }
        },
        Expr::Case { when, otherwise } => {
            for (p, e) in when {
                free_pred(p, hidden, out);
                free_expr(e, hidden, out);
            }
            free_expr(otherwise, hidden, out);
        }
        Expr::Map { of, otherwise, .. } => {
            free_expr(of, hidden, out);
            if let Some(o) = otherwise {
                free_expr(o, hidden, out);
            }
        }
    }
}
/// Leaves the aliases of the fold hidden.
fn free_over<'e>(o: &'e Over, hidden: &mut Vec<&'e str>, out: &mut Free<'e>) {
    o.on.iter().for_each(|(_, e)| free_expr(e, hidden, out));
    hidden.push("child");
    for j in &o.joins {
        j.on.iter().for_each(|(_, e)| free_expr(e, hidden, out));
        hidden.push(&j.alias);
        free_pred(&j.filter, hidden, out);
    }
    o.order_by
        .iter()
        .for_each(|(e, _)| free_expr(e, hidden, out));
}
fn free_pred<'e>(p: &'e Pred, hidden: &mut Vec<&'e str>, out: &mut Free<'e>) {
    match p {
        Pred::True => {}
        Pred::All(v) | Pred::Any(v) => v.iter().for_each(|p| free_pred(p, hidden, out)),
        Pred::Not(p) => free_pred(p, hidden, out),
        Pred::Cmp { left, right, .. } => {
            free_expr(left, hidden, out);
            free_expr(right, hidden, out);
        }
        Pred::In { of, .. } | Pred::StartsWith { of, .. } | Pred::Contains { of, .. } => {
            free_expr(of, hidden, out)
        }
        Pred::Blank(e) => free_expr(e, hidden, out),
        Pred::Exists(o, p) => {
            let n = hidden.len();
            free_over(o, hidden, out);
            free_pred(p, hidden, out);
            hidden.truncate(n);
        }
    }
}

/// The names in reach, and what the frame around them holds.
pub struct Scope<'p> {
    pub db: &'p Database,
    pub aliases: Vec<(String, usize)>,
    pub parent: Option<&'p Scope<'p>>,
    /// This is the frame of groups, not of rows: the keys, and the frame of the rows inside.
    pub groups: Option<(&'p [Expr], &'p [TExpr], &'p Scope<'p>)>,
}

/// Exact name first, then in any case.
pub fn table_index(db: &Database, name: &str) -> Res<usize> {
    db.tables
        .iter()
        .position(|t| t.name == name)
        .or_else(|| {
            db.tables
                .iter()
                .position(|t| t.name.eq_ignore_ascii_case(name))
        })
        .ok_or_else(|| format!("no table `{name}`"))
}
pub fn column_index(db: &Database, table: usize, name: &str) -> Res<usize> {
    let t = &db.tables[table];
    t.columns
        .iter()
        .position(|c| c.name == name)
        .or_else(|| {
            t.columns
                .iter()
                .position(|c| c.name.eq_ignore_ascii_case(name))
        })
        .ok_or_else(|| format!("no column `{name}` in `{}`", t.name))
}

impl<'p> Scope<'p> {
    pub fn rows(db: &'p Database, table: usize) -> Self {
        Scope {
            db,
            aliases: vec![("row".into(), table)],
            parent: None,
            groups: None,
        }
    }
    fn local(&self, alias: &str) -> Option<usize> {
        self.aliases
            .iter()
            .rposition(|(a, _)| a.eq_ignore_ascii_case(alias))
    }
    /// True when the expression can be read wholly in the frame around this one.
    fn from_outside(&self, e: &Expr) -> bool {
        if self.parent.is_none() || matches!(e, Expr::Const(_)) {
            return false;
        }
        let mut f = Free::default();
        free_expr(e, &mut vec![], &mut f);
        (f.outermost || !f.aliases.is_empty()) && !f.aliases.iter().any(|a| self.local(a).is_some())
    }
    pub fn expr(&self, e: &Expr) -> Res<TExpr> {
        if self.from_outside(e) {
            let t = self.parent.unwrap().expr(e)?;
            return Ok(TExpr {
                ty: t.ty,
                node: Node::Outer(Box::new(t)),
            });
        }
        if let Some((keys, typed, _)) = self.groups {
            if let Some(i) = keys.iter().position(|k| k == e) {
                return Ok(TExpr {
                    ty: typed[i].ty,
                    node: Node::Key(i),
                });
            }
        }
        match e {
            Expr::Col { alias, column } => {
                let Some(slot) = self.local(alias) else {
                    return Err(if self.groups.is_some() {
                        format!("`{alias}.{column}` is not one of the group's values")
                    } else {
                        format!("no table is called `{alias}` here")
                    });
                };
                let t = self.aliases[slot].1;
                let col = column_index(self.db, t, column)?;
                Ok(TExpr {
                    ty: Ty::of_kind(self.db.tables[t].columns[col].kind),
                    node: Node::Col { slot, col },
                })
            }
            Expr::Const(v) => Ok(konst(v.clone())),
            Expr::ReportDate => Ok(TExpr {
                ty: Ty::Date,
                node: Node::ReportDate,
            }),
            Expr::Call { f, args } => self.call(*f, args),
            Expr::Agg {
                f,
                of,
                filter,
                over: None,
            } => {
                if let Some((_, _, lines)) = self.groups {
                    let of = fold_arg(*f, lines.expr(of)?)?;
                    return Ok(TExpr {
                        ty: fold_ty(*f, of.ty),
                        node: Node::Fold {
                            f: *f,
                            of: Box::new(of),
                            filter: Box::new(lines.pred(filter)?),
                        },
                    });
                }
                if self.parent.is_some() {
                    return Err("the group's rows cannot be folded inside another fold".into());
                }
                // Without groups the row is a group of one.
                let of = fold_arg(*f, self.expr(of)?)?;
                let filter = self.pred(filter)?;
                let ty = fold_ty(*f, of.ty);
                let (when, value, otherwise) = match f {
                    AggFunc::Count | AggFunc::CountDistinct => (
                        TPred::All(vec![filter, TPred::Not(Box::new(TPred::Blank(of)))]),
                        konst(Value::Int(1)),
                        konst(Value::Int(0)),
                    ),
                    _ => (filter, of.to(ty)?, konst(Value::Null).to(ty)?),
                };
                Ok(TExpr {
                    ty,
                    node: Node::Case {
                        when: vec![(when, value)],
                        otherwise: Box::new(otherwise),
                    },
                })
            }
            Expr::Agg {
                f,
                of,
                filter,
                over: Some(o),
            } => {
                let (over, inner) = self.over(o)?;
                let of = fold_arg(*f, inner.expr(of)?)?;
                let filter = Box::new(inner.pred(filter)?);
                Ok(TExpr {
                    ty: fold_ty(*f, of.ty),
                    node: Node::Child {
                        f: *f,
                        of: Box::new(of),
                        filter,
                        over: Box::new(over),
                    },
                })
            }
            Expr::Case { when, otherwise } => {
                let when = when
                    .iter()
                    .map(|(p, e)| Ok((self.pred(p)?, self.expr(e)?)))
                    .collect::<Res<Vec<_>>>()?;
                case(when, self.expr(otherwise)?)
            }
            Expr::Map {
                of,
                pairs,
                otherwise,
            } => {
                let of = self.expr(of)?;
                let otherwise = match otherwise {
                    Some(o) => self.expr(o)?,
                    None => konst(Value::Null),
                };
                let mut mode = None;
                let mut one_mode = true;
                for (k, _) in pairs {
                    if !blank(k) {
                        let m = of.ty.compared(Ty::of(k));
                        one_mode &= *mode.get_or_insert(m) == m;
                    }
                }
                if one_mode {
                    let mode = mode.unwrap_or(of.ty.compared(of.ty));
                    let ty = pairs
                        .iter()
                        .fold(otherwise.ty, |t, (_, v)| t.both(Ty::of(v)));
                    return Ok(TExpr {
                        ty,
                        node: Node::Map {
                            of: Box::new(of.to(mode)?),
                            pairs: pairs
                                .iter()
                                .filter(|(k, _)| blank(k) || !blank(&cast(k, mode)))
                                .map(|(k, v)| (cast(k, mode), cast(v, ty)))
                                .collect(),
                            otherwise: Box::new(otherwise.to(ty)?),
                        },
                    });
                }
                let when = pairs
                    .iter()
                    .map(|(k, v)| {
                        Ok((cmp(of.clone(), Op::Eq, konst(k.clone()))?, konst(v.clone())))
                    })
                    .collect::<Res<Vec<_>>>()?;
                case(when, otherwise)
            }
        }
    }
    fn call(&self, f: Func, args: &[Expr]) -> Res<TExpr> {
        let mut a = args.iter().map(|e| self.expr(e)).collect::<Res<Vec<_>>>()?;
        use Func::*;
        let want = match f {
            Neg | Abs | Trim | Upper | Lower | Len | ToText | ToNumber | DateOnly | Year
            | Month | Day | MonthName => 1..=1,
            Add | Mul | Concat | Coalesce => 1..=usize::MAX,
            Mid | PadLeft => 3..=3,
            _ => 2..=2,
        };
        if !want.contains(&a.len()) {
            return Err(format!("{f:?} cannot take {} values", a.len()));
        }
        fn at(a: &mut [TExpr], i: usize, ty: Ty) -> Res<()> {
            let e = std::mem::replace(&mut a[i], konst(Value::Null));
            a[i] = e.to(ty)?;
            Ok(())
        }
        let ty = match f {
            Add | Sub | Mul | Neg | Abs => {
                let whole = a
                    .iter()
                    .all(|e| matches!(e.ty, Ty::Bool | Ty::Int | Ty::Null));
                let ty = if whole { Ty::Int } else { Ty::Num };
                for i in 0..a.len() {
                    if !a[i].ty.is_number() {
                        at(&mut a, i, ty)?;
                    }
                }
                ty
            }
            Div => {
                at(&mut a, 0, Ty::Num)?;
                at(&mut a, 1, Ty::Num)?;
                Ty::Num
            }
            Round => {
                at(&mut a, 0, Ty::Num)?;
                at(&mut a, 1, Ty::Int)?;
                match a[1].constant() {
                    Some(Value::Int(-6..=6)) => {}
                    _ => return Err("Round needs a fixed number of decimals, -6 to 6".into()),
                }
                Ty::Num
            }
            Trim | Upper | Lower | ToText => {
                at(&mut a, 0, Ty::Text)?;
                if f == ToText {
                    return Ok(a.remove(0));
                }
                Ty::Text
            }
            Concat => {
                for i in 0..a.len() {
                    at(&mut a, i, Ty::Text)?;
                }
                Ty::Text
            }
            Left | Right => {
                at(&mut a, 0, Ty::Text)?;
                at(&mut a, 1, Ty::Int)?;
                Ty::Text
            }
            Mid => {
                at(&mut a, 0, Ty::Text)?;
                at(&mut a, 1, Ty::Int)?;
                at(&mut a, 2, Ty::Int)?;
                Ty::Text
            }
            Before | After => {
                at(&mut a, 0, Ty::Text)?;
                match a[1].constant() {
                    Some(Value::Text(s)) if !s.is_empty() => {}
                    _ => return Err(format!("{f:?} needs a fixed separator")),
                }
                Ty::Text
            }
            PadLeft => {
                at(&mut a, 0, Ty::Text)?;
                at(&mut a, 1, Ty::Int)?;
                at(&mut a, 2, Ty::Text)?;
                match (a[1].constant(), a[2].constant()) {
                    (Some(Value::Int(0..=100)), Some(Value::Text(s))) if s.chars().count() == 1 => {
                    }
                    _ => {
                        return Err("PadLeft needs a fixed width up to 100 and one character".into())
                    }
                }
                Ty::Text
            }
            Len => {
                at(&mut a, 0, Ty::Text)?;
                Ty::Int
            }
            ToNumber => {
                if a[0].ty.is_number() {
                    return Ok(a.remove(0));
                }
                return a.remove(0).to(Ty::Num);
            }
            DateOnly => return a.remove(0).to(Ty::Date),
            AddDays => {
                if !a[0].ty.is_date() {
                    at(&mut a, 0, Ty::Date)?;
                }
                at(&mut a, 1, Ty::Int)?;
                a[0].ty
            }
            DaysBetween => {
                at(&mut a, 0, Ty::Date)?;
                at(&mut a, 1, Ty::Date)?;
                Ty::Int
            }
            Year | Month | Day => {
                at(&mut a, 0, Ty::Date)?;
                Ty::Int
            }
            MonthName => {
                at(&mut a, 0, Ty::Date)?;
                Ty::Text
            }
            TimeText => {
                // Texts and days are read to the day only: 00:00 would be made up.
                if !matches!(a[0].ty, Ty::DateTime | Ty::Null) {
                    return Err("only a moment has a time of day".into());
                }
                let form = a[1].constant().and_then(|v| match v {
                    Value::Text(t) => Clock::of(t),
                    _ => None,
                });
                if form.is_none() {
                    return Err(format!(
                        "a time is written as one of {}",
                        model::TIME_FORMS.join(", ")
                    ));
                }
                at(&mut a, 0, Ty::DateTime)?;
                Ty::Text
            }
            Coalesce => {
                let ty = a.iter().fold(Ty::Null, |t, e| t.both(e.ty));
                for i in 0..a.len() {
                    at(&mut a, i, ty)?;
                }
                if a.len() == 1 {
                    return Ok(a.remove(0));
                }
                ty
            }
            NullIf => {
                let b = a.pop().unwrap();
                let x = a.pop().unwrap();
                let ty = x.ty;
                return case(vec![(cmp(x.clone(), Op::Eq, b)?, konst(Value::Null))], x)
                    .map(|e| TExpr { ty, ..e });
            }
        };
        Ok(TExpr {
            ty,
            node: Node::Call { f, args: a },
        })
    }
    pub fn pred(&self, p: &Pred) -> Res<TPred> {
        Ok(match p {
            Pred::True => TPred::True,
            Pred::All(v) => TPred::All(v.iter().map(|p| self.pred(p)).collect::<Res<_>>()?),
            Pred::Any(v) => TPred::Any(v.iter().map(|p| self.pred(p)).collect::<Res<_>>()?),
            Pred::Not(p) => TPred::Not(Box::new(self.pred(p)?)),
            Pred::Cmp { left, op, right } => cmp(self.expr(left)?, *op, self.expr(right)?)?,
            Pred::In { of, values } => {
                let of = self.expr(of)?;
                let mut any = vec![];
                let mut lists: Vec<(Ty, Vec<Value>)> = vec![];
                for v in values {
                    if blank(v) {
                        any.push(TPred::Blank(of.clone()));
                        continue;
                    }
                    let mode = of.ty.compared(Ty::of(v));
                    let v = cast(v, mode);
                    if blank(&v) {
                        continue;
                    }
                    match lists.iter_mut().find(|(m, _)| *m == mode) {
                        Some((_, l)) => l.push(v),
                        None => lists.push((mode, vec![v])),
                    }
                }
                for (mode, values) in lists {
                    any.push(TPred::In {
                        of: of.clone().to(mode)?,
                        values,
                    });
                }
                match any.len() {
                    0 => TPred::False,
                    1 => any.remove(0),
                    _ => TPred::Any(any),
                }
            }
            Pred::Blank(e) => TPred::Blank(self.expr(e)?),
            Pred::StartsWith { of, prefix } => TPred::StartsWith {
                of: self.expr(of)?.to(Ty::Text)?,
                prefix: prefix.clone(),
            },
            Pred::Contains { of, part } => TPred::Contains {
                of: self.expr(of)?.to(Ty::Text)?,
                part: part.clone(),
            },
            Pred::Exists(o, p) => {
                let (over, inner) = self.over(o)?;
                TPred::Exists {
                    filter: Box::new(inner.pred(p)?),
                    over: Box::new(over),
                }
            }
        })
    }
    /// The links of a table to the frame `self`.
    fn on(&self, table: usize, on: &[(String, Expr)]) -> Res<Vec<(usize, Ty, TExpr)>> {
        on.iter()
            .map(|(c, e)| {
                let col = column_index(self.db, table, c)?;
                let e = self.expr(e)?;
                let mode = Ty::of_kind(self.db.tables[table].columns[col].kind).compared(e.ty);
                Ok((col, mode, e.to(mode)?))
            })
            .collect()
    }
    pub fn join(&mut self, j: &Join) -> Res<TJoin> {
        let table = table_index(self.db, &j.table)?;
        if self.local(&j.alias).is_some() {
            return Err(format!("two tables are called `{}`", j.alias));
        }
        let on = self.on(table, &j.on)?;
        self.aliases.push((j.alias.clone(), table));
        let mut f = Free::default();
        free_pred(&j.filter, &mut vec![], &mut f);
        Ok(TJoin {
            alias: j.alias.clone(),
            table,
            on,
            filter: self.pred(&j.filter)?,
            own_filter: !f.outermost && f.aliases.iter().all(|a| a.eq_ignore_ascii_case(&j.alias)),
            pick: j
                .pick
                .iter()
                .map(|(c, d)| Ok((column_index(self.db, table, c)?, *d)))
                .collect::<Res<_>>()?,
            required: j.required,
        })
    }
    pub fn over<'s>(&'s self, o: &Over) -> Res<(TOver, Scope<'s>)> {
        let table = table_index(self.db, &o.table)?;
        let on = self.on(table, &o.on)?;
        let mut inner = Scope {
            db: self.db,
            aliases: vec![("child".into(), table)],
            parent: Some(self),
            groups: None,
        };
        let joins = o
            .joins
            .iter()
            .map(|j| inner.join(j))
            .collect::<Res<Vec<_>>>()?;
        let order_by = inner.order(&o.order_by)?;
        Ok((
            TOver {
                table,
                on,
                joins,
                order_by,
            },
            inner,
        ))
    }
    pub fn order(&self, by: &[(Expr, bool)]) -> Res<Vec<(TExpr, bool)>> {
        by.iter().map(|(e, d)| Ok((self.expr(e)?, *d))).collect()
    }
}
fn fold_arg(f: AggFunc, of: TExpr) -> Res<TExpr> {
    match f {
        AggFunc::Sum if of.ty.is_number() => Ok(of),
        AggFunc::Sum | AggFunc::Avg => of.to(Ty::Num),
        AggFunc::JoinText => of.to(Ty::Text),
        _ => Ok(of),
    }
}
fn fold_ty(f: AggFunc, of: Ty) -> Ty {
    match f {
        AggFunc::Count | AggFunc::CountDistinct => Ty::Int,
        AggFunc::Sum if of == Ty::Bool => Ty::Int,
        AggFunc::Avg => Ty::Num,
        AggFunc::JoinText => Ty::Text,
        _ => of,
    }
}
fn case(when: Vec<(TPred, TExpr)>, otherwise: TExpr) -> Res<TExpr> {
    let ty = when.iter().fold(otherwise.ty, |t, (_, e)| t.both(e.ty));
    Ok(TExpr {
        ty,
        node: Node::Case {
            when: when
                .into_iter()
                .map(|(p, e)| Ok((p, e.to(ty)?)))
                .collect::<Res<_>>()?,
            otherwise: Box::new(otherwise.to(ty)?),
        },
    })
}
fn cmp(left: TExpr, op: Op, right: TExpr) -> Res<TPred> {
    let null = |e: &TExpr| e.ty == Ty::Null || e.constant().is_some_and(blank);
    let blank_side = match (null(&left), null(&right)) {
        (true, _) => Some(right.clone()),
        (_, true) => Some(left.clone()),
        _ => None,
    };
    if let Some(e) = blank_side {
        return Ok(match op {
            Op::Eq => TPred::Blank(e),
            Op::Ne => TPred::Not(Box::new(TPred::Blank(e))),
            _ => TPred::False,
        });
    }
    let mode = left.ty.compared(right.ty);
    let to = |e: TExpr| {
        if mode == Ty::Num && e.ty.is_number() {
            Ok(e)
        } else {
            e.to(mode)
        }
    };
    let (left, right) = (to(left)?, to(right)?);
    // A constant that cannot be read as the other side's type is the same as nothing.
    if [&left, &right]
        .iter()
        .any(|e| e.constant().is_some_and(blank))
    {
        return Ok(if op == Op::Ne {
            TPred::True
        } else {
            TPred::False
        });
    }
    Ok(TPred::Cmp { left, op, right })
}

/// A rule and its fields, checked against the database.
pub fn compile(db: &Database, rule: &RowRule, fields: &[Expr]) -> Res<(TRule, Vec<TExpr>)> {
    let table = table_index(db, &rule.table)?;
    let mut lines = Scope::rows(db, table);
    let mut joins = vec![];
    for j in &rule.joins {
        joins.push(lines.join(j)?);
    }
    let day = match &rule.day {
        Some(d) => {
            let e = lines.expr(&d.date)?;
            let e = if e.ty.is_date() { e } else { e.to(Ty::Date)? };
            Some((e, d.window.clone()))
        }
        None => None,
    };
    let filter = lines.pred(&rule.filter)?;
    let group_by = rule
        .group_by
        .iter()
        .map(|e| lines.expr(e))
        .collect::<Res<Vec<_>>>()?;
    let groups;
    let scope = if group_by.is_empty() {
        &lines
    } else {
        groups = Scope {
            db,
            aliases: vec![],
            parent: None,
            groups: Some((&rule.group_by, &group_by, &lines)),
        };
        &groups
    };
    let having = scope.pred(&rule.having)?;
    let order_by = scope.order(&rule.order_by)?;
    let typed = fields
        .iter()
        .map(|e| scope.expr(e))
        .collect::<Res<Vec<_>>>()?;
    Ok((
        TRule {
            table,
            joins,
            filter,
            group_by,
            having,
            day,
            order_by,
        },
        typed,
    ))
}
