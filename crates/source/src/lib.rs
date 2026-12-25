//! Any company's data -> `model::Database`, and running the finished SELECTs.
//!
//! ```no_run
//! let mut s = source::open("shop.sqlite")?;            // or a folder of CSV/XLSX, or mssql://user:pw@host/db
//! let db = s.load_all(&source::Limits::default())?;     // small databases: everything
//! let day = chrono::NaiveDate::from_ymd_opt(2026, 7, 1).unwrap();
//! let rows = s.select("SELECT * FROM Orders WHERE OrdDt >= :from AND OrdDt <= :to", day, day)?;
//! # Ok::<(), source::Error>(())
//! ```
//!
//! Every statement, also the ones this crate writes itself, goes through [`guard`].
//! In a SELECT the two dates are `:from` and `:to` (`@from`/`@to`, `$1`/`$2`, `@P1`/`@P2` work too),
//! in every dialect and as often as wanted.
mod access;
pub mod addr;
pub mod convert;
mod folder;
pub mod guard;
pub mod keep;
pub mod lite;
#[cfg(feature = "mssql")]
mod mssql;
#[cfg(feature = "mysql")]
mod mysql;
#[cfg(feature = "odbc")]
mod odbc;
pub mod plan;
#[cfg(feature = "postgres")]
mod postgres;
mod reach;
mod reader;
mod sqlite;
pub mod tally;
#[cfg(any(feature = "mssql", feature = "odbc"))]
mod tsql;

pub use addr::Address;
use chrono::NaiveDate;
use model::{Database, Kind, Link, Table, Value};
pub use reader::literal;
use serde::{Deserialize, Serialize};
use std::path::Path;

pub type Result<T> = std::result::Result<T, Error>;

/// What went wrong, in words for the person at the PC. Never holds a password or a row of data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The path or address could not be opened.
    Open(String),
    /// The server shows a certificate nobody vouches for (its own, as most office servers do).
    /// Ask the person whether to trust it, then add `trust=yes`.
    Certificate(String),
    /// The server only knows encryption from before 2016 (TLS 1.0): the ODBC driver is needed. What to do.
    OldEncryption(String),
    /// Signing in failed.
    Login(String),
    /// The guard refused a statement.
    Refused(String),
    /// The time limit was reached.
    Timeout(String),
    /// Somebody at the company held a lock longer than we are ready to wait.
    Locked(String),
    /// A table or column that is not there.
    Unknown(String),
    /// Anything else the database said.
    Database(String),
    /// The person has not said yes to a heavy read.
    NeedsYes(String),
    Stopped,
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Open(s) => write!(f, "could not open: {s}"),
            Error::Certificate(s) => write!(f, "the server's certificate is not known: {s}"),
            Error::OldEncryption(s) => write!(
                f,
                "the encrypted connection failed; the server probably knows only old encryption, from before 2016. \
                 Best: ask IT to install the SQL Server updates that bring TLS 1.2. Until then {s}"
            ),
            Error::Login(s) => write!(f, "could not sign in: {s}"),
            Error::Refused(s) => write!(f, "refused, only reading is allowed: {s}"),
            Error::Timeout(s) => write!(f, "took too long: {s}"),
            Error::Locked(s) => write!(f, "the data is in use by somebody else: {s}"),
            Error::Unknown(s) => write!(f, "not found: {s}"),
            Error::Database(s) => write!(f, "the database answered: {s}"),
            Error::NeedsYes(s) => write!(f, "needs your yes first: {s}"),
            Error::Stopped => write!(f, "stopped"),
        }
    }
}
impl std::error::Error for Error {}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Dialect {
    Sqlite,
    /// SQL Server 2008 and later.
    SqlServer,
    Postgres,
    /// MySQL and MariaDB.
    MySql,
}

