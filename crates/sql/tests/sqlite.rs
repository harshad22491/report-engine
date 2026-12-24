//! Random rules: the SQL run by SQLite gives what `eval` gives.
//! `RE_CASES` sets how many (default 4000), `RE_SEED` where to start.
mod common;
use common::*;
use model::Value;
use rusqlite::{types::ValueRef, Connection};
use sql::Dialect;

#[test]
fn sqlite_says_what_eval_says() {
    compare(
        Dialect::Sqlite,
        false,
        |db| {
            let con = Connection::open_in_memory().unwrap();
            con.execute_batch(&(script(db, Dialect::Sqlite).join(";\n") + ";"))
                .unwrap();
            con
        },
        |con, case| ask(con, case).map_err(|e| e.to_string()),
    );
}
fn ask(con: &Connection, case: &Case) -> rusqlite::Result<Vec<Vec<Value>>> {
    let mut st = con.prepare(&case.sql)?;
    assert_eq!(st.parameter_count(), 2, "{}", case.sql);
    let n = st.column_count();
    let mut rows = st.query([case.period.from.to_string(), case.period.to.to_string()])?;
    let mut out = vec![];
    while let Some(row) = rows.next()? {
        let mut v = vec![];
        for i in 0..n {
            v.push(match row.get_ref(i)? {
                ValueRef::Null => Value::Null,
                ValueRef::Integer(i) => Value::Int(i),
                ValueRef::Real(x) => Value::Num(x),
                ValueRef::Text(t) => Value::text(String::from_utf8_lossy(t)),
                ValueRef::Blob(_) => Value::text("blob"),
            });
        }
        out.push(v);
    }
    Ok(out)
}
