//! The shared words of the engine. Every other crate speaks only these types.
//! Data -> `Database`; staff workbooks -> `Region`s; what the finder returns -> `Finding`.
pub mod rule;
pub mod value;
use chrono::NaiveDate;
pub use rule::*;
use serde::{Deserialize, Serialize};
pub use value::Value;

/// A local, in-memory copy of the company's database (or of the part that was read).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Database {
    pub tables: Vec<Table>,
    /// Foreign keys the database itself declares. Old databases usually declare none.
    pub declared_links: Vec<Link>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Table {
    /// As the source writes it, with schema if any: `dbo.Orders`.
    pub name: String,
    pub columns: Vec<Column>,
    pub rows: usize,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Column {
    pub name: String,
    pub kind: Kind,
    /// Type as the source declares it: `decimal(18,3)`.
    pub declared: String,
    pub primary_key: bool,
    pub cells: Vec<Value>,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Kind {
    Bool,
    Int,
    Num,
    #[default]
    Text,
    Date,
    DateTime,
}
/// Many rows of `from` point at one row of `to`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Link {
    pub from_table: String,
    pub from_columns: Vec<String>,
    pub to_table: String,
    pub to_columns: Vec<String>,
}

/// One logical table that staff keep in a workbook, already straightened out:
/// a sheet per month, or day blocks side by side, become plain rows here.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Region {
    /// Stable name: `Workbook name / sheet or sheet family / n`.
    pub id: String,
    pub workbook: String,
    pub layout: Layout,
    pub fields: Vec<Field>,
    pub rows: Vec<Record>,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Layout {
    /// One heading row (or a few stacked), one line per record.
    #[default]
    List,
    /// The same list on several sheets, one per period; the sheet name carries the period.
    SheetPerPeriod,
    /// Entities down, days (or other values) across, one or more measures per day.
    Cross { measures: Vec<String> },
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Field {
    /// Heading as people read it, stacked headings joined with ` / `.
    pub heading: String,
    /// Where it stands on the first sheet it was seen: `C`.
    pub letter: String,
    /// Decimals the number format shows, if it is a number column.
    pub decimals: Option<u8>,
    pub percent: bool,
    /// The formula most data cells hold, relative form (`RC[-1]*2`), and the share that hold it.
    pub formula: Option<(String, f64)>,
    /// A field the reader derived (the day of a block, the month of a sheet), not a column of its own.
    pub derived: bool,
    /// Other headings the same column has on some sheets; `heading` is the most recent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<String>,
    /// What the reader put right in this field, in words: a day typed wrong over a block.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Record {
    pub cells: Vec<Cell>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Cell {
    pub value: Value,
    /// `Sheet!C14`; empty for derived cells.
    pub at: String,
    /// True when the cell holds a formula (the value is the saved result).
    pub formula: bool,
}

/// All the engine says about one region.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Finding {
    pub region: String,
    /// Which records exist. None: people decide which rows are there.
    pub rowset: Option<RowRule>,
    pub fields: Vec<FieldFinding>,
    pub mistakes: Vec<Mistake>,
    pub score: Score,
    /// Set when a written and proven SELECT makes the rows instead of `rowset`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sql: Option<WrittenSql>,
}
/// One SELECT somebody wrote for a report and `prove` checked against the workbooks. The two dates are
/// `:from` and `:to` (or the dialect's own markers), run through `source::Source::select`.
/// Fields it fills have the source `Rule` or `RuleThenTyped` with `Expr::Col { alias: ALIAS, column: heading }`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WrittenSql {
    pub text: String,
    /// `sqlite`, `sqlserver`, `postgres` or `mysql`.
    pub dialect: String,
    /// Result column with the report date of a row.
    pub day: Option<String>,
    /// Headings that tell the rows of one report apart.
    pub key: Vec<String>,
    /// Heading and the result column that fills it.
    pub columns: Vec<(String, String)>,
    /// People decide which rows there are; the SELECT is looked up by `key`.
    pub rows_by_people: bool,
}
impl WrittenSql {
    /// The alias that means "a result column of the written SELECT".
    pub const ALIAS: &'static str = "sql";
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FieldFinding {
    pub heading: String,
    pub source: Source,
    /// 0..1, calibrated: of all rules given 0.9, nine in ten must hold on unseen dates.
    pub confidence: f64,
    pub score: Score,
    /// Plain English, one or two sentences a clerk understands.
    pub explain: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Source {
    /// Comes from the database. The expression is read in the row context of `Finding::rowset`.
    Rule(Expr),
    /// The workbook works it out from other columns; keep its formula.
    Formula(String),
    /// The database gives a first value that people change on some rows.
    RuleThenTyped(Expr),
    /// A person types it. `why` says what was tried.
    Typed {
        why: String,
    },
    Constant(Value),
    /// 1, 2, 3 down the sheet (restarting per `Some(field)`).
    RunningNumber {
        restart: Option<String>,
    },
    Blank,
    /// Something fits, but not well enough to trust. Never used to fill.
    Unsure {
        best: Option<Expr>,
        why: String,
    },
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct Score {
    pub cells: usize,
    pub matched: usize,
    /// Same, on the dates the finder kept aside for itself.
    pub held_cells: usize,
    pub held_matched: usize,
    /// Row check: rows of the workbook that the rule makes, and rows it makes that are not there.
    pub rows: usize,
    pub rows_found: usize,
    pub rows_extra: usize,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Mistake {
    pub at: String,
    pub heading: String,
    pub in_book: Value,
    pub expected: Value,
    pub kind: MistakeKind,
    pub explain: String,
    pub confidence: f64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MistakeKind {
    DigitsSwapped,
    DecimalPoint,
    Typo,
    WrongRow,
    WrongDay,
    WrongCode,
    MissingRow,
    ExtraRow,
    DoubleRow,
    Stale,
    BrokenFormula,
    Other,
}
/// The dates a run is asked for, both inclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Period {
    pub from: NaiveDate,
    pub to: NaiveDate,
}
