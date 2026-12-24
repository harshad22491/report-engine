//! A rule in the words of a clerk: one or two sentences, the names as the database has them.
use model::{AggFunc, Expr, Func, Join, Op, Over, Pred, RowRule, Value, Window};

fn short(t: &str) -> &str {
    t.rsplit('.').next().unwrap_or(t)
}
fn value(v: &Value) -> String {
    match v {
        Value::Null => "blank".into(),
        Value::Bool(b) => if *b { "yes" } else { "no" }.into(),
        Value::Int(i) => i.to_string(),
        Value::Num(x) => eval::semantics::num_text(*x),
        Value::Text(t) if t.trim().is_empty() => "blank".into(),
        Value::Text(t) => format!("\"{t}\""),
        Value::Date(d) => d.format("%d/%m/%Y").to_string(),
        Value::DateTime(t) => t.format("%d/%m/%Y %H:%M").to_string(),
    }
}
fn list(v: &[String], word: &str) -> String {
    match v {
        [] => String::new(),
        [a] => a.clone(),
        [a @ .., b] => format!("{} {word} {b}", a.join(", ")),
    }
}
struct Names<'r> {
    row: &'r str,
    joins: Vec<&'r Join>,
    child: Option<&'r str>,
}
impl<'r> Names<'r> {
    fn table(&self, alias: &str) -> &'r str {
        if alias.eq_ignore_ascii_case("row") {
            return self.row;
        }
        if alias.eq_ignore_ascii_case("child") {
            return self.child.unwrap_or("the lines");
        }
        self.joins
            .iter()
            .rev()
            .find(|j| j.alias.eq_ignore_ascii_case(alias))
            .map_or("another table", |j| short(&j.table))
    }
    fn under(&self, o: &'r Over) -> Names<'r> {
        Names {
            row: self.row,
            joins: self.joins.iter().copied().chain(&o.joins).collect(),
            child: Some(short(&o.table)),
        }
    }
    fn expr(&self, e: &'r Expr) -> String {
        match e {
            Expr::Col { alias, column } => format!("{column} of {}", self.table(alias)),
            Expr::Const(v) => value(v),
            Expr::ReportDate => "the report date".into(),
            Expr::Call { f, args } => self.call(*f, args),
            Expr::Agg {
                f,
                of,
                filter,
                over,
            } => {
                let n;
                let (names, place) = match over {
                    Some(o) => {
                        n = self.under(o);
                        (&n, format!("the matching rows of {}", short(&o.table)))
                    }
                    None => (self, "the rows together".to_string()),
                };
                let of_s = names.expr(of);
                let what = match f {
                    AggFunc::Sum => format!("the total of {of_s} over {place}"),
                    AggFunc::Count if matches!(**of, Expr::Const(_)) => {
                        format!("how many there are of {place}")
                    }
                    AggFunc::Count => format!("how many of {place} have {of_s}"),
                    AggFunc::CountDistinct => format!("how many different {of_s} {place} have"),
                    AggFunc::Min => format!("the smallest {of_s} among {place}"),
                    AggFunc::Max => format!("the largest {of_s} among {place}"),
                    AggFunc::Avg => format!("the average {of_s} over {place}"),
                    AggFunc::First => format!("{of_s} from the first of {place}"),
                    AggFunc::Last => format!("{of_s} from the last of {place}"),
                    AggFunc::JoinText => format!("every different {of_s} in {place}, with commas"),
                };
                match names.pred(filter) {
                    None => what,
                    Some(p) => format!("{what}, counting only those where {p}"),
                }
            }
            Expr::Case { when, otherwise } => {
                let mut parts: Vec<String> = when
                    .iter()
                    .map(|(p, e)| {
                        format!(
                            "{} when {}",
                            self.expr(e),
                            self.pred(p).unwrap_or_else(|| "always".into())
                        )
                    })
                    .collect();
                parts.push(format!("otherwise {}", self.expr(otherwise)));
                parts.join(", ")
            }
            Expr::Map {
                of,
                pairs,
                otherwise,
            } => {
                let shown: Vec<String> = pairs
                    .iter()
                    .take(3)
                    .map(|(a, b)| format!("{} becomes {}", value(a), value(b)))
                    .collect();
                let more = if pairs.len() > 3 {
                    format!(" and {} more", pairs.len() - 3)
                } else {
                    String::new()
                };
                let other = match otherwise {
                    None => String::new(),
                    Some(o) if **o == **of => ", anything else stays as it is".into(),
                    Some(o) => format!(", anything else becomes {}", self.expr(o)),
                };
                format!(
                    "{} put into words ({}{more}{other})",
                    self.expr(of),
                    shown.join(", ")
                )
            }
        }
    }
    fn call(&self, f: Func, args: &'r [Expr]) -> String {
        let a: Vec<String> = args.iter().map(|e| self.part(e)).collect();
        let x = |i: usize| a.get(i).cloned().unwrap_or_default();
        match f {
            Func::Add => a.join(" plus "),
            Func::Sub => format!("{} less {}", x(0), x(1)),
            Func::Mul => a.join(" times "),
            Func::Div => format!("{} divided by {}", x(0), x(1)),
            Func::Neg => format!("{} with the sign turned", x(0)),
            Func::Abs => format!("{} without its sign", x(0)),
            Func::Round => match args.get(1) {
                Some(Expr::Const(Value::Int(0))) => format!("{} rounded to a whole number", x(0)),
                _ => format!("{} rounded to {} decimals", x(0), x(1)),
            },
            Func::Trim | Func::ToText | Func::ToNumber | Func::DateOnly => x(0),
            Func::Upper => format!("{} in capitals", x(0)),
            Func::Lower => format!("{} in small letters", x(0)),
            Func::Concat => format!("{} written one after the other", list(&a, "and")),
            Func::Left => format!("the first {} characters of {}", x(1), x(0)),
            Func::Right => format!("the last {} characters of {}", x(1), x(0)),
            Func::Mid => format!("{} characters of {} from character {}", x(2), x(0), x(1)),
            Func::Before => format!("the part of {} before {}", x(0), x(1)),
            Func::After => format!("the part of {} after {}", x(0), x(1)),
            Func::PadLeft => format!(
                "{} filled up in front with {} to {} characters",
                x(0),
                x(2),
                x(1)
            ),
            Func::Len => format!("the number of characters in {}", x(0)),
            Func::AddDays => match args.get(1) {
                Some(Expr::Const(Value::Int(n))) if *n < 0 => {
                    format!("{} day(s) before {}", -n, x(0))
                }
                _ => format!("{} day(s) after {}", x(1), x(0)),
            },
            Func::DaysBetween => format!("the days from {} to {}", x(1), x(0)),
            Func::Year => format!("the year of {}", x(0)),
            Func::Month => format!("the month number of {}", x(0)),
            Func::Day => format!("the day of the month of {}", x(0)),
            Func::MonthName => format!("the month name of {}", x(0)),
            Func::TimeText => match args.get(1) {
                Some(Expr::Const(Value::Text(form))) => format!("the time ({form}) of {}", x(0)),
                _ => format!("the time of {}", x(0)),
            },
            Func::Coalesce => a.join(", or if that is blank "),
            Func::NullIf => format!("{}, but blank when it is {}", x(0), x(1)),
        }
    }
    /// In brackets when it is itself made of parts.
    fn part(&self, e: &'r Expr) -> String {
        let s = self.expr(e);
        let made = matches!(
            e,
            Expr::Call {
                f: Func::Add | Func::Sub | Func::Mul | Func::Div | Func::Concat | Func::Coalesce,
                ..
            } | Expr::Case { .. }
                | Expr::Agg { .. }
        );
        if made {
            format!("({s})")
        } else {
            s
        }
    }
    /// None: always true.
    fn pred(&self, p: &'r Pred) -> Option<String> {
        self.test(p, true)
    }
    fn test(&self, p: &'r Pred, yes: bool) -> Option<String> {
        let is = |a: &str, b: &str| if yes { a.to_string() } else { b.to_string() };
        Some(match p {
            Pred::True if yes => return None,
            Pred::True => "never".into(),
            Pred::All(v) | Pred::Any(v) => {
                let all = matches!(p, Pred::All(_)) == yes;
                let parts: Vec<String> = v
                    .iter()
                    .filter_map(|p| {
                        let mixed = matches!(p, Pred::All(x) | Pred::Any(x) if x.len() > 1);
                        let s = self.test(p, yes)?;
                        Some(if mixed && v.len() > 1 {
                            format!("({s})")
                        } else {
                            s
                        })
                    })
                    .collect();
                if parts.is_empty() {
                    return None;
                }
                parts.join(if all { " and " } else { " or " })
            }
            Pred::Not(p) => return self.test(p, !yes),
            Pred::Cmp { left, op, right } => {
                let op = match (op, yes) {
                    (Op::Eq, true) | (Op::Ne, false) => "is",
                    (Op::Ne, true) | (Op::Eq, false) => "is not",
                    (Op::Lt, true) => "is less than",
                    (Op::Lt, false) => "is not less than",
                    (Op::Le, true) => "is at most",
                    (Op::Le, false) => "is not at most",
                    (Op::Gt, true) => "is more than",
                    (Op::Gt, false) => "is not more than",
                    (Op::Ge, true) => "is at least",
                    (Op::Ge, false) => "is not at least",
                };
                format!("{} {op} {}", self.part(left), self.part(right))
            }
            Pred::In { of, values } => {
                let v: Vec<String> = values.iter().map(value).collect();
                format!(
                    "{} {} {}",
                    self.part(of),
                    is("is", "is not"),
                    list(&v, "or")
                )
            }
            Pred::Blank(e) => format!("{} {}", self.part(e), is("is blank", "is filled in")),
            Pred::StartsWith { of, prefix } => format!(
                "{} {} \"{prefix}\"",
                self.part(of),
                is("starts with", "does not start with")
            ),
            Pred::Contains { of, part } => format!(
                "{} {} \"{part}\"",
                self.part(of),
                is("contains", "does not contain")
            ),
            Pred::Exists(o, p) => {
                let n = self.under(o);
                let s = format!(
                    "{} a matching row in {}",
                    is("there is", "there is not"),
                    short(&o.table)
                );
                match n.pred(p) {
                    Some(t) => format!("{s} where {t}"),
                    None => s,
                }
            }
        })
    }
}
fn capital(s: String) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => s,
    }
}
fn names(rule: &RowRule) -> Names<'_> {
    Names {
        row: short(&rule.table),
        joins: rule.joins.iter().collect(),
        child: None,
    }
}
/// One field: "Name of party, found by code = party of orders."
pub fn explain(rule: &RowRule, e: &Expr) -> String {
    let n = names(rule);
    let mut s = capital(n.expr(e));
    // Say how the looked-up table is reached when the field is simply one of its columns.
    if let Expr::Col { alias, .. } = e {
        if let Some(j) = rule
            .joins
            .iter()
            .find(|j| j.alias.eq_ignore_ascii_case(alias))
        {
            let on: Vec<String> =
                j.on.iter()
                    .map(|(c, e)| format!("{c} is {}", n.expr(e)))
                    .collect();
            if !on.is_empty() {
                s += &format!(", from the row whose {}", list(&on, "and"));
            }
            if let Some(p) = n.pred(&j.filter) {
                s += &format!(", where {p}");
            }
            if let Some((c, desc)) = j.pick.first() {
                let end = if *desc { "highest" } else { "lowest" };
                s += &format!(" (the one with the {end} {c} if there are several)");
            }
        }
    }
    s + "."
}
/// Which rows the report has.
pub fn explain_rows(rule: &RowRule) -> String {
    let n = names(rule);
    let mut s = if rule.group_by.is_empty() {
        format!("One line for each row of {}", n.row)
    } else {
        let by: Vec<String> = rule.group_by.iter().map(|e| n.expr(e)).collect();
        format!(
            "One line for each different {} in {}",
            list(&by, "and"),
            n.row
        )
    };
    if let Some(d) = &rule.day {
        let date = match &d.date {
            Expr::Col { alias, column } if alias.eq_ignore_ascii_case("row") => column.clone(),
            e => n.expr(e),
        };
        s += &match &d.window {
            Window::Same => format!(" whose {date} is the report date"),
            Window::Offset(-1) => format!(" whose {date} is the day before the report date"),
            Window::Offset(k) if *k < 0 => {
                format!(" whose {date} is {} days before the report date", -k)
            }
            Window::Offset(k) => format!(" whose {date} is {k} day(s) after the report date"),
            Window::PreviousWorkingDays => format!(
                " whose {date} is the last working day before the report date, or a day off since then"
            ),
            Window::SameMonth => format!(" whose {date} is in the month of the report date"),
            Window::MonthToDate => {
                format!(" whose {date} is from the first of the month to the report date")
            }
            Window::UpTo => format!(" whose {date} is on or before the report date"),
        };
    }
    let mut also = vec![];
    for j in rule.joins.iter().filter(|j| j.required) {
        also.push(format!("it has a match in {}", short(&j.table)));
    }
    also.extend(n.pred(&rule.filter));
    if !also.is_empty() {
        s += &format!(". Only where {}", also.join(" and "));
    }
    if let Some(h) = n.pred(&rule.having) {
        s += &format!(". Shown only if {h}");
    }
    s + "."
}
