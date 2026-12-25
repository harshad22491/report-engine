//! PostgreSQL.
use crate::addr::Address;
use crate::convert::{decimal, kind_of, Filler};
use crate::reader::{Meter, Reader, Safe, Shape, Wire};
use crate::{reach, Access, Catalog, ColumnInfo, Dialect, Error, Limits, Result, Rows, TableInfo};
use chrono::{Duration as Span, FixedOffset, NaiveDate, NaiveDateTime, NaiveTime};
use model::{Kind, Link, Value};
use postgres::config::SslMode;
use postgres::error::SqlState;
use postgres::types::{FromSql, ToSql, Type};
use postgres::{Client, Config, IsolationLevel};
use std::collections::HashMap;
use std::time::{Duration, Instant};

pub(crate) struct Postgres {
    config: Config,
    accept_any: bool,
    con: Option<Client>,
    database: String,
    label: String,
    /// The server's own clock against UTC, for times with a zone.
    offset: i32,
    /// The encryption the server names; empty: none.
    tls: String,
}

pub(crate) fn open(a: &Address) -> Result<Reader<Postgres>> {
    let mut c = Config::new();
    let database = if a.database.is_empty() {
        &a.user
    } else {
        &a.database
    };
    c.host(&a.host)
        .port(a.port.unwrap_or(5432))
        .user(&a.user)
        .password(&a.password)
        .dbname(database)
        .application_name("Report engine (reads only)")
        .connect_timeout(Duration::from_secs(reach::PATIENCE))
        // the second lock: the server itself refuses to write
        .options("-c default_transaction_read_only=on -c standard_conforming_strings=on -c idle_in_transaction_session_timeout=600000");
    let must = match a.option("encrypt") {
        Some("no" | "off" | "false") => {
            c.ssl_mode(SslMode::Disable);
            false
        }
        Some(_) => {
            c.ssl_mode(SslMode::Require);
            true
        }
        None => {
            c.ssl_mode(SslMode::Prefer);
            false
        }
    };
    let mut p = Postgres {
        config: c,
        accept_any: !must || a.on("trust"),
        con: None,
        database: database.clone(),
        label: String::new(),
        offset: 0,
        tls: String::new(),
    };
    let con = p.ready()?;
    let r = con
        .query_one(
            "SELECT current_setting('server_version'), CAST(EXTRACT(timezone FROM now()) AS integer)",
            &[],
        )
        .map_err(said)?;
    let version: String = r.get(0);
    p.offset = r.get(1);
    let tls = "SELECT COALESCE(version, '')::text FROM pg_stat_ssl WHERE pid = pg_backend_pid()";
    // servers before 9.5 do not tell; then what was allowed counts
    p.tls = match p.ask(tls) {
        Ok(r) => r.first().map_or(String::new(), |r| r.get(0)),
        Err(_) if must => "TLSv1.2".into(),
        Err(_) => String::new(),
    };
    p.label = format!(
        "PostgreSQL {} on {}, database {}",
        version.split_whitespace().next().unwrap_or(""),
        a.place(),
        p.database
    );
    Ok(Reader::new(p))
}

fn said(e: postgres::Error) -> Error {
    if let Some(d) = e.as_db_error() {
        let m = d.message().to_string();
        return match d.code() {
            c if *c == SqlState::QUERY_CANCELED => Error::Timeout(m),
            c if *c == SqlState::LOCK_NOT_AVAILABLE || *c == SqlState::T_R_DEADLOCK_DETECTED => {
                Error::Locked(m)
            }
            c if *c == SqlState::UNDEFINED_TABLE || *c == SqlState::UNDEFINED_COLUMN => {
                Error::Unknown(m)
            }
            c if *c == SqlState::READ_ONLY_SQL_TRANSACTION => Error::Refused(m),
            c if *c == SqlState::INSUFFICIENT_PRIVILEGE => {
                Error::Database(format!("no permission: {m}"))
            }
            c if c.code().starts_with("28") || c.code().starts_with("3D") => Error::Login(m),
            _ => Error::Database(m),
        };
    }
    let full = match std::error::Error::source(&e) {
        Some(s) => format!("{e}: {s}"),
        None => e.to_string(),
    };
    if full.to_lowercase().contains("certificate") {
        Error::Certificate(full)
    } else {
        Error::Open(full)
    }
}

