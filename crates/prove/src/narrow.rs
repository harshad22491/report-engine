//! One SELECT for a list on several sheets, narrowed to the rows of one sheet.
use source::Dialect;

/// Where words stand outside of brackets, quotes and names in quotes.
fn words(sql: &str) -> Vec<(usize, String)> {
    let b = sql.as_bytes();
    let (mut out, mut depth, mut i) = (vec![], 0i32, 0);
    while i < b.len() {
        match b[i] {
            q @ (b'\'' | b'"' | b'`' | b'[') => {
                let end = if q == b'[' { b']' } else { q };
                i += 1;
                while i < b.len() && b[i] != end {
                    i += 1;
                }
                i += 1;
            }
            b'(' | b')' => {
                depth += if b[i] == b'(' { 1 } else { -1 };
                i += 1;
            }
            c if c.is_ascii_alphabetic() || c == b'_' || c >= 0x80 => {
                let a = i;
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] >= 0x80)
                {
                    i += 1;
                }
                if depth == 0 {
                    out.push((a, sql[a..i].to_ascii_uppercase()));
                }
            }
            _ => i += 1,
        }
    }
    out
}
/// The dialect a written SELECT names.
pub fn dialect(name: &str) -> Option<Dialect> {
    Some(match name {
        "sqlite" => Dialect::Sqlite,
        "sqlserver" => Dialect::SqlServer,
        "postgres" => Dialect::Postgres,
        "mysql" => Dialect::MySql,
        _ => return None,
    })
}
/// The rows of `sql` whose `column` is `value`. None: the statement has another shape.
pub fn narrow(sql: &str, d: Dialect, column: &str, value: &str) -> Option<String> {
    let sql = sql.trim().trim_end_matches(';').trim_end();
    let w = words(sql);
    if !["WITH", "SELECT"].contains(&w.first()?.1.as_str()) {
        return None;
    }
    let main = w.iter().find(|x| x.1 == "SELECT")?.0;
    let mut body = &sql[main..];
    if d == Dialect::SqlServer && !w.iter().any(|x| ["TOP", "OFFSET"].contains(&x.1.as_str())) {
        // no order inside a part there
        let order = w
            .windows(2)
            .rev()
            .find(|x| x[0].1 == "ORDER" && x[1].1 == "BY");
        if let Some(o) = order.filter(|o| o[0].0 > main) {
            body = &sql[main..o[0].0];
        }
    }
    let head = sql[..main].trim_end();
    Some(format!(
        "{}one_sheet AS (\n{}\n)\nSELECT * FROM one_sheet WHERE {} = '{}'\n",
        if head.is_empty() {
            "WITH ".into()
        } else {
            format!("{head}, ")
        },
        body.trim_end(),
        crate::hint::name(d, column),
        value.replace('\'', "''")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn statements_of_every_shape() {
        let a = "SELECT 'x (' AS \"Sheet\", (SELECT 1 ORDER BY 1) AS n FROM t ORDER BY n;";
        let n = narrow(a, Dialect::SqlServer, "Sheet", "x (").unwrap();
        assert!(n.starts_with("WITH one_sheet AS (\nSELECT 'x ('"), "{n}");
        assert!(n.contains("FROM t\n)"), "{n}");
        let b = "WITH a (n) AS (SELECT 1), b AS (SELECT n FROM a) SELECT n, 'it''s' AS \"Sheet\" FROM b ORDER BY n";
        let n = narrow(b, Dialect::Sqlite, "Sheet", "it's").unwrap();
        assert!(
            n.starts_with(
                "WITH a (n) AS (SELECT 1), b AS (SELECT n FROM a), one_sheet AS (\nSELECT n"
            ),
            "{n}"
        );
        for d in [Dialect::Sqlite, Dialect::SqlServer, Dialect::Postgres] {
            for q in [a, b] {
                let n = narrow(q, d, "Sheet", "it's").unwrap();
                source::guard::check(&n, d, None).unwrap_or_else(|e| panic!("{n}: {e}"));
            }
        }
    }
}
