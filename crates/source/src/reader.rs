//! What all databases share: the guard, writing the small SELECTs, looking names up in the catalog.
use crate::guard::{self, Marker};
use crate::{
    Access, Catalog, Dialect, Error, Filter, Limits, Read, Result, Rows, Source, TableInfo,
};
use chrono::{Days, NaiveDate};
use model::{Kind, Value};

/// One database connection. Only `Reader` calls it, and only with checked text.
pub(crate) trait Wire: Send {
    fn dialect(&self) -> Dialect;
    fn describe(&self) -> String;
    /// The database names may start with.
    fn database(&self) -> Option<String> {
        None
    }
    /// Every date marker is a `?` with its own value, instead of numbered ones.
    fn questions(&self) -> bool {
        self.dialect() == Dialect::MySql
    }
    fn catalog(&mut self) -> Result<Catalog>;
    /// `dates` holds one value per marker for `?` dialects, and always [from, to] for numbered ones.
    /// `declared`: name, type and key of each column when the caller knows them (a table read).
    fn run(
        &mut self,
        sql: &Safe,
        dates: &[NaiveDate],
        shape: Shape,
        limits: &Limits,
    ) -> Result<Rows>;
    fn access(&mut self) -> Result<Access> {
        Ok(Access::Unknown)
    }
    /// What people must know about how safe this connection is.
    fn notice(&self) -> Option<String> {
        None
    }
}
/// Text that went through the guard. Only this module can make one.
pub(crate) struct Safe(String);
impl Safe {
    pub fn text(&self) -> &str {
        &self.0
    }
}
/// Known columns of a table read: (name, declared, kind, key). None for a free SELECT.
pub(crate) type Shape<'a> = Option<(&'a str, &'a [crate::ColumnInfo])>;

pub(crate) struct Reader<W: Wire> {
    pub wire: W,
    limits: Limits,
    catalog: Option<Catalog>,
}
impl<W: Wire> Reader<W> {
    pub fn new(wire: W) -> Self {
        Reader {
            wire,
            limits: Limits::default(),
            catalog: None,
        }
    }
    fn known(&mut self) -> Result<&Catalog> {
        if self.catalog.is_none() {
            self.catalog = Some(self.wire.catalog()?);
        }
        Ok(self.catalog.as_ref().unwrap())
    }
}
impl<W: Wire> Source for Reader<W> {
    fn dialect(&self) -> Dialect {
        self.wire.dialect()
    }
    fn describe(&self) -> String {
        self.wire.describe()
    }
    fn notice(&self) -> Option<String> {
        self.wire.notice()
    }
    fn catalog(&mut self) -> Result<Catalog> {
        self.catalog = None;
        self.known().cloned()
    }
    fn limits(&mut self) -> &mut Limits {
        &mut self.limits
    }
    fn access(&mut self) -> Result<Access> {
        self.wire.access()
    }
    fn read(&mut self, what: &Read) -> Result<Rows> {
        let dialect = self.wire.dialect();
        let mut limits = self.limits;
        let info = self
            .known()?
            .table(&what.table)
            .ok_or_else(|| Error::Unknown(format!("table {}", what.table)))?
            .clone();
        let mut columns = Vec::new();
        for c in &what.columns {
            columns.push(
                info.column(c)
                    .ok_or_else(|| Error::Unknown(format!("column {c} of {}", info.name)))?
                    .clone(),
            );
        }
        if columns.is_empty() {
            columns = info.columns.clone();
        }
        if columns.is_empty() {
            return Err(Error::Unknown(format!("columns of {}", info.name)));
        }
        if let Some(n) = what.limit {
            limits.rows = limits.rows.min(n);
        }
        // one more than allowed, to know whether anything was left out
        let top = match what.limit {
            Some(n) if n <= self.limits.rows => Some(n),
            _ if self.limits.rows >= i32::MAX as usize => None,
            _ => Some(self.limits.rows + 1),
        };
        let sql = render(dialect, &info, &columns, what, top)?;
        let safe = guard::check(&sql, dialect, self.wire.database().as_deref())?;
        let mut rows =
            self.wire
                .run(&Safe(safe.sql), &[], Some((&info.name, &columns)), &limits)?;
        if what.limit.is_some_and(|n| rows.table.rows >= n) && rows.cut == Some("rows") {
            rows.cut = None; // asked for that many
        }
        Ok(rows)
    }
    fn select(&mut self, sql: &str, from: NaiveDate, to: NaiveDate) -> Result<Rows> {
        if from > to {
            return Err(Error::Refused("the first date is after the last".into()));
        }
        let dialect = self.wire.dialect();
        let questions = self.wire.questions();
        let c = guard::check_as(sql, dialect, self.wire.database().as_deref(), questions)?;
        let dates: Vec<NaiveDate> = if questions {
            let pick = |m: &Marker| if *m == Marker::From { from } else { to };
            c.markers.iter().map(pick).collect()
        } else {
            vec![from, to]
        };
        self.wire.run(&Safe(c.sql), &dates, None, &self.limits)
    }
}

