//! How rows of a server are kept in a SQLite file. The daily copy of the app and the copy that definitions
//! are written on (`crate::keep`) both write here, so a SELECT that is right on one is right on the other.
use crate::{ColumnInfo, TableInfo};
use model::{Kind, Table, Value};
use rusqlite::types::Value as Lite;
use rusqlite::Connection;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// What is known about the SELECTs that will read the file. Nothing known: yes-or-no is 1 and 0, and texts
/// have no spaces at the end.
#[derive(Clone, Debug, Default)]
pub struct Forms {
    /// How a yes-or-no column is written where the SELECTs were proven: `active = 't'`.
    pub yes_no: HashMap<String, (&'static str, &'static str)>,
    /// They compare with a text that ends in a space, so such spaces were there where they were proven.
    pub spaces: bool,
    /// Yes-or-no columns that the server keeps as the numbers 0 and 1, as MySQL does.
    pub flags: HashSet<String>,
}

pub fn quote(n: &str) -> String {
    format!("\"{}\"", n.replace('"', "\"\""))
}
/// A new file that only this user of the computer can read.
pub fn create(path: &Path) -> rusqlite::Result<Connection> {
    let c = Connection::open(path)?;
    private(path);
    Ok(c)
}
fn private(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    let _ = path;
}
/// The same for a text beside it.
pub fn write(path: &Path, text: impl AsRef<[u8]>) -> std::io::Result<()> {
    std::fs::write(path, "")?;
    private(path);
    std::fs::write(path, text)
}
/// Dates are texts in SQLite: `2026-07-01`, and with a time where the server keeps one. Servers take `A1` and
/// `A1  ` for the same code and SQLite does not, so spaces at the end go unless the SELECTs count on them.
pub fn cell(v: &Value, spaces: bool) -> Lite {
    match v {
        Value::Null => Lite::Null,
        Value::Bool(b) => Lite::Integer(i64::from(*b)),
        Value::Int(i) => Lite::Integer(*i),
        Value::Num(n) => Lite::Real(*n),
        Value::Text(t) if spaces => Lite::Text(t.to_string()),
        Value::Text(t) => Lite::Text(t.trim_end_matches(' ').to_string()),
        Value::Date(d) => Lite::Text(d.to_string()),
        Value::DateTime(d) => Lite::Text(d.format("%Y-%m-%d %H:%M:%S%.f").to_string()),
    }
}
/// The way back.
pub fn value(v: Lite, kind: Option<Kind>) -> Value {
    if let (Lite::Text(t), Some(Kind::Date | Kind::DateTime)) = (&v, kind) {
        let day = || t.parse().map(Value::Date);
        let form = "%Y-%m-%d %H:%M:%S%.f";
        let moment = chrono::NaiveDateTime::parse_from_str(t, form).map(Value::DateTime);
        return moment.or_else(|_| day()).unwrap_or(Value::Null);
    }
    match v {
        Lite::Integer(i) => Value::Int(i),
        Lite::Real(n) => Value::Num(n),
        Lite::Text(t) => Value::text(t),
        _ => Value::Null,
    }
}
/// Names in the file have no schema in front.
pub fn table<'a>(
    c: &Connection,
    name: &str,
    columns: impl Iterator<Item = (&'a str, Kind)>,
) -> rusqlite::Result<()> {
    let defs: Vec<String> = columns
        .map(|(n, kind)| {
            let kind = match kind {
                Kind::Bool => "BOOLEAN",
                Kind::Int => "BIGINT",
                Kind::Num => "DOUBLE",
                Kind::Date => "DATE",
                Kind::DateTime => "DATETIME",
                Kind::Text => "TEXT",
            };
            format!("{} {kind}", quote(n))
        })
        .collect();
    c.execute_batch(&format!(
        "CREATE TABLE {} ({})",
        quote(name),
        defs.join(", ")
    ))
}
/// The rows of `t` that `keep` lets through.
pub fn put(
    c: &Connection,
    name: &str,
    t: &Table,
    said: &Forms,
    keep: impl Fn(usize) -> bool,
) -> rusqlite::Result<u64> {
    if t.rows == 0 {
        return Ok(0);
    }
    let columns: Vec<String> = t.columns.iter().map(|c| quote(&c.name)).collect();
    let marks = vec!["?"; columns.len()].join(",");
    let columns = columns.join(",");
    let mut put = c.prepare(&format!(
        "INSERT INTO {} ({columns}) VALUES ({marks})",
        quote(name)
    ))?;
    let forms: Vec<_> = (t.columns.iter())
        .map(|c| said.yes_no.get(&c.name.to_lowercase()))
        .collect();
    let flags: Vec<bool> = (t.columns.iter())
        .map(|c| said.flags.contains(&c.name.to_lowercase()))
        .collect();
    let mut n = 0;
    for r in (0..t.rows).filter(|r| keep(*r)) {
        for (i, c) in t.columns.iter().enumerate() {
            let v = match (&c.cells[r], forms[i]) {
                (Value::Bool(b), Some(f)) => Lite::Text(if *b { f.0 } else { f.1 }.into()),
                (Value::Int(n @ (0 | 1)), Some(f)) if flags[i] => {
                    Lite::Text(if *n == 1 { f.0 } else { f.1 }.into())
                }
                (v, _) => cell(v, said.spaces),
            };
            put.raw_bind_parameter(i + 1, v)?;
        }
        n += put.raw_execute()? as u64;
    }
    Ok(n)
}
/// The indexes of the server, as far as their columns are here.
pub fn ways(c: &Connection, t: &TableInfo, here: &[&str]) -> rusqlite::Result<()> {
    let key: Vec<String> = (t.columns.iter())
        .filter(|c| c.primary_key)
        .map(|c| c.name.clone())
        .collect();
    let has = |x: &&Vec<String>| !x.is_empty() && x.iter().all(|c| here.contains(&c.as_str()));
    let mut ways: Vec<&Vec<String>> = t.indexes.iter().chain([&key]).filter(has).collect();
    ways.sort();
    ways.dedup();
    for (n, way) in ways.into_iter().enumerate() {
        let on: Vec<String> = way.iter().map(|c| quote(c)).collect();
        c.execute_batch(&format!(
            "CREATE INDEX IF NOT EXISTS {} ON {} ({})",
            quote(&format!("way {n} {}", t.name)),
            quote(&t.table),
            on.join(", ")
        ))?;
    }
    Ok(())
}

