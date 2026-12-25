//! The same rule over another stretch of time: next to the figure of the day stand those of the month so far,
//! of all time, of what came before the month.
use crate::kids::month_start;
use crate::scope::*;
use model::*;

/// What a stretch of time asks of a date.
type Stretch = Vec<(Op, Expr)>;
fn stretches() -> Vec<Stretch> {
    let today = || Expr::ReportDate;
    let back = |n: i64| {
        call(
            Func::AddDays,
            vec![Expr::ReportDate, Expr::Const(Value::Int(-n))],
        )
    };
    let last_month = || {
        let end = call(
            Func::AddDays,
            vec![month_start(), Expr::Const(Value::Int(-1))],
        );
        // the first day of the month that the day before this month belongs to
        let days = call(Func::Day, vec![end.clone()]);
        let less = call(Func::Sub, vec![Expr::Const(Value::Int(1)), days]);
        call(Func::AddDays, vec![end, less])
    };
    vec![
        vec![(Op::Eq, today())],
        vec![(Op::Le, today())],
        vec![(Op::Lt, today())],
        vec![(Op::Ge, month_start()), (Op::Le, today())],
        vec![(Op::Ge, month_start()), (Op::Lt, today())],
        vec![(Op::Lt, month_start())],
        vec![(Op::Eq, back(1))],
        vec![(Op::Gt, back(7)), (Op::Le, today())],
        vec![(Op::Ge, last_month()), (Op::Lt, month_start())],
    ]
}
fn dated(e: &Expr) -> bool {
    match e {
        Expr::ReportDate => true,
        Expr::Call { args, .. } => args.iter().any(dated),
        _ => false,
    }
}
/// The date a condition holds against the report date.
fn held(p: &Pred) -> Option<&Expr> {
    match p {
        Pred::Not(p) => held(p),
        Pred::Cmp { left, right, .. } if dated(right) && !dated(left) => Some(left),
        Pred::Cmp { left, right, .. } if dated(left) && !dated(right) => Some(right),
        _ => None,
    }
}
/// Puts `s` in place of the time each fold over another table looks at; how many folds were changed.
fn put(e: &mut Expr, s: &Stretch) -> usize {
    match e {
        Expr::Agg {
            filter,
            over: Some(o),
            ..
        } => {
            let mut parts = match std::mem::take(filter) {
                Pred::All(v) => v,
                Pred::True => vec![],
                p => vec![p],
            };
            let keep = parts.clone();
            let mut date: Option<Expr> = None;
            let mut two = false;
            parts.retain(|p| match held(p) {
                Some(d) => {
                    two |= date.as_ref().is_some_and(|x| x != d);
                    date = Some(d.clone());
                    false
                }
                None => true,
            });
            if date.is_none() {
                if let Some(i) = o.on.iter().position(|x| x.1 == Expr::ReportDate) {
                    let c = o.on.remove(i).0;
                    date = Some(call(Func::DateOnly, vec![col("child", &c)]));
                }
            }
            let (Some(d), false) = (date, two) else {
                *filter = and(keep);
                return 0;
            };
            // the limits first, as they are written elsewhere
            let mut all: Vec<Pred> = s
                .iter()
                .map(|(op, x)| cmp_pred(d.clone(), *op, x.clone()))
                .collect();
            all.extend(parts);
            *filter = and(all);
            1
        }
        Expr::Call { args, .. } => args.iter_mut().map(|a| put(a, s)).sum(),
        Expr::Case { when, otherwise } => {
            when.iter_mut().map(|w| put(&mut w.1, s)).sum::<usize>() + put(otherwise, s)
        }
        _ => 0,
    }
}
/// `e` over every other stretch of time.
pub fn others(e: &Expr) -> Vec<Expr> {
    let mut out: Vec<Expr> = vec![];
    for s in stretches() {
        let mut x = e.clone();
        if put(&mut x, &s) > 0 && x != *e {
            out.push(x);
        }
    }
    out
}
