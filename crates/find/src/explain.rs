//! Rules in plain English.
use crate::cell::show;
use model::*;

fn list(v: &[String]) -> String {
    match v.len() {
        0 => String::new(),
        1 => v[0].clone(),
        n => format!("{} and {}", v[..n - 1].join(", "), v[n - 1]),
    }
}
fn short(t: &str) -> &str {
    t.rsplit('.').next().unwrap_or(t)
}
pub fn expr(e: &Expr, joins: &[Join]) -> String {
    match e {
        Expr::Col { alias, column } => match joins.iter().find(|j| j.alias == *alias) {
            Some(j) => {
                let by: Vec<String> = j.on.iter().map(|(_, e)| expr(e, joins)).collect();
                format!("{column} of {} (found by {})", short(&j.table), list(&by))
            }
            None => column.clone(),
        },
        Expr::Const(v) if v.is_blank() => "nothing".into(),
        Expr::Const(v) => match v {
            Value::Text(t) => format!("\"{t}\""),
            Value::Date(d) => d.format("%d/%m/%Y").to_string(),
            v => show(v),
        },
        Expr::ReportDate => "the report date".into(),
        Expr::Call { f, args } => {
            let a: Vec<String> = args.iter().map(|a| expr(a, joins)).collect();
            let two = |op: &str| {
                let wrap = |i: usize| match &args[i] {
                    Expr::Call {
                        f: Func::Add | Func::Sub | Func::Mul | Func::Div,
                        ..
                    } => format!("({})", a[i]),
                    _ => a[i].clone(),
                };
                format!("{} {op} {}", wrap(0), wrap(1))
            };
            match f {
                Func::Add => two("+"),
                Func::Sub => two("-"),
                Func::Mul => two("x"),
                Func::Div => two("/"),
                Func::Neg => format!("minus {}", a[0]),
                Func::Abs => format!("{} without its sign", a[0]),
                Func::Round => format!("{}, rounded to {} decimals", a[0], a[1]),
                Func::Trim | Func::ToText | Func::ToNumber => a[0].clone(),
                Func::Upper => format!("{} in capitals", a[0]),
                Func::Lower => format!("{} in small letters", a[0]),
                Func::Concat => list(&a).replace(" and ", ", then ").replace(", ", " "),
                Func::Left => format!("the first {} characters of {}", a[1], a[0]),
                Func::Right => format!("the last {} characters of {}", a[1], a[0]),
                Func::Mid => format!("{} characters of {} from number {}", a[2], a[0], a[1]),
                Func::Before => format!("the part of {} before {}", a[0], a[1]),
                Func::After => format!("the part of {} after {}", a[0], a[1]),
                Func::PadLeft => format!("{} filled up to {} places", a[0], a[1]),
                Func::Len => format!("the length of {}", a[0]),
                Func::DateOnly => format!("the day of {}", a[0]),
                Func::AddDays => format!("{} days after {}", a[1], a[0]),
                Func::DaysBetween => format!("days from {} to {}", a[1], a[0]),
                Func::Year => format!("the year of {}", a[0]),
                Func::Month => format!("the month of {}", a[0]),
                Func::Day => format!("the day number of {}", a[0]),
                Func::TimeText => format!("the time of {}", a[0]),
                Func::MonthName => format!("the month name of {}", a[0]),
                Func::Coalesce => {
                    format!("{}, or {} when that is empty", a[0], a[1..].join(", or "))
                }
                Func::NullIf => format!("{} (left empty when {})", a[0], a[1]),
            }
        }
        Expr::Agg {
            f,
            of,
            filter,
            over,
        } => {
            let (what, j): (String, Vec<Join>) = match over {
                Some(o) => {
                    let mut j = joins.to_vec();
                    j.extend(o.joins.clone());
                    let by: Vec<String> =
                        o.on.iter()
                            .map(|(c, e)| format!("{c} = {}", expr(e, joins)))
                            .collect();
                    (
                        format!("the {} rows with {}", short(&o.table), list(&by)),
                        j,
                    )
                }
                None => ("the rows of the line".into(), joins.to_vec()),
            };
            let when = match filter {
                Pred::True => String::new(),
                p => format!(", only where {}", pred(p, &j)),
            };
            let x = expr(of, &j);
            let first = over
                .as_ref()
                .and_then(|o| o.order_by.first())
                .map(|o| format!(" by {}", expr(&o.0, &j)))
                .unwrap_or_default();
            match f {
                AggFunc::Sum => format!("total of {x} over {what}{when}"),
                AggFunc::Count if matches!(**of, Expr::Const(_)) => {
                    format!("number of {}{when}", what.trim_start_matches("the "))
                }
                AggFunc::Count => format!("number of rows with {x} among {what}{when}"),
                AggFunc::CountDistinct => format!("number of different {x} among {what}{when}"),
                AggFunc::Min => format!("the smallest {x} of {what}{when}"),
                AggFunc::Max => format!("the largest {x} of {what}{when}"),
                AggFunc::Avg => format!("the average {x} of {what}{when}"),
                AggFunc::First => format!("{x} of the first{first} of {what}{when}"),
                AggFunc::Last => format!("{x} of the last{first} of {what}{when}"),
                AggFunc::JoinText => format!("every {x} of {what}{when}"),
            }
        }
        Expr::Case { when, otherwise } => {
            let mut s: Vec<String> = when
                .iter()
                .map(|(p, e)| format!("{} when {}", expr(e, joins), pred(p, joins)))
                .collect();
            s.push(format!("otherwise {}", expr(otherwise, joins)));
            s.join("; ")
        }
        Expr::Map { of, pairs, .. } => {
            let p: Vec<String> = pairs
                .iter()
                .take(6)
                .map(|(a, b)| format!("{} = {}", show(a), show(b)))
                .collect();
            format!(
                "{} written out ({}{})",
                expr(of, joins),
                p.join(", "),
                if pairs.len() > 6 { ", ..." } else { "" }
            )
        }
    }
}
pub fn pred(p: &Pred, joins: &[Join]) -> String {
    match p {
        Pred::True => "always".into(),
        Pred::All(v) => v
            .iter()
            .map(|p| pred(p, joins))
            .collect::<Vec<_>>()
            .join(" and "),
        Pred::Any(v) => format!(
            "({})",
            v.iter()
                .map(|p| pred(p, joins))
                .collect::<Vec<_>>()
                .join(" or ")
        ),
        Pred::Not(p) => match &**p {
            Pred::Blank(e) => format!("{} is filled", expr(e, joins)),
            Pred::In { of, values } => format!(
                "{} is none of {}",
                expr(of, joins),
                values.iter().map(show).collect::<Vec<_>>().join(", ")
            ),
            p => format!("not {}", pred(p, joins)),
        },
        Pred::Cmp { left, op, right } => {
            let o = match op {
                Op::Eq => "is",
                Op::Ne => "is not",
                Op::Lt => "is before or below",
                Op::Le => "is up to",
                Op::Gt => "is after or above",
                Op::Ge => "is from",
            };
            format!("{} {o} {}", expr(left, joins), expr(right, joins))
        }
        Pred::In { of, values } => format!(
            "{} is one of {}",
            expr(of, joins),
            values.iter().map(show).collect::<Vec<_>>().join(", ")
        ),
        Pred::Blank(e) => format!("{} is empty", expr(e, joins)),
        Pred::StartsWith { of, prefix } => format!("{} starts with {prefix}", expr(of, joins)),
        Pred::Contains { of, part } => format!("{} contains {part}", expr(of, joins)),
        Pred::Exists(o, p) => format!(
            "there is a row in {} where {}",
            short(&o.table),
            pred(p, joins)
        ),
    }
}
