//! SQL Server without any driver installed (tiberius). Old servers that only speak TLS 1.0 need the
//! ODBC way: this client refuses such old encryption.
use crate::addr::{off, Address};
use crate::convert::{decimal, Filler};
use crate::reader::{Meter, Reader, Safe, Shape, Wire};
use crate::{reach, tsql, Access, Catalog, Dialect, Error, Limits, Result, Rows};
use chrono::{Days, Duration as Span, NaiveDate, NaiveDateTime, NaiveTime};
use futures_util::TryStreamExt;
use model::{Kind, Value};
use std::future::Future;
use std::time::Duration;
use tiberius::{
    AuthMethod, Client, ColumnData, ColumnType, Config, EncryptionLevel, Query, QueryItem, Row,
    SqlBrowser,
};
use tokio::net::TcpStream;
use tokio::runtime::Runtime;
use tokio::time::{timeout_at, Instant};
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt};

type Con = Client<Compat<TcpStream>>;
pub(crate) struct Mssql {
    rt: Runtime,
    config: Config,
    con: Option<Con>,
    database: String,
    label: String,
    lock_seconds: u32,
    /// No encryption was asked for.
    plain: bool,
    notice: Option<String>,
}

pub(crate) fn open(a: &Address) -> Result<Reader<Mssql>> {
    let mut c = Config::new();
    c.host(&a.host);
    if let Some(p) = a.port {
        c.port(p);
    } else if let Some(i) = &a.instance {
        c.port(1434);
        c.instance_name(i);
    }
    if !a.database.is_empty() {
        c.database(&a.database);
    }
    c.application_name("Report engine (reads only)");
    c.readonly(true);
    c.command_timeout(None); // the whole statement has a deadline instead
    c.lossy_utf16_decoding(true);
    match a.option("encrypt").unwrap_or("yes") {
        "no" | "off" | "false" => c.encryption(EncryptionLevel::NotSupported),
        "login" => c.encryption(EncryptionLevel::Off),
        _ => c.encryption(EncryptionLevel::Required),
    }
    if a.on("trust") {
        c.trust_cert();
    }
    if a.option("auth") == Some("windows") {
        #[cfg(windows)]
        c.authentication(AuthMethod::Integrated);
        #[cfg(not(windows))]
        return Err(Error::Login(
            "signing in as the Windows user works on Windows only".into(),
        ));
    } else {
        c.authentication(AuthMethod::sql_server(&a.user, &a.password));
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| Error::Open(e.to_string()))?;
    let mut m = Mssql {
        rt,
        config: c,
        con: None,
        database: a.database.clone(),
        label: String::new(),
        lock_seconds: 5,
        plain: a.option("encrypt").is_some_and(off),
        // the library itself takes nothing below TLS 1.2
        notice: match a.option("encrypt") {
            Some(v) if off(v) => Some(format!("{}, and the password too.", reach::OPEN)),
            Some("login") => Some(format!("{}. Only the password is encrypted.", reach::OPEN)),
            _ => None,
        },
    };
    let limits = Limits {
        seconds: reach::PATIENCE as u32,
        ..Limits::default()
    };
    let v = m.go(tsql::VERSION, &[], None, &limits)?.table;
    let cell = |i: usize| match v.columns.get(i).and_then(|c| c.cells.first()) {
        Some(Value::Text(t)) => t.to_string(),
        _ => String::new(),
    };
    m.database = cell(1);
    m.label = format!(
        "{} on {}, database {}",
        tsql::product(&cell(0)),
        a.place(),
        m.database
    );
    Ok(Reader::new(m))
}

fn said(e: tiberius::error::Error) -> Error {
    use tiberius::error::{Error as E, IoErrorKind};
    match &e {
        E::Server(t) => match t.code() {
            18456 | 18452 | 18470 | 18486 | 18487 | 18488 | 4060 | 916 => {
                Error::Login(t.message().into())
            }
            1222 | 1205 => Error::Locked(t.message().into()),
            207 | 208 => Error::Unknown(t.message().into()),
            229 | 230 | 262 | 297 | 300 => {
                Error::Database(format!("no permission: {}", t.message()))
            }
            _ => Error::Database(t.message().into()),
        },
        E::Io {
            kind: IoErrorKind::TimedOut,
            message,
        } => Error::Timeout(message.clone()),
        E::Tls(m) if m.to_lowercase().contains("certificate") => Error::Certificate(m.clone()),
        E::Tls(m) => Error::OldEncryption(m.clone()),
        _ => Error::Database(e.to_string()),
    }
}

