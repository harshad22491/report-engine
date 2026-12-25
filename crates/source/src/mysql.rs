//! MySQL and MariaDB.
use crate::addr::Address;
use crate::convert::{kind_of, Filler};
use crate::reader::{Meter, Reader, Safe, Shape, Wire};
use crate::{reach, Access, Catalog, ColumnInfo, Dialect, Error, Limits, Result, Rows, TableInfo};
use chrono::{NaiveDate, NaiveTime};
use model::{Kind, Link, Value};
use mysql::consts::{ColumnFlags, ColumnType};
use mysql::prelude::Queryable;
use mysql::{Conn, OptsBuilder, SslOpts};
use std::collections::HashMap;
use std::time::{Duration, Instant};

pub(crate) struct MySql {
    opts: OptsBuilder,
    con: Option<Conn>,
    database: String,
    label: String,
    maria: bool,
    /// The encryption the server names; empty: none.
    tls: String,
}

pub(crate) fn open(a: &Address) -> Result<Reader<MySql>> {
    if a.database.is_empty() {
        return Err(Error::Open("the address names no database".into()));
    }
    let base = OptsBuilder::new()
        .ip_or_hostname(Some(a.host.clone()))
        .tcp_port(a.port.unwrap_or(3306))
        .prefer_socket(false)
        .user(Some(a.user.clone()))
        .pass(Some(a.password.clone()))
        .db_name(Some(a.database.clone()))
        .tcp_connect_timeout(Some(Duration::from_secs(reach::PATIENCE)));
    let must = a.option("encrypt").is_some_and(|e| e != "no" && e != "off");
    let never = a.option("encrypt").is_some() && !must;
    // encrypted when the server can; checked against known authorities only when it was asked for
    let easy = a.on("trust") || !must;
    let ssl = SslOpts::default()
        .with_danger_accept_invalid_certs(easy)
        .with_danger_skip_domain_validation(easy);
    let mut m = MySql {
        opts: if never {
            base.clone()
        } else {
            base.clone().ssl_opts(ssl)
        },
        con: None,
        database: a.database.clone(),
        label: String::new(),
        maria: false,
        tls: String::new(),
    };
    let version = match m.version() {
        // an office server without encryption; the password still travels scrambled
        Err(Error::Open(_) | Error::Database(_)) if !must && !never => {
            m.opts = base;
            m.version()?
        }
        r => r?,
    };
    m.maria = version.contains("MariaDB");
    m.con = None;
    m.label = format!(
        "{} {} on {}, database {}",
        if m.maria { "MariaDB" } else { "MySQL" },
        version.split('-').next().unwrap_or(""),
        a.place(),
        a.database
    );
    Ok(Reader::new(m))
}

fn said(e: mysql::Error) -> Error {
    use mysql::Error as E;
    match e {
        E::MySqlError(m) => match m.code {
            1044 | 1045 | 1049 | 1130 | 1698 | 1251 => Error::Login(m.message),
            1205 | 1213 | 3572 => Error::Locked(m.message),
            1317 | 1969 | 3024 => Error::Timeout(m.message),
            1054 | 1146 => Error::Unknown(m.message),
            1792 => Error::Refused(m.message),
            1142 | 1143 | 1227 | 1370 => Error::Database(format!("no permission: {}", m.message)),
            _ => Error::Database(m.message),
        },
        E::IoError(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
            ) =>
        {
            Error::Timeout("no answer in time".into())
        }
        E::IoError(e) => Error::Open(e.to_string()),
        E::TlsError(e) if e.to_string().to_lowercase().contains("certificate") => {
            Error::Certificate(e.to_string())
        }
        E::TlsError(e) => Error::Open(e.to_string()),
        e => Error::Open(e.to_string()),
    }
}

const TABLES: &str =
    "SELECT TABLE_NAME, TABLE_TYPE, TABLE_ROWS, DATA_LENGTH FROM information_schema.TABLES \
    WHERE TABLE_SCHEMA = DATABASE() ORDER BY TABLE_NAME";