const TABLES: &str = "SELECT c.oid, n.nspname::text, c.relname::text, c.relkind IN ('v','m','f') AS vw, c.reltuples::float8, \
    CASE WHEN c.relkind IN ('v','f') THEN NULL ELSE pg_relation_size(c.oid) END \
    FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
    WHERE c.relkind IN ('r','p','v','m','f') AND NOT c.relispartition AND n.nspname NOT IN ('pg_catalog','information_schema') \
      AND n.nspname NOT LIKE 'pg\\_%' AND has_schema_privilege(n.oid, 'USAGE') AND has_table_privilege(c.oid, 'SELECT') ORDER BY 2, 3";
/// A table in pieces has no size of its own.
const PIECES: &str = "SELECT i.inhparent, SUM(GREATEST(c.reltuples, 0))::float8, SUM(pg_relation_size(c.oid))::bigint \
    FROM pg_inherits i JOIN pg_class c ON c.oid = i.inhrelid AND c.relispartition GROUP BY i.inhparent";
const COLUMNS: &str = "SELECT a.attrelid, a.attname::text, format_type(COALESCE(NULLIF(t.typbasetype, 0), a.atttypid), \
      CASE WHEN t.typbasetype <> 0 THEN t.typtypmod ELSE a.atttypmod END), \
    EXISTS (SELECT 1 FROM pg_index i WHERE i.indrelid = a.attrelid AND i.indisprimary AND a.attnum = ANY(i.indkey)) \
    FROM pg_attribute a JOIN pg_class c ON c.oid = a.attrelid AND c.relkind IN ('r','p','v','m','f') JOIN pg_type t ON t.oid = a.atttypid \
    WHERE a.attnum > 0 AND NOT a.attisdropped ORDER BY a.attrelid, a.attnum";
const INDEXES: &str = "SELECT x.indrelid, x.indexrelid, a.attname::text FROM (SELECT i.indrelid, i.indexrelid, i.indisprimary, k.n, k.attnum \
      FROM pg_index i, unnest(i.indkey) WITH ORDINALITY k(attnum, n) WHERE i.indisvalid AND i.indpred IS NULL) x \
    JOIN pg_attribute a ON a.attrelid = x.indrelid AND a.attnum = x.attnum ORDER BY x.indrelid, x.indisprimary DESC, x.indexrelid, x.n";
const LINKS: &str = "SELECT x.oid, x.conrelid, a.attname::text, x.confrelid, b.attname::text FROM (SELECT c.oid, c.conrelid, c.confrelid, k.a, k.b, k.n \
      FROM pg_constraint c, unnest(c.conkey, c.confkey) WITH ORDINALITY k(a, b, n) WHERE c.contype = 'f') x \
    JOIN pg_attribute a ON a.attrelid = x.conrelid AND a.attnum = x.a JOIN pg_attribute b ON b.attrelid = x.confrelid AND b.attnum = x.b \
    ORDER BY x.oid, x.n";
const RIGHTS: &str = "SELECT EXISTS (SELECT 1 FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace WHERE c.relkind IN ('r','p') \
    AND n.nspname NOT IN ('pg_catalog','information_schema') AND n.nspname NOT LIKE 'pg\\_%' \
    AND has_table_privilege(c.oid, 'INSERT, UPDATE, DELETE'))";