/// What went wrong before the first question.
fn no_talk(e: tiberius::error::Error, plain: bool) -> Error {
    use tiberius::error::{Error as E, IoErrorKind as K};
    match &e {
        // servers that find no common encryption often just hang up
        E::Io {
            kind: K::ConnectionReset | K::ConnectionAborted | K::BrokenPipe | K::UnexpectedEof,
            message,
        } if !plain => Error::OldEncryption(message.clone()),
        E::Server(_) | E::Tls(_) => said(e),
        _ => Error::Open(e.to_string()),
    }
}

impl Mssql {
    async fn connect(config: &Config, plain: bool, lock_seconds: u32) -> Result<Con> {
        let wait = Instant::now() + Duration::from_secs(reach::PATIENCE);
        let work = async {
            let tcp = TcpStream::connect_named(config)
                .await
                .map_err(|e| match said(e) {
                    Error::Database(m) => Error::Open(m),
                    e => e,
                })?;
            let _ = tcp.set_nodelay(true);
            let mut con = Client::connect(config.clone(), tcp.compat_write())
                .await
                .map_err(|e| no_talk(e, plain))?;
            run_plain(&mut con, &tsql::settings(lock_seconds)).await?;
            Ok(con)
        };
        timeout_at(wait, work)
            .await
            .unwrap_or_else(|_| Err(Error::Open("the server does not answer".into())))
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
        if self.con.is_none() || self.lock_seconds != limits.lock_seconds {
            self.lock_seconds = limits.lock_seconds;
            self.con = None;
            let c = self
                .rt
                .block_on(Self::connect(&self.config, self.plain, self.lock_seconds))?;
            self.con = Some(c);
        }
        let mut con = self.con.take().unwrap();
        let end = Instant::now() + Duration::from_secs(limits.seconds.max(1) as u64);
        let meter = Meter::new(limits);
        let (r, clean) = self.rt.block_on(async {
            let work = async {
                run_plain(&mut con, tsql::BEGIN).await?;
                read(&mut con, sql, dates, shape, meter).await
            };
            let r = match timeout_at(end, work).await {
                Ok(r) => r,
                Err(_) => Err(Error::Timeout(format!(
                    "more than {} seconds",
                    limits.seconds
                ))),
            };
            // tell the server to stop, then undo: nothing may keep running there
            let tidy = async {
                let cut = !matches!(&r, Ok(x) if x.cut.is_none());
                if cut {
                    con.cancel_query().await.map_err(said)?;
                }
                run_plain(&mut con, tsql::END).await
            };
            let clean = within(Duration::from_secs(5), tidy).await;
            (r, clean)
        });
        if clean {
            self.con = Some(con);
        }
        r
    }
}
async fn within(d: Duration, f: impl Future<Output = Result<()>>) -> bool {
    matches!(tokio::time::timeout(d, f).await, Ok(Ok(())))
}
async fn run_plain(con: &mut Con, sql: &str) -> Result<()> {
    con.simple_query(sql)
        .await
        .map_err(said)?
        .into_results()
        .await
        .map_err(said)?;
    Ok(())
}
async fn read(
    con: &mut Con,
    sql: &str,
    dates: &[NaiveDate],
    shape: Shape<'_>,
    mut meter: Meter,
) -> Result<Rows> {
    let mut q = Query::new(sql);
    for d in dates {
        q.bind(*d);
    }
    let mut s = q.query(con).await.map_err(said)?;
    let mut fill: Vec<Filler> = Vec::new();
    let mut cut = None;
    let mut seen = false;
    while let Some(item) = s.try_next().await.map_err(said)? {
        match item {
            QueryItem::Metadata(m) => {
                if seen {
                    return Err(Error::Refused("a second answer".into()));
                }
                seen = true;
                fill = match shape {
                    Some((_, cols)) => cols
                        .iter()
                        .map(|c| Filler::new(&c.name, &c.declared, Some(c.kind), c.primary_key))
                        .collect(),
                    None => m
                        .columns()
                        .iter()
                        .map(|c| filler(c.name(), c.column_type()))
                        .collect(),
                };
            }
            QueryItem::Row(r) => {
                cut = meter.full(&fill);
                if cut.is_some() {
                    break;
                }
                put_row(&mut fill, r);
                meter.rows += 1;
            }
        }
    }
    drop(s);
    Ok(meter.done(shape.map_or("", |s| s.0), fill, cut))
}
fn filler(name: &str, t: ColumnType) -> Filler {
    use ColumnType::*;
    let (declared, kind) = match t {
        Bit | Bitn => ("bit", Some(Kind::Bool)),
        Int1 | Int2 | Int4 | Int8 | Intn => ("int", Some(Kind::Int)),
        Float4 | Float8 | Floatn => ("float", Some(Kind::Num)),
        Money | Money4 => ("money", Some(Kind::Num)),
        // whole numbers when every value is one
        Decimaln | Numericn => ("decimal", None),
        Datetime | Datetime4 | Datetimen | Datetime2 | DatetimeOffsetn => {
            ("datetime", Some(Kind::DateTime))
        }
        Daten => ("date", Some(Kind::Date)),
        Null => ("", None),
        _ => ("varchar", Some(Kind::Text)),
    };
    let mut f = Filler::new(name, declared, kind, false);
    if declared == "decimal" {
        f.column.kind = Kind::Num;
    }
    f
}
fn put_row(fill: &mut [Filler], r: Row) {
    for (f, (_, v)) in fill.iter_mut().zip(r.cells()) {
        put(f, v);
    }
}
fn put(f: &mut Filler, v: &ColumnData) {
    use ColumnData::*;
    let v = match v {
        U8(Some(n)) => return f.int(*n as i64),
        I16(Some(n)) => return f.int(*n as i64),
        I32(Some(n)) => return f.int(*n as i64),
        I64(Some(n)) => return f.int(*n),
        // through text, so that 0.1 stays 0.1
        F32(Some(n)) => return f.num(n.to_string().parse().unwrap_or(*n as f64)),
        F64(Some(n)) => return f.num(*n),
        Bit(Some(b)) => Value::Bool(*b),
        String(Some(s)) => return f.text(s),
        Guid(Some(g)) => return f.text(&g.to_string().to_uppercase()),
        Binary(Some(_)) => return f.text("(file)"),
        Numeric(Some(n)) => {
            return if n.scale() == 0 {
                match i64::try_from(n.value()) {
                    Ok(i) => f.int(i),
                    Err(_) => f.num(n.value() as f64),
                }
            } else {
                f.num(decimal(n.value(), n.scale() as u32))
            }
        }
        Xml(Some(x)) => return f.text(x.as_ref().as_ref()),
        DateTime(Some(d)) => when(1900, d.days() as i64, thirds(d.seconds_fragments())),
        SmallDateTime(Some(d)) => when(
            1900,
            d.days() as i64,
            d.seconds_fragments() as i64 * 60 * 1_000_000_000,
        ),
        Date(Some(d)) => day(1, d.days() as i64).map_or(Value::Null, Value::Date),
        DateTime2(Some(d)) => when(1, d.date().days() as i64, nanos(d.time())),
        DateTimeOffset(Some(d)) => {
            let t = d.datetime2();
            let v = when(1, t.date().days() as i64, nanos(t.time()));
            match v {
                Value::DateTime(t) => Value::DateTime(t + Span::minutes(d.offset() as i64)),
                v => v,
            }
        }
        Time(Some(t)) => {
            let t = NaiveTime::MIN + Span::nanoseconds(nanos(*t));
            return f.text(&t.format("%H:%M:%S%.f").to_string());
        }
        _ => Value::Null,
    };
    f.value(v)
}
/// `datetime` counts 1/300 seconds and shows them to the millisecond.
fn thirds(n: u32) -> i64 {
    (n as i64 * 10 + 1) / 3 * 1_000_000
}
fn nanos(t: tiberius::time::Time) -> i64 {
    (t.increments() * 10u64.pow(9 - t.scale().min(9) as u32)) as i64
}
fn day(year: i32, days: i64) -> Option<NaiveDate> {
    let start = NaiveDate::from_ymd_opt(year, 1, 1)?;
    if days < 0 {
        start.checked_sub_days(Days::new(days.unsigned_abs()))
    } else {
        start.checked_add_days(Days::new(days as u64))
    }
}
fn when(year: i32, days: i64, ns: i64) -> Value {
    match day(year, days) {
        Some(d) => {
            let t: NaiveDateTime = d.and_time(NaiveTime::MIN);
            Value::DateTime(t + Span::nanoseconds(ns))
        }
        None => Value::Null,
    }
}

impl Wire for Mssql {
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
