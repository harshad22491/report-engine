//! Random rules against real servers: `crates/sql/live-test.sh` starts them and runs these.
//! `RE_CASES`, `RE_SEED` and `RE_SHOW` as in `sqlite.rs`.
mod common;
use common::*;
use model::{Database, Value};
use sql::Dialect;
use std::cell::RefCell;

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set: run live-test.sh"))
}

#[test]
#[ignore = "needs a server: live-test.sh mssql"]
fn sql_server_says_what_eval_says() {
    use tiberius::{AuthMethod, Client, ColumnData, Config, EncryptionLevel, FromSql, Query};
    use tokio_util::compat::TokioAsyncWriteCompatExt;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let mut c = Config::new();
    c.host("127.0.0.1");
    c.port(env("RE_LIVE_PORT").parse().unwrap());
    c.database("re_sql");
    c.authentication(AuthMethod::sql_server("sa", env("RE_LIVE_PASSWORD")));
    c.encryption(EncryptionLevel::NotSupported);
    let con = rt.block_on(async {
        let t = tokio::net::TcpStream::connect(c.get_addr()).await.unwrap();
        t.set_nodelay(true).unwrap();
        Client::connect(c, t.compat_write()).await.unwrap()
    });
    let con = RefCell::new(con);
    let load = |db: &Database| {
        let drop = "DECLARE @s nvarchar(max) = ''; \
             SELECT @s += 'DROP TABLE ' + QUOTENAME(name) + ';' FROM sys.tables; EXEC (@s)";
        rt.block_on(async {
            let mut con = con.borrow_mut();
            for s in [drop, &script(db, Dialect::SqlServer).join(";\n")] {
                let r = con.simple_query(s).await.unwrap();
                r.into_results().await.unwrap();
            }
        });
    };
    let value = |d: ColumnData<'static>| -> Value {
        match d {
            ColumnData::U8(v) => v.map(|v| Value::Int(v as i64)),
            ColumnData::I16(v) => v.map(|v| Value::Int(v as i64)),
            ColumnData::I32(v) => v.map(|v| Value::Int(v as i64)),
            ColumnData::I64(v) => v.map(Value::Int),
            ColumnData::Bit(v) => v.map(Value::Bool),
            ColumnData::F32(v) => v.map(|v| Value::Num(v as f64)),
            ColumnData::F64(v) => v.map(Value::Num),
            ColumnData::Numeric(v) => v.map(|v| Value::Num(v.into())),
            ColumnData::String(v) => v.map(|v| Value::text(&*v)),
            d @ ColumnData::Date(_) => chrono::NaiveDate::from_sql(&d).unwrap().map(Value::Date),
            d => chrono::NaiveDateTime::from_sql(&d)
                .unwrap()
                .map(Value::DateTime),
        }
        .unwrap_or(Value::Null)
    };
    let ask = |_: &mut (), case: &Case| {
        rt.block_on(async {
            let mut q = Query::new(&case.sql);
            q.bind(case.period.from);
            q.bind(case.period.to);
            let mut con = con.borrow_mut();
            let rows = q.query(&mut *con).await?.into_first_result().await?;
            Ok(rows
                .into_iter()
                .map(|r| r.into_iter().map(value).collect())
                .collect())
        })
        .map_err(|e: tiberius::error::Error| e.to_string())
    };
    compare(Dialect::SqlServer, true, load, ask);
}

#[test]
#[ignore = "needs a server: live-test.sh postgres"]
fn postgres_says_what_eval_says() {
    use postgres::{types::Type, Client, NoTls, SimpleQueryMessage};
    let con = Client::connect(
        &format!(
            "host={} user=postgres dbname=re_sql options='-c jit=off'",
            env("RE_LIVE_SOCKET")
        ),
        NoTls,
    );
    let con = RefCell::new(con.unwrap());
    let load = |db: &Database| {
        let all = script(db, Dialect::Postgres).join(";\n");
        con.borrow_mut()
            .batch_execute(&format!(
                "DROP SCHEMA public CASCADE; CREATE SCHEMA public; {all}"
            ))
            .unwrap();
    };
    let ask = |_: &mut (), case: &Case| {
        let mut con = con.borrow_mut();
        let said = |e: postgres::Error| match e.as_db_error() {
            Some(e) => e.to_string(),
            None => e.to_string(),
        };
        let st = con.prepare(&case.sql).map_err(said)?;
        assert_eq!(st.params(), [Type::DATE, Type::DATE], "{}", case.sql);
        // Every value as text, so that nothing is lost on the way.
        let all = con
            .simple_query(&format!(
                "PREPARE q (date, date) AS {}; EXECUTE q ('{}', '{}'); DEALLOCATE q",
                case.sql, case.period.from, case.period.to
            ))
            .map_err(|e| {
                let _ = con.batch_execute("DEALLOCATE q");
                said(e)
            })?;
        Ok(all
            .iter()
            .filter_map(|m| match m {
                SimpleQueryMessage::Row(r) => Some(
                    (0..r.len())
                        .map(|i| r.get(i).map_or(Value::Null, Value::text))
                        .collect(),
                ),
                _ => None,
            })
            .collect())
    };
    compare(Dialect::Postgres, true, load, ask);
}

fn mysql(dialect: Dialect) {
    use mysql::{prelude::Queryable, Conn, OptsBuilder, Value as V};
    let o = OptsBuilder::new()
        .ip_or_hostname(Some("127.0.0.1"))
        .tcp_port(env("RE_LIVE_PORT").parse().unwrap())
        .prefer_socket(false)
        .user(Some("root"))
        .pass(Some(env("RE_LIVE_PASSWORD")));
    let con = RefCell::new(Conn::new(o).unwrap());
    let load = |db: &Database| {
        let mut con = con.borrow_mut();
        for s in [
            "DROP DATABASE IF EXISTS re_sql",
            "CREATE DATABASE re_sql",
            "USE re_sql",
            "SET collation_connection = @@collation_database",
        ] {
            con.query_drop(s).unwrap();
        }
        for s in script(db, dialect) {
            con.query_drop(s).unwrap();
        }
    };
    let ask = |_: &mut (), case: &Case| {
        let days = [case.period.from.to_string(), case.period.to.to_string()];
        let rows: Vec<mysql::Row> = con
            .borrow_mut()
            .exec(&case.sql, (&days[0], &days[1]))
            .map_err(|e| e.to_string())?;
        Ok(rows
            .into_iter()
            .map(|r| {
                r.unwrap()
                    .into_iter()
                    .map(|v| match v {
                        V::NULL => Value::Null,
                        V::Int(i) => Value::Int(i),
                        V::UInt(i) => Value::Int(i as i64),
                        V::Float(x) => Value::Num(x as f64),
                        V::Double(x) => Value::Num(x),
                        V::Bytes(b) => Value::text(String::from_utf8_lossy(&b)),
                        V::Date(y, m, d, h, i, s, _) => {
                            Value::text(format!("{y:04}-{m:02}-{d:02} {h:02}:{i:02}:{s:02}"))
                        }
                        v => Value::text(format!("{v:?}")),
                    })
                    .collect()
            })
            .collect())
    };
    compare(dialect, true, load, ask);
}
#[test]
#[ignore = "needs a server: live-test.sh mysql8"]
fn mysql_8_says_what_eval_says() {
    mysql(Dialect::MySql8);
}
#[test]
#[ignore = "needs a server: live-test.sh mysql57"]
fn mysql_57_says_what_eval_says() {
    mysql(Dialect::MySql57);
}