impl Postgres {
    fn ready(&mut self) -> Result<&mut Client> {
        if self.con.as_ref().is_none_or(|c| c.is_closed()) {
            let tls = native_tls::TlsConnector::builder()
                .danger_accept_invalid_certs(self.accept_any)
                .danger_accept_invalid_hostnames(self.accept_any)
                .build()
                .map_err(|e| Error::Open(e.to_string()))?;
            let tls = postgres_native_tls::MakeTlsConnector::new(tls);
            // the client has a clock for the first step only
            let config = self.config.clone();
            let late = || Err(Error::Open("the server does not answer".into()));
            let con = reach::within(reach::PATIENCE, move || config.connect(tls).map_err(said));
            self.con = Some(con.unwrap_or_else(late)?);
        }
        Ok(self.con.as_mut().unwrap())
    }
    /// One constant question of our own; not guarded because it is part of the program.
    fn ask(&mut self, q: &'static str) -> Result<Vec<postgres::Row>> {
        self.ready()?.query(q, &[]).map_err(said)
    }
    fn read(
        &mut self,
        sql: &str,
        dates: &[NaiveDate],
        shape: Shape,
        limits: &Limits,
        mut meter: Meter,
    ) -> Result<Rows> {
        let end = Instant::now() + Duration::from_secs(limits.seconds.max(1) as u64);
        let offset = self.offset;
        let set = format!(
            "SET LOCAL statement_timeout = {}; SET LOCAL lock_timeout = {}; SET LOCAL jit = off",
            limits.seconds.max(1) as u64 * 1000,
            limits.lock_seconds as u64 * 1000
        );
        let con = self.ready()?;
        let mut tx = con
            .build_transaction()
            .read_only(true)
            .isolation_level(IsolationLevel::RepeatableRead)
            .start()
            .map_err(said)?;
        tx.batch_execute(&set).map_err(said)?;
        let st = tx.prepare(sql).map_err(said)?;
        let params: Vec<&(dyn ToSql + Sync)> = dates
            .iter()
            .take(st.params().len())
            .map(|d| d as &(dyn ToSql + Sync))
            .collect();
        let mut fill: Vec<Filler> = match shape {
            Some((_, cols)) => cols
                .iter()
                .map(|c| Filler::new(&c.name, &c.declared, Some(c.kind), c.primary_key))
                .collect(),
            None => st
                .columns()
                .iter()
                .map(|c| {
                    let name = if *c.type_() == Type::NUMERIC {
                        ""
                    } else {
                        c.type_().name()
                    };
                    let mut f = Filler::new(c.name(), c.type_().name(), kind_of(name), false);
                    if name.is_empty() {
                        f.column.kind = Kind::Num; // whole numbers when every value is one
                    }
                    f
                })
                .collect(),
        };
        // in portions, so that a cap stops the server too
        let portal = tx.bind(&st, &params).map_err(said)?;
        let mut cut = None;
        'all: loop {
            let rows = tx.query_portal(&portal, 5000).map_err(said)?;
            for r in &rows {
                cut = meter.full(&fill);
                if cut.is_some() {
                    break 'all;
                }
                for (i, f) in fill.iter_mut().enumerate() {
                    match r.try_get::<_, Option<Any>>(i).map_err(said)? {
                        Some(Any(v)) => match v {
                            Raw::Value(v) => f.value(v),
                            Raw::Zoned(t) => f.value(Value::DateTime(
                                t + FixedOffset::east_opt(offset)
                                    .map_or(Span::zero(), |_| Span::seconds(offset as i64)),
                            )),
                        },
                        None => f.put(Value::Null),
                    }
                }
                meter.rows += 1;
            }
            if rows.len() < 5000 {
                break;
            }
            if Instant::now() > end {
                return Err(Error::Timeout(format!(
                    "more than {} seconds",
                    limits.seconds
                )));
            }
        }
        drop(portal);
        tx.rollback().map_err(said)?;
        Ok(meter.done(shape.map_or("", |s| s.0), fill, cut))
    }
}

