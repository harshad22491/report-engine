//! The rule language: small enough to search, to say in English, and to turn into one SELECT.
use crate::Value;
use chrono::{NaiveDateTime, Timelike};
use serde::{Deserialize, Serialize};

/// Which rows a report has.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RowRule {
    /// `row` is the alias of this table in every expression.
    pub table: String,
    /// Tables reached from the row, one match each. Later joins may use earlier aliases.
    pub joins: Vec<Join>,
    pub filter: Pred,
    /// One report row per distinct set of these, instead of one per table row.
    /// When set, plain columns outside the set may appear only inside `Expr::Agg`.
    pub group_by: Vec<Expr>,
    /// Keep a group only if this holds.
    pub having: Pred,
    /// The date that decides which report date a row belongs to, and how.
    pub day: Option<DayRule>,
    pub order_by: Vec<(Expr, bool)>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DayRule {
    pub date: Expr,
    pub window: Window,
}
/// How a row's date must stand to the report date D.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Window {
    /// The row's date is D (the report covers the days asked for).
    Same,
    /// The row's date is D + this many days (yesterday's work reported today: -1).
    Offset(i32),
    /// As `Offset(-1)`, and the first working day also covers the days off before it.
    PreviousWorkingDays,
    SameMonth,
    /// From the first day of the month up to D.
    MonthToDate,
    /// On or before D: everything still there on D (use with an "open on D" filter).
    UpTo,
}
/// A lookup that finds at most one row.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Join {
    pub alias: String,
    pub table: String,
    /// `table.column = expression over earlier aliases`.
    pub on: Vec<(String, Expr)>,
    /// Extra fixed conditions on the joined table (`type = 'WORK'`).
    pub filter: Pred,
    /// When several rows match: take the first in this order (true = descending).
    pub pick: Vec<(String, bool)>,
    /// Rows without a match are dropped.
    pub required: bool,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Expr {
    Col {
        alias: String,
        column: String,
    },
    Const(Value),
    /// The report date the row is made for.
    ReportDate,
    Call {
        f: Func,
        args: Vec<Expr>,
    },
    /// Fold rows. `over` None: the rows of the current group. Some: rows of another table that belong to this row.
    Agg {
        f: AggFunc,
        of: Box<Expr>,
        filter: Pred,
        over: Option<Box<Over>>,
    },
    Case {
        when: Vec<(Pred, Expr)>,
        otherwise: Box<Expr>,
    },
    /// A fixed code list learnt from the workbook (`Y` -> `Yellow`), kept as data people can edit.
    Map {
        of: Box<Expr>,
        pairs: Vec<(Value, Value)>,
        otherwise: Option<Box<Expr>>,
    },
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Over {
    /// Alias `child` inside the fold.
    pub table: String,
    pub on: Vec<(String, Expr)>,
    /// Lookups made from the child row, usable in `of` and `filter`.
    pub joins: Vec<Join>,
    /// For First, Last and Join.
    pub order_by: Vec<(Expr, bool)>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AggFunc {
    Sum,
    Count,
    CountDistinct,
    Min,
    Max,
    Avg,
    First,
    Last,
    /// Distinct values joined with ", ".
    JoinText,
}
/// What `Func::TimeText` can write, spelled exactly so. HH counts to 23; with AM the hour goes from
/// 12 (midnight, noon) to 11, `hh` with a zero in front and `h` without.
pub const TIME_FORMS: [&str; 6] = [
    "HH:MM",
    "HH:MM:SS",
    "hh:MM AM",
    "hh:MM:SS AM",
    "h:MM AM",
    "h:MM:SS AM",
];
/// How `Func::TimeText` writes: 12-hour clock, a zero before one digit of the hour, seconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clock {
    pub noon: bool,
    pub padded: bool,
    pub seconds: bool,
}
impl Clock {
    /// One of `TIME_FORMS`, spelled exactly so.
    pub fn of(form: &str) -> Option<Clock> {
        TIME_FORMS.contains(&form).then(|| Clock {
            noon: form.ends_with("AM"),
            padded: !form.starts_with("h:"),
            seconds: form.contains("SS"),
        })
    }
    pub fn write(self, t: NaiveDateTime) -> String {
        let (pm, hour) = t.hour12();
        let h = if self.noon { hour } else { t.hour() };
        let mut s = if self.padded {
            format!("{h:02}")
        } else {
            h.to_string()
        };
        s += &format!(":{:02}", t.minute());
        if self.seconds {
            s += &format!(":{:02}", t.second());
        }
        if self.noon {
            s += if pm { " PM" } else { " AM" };
        }
        s
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Func {
    // numbers
    Add,
    Sub,
    Mul,
    /// Null when the divisor is 0 or Null.
    Div,
    Neg,
    Abs,
    /// (x, decimals), halves away from zero like Excel.
    Round,
    // text; positions count from 1
    Trim,
    Upper,
    Lower,
    Concat,
    Left,
    Right,
    Mid,
    /// The part of the text before / after the first separator: (x, sep).
    Before,
    After,
    /// (x, width, pad character)
    PadLeft,
    Len,
    ToText,
    ToNumber,
    // dates
    /// The day of a date with a time.
    DateOnly,
    /// (x, days)
    AddDays,
    /// (later, earlier) in days
    DaysBetween,
    Year,
    Month,
    Day,
    /// "Jan"
    MonthName,
    /// The time of day of a moment: (x, how it is written), cut to the minute or second, never rounded.
    /// Written as one of `TIME_FORMS`. A day without a time has none, and is refused.
    TimeText,
    // blanks
    /// First that is not blank.
    Coalesce,
    /// Blank when equal to the second.
    NullIf,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Pred {
    #[default]
    True,
    All(Vec<Pred>),
    Any(Vec<Pred>),
    Not(Box<Pred>),
    Cmp {
        left: Box<Expr>,
        op: Op,
        right: Box<Expr>,
    },
    In {
        of: Box<Expr>,
        values: Vec<Value>,
    },
    Blank(Box<Expr>),
    StartsWith {
        of: Box<Expr>,
        prefix: String,
    },
    Contains {
        of: Box<Expr>,
        part: String,
    },
    /// A row of another table exists for this row.
    Exists(Box<Over>, Box<Pred>),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Op {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}
