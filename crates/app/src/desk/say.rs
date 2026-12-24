//! Rules in plain English, for rules a person corrected and for the rule that makes the rows.
use super::wire::{say, DateStyle};
use model::*;

pub struct Speaker<'a> {
    pub rule: &'a RowRule,
    pub dates: DateStyle,
}
fn q(s: &str) -> String {
    format!("“{s}”")
}
fn and(v: Vec<String>, word: &str) -> String {
    match v.len() {
        0 => String::new(),
        1 => v.into_iter().next().unwrap_or_default(),
        n => format!("{} {word} {}", v[..n - 1].join(", "), v[n - 1]),
    }
}
impl Speaker<'_> {
    /// “One row for every invoice whose invoice_date is the report date, only where status is POSTED.”
    pub fn rows(&self) -> String {
        let r = self.rule;
        let mut s = if r.group_by.is_empty() {
            format!("One row for every record in the table {}", q(&r.table))
        } else {
            let by = r.group_by.iter().map(|e| self.expr(e)).collect();
            format!(
                "One row for each different {} in the table {}",
                and(by, "and"),
                q(&r.table)
            )
        };
        if let Some(d) = &r.day {
            let date = self.expr(&d.date);
            s += &match &d.window {
                Window::Same => format!(", where {date} is the report date"),
                Window::Offset(-1) => format!(", where {date} is the day before the report date"),
                Window::Offset(n) if *n < 0 => {
                    format!(", where {date} is {} days before the report date", -n)
                }
                Window::Offset(n) => format!(", where {date} is {n} day(s) after the report date"),
                Window::PreviousWorkingDays => format!(
                    ", where {date} is the previous working day (after days off, those days too)"
                ),
                Window::SameMonth => format!(", where {date} is in the month of the report date"),
                Window::MonthToDate => {
                    format!(", where {date} is from the 1st of the month up to the report date")
                }
                Window::UpTo => format!(", where {date} is on or before the report date"),
            };
        }
        if r.filter != Pred::True {
            s += &format!(", only when {}", self.pred(&r.filter));
        }
        let must: Vec<_> = r
            .joins
            .iter()
            .filter(|j| j.required)
            .map(|j| q(&j.table))
            .collect();
        if !must.is_empty() {
            s += &format!(
                ", and only when there is a matching record in {}",
                and(must, "and")
            );
        }
        if r.having != Pred::True {
            s += &format!(", keeping only those where {}", self.pred(&r.having));
        }
        s + "."
    }
    /// One sentence for a column.
    pub fn column(&self, e: &Expr) -> String {
        let s = self.expr(e);
        let mut c = s.chars();
        let first: String = c
            .next()
            .map(|x| x.to_uppercase().collect())
            .unwrap_or_default();
        format!("{first}{}.", c.as_str())
    }
    fn table_of(&self, alias: &str) -> Option<&Join> {
        self.rule.joins.iter().find(|j| j.alias == alias)
    }
    pub fn expr(&self, e: &Expr) -> String {
        let v = |e: &Value| match e {
            v if v.is_blank() => "blank".into(),
            v => say(v, self.dates),
        };
        match e {
            Expr::Col { alias, column } => match self.table_of(alias) {
                Some(j) => format!("{} from the table {}", q(column), q(&j.table)),
                None => q(column),
            },
            Expr::Const(x) => v(x),
            Expr::ReportDate => "the report date".into(),
            Expr::Call { f, args } => self.call(*f, args),
            Expr::Agg {
                f,
                of,
                filter,
                over,
            } => {
                let what = self.expr(of);
                let mut s = match f {
                    AggFunc::Sum => format!("the sum of {what}"),
                    AggFunc::Count => "the number of records".into(),
                    AggFunc::CountDistinct => format!("how many different {what} there are"),
                    AggFunc::Min => format!("the smallest {what}"),
                    AggFunc::Max => format!("the largest {what}"),
                    AggFunc::Avg => format!("the average of {what}"),
                    AggFunc::First => format!("the first {what}"),
                    AggFunc::Last => format!("the last {what}"),
                    AggFunc::JoinText => format!("every different {what}, with commas between"),
                };
                if let Some(o) = over {
                    s += &format!(" in the table {} that belong to this row", q(&o.table));
                }
                if *filter != Pred::True {
                    s += &format!(", counting only where {}", self.pred(filter));
                }
                s
            }
            Expr::Case { when, otherwise } => {
                let mut parts: Vec<_> = when
                    .iter()
                    .map(|(p, e)| format!("{} when {}", self.expr(e), self.pred(p)))
                    .collect();
                parts.push(format!("otherwise {}", self.expr(otherwise)));
                parts.join("; ")
            }
            Expr::Map { of, pairs, .. } => {
                let shown: Vec<_> = pairs
                    .iter()
                    .take(4)
                    .map(|(a, b)| format!("{} is written {}", v(a), v(b)))
                    .collect();
                let more = if pairs.len() > 4 {
                    format!(" and {} more", pairs.len() - 4)
                } else {
                    String::new()
                };
                format!(
                    "{}, put into words with a list ({}{more})",
                    self.expr(of),
                    shown.join(", ")
                )
            }
        }
    }
    fn call(&self, f: Func, args: &[Expr]) -> String {
        let a: Vec<String> = args.iter().map(|x| self.expr(x)).collect();
        let one = a.first().cloned().unwrap_or_default();
        let two = a.get(1).cloned().unwrap_or_default();
        match f {
            Func::Add => a.join(" plus "),
            Func::Sub => a.join(" minus "),
            Func::Mul => a.join(" times "),
            Func::Div => a.join(" divided by "),
            Func::Neg => format!("minus {one}"),
            Func::Abs => format!("{one} without its sign"),
            Func::Round if a.len() > 1 => format!("{one}, rounded to {two} decimals"),
            Func::Round => format!("{one}, rounded"),
            Func::Trim | Func::ToText | Func::ToNumber | Func::DateOnly => one,
            Func::Upper => format!("{one} in capitals"),
            Func::Lower => format!("{one} in small letters"),
            Func::Concat => format!("{} put together", and(a, "and")),
            Func::Left => format!("the first {two} characters of {one}"),
            Func::Right => format!("the last {two} characters of {one}"),
            Func::Mid => format!(
                "{} characters of {one} from position {two}",
                a.get(2).cloned().unwrap_or_default()
            ),
            Func::Before => format!("the part of {one} before “{two}”"),
            Func::After => format!("the part of {one} after “{two}”"),
            Func::PadLeft => format!("{one} filled up to {two} characters"),
            Func::Len => format!("the length of {one}"),
            Func::AddDays => format!("{one} plus {two} days"),
            Func::DaysBetween => format!("the days from {two} to {one}"),
            Func::Year => format!("the year of {one}"),
            Func::Month => format!("the month number of {one}"),
            Func::Day => format!("the day of the month of {one}"),
            Func::MonthName => format!("the month name of {one}"),
            Func::Coalesce => format!("the first of {} that is not blank", and(a, "and")),
            Func::NullIf => format!("{one}, or blank when it is {two}"),
        }
    }
    pub fn pred(&self, p: &Pred) -> String {
        match p {
            Pred::True => "always".into(),
            Pred::All(v) => and(v.iter().map(|p| self.pred(p)).collect(), "and"),
            Pred::Any(v) => format!(
                "either {}",
                and(v.iter().map(|p| self.pred(p)).collect(), "or")
            ),
            Pred::Not(p) => match &**p {
                Pred::Blank(e) => format!("{} is filled in", self.expr(e)),
                Pred::In { of, values } => format!(
                    "{} is none of {}",
                    self.expr(of),
                    and(values.iter().map(|v| say(v, self.dates)).collect(), "and")
                ),
                p => format!("it is not true that {}", self.pred(p)),
            },
            Pred::Cmp { left, op, right } => {
                let word = match op {
                    Op::Eq => "is",
                    Op::Ne => "is not",
                    Op::Lt => "is less than",
                    Op::Le => "is at most",
                    Op::Gt => "is more than",
                    Op::Ge => "is at least",
                };
                format!("{} {word} {}", self.expr(left), self.expr(right))
            }
            Pred::In { of, values } => format!(
                "{} is one of {}",
                self.expr(of),
                and(values.iter().map(|v| say(v, self.dates)).collect(), "or")
            ),
            Pred::Blank(e) => format!("{} is blank", self.expr(e)),
            Pred::StartsWith { of, prefix } => format!("{} starts with {prefix}", self.expr(of)),
            Pred::Contains { of, part } => format!("{} contains {part}", self.expr(of)),
            Pred::Exists(o, p) => {
                let s = format!("there is a record for it in the table {}", q(&o.table));
                if **p == Pred::True {
                    s
                } else {
                    format!("{s} where {}", self.pred(p))
                }
            }
        }
    }
}