/// Any value in PostgreSQL's binary form.
struct Any(Raw);
enum Raw {
    Value(Value),
    Zoned(NaiveDateTime),
}
impl<'a> FromSql<'a> for Any {
    fn from_sql(
        ty: &Type,
        b: &'a [u8],
    ) -> std::result::Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        let start = NaiveDate::from_ymd_opt(2000, 1, 1)
            .unwrap()
            .and_time(NaiveTime::MIN);
        let time = |us: i64| {
            (us > i64::MIN && us < i64::MAX)
                .then(|| start.checked_add_signed(Span::microseconds(us)))
                .flatten()
        };
        let v = match *ty {
            Type::BOOL => Value::Bool(bool::from_sql(ty, b)?),
            Type::INT2 => Value::Int(i16::from_sql(ty, b)? as i64),
            Type::INT4 => Value::Int(i32::from_sql(ty, b)? as i64),
            Type::INT8 => Value::Int(i64::from_sql(ty, b)?),
            Type::OID => Value::Int(u32::from_sql(ty, b)? as i64),
            // through text, so that 0.1 stays 0.1
            Type::FLOAT4 => Value::Num(
                f32::from_sql(ty, b)?
                    .to_string()
                    .parse()
                    .unwrap_or(f64::NAN),
            ),
            Type::FLOAT8 => Value::Num(f64::from_sql(ty, b)?),
            Type::NUMERIC => numeric(b),
            Type::MONEY => Value::Num(decimal(i64::from_be_bytes(b.try_into()?) as i128, 2)),
            Type::DATE => {
                let d = i32::from_be_bytes(b.try_into()?);
                let d = (d > i32::MIN && d < i32::MAX)
                    .then(|| start.date().checked_add_signed(Span::days(d as i64)));
                d.flatten().map_or(Value::Null, Value::Date)
            }
            Type::TIMESTAMP => {
                time(i64::from_be_bytes(b.try_into()?)).map_or(Value::Null, Value::DateTime)
            }
            Type::TIMESTAMPTZ => {
                return Ok(Any(time(i64::from_be_bytes(b.try_into()?))
                    .map_or(Raw::Value(Value::Null), Raw::Zoned)))
            }
            Type::TIME => {
                let t = NaiveTime::MIN + Span::microseconds(i64::from_be_bytes(b.try_into()?));
                Value::text(t.format("%H:%M:%S%.f").to_string())
            }
            Type::UUID if b.len() == 16 => {
                let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
                Value::text(format!(
                    "{}-{}-{}-{}-{}",
                    &h[..8],
                    &h[8..12],
                    &h[12..16],
                    &h[16..20],
                    &h[20..]
                ))
            }
            Type::JSONB => Value::text(String::from_utf8_lossy(b.get(1..).unwrap_or(&[]))),
            Type::BYTEA => Value::text("(file)"),
            _ => match std::str::from_utf8(b) {
                Ok(s) if !s.contains('\0') => Value::text(s),
                _ => Value::text(format!("({})", ty.name())),
            },
        };
        Ok(Any(Raw::Value(v)))
    }
    fn accepts(_: &Type) -> bool {
        true
    }
}
/// Groups of four digits, a weight, a sign and the number of decimals shown.
fn numeric(b: &[u8]) -> Value {
    let at = |i: usize| {
        b.get(i * 2..i * 2 + 2)
            .map(|x| i16::from_be_bytes([x[0], x[1]]))
            .unwrap_or(0)
    };
    let (n, weight, sign, scale) = (at(0) as usize, at(1) as i32, at(2) as u16, at(3));
    if sign != 0 && sign != 0x4000 {
        return Value::Null; // NaN, infinity
    }
    let neg = sign == 0x4000;
    let mut whole = String::new();
    let mut part = String::new();
    for i in 0..n {
        let g = format!("{:04}", at(4 + i));
        if i as i32 <= weight {
            whole.push_str(&g);
        } else {
            if part.is_empty() {
                part.push_str(&"0000".repeat((i as i32 - weight - 1).max(0) as usize));
            }
            part.push_str(&g);
        }
    }
    whole.push_str(&"0000".repeat((weight + 1 - n as i32).max(0) as usize));
    let s = format!(
        "{}{}.{}",
        if neg { "-" } else { "" },
        if whole.is_empty() { "0" } else { &whole },
        if part.is_empty() { "0" } else { &part }
    );
    if scale == 0 {
        if let Ok(i) = s.split('.').next().unwrap_or("").parse::<i64>() {
            return Value::Int(i);
        }
    }
    s.parse().map_or(Value::Null, Value::Num)
}

