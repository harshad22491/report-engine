//! A rule as one SELECT for the company's own database, whose answer equals `eval`'s, and as plain English.
pub mod dialect;
mod explain;
mod simple;
mod write;
use chrono::{NaiveDate, Weekday};
pub use dialect::Dialect;
use eval::Ctx;
pub use explain::{explain, explain_rows};
use model::{Database, Expr, Finding, RowRule, Source};

#[derive(Clone, Debug)]
pub struct Opts {
    pub weekly_off: Vec<Weekday>,
    pub holidays: Vec<NaiveDate>,
    /// A first column `report date`.
    pub report_date: bool,
    /// Use what is true of every row read (one match per key, no spaces at the end) to write
    /// shorter and faster SQL. Only tables that were read whole count. What is relied on is in `notes`.
    pub trust_data: bool,
    /// The database itself tells `a` from `A` (SQL Server with a `_CS_` or `_BIN` collation).
    pub case_sensitive: bool,
}
impl Default for Opts {
    fn default() -> Self {
        Opts {
            weekly_off: vec![Weekday::Sun],
            holidays: vec![],
            report_date: true,
            trust_data: true,
            case_sensitive: false,
        }
    }
}
/// One SELECT with exactly two parameters, the first and the last report date, both included.
/// Bind them as dates. They are `@P1`, `@P2` for SQL Server, `$1`, `$2` for PostgreSQL,
/// `?1`, `?2` for SQLite (as `yyyy-mm-dd`) and two `?` in that order for MySQL.
///
/// MySQL refuses to compare texts of two collations: run `SET collation_connection =
/// @@collation_database` first. It also takes accents away (`e` is `é`), which `eval` does not.
/// MySQL 5.7 has no way to say a few folds of looked-up values; `select` answers those with an error.
///
/// SQLite keeps dates as text: with or without a time, a space or a `T` between, all count as the day
/// they start with. Times there are compared to the second.
#[derive(Clone, Debug)]
pub struct Query {
    pub sql: String,
    /// The names of the result columns, in order.
    pub columns: Vec<String>,
    /// What the statement relies on, in plain English.
    pub notes: Vec<String>,
}

/// `fields`: heading and expression of each column.
pub fn select(
    db: &Database,
    rule: &RowRule,
    fields: &[(String, Expr)],
    dialect: Dialect,
    opts: &Opts,
) -> Result<Query, String> {
    select_with(&Ctx::new(db), rule, fields, dialect, opts)
}
/// As `select`, with the indexes of a context that is already there.
pub fn select_with(
    ctx: &Ctx,
    rule: &RowRule,
    fields: &[(String, Expr)],
    dialect: Dialect,
    opts: &Opts,
) -> Result<Query, String> {
    let exprs: Vec<Expr> = fields.iter().map(|f| f.1.clone()).collect();
    let headings: Vec<String> = fields.iter().map(|f| f.0.clone()).collect();
    let (mut rule_t, mut fields_t) = eval::typed::compile(ctx.db, rule, &exprs)?;
    simple::rule(ctx, &mut rule_t, &mut fields_t);
    let about = vec![
        explain_rows(rule),
        "The two parameters are the first and the last report date, both included.".to_string(),
    ];
    write::Writer::new(ctx, dialect, opts).statement(&rule_t, &fields_t, &headings, &about)
}
/// The columns of a finding that come from the database. None when people decide which rows exist.
pub fn select_finding(
    db: &Database,
    finding: &Finding,
    dialect: Dialect,
    opts: &Opts,
) -> Option<Result<Query, String>> {
    let rule = finding.rowset.as_ref()?;
    let fields: Vec<(String, Expr)> = finding
        .fields
        .iter()
        .filter_map(|f| match &f.source {
            Source::Rule(e) | Source::RuleThenTyped(e) => Some((f.heading.clone(), e.clone())),
            Source::Constant(v) => Some((f.heading.clone(), Expr::Const(v.clone()))),
            _ => None,
        })
        .collect();
    Some(select(db, rule, &fields, dialect, opts))
}