const COLUMNS: &str =
    "SELECT TABLE_NAME, COLUMN_NAME, COLUMN_TYPE, COLUMN_KEY FROM information_schema.COLUMNS \
    WHERE TABLE_SCHEMA = DATABASE() ORDER BY TABLE_NAME, ORDINAL_POSITION";
const INDEXES: &str = "SELECT TABLE_NAME, INDEX_NAME, COLUMN_NAME FROM information_schema.STATISTICS \
    WHERE TABLE_SCHEMA = DATABASE() ORDER BY TABLE_NAME, INDEX_NAME = 'PRIMARY' DESC, INDEX_NAME, SEQ_IN_INDEX";
const LINKS: &str = "SELECT CONSTRAINT_NAME, TABLE_NAME, COLUMN_NAME, REFERENCED_TABLE_NAME, REFERENCED_COLUMN_NAME \
    FROM information_schema.KEY_COLUMN_USAGE WHERE TABLE_SCHEMA = DATABASE() AND REFERENCED_TABLE_SCHEMA = DATABASE() \
    ORDER BY TABLE_NAME, CONSTRAINT_NAME, ORDINAL_POSITION";

impl MySql {
    fn version(&mut self) -> Result<String> {
        let quiet = Some(Duration::from_secs(reach::PATIENCE / 2));
        let mut con = Conn::new(self.opts.clone().read_timeout(quiet)).map_err(said)?;
        let v: Option<String> = con.query_first("SELECT VERSION()").map_err(said)?;
        let tls: Option<(String, String)> =
            (con.query_first("SHOW SESSION STATUS LIKE 'Ssl_version'")).map_err(said)?;
        self.tls = tls.map_or(String::new(), |t| t.1);
        self.con = Some(con);
        Ok(v.unwrap_or_default())
    }
    fn ready(&mut self, limits: &Limits) -> Result<Conn> {
        let alive = |mut c: Conn| c.ping().is_ok().then_some(c);
        let mut con = match self.con.take().and_then(alive) {
            Some(c) => c,
            None => {
                // when the server does not stop by itself (before 5.7.8), silence does
                let quiet = Duration::from_secs(limits.seconds as u64 + 10);
                let o = self.opts.clone().read_timeout(Some(quiet));
                Conn::new(o).map_err(said)?
            }
        };
        let mut go = |q: String, must: bool| match con.query_drop(&q) {
            Err(e) if must => Err(said(e)),
            _ => Ok(()),
        };
        go(
            "SET SESSION sql_mode = 'NO_ENGINE_SUBSTITUTION'".into(),
            true,
        )?;
        go("SET NAMES utf8mb4".into(), false)?;
        go(
            "SET SESSION TRANSACTION ISOLATION LEVEL READ UNCOMMITTED".into(),
            true,
        )?;
        // from 5.6 / MariaDB 10; before that the guard and the rollback stand alone
        go("SET SESSION TRANSACTION READ ONLY".into(), false)?;
        go(
            format!(
                "SET SESSION lock_wait_timeout = {}",
                limits.lock_seconds.max(1)
            ),
            false,
        )?;
        go(
            format!(
                "SET SESSION innodb_lock_wait_timeout = {}",
                limits.lock_seconds.max(1)
            ),
            false,
        )?;
        if self.maria {
            go(
                format!("SET SESSION max_statement_time = {}", limits.seconds),
                false,
            )?;
        } else {
            go(
                format!(
                    "SET SESSION max_execution_time = {}",
                    limits.seconds as u64 * 1000
                ),
                false,
            )?;
        }
        go(
            format!(
                "SET SESSION sql_select_limit = {}",
                (limits.rows as u64).saturating_add(1)
            ),
            true,
        )?;
        go("SET SESSION group_concat_max_len = 1048576".into(), false)?;
        Ok(con)
    }
    /// One constant question of our own; not guarded because it is part of the program.
    fn ask<T: mysql::prelude::FromRow>(&mut self, q: &'static str) -> Result<Vec<T>> {
        let mut con = self.ready(&Limits::default())?;
        let r = con.query(q).map_err(said)?;
        self.con = Some(con);
        Ok(r)
    }
}