impl Wire for Postgres {
    fn dialect(&self) -> Dialect {
        Dialect::Postgres
    }
    fn describe(&self) -> String {
        self.label.clone()
    }
    fn notice(&self) -> Option<String> {
        reach::notice(&self.tls)
    }
    fn database(&self) -> Option<String> {
        Some(self.database.clone())
    }
    fn access(&mut self) -> Result<Access> {
        let w: bool = self.ask(RIGHTS)?.first().is_some_and(|r| r.get(0));
        Ok(if w {
            Access::CanWrite
        } else {
            Access::ReadOnly
        })
    }
    fn catalog(&mut self) -> Result<Catalog> {
        let mut out = Catalog::default();
        let mut at: HashMap<u32, usize> = HashMap::new();
        for r in self.ask(TABLES)? {
            at.insert(r.get(0), out.tables.len());
            let (schema, table): (String, String) = (r.get(1), r.get(2));
            let view: bool = r.get(3);
            let rows: f64 = r.get(4);
            out.tables.push(TableInfo {
                name: format!("{schema}.{table}"),
                schema: Some(schema),
                table,
                view,
                // -1: never looked at
                rows: (!view && rows >= 0.0).then_some(rows as u64),
                bytes: r.get::<_, Option<i64>>(5).map(|b| b as u64),
                ..TableInfo::default()
            });
        }
        for r in self.ask(PIECES)? {
            if let Some(i) = at.get(&r.get::<_, u32>(0)) {
                let (n, b): (Option<f64>, Option<i64>) = (r.get(1), r.get(2));
                out.tables[*i].rows = n.map(|n| n as u64);
                out.tables[*i].bytes = b.map(|b| b as u64);
            }
        }
        for r in self.ask(COLUMNS)? {
            let Some(i) = at.get(&r.get::<_, u32>(0)) else {
                continue;
            };
            let declared: String = r.get(2);
            out.tables[*i].columns.push(ColumnInfo {
                name: r.get(1),
                kind: kind_of(&declared).unwrap_or_default(),
                declared,
                primary_key: r.get(3),
            });
        }
        let mut last = 0u32;
        for r in self.ask(INDEXES)? {
            let Some(i) = at.get(&r.get::<_, u32>(0)) else {
                continue;
            };
            if last != r.get::<_, u32>(1) {
                last = r.get(1);
                out.tables[*i].indexes.push(vec![]);
            }
            if let Some(l) = out.tables[*i].indexes.last_mut() {
                l.push(r.get(2));
            }
        }
        let mut last = 0u32;
        for r in self.ask(LINKS)? {
            let (Some(a), Some(b)) = (at.get(&r.get::<_, u32>(1)), at.get(&r.get::<_, u32>(3)))
            else {
                continue;
            };
            if last != r.get::<_, u32>(0) {
                last = r.get(0);
                out.links.push(Link {
                    from_table: out.tables[*a].name.clone(),
                    from_columns: vec![],
                    to_table: out.tables[*b].name.clone(),
                    to_columns: vec![],
                });
            }
            let l = out.links.last_mut().unwrap();
            l.from_columns.push(r.get(2));
            l.to_columns.push(r.get(4));
        }
        Ok(out)
    }
    fn run(
        &mut self,
        sql: &Safe,
        dates: &[NaiveDate],
        shape: Shape,
        limits: &Limits,
    ) -> Result<Rows> {
        let meter = Meter::new(limits);
        self.read(sql.text(), dates, shape, limits, meter)
    }
}
