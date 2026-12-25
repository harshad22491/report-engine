//! SQL Server through the ODBC driver of the PC. Everything travels as wide text and is read back by
//! the column's type, which works the same in every driver.
use crate::addr::{off, Address};
use crate::convert::Filler;
use crate::reader::{Meter, Reader, Safe, Shape, Wire};
use crate::{reach, tsql, Access, Catalog, Dialect, Error, Limits, Result, Rows};
use chrono::{Datelike, NaiveDate};
use model::{Kind, Value};
use odbc_api::buffers::{ColumnarBuffer, WCharColumn};
use odbc_api::{
    sys, Connection, ConnectionOptions, Cursor, DataType, IntoParameter, ResultSetMetadata,
};
use std::time::{Duration, Instant};

pub(crate) struct Odbc {
    text: String,
    con: Option<(Connection<'static>, u32)>,
    database: String,
    label: String,
    notice: Option<String>,
}
impl Odbc {
    /// The server takes no TLS 1.2, so what the driver agreed on with it is older.
    pub(crate) fn old(&mut self) {
        self.notice = reach::notice("1.0");
    }
}

/// Newest first, except that 17 still talks to servers that only know old encryption.
const DRIVERS: [&str; 6] = [
    "ODBC Driver 17 for SQL Server",
    "ODBC Driver 18 for SQL Server",
    "ODBC Driver 13 for SQL Server",
    "ODBC Driver 11 for SQL Server",
    "SQL Server Native Client 11.0",
    "SQL Server",
];

pub(crate) const NO_DRIVER: &str = "no ODBC driver for SQL Server on this PC";

/// `driver=auto` (or none) takes the best one installed.
pub(crate) fn open(a: &Address) -> Result<Reader<Odbc>> {
    let env = odbc_api::environment().map_err(said)?;
    let driver = match a.option("driver") {
        Some(d) if !matches!(d, "auto" | "yes") => d.to_string(),
        _ => {
            let have = env.drivers().map_err(said)?;
            DRIVERS
                .iter()
                .find(|d| have.iter().any(|h| h.description.eq_ignore_ascii_case(d)))
                .ok_or_else(|| Error::Open(NO_DRIVER.into()))?
                .to_string()
        }
    };
    let brace = |s: &str| format!("{{{}}}", s.replace('}', "}}"));
    let mut server = a.host.clone();
    if let (Some(i), None) = (&a.instance, a.port) {
        server = format!("{server}\\{i}");
    }
    let mut s = format!("Driver={};Server=", brace(&driver));
    if driver.eq_ignore_ascii_case("FreeTDS") {
        s.push_str(&format!(
            "{server};Port={};TDS_Version=7.4;ClientCharset=UTF-8;",
            a.port.unwrap_or(1433)
        ));
    } else if let Some(p) = a.port {
        s.push_str(&format!("tcp:{server},{p};"));
    } else {
        s.push_str(&format!("{server};"));
    }
    if !a.database.is_empty() {
        s.push_str(&format!("Database={};", brace(&a.database)));
    }
    if a.option("auth") == Some("windows") {
        s.push_str("Trusted_Connection=yes;");
    } else {
        s.push_str(&format!(
            "UID={};PWD={};",
            brace(&a.user),
            brace(&a.password)
        ));
    }
    s.push_str(match a.option("encrypt").unwrap_or("yes") {
        "no" | "off" | "false" | "login" => "Encrypt=no;",
        _ => "Encrypt=yes;",
    });
    if a.on("trust") {
        s.push_str("TrustServerCertificate=yes;");
    }
    s.push_str("ApplicationIntent=ReadOnly;APP=Report engine (reads only);");
    let mut o = start(s, &a.place())?;
    if a.option("encrypt").is_some_and(|v| off(v) || v == "login") {
        o.wire.notice = Some(format!(
            "{}. Only the password is encrypted, if the server can.",
            reach::OPEN
        ));
    }
    Ok(o)
}
pub(crate) fn open_string(s: &str) -> Result<Reader<Odbc>> {
    let mut o = start(s.trim().to_string(), "the ODBC address")?;
    let said = s.to_lowercase().replace(' ', "");
    // newer drivers encrypt unless told otherwise, older ones do not unless told so
    let on = [
        "encrypt=yes",
        "encrypt=true",
        "encrypt=mandatory",
        "encrypt=strict",
    ];
    let new = said.contains("driver18") && !said.contains("encrypt=");
    if !new && !on.iter().any(|w| said.contains(w)) {
        o.wire.notice = reach::notice("");
    }
    Ok(o)
}
fn start(text: String, place: &str) -> Result<Reader<Odbc>> {
    let mut o = Odbc {
        text,
        con: None,
        database: String::new(),
        label: String::new(),
        notice: None,
    };
    o.connect(5)?;
    let name = o
        .con
        .as_ref()
        .unwrap()
        .0
        .database_management_system_name()
        .map_err(said)?;
    if !name.to_lowercase().contains("sql server") {
        return Err(Error::Open(format!(
            "the ODBC way is for SQL Server; this is {name}"
        )));
    }
    let v = o.ask(tsql::VERSION)?.table;
    let cell = |i: usize| match v.columns.get(i).and_then(|c| c.cells.first()) {
        Some(Value::Text(t)) => t.to_string(),
        _ => String::new(),
    };
    o.database = cell(1);
    o.label = format!(
        "{} on {place}, database {} (ODBC)",
        tsql::product(&cell(0)),
        o.database
    );
    Ok(Reader::new(o))
}

fn said(e: odbc_api::Error) -> Error {
    if let odbc_api::Error::Diagnostics { record, .. } = &e {
        let state = record.state.as_str().to_string();
        let text =
            String::from_utf16_lossy(&record.message.iter().map(|c| *c as u16).collect::<Vec<_>>());
        // drivers put their own name in front: [Microsoft][ODBC Driver 17 for SQL Server][SQL Server]
        let text = text.rsplit(']').next().unwrap_or(&text).trim().to_string();
        let lower = text.to_lowercase();
        return match (state.as_str(), record.native_error) {
            ("HYT00" | "HYT01", _) => Error::Timeout(text),
            (_, 1222 | 1205) => Error::Locked(text),
            (_, 18456 | 18452 | 4060 | 916) | ("28000", _) => Error::Login(text),
            (_, 207 | 208) | ("42S02" | "42S22", _) => Error::Unknown(text),
            _ if lower.contains("certificate") => Error::Certificate(text),
            // the driver knows old encryption, but this PC or the server wants no part of it
            _ if [
                "common algorithm",
                "unsupported protocol",
                "no protocols available",
                "legacy",
            ]
            .iter()
            .any(|w| lower.contains(w)) =>
            {
                Error::OldEncryption(format!("the ODBC driver: {text}"))
            }
            ("08001" | "08S01" | "IM002" | "01000" | "IM003", _) => Error::Open(text),
            _ => Error::Database(text),
        };
    }
    Error::Database(e.to_string())
}

impl Odbc {
    fn connect(&mut self, lock_seconds: u32) -> Result<()> {
        if self
            .con
            .as_ref()
            .is_some_and(|c| c.1 == lock_seconds && !c.0.is_dead().unwrap_or(true))
        {
            return Ok(());
        }
        self.con = None;
        let env = odbc_api::environment().map_err(said)?;
        let options = ConnectionOptions {
            login_timeout_sec: Some(reach::PATIENCE as u32),
            ..ConnectionOptions::default()
        };
        let con = env
            .connect_with_connection_string(&self.text, options)
            .map_err(said)?;
        con.execute(&tsql::settings(lock_seconds), (), Some(20))
            .map_err(said)?;
        // from here on every statement opens a transaction by itself, and each ends in a rollback
        con.set_autocommit(false).map_err(said)?;
        self.con = Some((con, lock_seconds));
        Ok(())
    }
    /// One constant question of our own; not guarded because it is part of the program.
    fn ask(&mut self, sql: &'static str) -> Result<Rows> {
        self.go(sql, &[], None, &Limits::default())
    }
    fn go(
        &mut self,
        sql: &str,
        dates: &[NaiveDate],
        shape: Shape,
        limits: &Limits,
    ) -> Result<Rows> {
        self.connect(limits.lock_seconds)?;
        let con = &self.con.as_ref().unwrap().0;
        let r = read(con, sql, dates, shape, limits);
        if con.rollback().is_err() {
            self.con = None;
        }
        r
    }
}

const BATCH: usize = 1000;
/// Longer texts are fetched one by one instead of making room for a thousand of them.
const LONG: usize = 4000;

fn read(
    con: &Connection<'static>,
    sql: &str,
    dates: &[NaiveDate],
    shape: Shape,
    limits: &Limits,
) -> Result<Rows> {
    let end = Instant::now() + Duration::from_secs(limits.seconds.max(1) as u64);
    let late = || Error::Timeout(format!("more than {} seconds", limits.seconds));
    let mut meter = Meter::new(limits);
    let params: Vec<_> = dates
        .iter()
        .map(|d| {
            sys::Date {
                year: d.year() as i16,
                month: d.month() as u16,
                day: d.day() as u16,
            }
            .into_parameter()
        })
        .collect();
    let mut cur = con
        .execute(sql, params.as_slice(), Some(limits.seconds.max(1) as usize))
        .map_err(said)?
        .ok_or_else(|| Error::Database("no answer".into()))?;
    let n = cur.num_result_cols().map_err(said)? as u16;
    let mut types = Vec::new();
    for i in 1..=n {
        types.push((
            cur.col_name(i).map_err(said)?,
            cur.col_data_type(i).map_err(said)?,
        ));
    }
    let mut fill: Vec<Filler> = match shape {
        Some((_, cols)) => cols
            .iter()
            .map(|c| Filler::new(&c.name, &c.declared, Some(c.kind), c.primary_key))
            .collect(),
        None => types.iter().map(|(name, t)| filler(name, t)).collect(),
    };
    let room: Option<Vec<usize>> = types
        .iter()
        .map(|(_, t)| {
            let n = match t {
                DataType::LongVarchar { .. }
                | DataType::WLongVarchar { .. }
                | DataType::LongVarbinary { .. } => None,
                t => t.utf16_len().map(|n| n.get()),
            };
            n.filter(|n| *n <= LONG).map(|n| n.max(40))
        })
        .collect();
    let mut cut = None;
    // single precision: 0.1 comes as 0.100000001
    let single: Vec<bool> = types
        .iter()
        .map(|(_, t)| matches!(t, DataType::Real | DataType::Float { precision: ..=24 }))
        .collect();
    let put = |f: &mut Filler, c: usize, t: Option<&[u16]>| match t {
        None => f.put(Value::Null),
        Some(u) if single[c] => {
            let t = String::from_utf16_lossy(u);
            let short = t.trim().parse::<f32>().map(|x| x.to_string());
            f.text(&short.unwrap_or(t))
        }
        Some(u) => f.text(&String::from_utf16_lossy(u)),
    };
    match room {
        Some(room) => {
            let wide: usize = room.iter().sum::<usize>() * 2;
            let batch = BATCH.min((16 << 20) / wide.max(1)).max(1);
            let cols = room
                .iter()
                .enumerate()
                .map(|(i, w)| (i as u16 + 1, WCharColumn::new(batch, *w)))
                .collect();
            let mut block = cur.bind_buffer(ColumnarBuffer::new(cols)).map_err(said)?;
            'all: while let Some(b) = block.fetch_with_truncation_check(true).map_err(said)? {
                if Instant::now() > end {
                    return Err(late());
                }
                for r in 0..b.num_rows() {
                    cut = meter.full(&fill);
                    if cut.is_some() {
                        break 'all;
                    }
                    for (c, f) in fill.iter_mut().enumerate() {
                        put(f, c, b.column(c).get(r));
                    }
                    meter.rows += 1;
                }
            }
        }
        None => {
            let mut buf = Vec::new();
            while let Some(mut row) = cur.next_row().map_err(said)? {
                if meter.rows % 256 == 0 && Instant::now() > end {
                    return Err(late());
                }
                cut = meter.full(&fill);
                if cut.is_some() {
                    break;
                }
                for (c, f) in fill.iter_mut().enumerate() {
                    let some = row.get_wide_text(c as u16 + 1, &mut buf).map_err(said)?;
                    put(f, c, some.then_some(buf.as_slice()));
                }
                meter.rows += 1;
            }
        }
    }
    Ok(meter.done(shape.map_or("", |s| s.0), fill, cut))
}
fn filler(name: &str, t: &DataType) -> Filler {
    let (declared, kind) = match t {
        DataType::Bit => ("bit".to_string(), Kind::Bool),
        DataType::Integer | DataType::SmallInt | DataType::BigInt | DataType::TinyInt => {
            ("int".into(), Kind::Int)
        }
        DataType::Decimal { precision, scale } | DataType::Numeric { precision, scale } => (
            format!("decimal({precision},{scale})"),
            if *scale == 0 { Kind::Int } else { Kind::Num },
        ),
        DataType::Float { .. } | DataType::Real | DataType::Double => ("float".into(), Kind::Num),
        DataType::Date => ("date".into(), Kind::Date),
        DataType::Timestamp { .. } => ("datetime".into(), Kind::DateTime),
        // the driver's own numbers for `date` and `datetimeoffset` when it is asked in old words
        DataType::Other { data_type, .. } if data_type.0 == -155 => {
            ("datetimeoffset".into(), Kind::DateTime)
        }
        _ => ("varchar".into(), Kind::Text),
    };
    Filler::new(name, &declared, Some(kind), false)
}

impl Wire for Odbc {
    fn dialect(&self) -> Dialect {
        Dialect::SqlServer
    }
    fn describe(&self) -> String {
        self.label.clone()
    }
    fn notice(&self) -> Option<String> {
        self.notice.clone()
    }
    fn database(&self) -> Option<String> {
        Some(self.database.clone())
    }
    fn questions(&self) -> bool {
        true
    }
    fn catalog(&mut self) -> Result<Catalog> {
        tsql::catalog(|q| self.ask(q))
    }
    fn access(&mut self) -> Result<Access> {
        Ok(tsql::rights(self.ask(tsql::RIGHTS)?))
    }
    fn run(
        &mut self,
        sql: &Safe,
        dates: &[NaiveDate],
        shape: Shape,
        limits: &Limits,
    ) -> Result<Rows> {
        self.go(sql.text(), dates, shape, limits)
    }
}