/// Whether a column holds passwords or keys to something. Such columns are never read.
pub fn secret(c: &ColumnInfo) -> bool {
    if matches!(c.kind, Kind::Bool | Kind::Date | Kind::DateTime) {
        return false; // when it was changed, not what it is
    }
    let mut parts: Vec<String> = vec![String::new()];
    let mut before = ' ';
    for x in c.name.chars() {
        if !x.is_alphanumeric() {
            parts.push(String::new());
        } else {
            if x.is_uppercase() && before.is_lowercase() {
                parts.push(String::new());
            }
            parts.last_mut().unwrap().extend(x.to_lowercase());
        }
        before = x;
    }
    let all = parts.concat();
    let long = [
        "password",
        "passwd",
        "passwrd",
        "passwort",
        "pasword",
        "passcode",
        "passphrase",
        "motdepasse",
        "contrasena",
        "contraseña",
        "apikey",
        "secretkey",
        "privatekey",
        "accesstoken",
        "refreshtoken",
    ];
    if long.iter().any(|w| all.contains(w)) || all.ends_with("pwd") || all.starts_with("pwd") {
        return true;
    }
    // `PASS` alone is a password in a wide text, and passed or not in one letter
    let wide = c.kind == Kind::Text && {
        let d = &c.declared;
        let n: String = d.chars().filter(char::is_ascii_digit).collect();
        !d.contains('(') || n.is_empty() || n.parse().is_ok_and(|n: u32| n >= 6)
    };
    let short = ["pass", "pw", "pswd", "psw", "secret", "salt", "otp"];
    let ends = ["userpass", "usrpass", "loginpass"];
    wide && (parts.iter().any(|p| short.contains(&p.as_str()))
        || ends.iter().any(|e| all.ends_with(e)))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn is(name: &str, declared: &str, kind: Kind) -> bool {
        secret(&ColumnInfo {
            name: name.into(),
            declared: declared.into(),
            kind,
            primary_key: false,
        })
    }
    #[test]
    fn columns_with_passwords() {
        for n in [
            "Password",
            "UserPwd",
            "pwd_hash",
            "USR_PASS",
            "LoginPass",
            "login_password_md5",
            "ApiKey",
            "otp",
            "PASSWD",
        ] {
            assert!(is(n, "varchar(50)", Kind::Text), "{n}");
        }
        assert!(is("Password", "int", Kind::Int));
        assert!(!is("Pass", "char(1)", Kind::Text));
        assert!(!is("QtyPass", "int", Kind::Int));
        assert!(!is("PasswordChangedOn", "datetime", Kind::DateTime));
        for n in [
            "Passenger",
            "PassportNo",
            "PinCode",
            "Salted",
            "Compass",
            "SpwdType",
            "Token",
        ] {
            assert!(!is(n, "varchar(50)", Kind::Text), "{n}");
        }
    }
}