/// Caps on one statement. Reaching rows or bytes cuts the answer (and says so); time is an error.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Limits {
    pub rows: usize,
    pub bytes: usize,
    pub seconds: u32,
    /// How long to wait for somebody else's lock before giving up.
    pub lock_seconds: u32,
}
impl Default for Limits {
    fn default() -> Self {
        Limits {
            rows: 2_000_000,
            bytes: 1 << 30,
            seconds: 120,
            lock_seconds: 5,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Catalog {
    pub tables: Vec<TableInfo>,
    /// Foreign keys the database declares.
    pub links: Vec<Link>,
}
impl Catalog {
    /// By full name, or by bare name when only one schema has it; case does not matter.
    pub fn table(&self, name: &str) -> Option<&TableInfo> {
        let same = |a: &str| a.eq_ignore_ascii_case(name);
        self.tables.iter().find(|t| t.name == name).or_else(|| {
            let mut hits = self
                .tables
                .iter()
                .filter(|t| same(&t.name) || same(&t.table));
            match (hits.next(), hits.next()) {
                (Some(t), None) => Some(t),
                _ => None,
            }
        })
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TableInfo {
    /// The name used everywhere else: `dbo.Orders`, or `Orders` where there are no schemas.
    pub name: String,
    pub schema: Option<String>,
    pub table: String,
    pub columns: Vec<ColumnInfo>,
    /// From the database's own statistics, not from counting. None: not known.
    pub rows: Option<u64>,
    /// `rows` is a real count.
    pub counted: bool,
    /// Size on disk, where known.
    pub bytes: Option<u64>,
    pub view: bool,
    /// Columns of each index, first column first. Tells which filters are cheap.
    pub indexes: Vec<Vec<String>>,
}
impl TableInfo {
    pub fn column(&self, name: &str) -> Option<&ColumnInfo> {
        self.columns.iter().find(|c| c.name == name).or_else(|| {
            self.columns
                .iter()
                .find(|c| c.name.eq_ignore_ascii_case(name))
        })
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ColumnInfo {
    pub name: String,
    pub kind: Kind,
    /// As the source declares it: `decimal(18,3)`.
    pub declared: String,
    pub primary_key: bool,
}

/// What to read from one table.
#[derive(Clone, Debug, Default)]
pub struct Read {
    pub table: String,
    /// Empty: all columns.
    pub columns: Vec<String>,
    pub filter: Filter,
    /// Stop after this many rows (which rows is up to the database unless `newest_by` is set).
    pub limit: Option<usize>,
    /// Newest first by this column; only sensible on an indexed column of a big table.
    pub newest_by: Option<String>,
    /// Lowest first by this column; the same advice.
    pub first_by: Option<String>,
}
impl Read {
    pub fn all(table: impl Into<String>) -> Read {
        Read {
            table: table.into(),
            ..Read::default()
        }
    }
}
#[derive(Clone, Debug, Default)]
pub enum Filter {
    #[default]
    All,
    /// Days, both included; the time of day does not matter.
    Days {
        column: String,
        from: NaiveDate,
        to: NaiveDate,
    },
    /// From..=to on a number or text column.
    Range {
        column: String,
        from: Value,
        to: Value,
    },
    /// One of these values.
    In {
        column: String,
        values: Vec<Value>,
    },
    And(Vec<Filter>),
    Or(Vec<Filter>),
}

/// Rows that came back.
#[derive(Clone, Debug, Default)]
pub struct Rows {
    /// Named after the table for a read, empty for a SELECT.
    pub table: Table,
    /// Set when a cap cut the answer: which one.
    pub cut: Option<&'static str>,
    pub seconds: f64,
    pub bytes: usize,
}

/// Whether the login could change data. Reading works either way; a login that cannot write is safer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Access {
    ReadOnly,
    CanWrite,
    Unknown,
}

pub trait Source: Send {
    fn dialect(&self) -> Dialect;
    /// For people: `SQL Server 2017 on SRV1, database Shop`. No password in it.
    fn describe(&self) -> String;
    /// What people must know about this connection: that it is not encrypted, or in an old way.
    fn notice(&self) -> Option<String> {
        None
    }
    /// Tables, columns, keys, sizes. Cheap: from the system views, nothing is counted.
    fn catalog(&mut self) -> Result<Catalog>;
    fn read(&mut self, what: &Read) -> Result<Rows>;
    /// Run one finished SELECT for these dates (both included).
    fn select(&mut self, sql: &str, from: NaiveDate, to: NaiveDate) -> Result<Rows>;
    fn limits(&mut self) -> &mut Limits;
    fn access(&mut self) -> Result<Access> {
        Ok(Access::Unknown)
    }
    /// Everything, up to `limits` per table. For small databases; use `plan::plan_copy` for real ones.
    fn load_all(&mut self, limits: &Limits) -> Result<Database> {
        let before = *self.limits();
        *self.limits() = *limits;
        let cat = self.catalog()?;
        let mut db = Database {
            tables: Vec::with_capacity(cat.tables.len()),
            declared_links: cat.links.clone(),
        };
        for t in cat.tables.iter().filter(|t| !t.view) {
            match self.read(&Read::all(&t.name)) {
                Ok(r) => db.tables.push(r.table),
                Err(e) => {
                    *self.limits() = before;
                    return Err(e);
                }
            }
        }
        *self.limits() = before;
        Ok(db)
    }
}

#[cfg(any(
    feature = "mssql",
    feature = "postgres",
    feature = "mysql",
    feature = "odbc"
))]
fn at<T: Send + 'static>(a: &Address, open: fn(&Address) -> Result<T>) -> Result<T> {
    let to = a.clone();
    reach::attempt(a, move || open(&to))
}
/// Open a database server by its parts. Ends within half a minute, whatever the server does.
pub fn open_address(a: &Address) -> Result<Box<dyn Source>> {
    match a.scheme.as_str() {
        "tally" => Ok(Box::new(tally::open_port(a)?)),
        #[cfg(feature = "odbc")]
        "mssql" if a.options.contains_key("driver") => {
            let mut s = at(a, odbc::open)?;
            // the driver does not say how it encrypts; a client that knows no old way does
            #[cfg(feature = "mssql")]
            if !a.option("encrypt").is_some_and(addr::off)
                && matches!(at(a, mssql::open), Err(Error::OldEncryption(_)))
            {
                s.wire.old();
            }
            Ok(Box::new(s))
        }
        #[cfg(feature = "mssql")]
        "mssql" => match at(a, mssql::open) {
            // the encryption is too old for this client; the driver on the PC may know it
            #[cfg(feature = "odbc")]
            Err(Error::OldEncryption(m)) => match at(a, odbc::open) {
                Ok(mut s) => {
                    s.wire.old();
                    Ok(Box::new(s))
                }
                Err(Error::Open(why)) if why == odbc::NO_DRIVER => Err(Error::OldEncryption(format!(
                    "the \"ODBC Driver 17 for SQL Server\" on this PC can reach it (free, from Microsoft): \
                     install it and connect again ({m})"
                ))),
                // the server is there, so it is the encryption again
                Err(Error::Open(why) | Error::OldEncryption(why)) => Err(Error::OldEncryption(format!(
                    "it cannot be reached from this PC: the ODBC driver was refused too, most likely because \
                     Windows here has TLS 1.0 switched off ({m}; {why})"
                ))),
                Err(e) => Err(e),
            },
            #[cfg(not(feature = "odbc"))]
            Err(Error::OldEncryption(m)) => Err(Error::OldEncryption(format!(
                "the Windows build of this program can reach it, with the \"ODBC Driver 17 for SQL Server\" on \
                 the PC; this build cannot ({m})"
            ))),
            r => Ok(Box::new(r?)),
        },
        #[cfg(feature = "postgres")]
        "postgres" => Ok(Box::new(at(a, postgres::open)?)),
        #[cfg(feature = "mysql")]
        "mysql" => Ok(Box::new(at(a, mysql::open)?)),
        s => Err(Error::Open(format!("this build cannot read {s} databases"))),
    }
}

/// Open a Microsoft Access file that has a password.
pub fn open_access(path: &Path, password: &str) -> Result<Box<dyn Source>> {
    Ok(Box::new(access::open(path, password)?))
}

/// Open anything: a SQLite or Microsoft Access file, a CSV or XLSX file, a Tally XML export, a folder of them, or
/// an address:
/// `mssql://user:password@SERVER\\INSTANCE/Database?trust=yes`, `postgres://...`, `mysql://...`,
/// `tally://localhost:9000/Company`, `odbc:Driver={...};Server=...`.
pub fn open(place: &str) -> Result<Box<dyn Source>> {
    let place = place.trim();
    #[cfg(feature = "odbc")]
    if let Some(s) = place.strip_prefix("odbc:") {
        let s = s.to_string();
        let late = || Err(Error::Open("the server does not answer".into()));
        let r = reach::within(reach::PATIENCE + 5, move || odbc::open_string(&s));
        return Ok(Box::new(r.unwrap_or_else(late)?));
    }
    if place.contains("://") {
        return open_address(&Address::parse(place)?);
    }
    let path = Path::new(place);
    if path.is_dir() {
        return Ok(Box::new(folder::open(path)?));
    }
    if path.is_file() {
        let mut head = [0u8; 16];
        let n = std::fs::File::open(path)
            .and_then(|mut f| std::io::Read::read(&mut f, &mut head))
            .map_err(|e| Error::Open(format!("{}: {}", path.display(), e.kind())))?;
        if n == 0 || head.starts_with(b"SQLite format 3") {
            return Ok(Box::new(sqlite::open(path)?));
        }
        if access::is_one(path) {
            return Ok(Box::new(access::open(path, "")?));
        }
        if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("xml"))
        {
            let b = std::fs::read(path)
                .map_err(|e| Error::Open(format!("{}: {}", path.display(), e.kind())))?;
            return Ok(Box::new(tally::open(path, &folder::decode(&b))?));
        }
        return Ok(Box::new(folder::open(path)?));
    }
    Err(Error::Open(format!(
        "{place} is not a file, a folder or a database address"
    )))
}

/// Shorthand for tests and tools: open and load everything.
pub fn load(place: &str) -> Result<Database> {
    open(place)?.load_all(&Limits::default())
}