pub(crate) fn name(dialect: Dialect, n: &str) -> Result<String> {
    if n.chars().any(|c| c.is_control()) {
        return Err(Error::Refused("a name with an invisible character".into()));
    }
    Ok(match dialect {
        Dialect::SqlServer => format!("[{}]", n.replace(']', "]]")),
        Dialect::MySql => format!("`{}`", n.replace('`', "``")),
        Dialect::Sqlite | Dialect::Postgres => format!("\"{}\"", n.replace('"', "\"\"")),
    })
}
fn table_name(dialect: Dialect, t: &TableInfo) -> Result<String> {
    Ok(match &t.schema {
        Some(s) => format!("{}.{}", name(dialect, s)?, name(dialect, &t.table)?),
        None => name(dialect, &t.table)?,
    })
}

/// A value written into a statement. `wide`: the column holds Unicode text (nvarchar).
pub fn literal(dialect: Dialect, v: &Value, wide: bool) -> Result<String> {
    Ok(match v {
        Value::Null => "NULL".into(),
        Value::Bool(b) if dialect == Dialect::Postgres => {
            (if *b { "TRUE" } else { "FALSE" }).into()
        }
        Value::Bool(b) => (*b as u8).to_string(),
        Value::Int(i) => i.to_string(),
        Value::Num(n) if !n.is_finite() => "NULL".into(),
        Value::Num(n) => {
            let s = format!("{n}");
            if s.len() > 30 {
                format!("{n:e}")
            } else {
                s
            }
        }
        Value::Date(d) => day(dialect, *d),
        Value::DateTime(t) => match dialect {
            Dialect::SqlServer => {
                format!("CAST('{}' AS datetime)", t.format("%Y-%m-%dT%H:%M:%S%.3f"))
            }
            Dialect::Postgres => {
                format!("CAST('{}' AS timestamp)", t.format("%Y-%m-%d %H:%M:%S%.6f"))
            }
            _ => format!("'{}'", t.format("%Y-%m-%d %H:%M:%S")),
        },
        Value::Text(t) => {
            if t.contains('\0') {
                return Err(Error::Refused("text with an invisible character".into()));
            }
            let mut q = t.replace('\'', "''");
            if dialect == Dialect::MySql && q.contains('\\') {
                // doubled, a \ means the same whichever way the server is set... only with escapes on,
                // which the session sets
                q = q.replace('\\', "\\\\");
            }
            if dialect == Dialect::SqlServer && (wide || !t.is_ascii()) {
                format!("N'{q}'")
            } else {
                format!("'{q}'")
            }
        }
    })
}
fn day(dialect: Dialect, d: NaiveDate) -> String {
    match dialect {
        // yyyymmdd is the one form SQL Server reads the same in every language setting
        Dialect::SqlServer => format!("'{}'", d.format("%Y%m%d")),
        Dialect::Postgres => format!("CAST('{d}' AS date)"),
        _ => format!("'{d}'"),
    }
}

fn condition(dialect: Dialect, info: &TableInfo, f: &Filter) -> Result<String> {
    let col = |c: &str| {
        info.column(c)
            .ok_or_else(|| Error::Unknown(format!("column {c} of {}", info.name)))
    };
    Ok(match f {
        Filter::All => String::new(),
        Filter::Days { column, from, to } => {
            let c = col(column)?;
            let n = name(dialect, &c.name)?;
            let next = to.checked_add_days(Days::new(1)).unwrap_or(*to);
            match c.kind {
                Kind::Int => format!(
                    "({n} BETWEEN {} AND {})",
                    from.format("%Y%m%d"),
                    to.format("%Y%m%d")
                ),
                _ => format!(
                    "({n} >= {} AND {n} < {})",
                    day(dialect, *from),
                    day(dialect, next)
                ),
            }
        }
        Filter::Range { column, from, to } => {
            let c = col(column)?;
            let wide = c.declared.to_ascii_lowercase().starts_with('n');
            format!(
                "({} BETWEEN {} AND {})",
                name(dialect, &c.name)?,
                literal(dialect, from, wide)?,
                literal(dialect, to, wide)?
            )
        }
        Filter::In { column, values } => {
            let c = col(column)?;
            let wide = c.declared.to_ascii_lowercase().starts_with('n') && c.kind == Kind::Text;
            let mut list = Vec::new();
            for v in values.iter().filter(|v| !matches!(v, Value::Null)) {
                // compare like with like, so that an index on the column can be used
                let v = match (c.kind, v) {
                    (Kind::Text, Value::Int(i)) => Value::text(i.to_string()),
                    (Kind::Text, Value::Num(n)) => Value::text(n.to_string()),
                    (Kind::Int | Kind::Num, Value::Text(t)) => match t.trim().parse::<f64>() {
                        Ok(n) if n.fract() == 0.0 && n.abs() < 9e15 => Value::Int(n as i64),
                        Ok(n) => Value::Num(n),
                        Err(_) => continue,
                    },
                    _ => v.clone(),
                };
                list.push(literal(dialect, &v, wide)?);
            }
            if list.is_empty() {
                "(1 = 0)".into()
            } else {
                format!("({} IN ({}))", name(dialect, &c.name)?, list.join(", "))
            }
        }
        Filter::And(fs) | Filter::Or(fs) => {
            let and = matches!(f, Filter::And(_));
            let mut parts = Vec::new();
            for x in fs {
                let s = condition(dialect, info, x)?;
                if !s.is_empty() {
                    parts.push(s);
                } else if !and {
                    return Ok(String::new()); // everything OR something is everything
                }
            }
            match parts.len() {
                0 => String::new(),
                _ => format!("({})", parts.join(if and { " AND " } else { " OR " })),
            }
        }
    })
}