impl Wire for MySql {
    fn dialect(&self) -> Dialect {
        Dialect::MySql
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
        let g: Vec<String> = self.ask("SHOW GRANTS")?;
        let writes = [
            "ALL PRIVILEGES",
            "INSERT",
            "UPDATE",
            "DELETE",
            "DROP",
            "ALTER",
            "SUPER",
            "FILE",
        ];
        let any = g.iter().any(|g| {
            let list = g.split(" ON ").next().unwrap_or("").to_uppercase();
            writes.iter().any(|w| list.contains(w))
        });
        Ok(if any {
            Access::CanWrite
        } else {
            Access::ReadOnly
        })
    }
    fn catalog(&mut self) -> Result<Catalog> {
        let mut out = Catalog::default();
        let mut at = HashMap::new();
        for (table, kind, rows, bytes) in
            self.ask::<(String, String, Option<u64>, Option<u64>)>(TABLES)?
        {
            at.insert(table.clone(), out.tables.len());
            let view = kind != "BASE TABLE";
            out.tables.push(TableInfo {
                name: table.clone(),
                table,
                view,
                rows: rows.filter(|_| !view),
                bytes: bytes.filter(|_| !view),
                ..TableInfo::default()
            });
        }
        for (table, column, declared, key) in
            self.ask::<(String, String, String, String)>(COLUMNS)?
        {
            if let Some(i) = at.get(&table) {
                out.tables[*i].columns.push(ColumnInfo {
                    name: column,
                    kind: kind_of(&declared).unwrap_or_default(),
                    declared,
                    primary_key: key == "PRI",
                });
            }
        }
        let mut last = (String::new(), String::new());
        for (table, index, column) in self.ask::<(String, String, Option<String>)>(INDEXES)? {
            let (Some(i), Some(column)) = (at.get(&table), column) else {
                continue;
            };
            if last != (table.clone(), index.clone()) {
                last = (table, index);
                out.tables[*i].indexes.push(vec![]);
            }
            if let Some(l) = out.tables[*i].indexes.last_mut() {
                l.push(column);
            }
        }
        let mut last = (String::new(), String::new());
        for (fk, a, ac, b, bc) in self.ask::<(String, String, String, String, String)>(LINKS)? {
            if last != (fk.clone(), a.clone()) {
                last = (fk, a.clone());
                let b = out.table(&b).map_or(b, |t| t.name.clone());
                out.links.push(Link {
                    from_table: a,
                    from_columns: vec![],
                    to_table: b,
                    to_columns: vec![],
                });
            }
            let l = out.links.last_mut().unwrap();
            l.from_columns.push(ac);
            l.to_columns.push(bc);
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
        let mut con = self.ready(limits)?;
        let meter = Meter::new(limits);
        con.query_drop("START TRANSACTION").map_err(said)?;
        let r = read(&mut con, sql.text(), dates, shape, limits, meter);
        if con.query_drop("ROLLBACK").is_ok() {
            self.con = Some(con);
        }
        r
    }
}

fn read(
    con: &mut Conn,
    sql: &str,
    dates: &[NaiveDate],
    shape: Shape,
    limits: &Limits,
    mut meter: Meter,
) -> Result<Rows> {
    let end = Instant::now() + Duration::from_secs(limits.seconds.max(1) as u64);
    let params: Vec<mysql::Value> = dates
        .iter()
        .map(|d| mysql::Value::from(d.to_string()))
        .collect();
    let mut res = con.exec_iter(sql, params).map_err(said)?;
    let mut fill: Vec<Filler> = match shape {
        Some((_, cols)) => cols
            .iter()
            .map(|c| Filler::new(&c.name, &c.declared, Some(c.kind), c.primary_key))
            .collect(),
        None => res.columns().as_ref().iter().map(filler).collect(),
    };
    let mut cut = None;
    if let Some(set) = res.iter() {
        for row in set {
            let row = row.map_err(said)?;
            cut = meter.full(&fill);
            if cut.is_some() {
                break;
            }
            if meter.rows % 256 == 0 && Instant::now() > end {
                return Err(Error::Timeout(format!(
                    "more than {} seconds",
                    limits.seconds
                )));
            }
            for (f, v) in fill.iter_mut().zip(row.unwrap()) {
                put(f, v);
            }
            meter.rows += 1;
        }
    }
    Ok(meter.done(shape.map_or("", |s| s.0), fill, cut))
}
fn filler(c: &mysql::Column) -> Filler {
    use ColumnType::*;
    let (declared, kind) = match c.column_type() {
        MYSQL_TYPE_DECIMAL | MYSQL_TYPE_NEWDECIMAL => match c.decimals() {
            0 => ("decimal", Kind::Int),
            _ => ("decimal", Kind::Num),
        },
        MYSQL_TYPE_FLOAT | MYSQL_TYPE_DOUBLE => ("double", Kind::Num),
        MYSQL_TYPE_TINY | MYSQL_TYPE_SHORT | MYSQL_TYPE_LONG | MYSQL_TYPE_LONGLONG
        | MYSQL_TYPE_INT24 | MYSQL_TYPE_YEAR => ("int", Kind::Int),
        MYSQL_TYPE_DATE | MYSQL_TYPE_NEWDATE => ("date", Kind::Date),
        MYSQL_TYPE_DATETIME
        | MYSQL_TYPE_TIMESTAMP
        | MYSQL_TYPE_DATETIME2
        | MYSQL_TYPE_TIMESTAMP2 => ("datetime", Kind::DateTime),
        MYSQL_TYPE_BIT if c.column_length() == 1 => ("bit", Kind::Bool),
        MYSQL_TYPE_NULL => ("", Kind::Text),
        _ if c.flags().contains(ColumnFlags::BINARY_FLAG) && c.character_set() == 63 => {
            ("blob", Kind::Text)
        }
        _ => ("varchar", Kind::Text),
    };
    Filler::new(&c.name_str(), declared, Some(kind), false)
}
fn put(f: &mut Filler, v: mysql::Value) {
    use mysql::Value as M;
    let v = match v {
        M::NULL => Value::Null,
        M::Int(i) => return f.int(i),
        M::UInt(u) => {
            return match i64::try_from(u) {
                Ok(i) => f.int(i),
                Err(_) => f.num(u as f64),
            }
        }
        // through text, so that 0.1 stays 0.1
        M::Float(x) => return f.num(x.to_string().parse().unwrap_or(x as f64)),
        M::Double(x) => return f.num(x),
        M::Date(y, m, d, h, mi, s, us) => NaiveDate::from_ymd_opt(y as i32, m as u32, d as u32)
            .and_then(|d| d.and_hms_micro_opt(h as u32, mi as u32, s as u32, us))
            .map_or(Value::Null, Value::DateTime), // 0000-00-00 is their blank
        M::Time(neg, d, h, m, s, us) => {
            let hours = d * 24 + h as u32;
            let t = NaiveTime::from_hms_micro_opt(0, m as u32, s as u32, us).unwrap_or_default();
            let t = t.format("%M:%S%.f");
            return f.text(&format!("{}{hours:02}:{t}", if neg { "-" } else { "" }));
        }
        M::Bytes(b) if f.column.kind == Kind::Bool && b.len() == 1 && b[0] <= 1 => {
            Value::Bool(b[0] == 1)
        }
        M::Bytes(b)
            if f.column.declared.starts_with("blob") || f.column.declared.contains("binary") =>
        {
            // CONCAT(number, text) also claims to be binary: show what is readable
            return match std::str::from_utf8(&b) {
                Ok(s) if !s.contains('\0') => f.text(s),
                _ => f.text("(file)"),
            };
        }
        M::Bytes(b) => return f.text(&String::from_utf8_lossy(&b)),
    };
    f.value(v)
}