fn render(
    dialect: Dialect,
    info: &TableInfo,
    columns: &[crate::ColumnInfo],
    what: &Read,
    top: Option<usize>,
) -> Result<String> {
    // times with a zone: as the server's own clock shows them
    let zoned = |d: &str| {
        dialect == Dialect::Postgres && d.starts_with("timestamp") && d.ends_with("with time zone")
    };
    let mut list = Vec::new();
    for c in columns {
        let n = name(dialect, &c.name)?;
        // pictures and files are never copied; only whether there is one
        list.push(if is_binary(&c.declared) {
            format!("CASE WHEN {n} IS NULL THEN NULL ELSE '(file)' END AS {n}")
        } else if zoned(&c.declared) {
            format!("CAST({n} AS timestamp) AS {n}")
        } else if dialect == Dialect::Postgres
            && c.kind == Kind::Text
            && !(c.declared.starts_with("char") || c.declared == "text")
        {
            // lists, intervals, addresses: as the server writes them
            format!("CAST({n} AS text) AS {n}")
        } else {
            n
        });
    }
    let mut s = String::from("SELECT ");
    if let (Dialect::SqlServer, Some(n)) = (dialect, top) {
        s.push_str(&format!("TOP ({n}) "));
    }
    s.push_str(&list.join(", "));
    s.push_str(" FROM ");
    s.push_str(&table_name(dialect, info)?);
    if dialect == Dialect::SqlServer && !info.view {
        s.push_str(" WITH (NOLOCK)");
    }
    let cond = condition(dialect, info, &what.filter)?;
    if !cond.is_empty() {
        s.push_str(" WHERE ");
        s.push_str(&cond);
    }
    let order = what.newest_by.iter().map(|c| (c, " DESC"));
    if let Some((c, down)) = order.chain(what.first_by.iter().map(|c| (c, ""))).next() {
        let c = info
            .column(c)
            .ok_or_else(|| Error::Unknown(format!("column {c} of {}", info.name)))?;
        s.push_str(&format!(" ORDER BY {}{down}", name(dialect, &c.name)?));
    }
    if let (true, Some(n)) = (dialect != Dialect::SqlServer, top) {
        s.push_str(&format!(" LIMIT {n}"));
    }
    Ok(s)
}
pub(crate) fn is_binary(declared: &str) -> bool {
    let d = declared.to_ascii_lowercase();
    [
        "rowversion",
        "binary",
        "varbinary",
        "image",
        "blob",
        "bytea",
        "longblob",
        "mediumblob",
        "tinyblob",
        "geometry",
        "geography",
    ]
    .iter()
    .any(|b| d.starts_with(b))
}

/// Counts what comes in and says when to stop.
pub(crate) struct Meter {
    started: std::time::Instant,
    limits: Limits,
    pub rows: usize,
}
impl Meter {
    pub fn new(limits: &Limits) -> Meter {
        Meter {
            started: std::time::Instant::now(),
            limits: *limits,
            rows: 0,
        }
    }
    /// Before taking one more row.
    pub fn full(&self, columns: &[crate::convert::Filler]) -> Option<&'static str> {
        if self.rows >= self.limits.rows {
            return Some("rows");
        }
        if self.rows % 64 == 0
            && columns.iter().map(|c| c.bytes).sum::<usize>() >= self.limits.bytes
        {
            return Some("bytes");
        }
        None
    }
    pub fn done(
        self,
        name: &str,
        columns: Vec<crate::convert::Filler>,
        cut: Option<&'static str>,
    ) -> Rows {
        let bytes = columns.iter().map(|c| c.bytes).sum();
        Rows {
            table: model::Table {
                name: name.into(),
                rows: self.rows,
                columns: columns.into_iter().map(|c| c.done()).collect(),
            },
            cut,
            seconds: self.started.elapsed().as_secs_f64(),
            bytes,
        }
    }
}
