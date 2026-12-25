//! Lets one plain SELECT through and nothing else.
//!
//! The text is cut into words the way the database would do it; anything whose meaning could differ
//! between this reader and the server (comments, odd quotes, stray characters) is refused rather than
//! guessed at. Then: one statement, every SELECT where a query may start, no word that starts another
//! statement or takes a lock, and only functions from a list of harmless ones. The connection is
//! read-only as well (see each source); this is the first of two locks.
//!
//! Names of tables and columns should be quoted: a bare word that is also a command is refused.
use crate::{Dialect, Error, Result};

/// A statement that passed, with the date markers in the form the database wants.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checked {
    pub sql: String,
    /// One entry per marker in the text, in order.
    pub markers: Vec<Marker>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Marker {
    From,
    To,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum K {
    Word,
    Quoted,
    Str,
    Num,
    Mark(Marker),
    Punct,
}
#[derive(Clone, Copy, Debug)]
struct Tok<'a> {
    k: K,
    s: &'a str,
    at: usize,
}
impl Tok<'_> {
    fn is(&self, w: &str) -> bool {
        matches!(self.k, K::Word | K::Punct) && self.s.eq_ignore_ascii_case(w)
    }
    fn any(&self, ws: &[&str]) -> bool {
        ws.iter().any(|w| self.is(w))
    }
    fn name(&self) -> bool {
        matches!(self.k, K::Word | K::Quoted)
    }
    /// The bare name, without its quotes.
    fn bare(&self) -> &str {
        match self.k {
            K::Quoted => &self.s[1..self.s.len() - 1],
            _ => self.s,
        }
    }
}

const LONGEST: usize = 400_000;
const DEEPEST: usize = 60;

/// Of `NEVER`: words people give to the parts of a WITH, that begin no statement in SQL Server, the one
/// database that takes two statements without a `;` between them. The name of a part may be one of them.
const NAMES: &[&str] = &[
    "CALL", "DO", "START", "SHOW", "COPY", "LOCK", "REFRESH", "CLUSTER", "NOTIFY", "LISTEN",
];

/// Words that begin another statement, write, lock, or reach outside. Refused wherever they stand bare.
#[rustfmt::skip]
const NEVER: &[&str] = &[
    "INSERT", "UPDATE", "DELETE", "MERGE", "UPSERT", "INTO", "RETURNING", "OUTPUT", "DROP", "CREATE",
    "ALTER", "TRUNCATE", "RENAME", "EXEC", "EXECUTE", "CALL", "DO", "GRANT", "REVOKE", "DENY", "REVERT",
    "SETUSER", "DECLARE", "SET", "USE", "RESET", "DISCARD", "BACKUP", "RESTORE", "DBCC", "BULK", "KILL",
    "SHUTDOWN", "RECONFIGURE", "WAITFOR", "PRINT", "RAISERROR", "THROW", "IF", "WHILE", "BREAK",
    "CONTINUE", "BEGIN", "START", "COMMIT", "ROLLBACK", "SAVE", "SAVEPOINT", "RELEASE", "TRAN",
    "TRANSACTION", "RETURN", "GOTO", "OPEN", "CLOSE", "CURSOR", "DEALLOCATE", "CHECKPOINT", "READTEXT",
    "WRITETEXT", "UPDATETEXT", "TRIGGER", "PROCEDURE", "PROC", "RECEIVE", "CONVERSATION", "SIGNATURE",
    "SENSITIVITY", "LINENO", "ATTACH", "DETACH", "PRAGMA", "VACUUM", "REINDEX", "ANALYZE", "ANALYSE",
    "EXPLAIN", "LOAD", "HANDLER", "LOCK", "UNLOCK", "PREPARE", "LISTEN", "NOTIFY", "UNLISTEN", "COPY",
    "CLUSTER", "REFRESH", "REASSIGN", "OUTFILE", "DUMPFILE", "INFILE", "TABLE", "SHOW", "FLUSH", "PURGE",
    "INSTALL", "UNINSTALL", "DELIMITER", "GO",
    // other servers and files
    "OPENROWSET", "OPENQUERY", "OPENDATASOURCE", "OPENXML", "OPENJSON", "CONTAINSTABLE", "FREETEXTTABLE",
    // locks other people would feel, and switches for the server itself
    "TABLOCK", "TABLOCKX", "UPDLOCK", "XLOCK", "HOLDLOCK", "ROWLOCK", "PAGLOCK", "SERIALIZABLE",
    "REPEATABLEREAD", "READCOMMITTEDLOCK", "KEEPIDENTITY", "KEEPDEFAULTS", "IGNORE_TRIGGERS",
    "IGNORE_CONSTRAINTS", "QUERYTRACEON", "SHARE", "NEXTVAL", "SETVAL",
];
/// Words that may stand before `(` without being a function.
#[rustfmt::skip]
const BEFORE_PAREN: &[&str] = &[
    "IN", "EXISTS", "AND", "OR", "NOT", "ON", "AS", "SELECT", "DISTINCT", "ALL", "ANY", "SOME", "FROM",
    "JOIN", "APPLY", "WHERE", "HAVING", "BY", "WHEN", "THEN", "ELSE", "CASE", "BETWEEN", "LIKE", "ILIKE",
    "UNION", "INTERSECT", "EXCEPT", "OVER", "VALUES", "WITH", "OPTION", "PATH", "RAW", "AUTO", "TOP",
    "LIMIT", "OFFSET", "USING", "LATERAL", "FILTER", "GROUP", "SETS", "ROLLUP", "CUBE", "MATERIALIZED",
    "INTERVAL", "INDEX", "ESCAPE", "GLOB", "REGEXP", "DIV", "MOD", "IS", "PIVOT", "UNPIVOT", "HASH",
    "FAST", "ROOT",
];
/// Functions that only work something out. Types are here too: `CONVERT(varchar(10), x)`.
#[rustfmt::skip]
const HARMLESS: &[&str] = &[
    // folds and windows
    "SUM", "COUNT", "COUNT_BIG", "MIN", "MAX", "AVG", "TOTAL", "STDEV", "STDEVP", "STDDEV", "VAR", "VARP",
    "VARIANCE", "STRING_AGG", "GROUP_CONCAT", "ARRAY_AGG", "BOOL_AND", "BOOL_OR", "ROW_NUMBER", "RANK",
    "DENSE_RANK", "NTILE", "LAG", "LEAD", "FIRST_VALUE", "LAST_VALUE", "NTH_VALUE", "PERCENTILE_CONT",
    "PERCENTILE_DISC", "PERCENT_RANK", "CUME_DIST", "MODE", "GROUPING", "CHECKSUM_AGG", "ANY_VALUE",
    // choice and blanks
    "COALESCE", "ISNULL", "IFNULL", "NVL", "NULLIF", "IIF", "CHOOSE", "GREATEST", "LEAST", "DECODE",
    // types and conversion
    "CAST", "TRY_CAST", "CONVERT", "TRY_CONVERT", "PARSE", "TRY_PARSE", "FORMAT", "TO_CHAR", "TO_DATE",
    "TO_NUMBER", "TO_TIMESTAMP", "STR", "TYPEOF", "PG_TYPEOF", "ISNUMERIC", "ISDATE", "DECIMAL", "NUMERIC", "CHAR",
    "NCHAR", "VARCHAR", "NVARCHAR", "CHARACTER", "VARBINARY", "BINARY", "FLOAT", "REAL", "DOUBLE",
    "DATETIME", "DATETIME2", "DATETIMEOFFSET", "TIME", "TIMESTAMP", "DATE", "BIT", "SIGNED", "VARYING",
    // numbers
    "ABS", "ROUND", "FLOOR", "CEIL", "CEILING", "TRUNC", "SIGN", "SQRT", "POWER", "POW", "EXP", "LOG",
    "LOG10", "LOG2", "LN", "MOD", "PI", "SQUARE", "DIV",
    // text
    "TRIM", "LTRIM", "RTRIM", "BTRIM", "UPPER", "LOWER", "UCASE", "LCASE", "INITCAP", "CONCAT",
    "CONCAT_WS", "LEFT", "RIGHT", "MID", "SUBSTR", "SUBSTRING", "SUBSTRING_INDEX", "SPLIT_PART", "LEN",
    "LENGTH", "CHAR_LENGTH", "DATALENGTH", "OCTET_LENGTH", "REPLACE", "TRANSLATE", "STUFF", "OVERLAY",
    "REVERSE", "REPLICATE", "REPEAT", "SPACE", "LPAD", "RPAD", "CHARINDEX", "PATINDEX", "INSTR", "LOCATE",
    "POSITION", "STRPOS", "ASCII", "UNICODE", "CHR", "QUOTENAME", "PRINTF", "FIELD", "ELT",
    "REGEXP_REPLACE", "REGEXP_MATCH", "REGEXP_SUBSTR", "REGEXP_LIKE", "REGEXP_INSTR", "STRING_SPLIT",
    "SOUNDEX", "HEX", "QUOTE", "QUOTE_LITERAL", "STRCMP", "FIND_IN_SET", "STARTS_WITH",
    // dates
    "GETDATE", "SYSDATETIME", "NOW", "CURDATE", "CURRENT_DATE", "CURRENT_TIMESTAMP", "DATEADD",
    "DATEDIFF", "DATEPART", "DATENAME", "DATEFROMPARTS", "DATETIMEFROMPARTS", "EOMONTH", "DATE_ADD",
    "DATE_SUB", "ADDDATE", "SUBDATE", "DATE_FORMAT", "STR_TO_DATE", "DATE_TRUNC", "DATE_PART",
    "MAKE_DATE", "EXTRACT", "AGE", "YEAR", "MONTH", "DAY", "HOUR", "MINUTE", "SECOND", "WEEKDAY",
    "DAYOFWEEK", "DAYOFMONTH", "DAYOFYEAR", "DAYNAME", "MONTHNAME", "WEEK", "WEEKOFYEAR", "QUARTER",
    "LAST_DAY", "TIMESTAMPDIFF", "TIMESTAMPADD", "TO_DAYS", "FROM_DAYS", "STRFTIME", "JULIANDAY",
    "UNIXEPOCH", "TIMEDIFF", "DATEDIFF_BIG", "MAKEDATE", "MAKETIME", "MAKE_TIME", "TIME_FORMAT",
    "SEC_TO_TIME", "TIME_TO_SEC", "YEARWEEK", "JUSTIFY_DAYS",
];
const SYSTEM: &[&str] = &[
    "sys",
    "information_schema",
    "pg_catalog",
    "pg_toast",
    "mysql",
    "performance_schema",
];

/// Check a statement. `database`: the one we are connected to; names may only start with that one.
pub fn check(sql: &str, dialect: Dialect, database: Option<&str>) -> Result<Checked> {
    check_as(sql, dialect, database, dialect == Dialect::MySql)
}
/// As `check`; `questions`: write every date marker as `?` (MySQL, and all ODBC drivers).
pub(crate) fn check_as(
    sql: &str,
    dialect: Dialect,
    database: Option<&str>,
    questions: bool,
) -> Result<Checked> {
    let no = |why: String| Err(Error::Refused(why));
    if sql.len() > LONGEST {
        return no("the statement is too long".into());
    }
    let mut toks = cut(sql, dialect).map_err(Error::Refused)?;
    if toks.last().is_some_and(|t| t.is(";")) {
        toks.pop();
    }
    let t = &toks[..];
    if !t.first().is_some_and(|x| x.any(&["SELECT", "WITH"])) {
        return no("it must begin with SELECT or WITH".into());
    }

    // brackets: partner of each, and depth
    let mut partner = vec![usize::MAX; t.len()];
    let mut open = Vec::new();
    for (i, x) in t.iter().enumerate() {
        if x.is("(") {
            open.push(i);
            if open.len() > DEEPEST {
                return no("too many brackets inside each other".into());
            }
        } else if x.is(")") {
            let Some(o) = open.pop() else {
                return no("a closing bracket too many".into());
            };
            partner[o] = i;
            partner[i] = o;
        }
    }
    if !open.is_empty() {
        return no("a bracket is not closed".into());
    }

    // where a query may start, and names that carry a column list
    let mut starts = vec![false; t.len()];
    let mut listed = vec![false; t.len()];
    let mut parts = vec![];
    for i in 0..t.len() {
        if i > 0 && !t[i - 1].is("(") {
            continue;
        }
        if t[i].is("SELECT") {
            starts[i] = true;
        } else if t[i].is("WITH") {
            with_list(t, i, &partner, &mut starts, &mut listed, &mut parts)
                .map_err(Error::Refused)?;
        }
    }

    for i in 0..t.len() {
        let x = t[i];
        let prev = i.checked_sub(1).map(|p| t[p]);
        let next = t.get(i + 1).copied();
        let calls = next.is_some_and(|n| n.is("("));
        if x.is(";") {
            return no("only one statement at a time".into());
        }
        if x.is("SELECT") && !starts[i] {
            let set = |j: usize| t[j].any(&["UNION", "INTERSECT", "EXCEPT"]);
            let after_set =
                i >= 1 && set(i - 1) || i >= 2 && t[i - 1].any(&["ALL", "DISTINCT"]) && set(i - 2);
            if !after_set {
                return no("a second statement".into());
            }
        }
        if x.is("WITH") && !calls && i > 0 && !t[i - 1].is("(") {
            // `GROUP BY x WITH ROLLUP`, `timestamp with time zone`; otherwise a new statement
            if !next.is_some_and(|n| n.any(&["ROLLUP", "CUBE", "TIME", "TIES"])) {
                return no("a second statement".into());
            }
        }
        if x.k == K::Word {
            let up = x.s.to_ascii_uppercase();
            let mysql_call = dialect == Dialect::MySql && calls && (up == "IF" || up == "TRUNCATE");
            // the name of a part of the WITH, where it is given, read from, or in front of a column
            let part = NAMES.contains(&up.as_str())
                && parts.iter().any(|p: &usize| t[*p].is(&up))
                && (parts.contains(&i)
                    || prev.is_some_and(|p| p.any(&["FROM", "JOIN"]))
                    || next.is_some_and(|n| n.is(".")) && !prev.is_some_and(|p| p.is(".")));
            if NEVER.contains(&up.as_str()) && !mysql_call && !part {
                return no(format!("the word {up} (put it in quotes if it is a name)"));
            }
            if [
                "XP_", "SP_", "PG_", "LO_", "DBLINK", "FN_", "SQLITE_", "PRAGMA_",
            ]
            .iter()
            .any(|p| up.starts_with(p))
            {
                return no(format!("the system name {up}"));
            }
            if up == "NEXT" && next.is_some_and(|n| n.is("VALUE")) {
                return no("NEXT VALUE uses up a number".into());
            }
            if (up == "ENABLE" || up == "DISABLE") && !next.is_some_and(|n| n.any(&[",", ")", "."]))
            {
                return no(format!("the word {up}"));
            }
            if up == "FOR" {
                // FOR XML / JSON, SUBSTRING(x FROM 1 FOR 3), PIVOT (... FOR col IN ...)
                let inside = depth_of(t, i) > 0;
                let fine = next.is_some_and(|n| {
                    n.any(&["XML", "JSON"])
                        || inside && !n.any(&["NO", "KEY", "BROWSE", "SYSTEM_TIME"])
                });
                if !fine {
                    return no("FOR may only be FOR XML or FOR JSON here".into());
                }
            }
            if up == "FETCH" {
                let ok = next.is_some_and(|n| n.any(&["NEXT", "FIRST"]))
                    && t.get(i + 2)
                        .is_some_and(|n| n.k == K::Num || n.any(&["ROW", "ROWS"]))
                    && prev.is_some_and(|p| !p.is("SELECT"));
                if !ok {
                    return no("the word FETCH".into());
                }
            }
        }
        // names with several parts
        if x.name() && !prev.is_some_and(|p| p.is(".")) && next.is_some_and(|n| n.is(".")) {
            let mut parts = vec![x];
            let mut j = i + 1;
            while t.get(j).is_some_and(|n| n.is(".")) {
                match t.get(j + 1) {
                    Some(n) if n.name() => parts.push(*n),
                    Some(n) if n.is("*") => {}
                    _ => return no("a name with a gap in it (a..b)".into()),
                }
                j += 2;
            }
            if SYSTEM
                .iter()
                .any(|s| s.eq_ignore_ascii_case(parts[0].bare()))
            {
                return no(format!("the system tables ({})", parts[0].bare()));
            }
            let ours = database.is_some_and(|d| d.eq_ignore_ascii_case(parts[0].bare()));
            if parts.len() > 3 || parts.len() == 3 && !ours {
                return no("a name in another database or server (more than two parts)".into());
            }
            if ours
                && parts.len() == 3
                && SYSTEM
                    .iter()
                    .any(|s| s.eq_ignore_ascii_case(parts[1].bare()))
            {
                return no("the system tables".into());
            }
        }
        // calls
        if calls && x.name() {
            let up = x.s.to_ascii_uppercase();
            let dotted = prev.is_some_and(|p| p.is("."));
            let known = x.k == K::Word
                && !dotted
                && (BEFORE_PAREN.contains(&up.as_str())
                    || HARMLESS.contains(&up.as_str())
                    || dialect == Dialect::MySql && (up == "IF" || up == "TRUNCATE")
                    || up == "XML");
            // `(SELECT ... FOR XML PATH(''), TYPE).value('.', 'nvarchar(max)')`
            let xml_value = dialect == Dialect::SqlServer
                && dotted
                && x.k == K::Word
                && x.s == "value"
                && i >= 2
                && t[i - 2].is(")");
            // `(SELECT ...) v(a, b)`, `(VALUES ...) AS v(a, b)`: only a list of plain names may follow
            let names = &t[i + 2..partner[i + 1]];
            let table =
                |j: usize| t[j].is(")") && t[partner[j] + 1].any(&["SELECT", "WITH", "VALUES"]);
            let alias = i >= 1
                && (table(i - 1) || i >= 2 && t[i - 1].is("AS") && table(i - 2))
                && !names.is_empty()
                && names.iter().all(|n| n.name() || n.is(","));
            if !(known || xml_value || alias || listed[i]) {
                return no(format!("the function {}", x.s));
            }
        }
        if x.is("(") && i > 0 && t[i - 1].k == K::Str {
            return no("a bracket after a text".into());
        }
    }

    // markers in the form the database wants
    let mut out = String::with_capacity(sql.len() + 32);
    let mut markers = Vec::new();
    let mut from = 0;
    for x in t {
        if let K::Mark(m) = x.k {
            out.push_str(&sql[from..x.at]);
            let n = if m == Marker::From { 1 } else { 2 };
            match dialect {
                _ if questions => out.push('?'),
                Dialect::Sqlite => out.push_str(&format!("?{n}")),
                Dialect::SqlServer => out.push_str(&format!("@P{n}")),
                Dialect::Postgres => out.push_str(&format!("CAST(${n} AS date)")),
                Dialect::MySql => out.push('?'),
            }
            markers.push(m);
            from = x.at + x.s.len();
        }
    }
    let end = t.last().map_or(0, |x| x.at + x.s.len());
    out.push_str(&sql[from..end]);
    Ok(Checked { sql: out, markers })
}

fn depth_of(t: &[Tok], i: usize) -> i32 {
    t[..i]
        .iter()
        .map(|x| x.is("(") as i32 - x.is(")") as i32)
        .sum()
}
/// `a, b` or `18, 3` or `max`: nothing that could work something out.
fn plain_list(t: &[Tok]) -> bool {
    !t.is_empty() && t.iter().all(|x| x.name() || x.k == K::Num || x.is(","))
}

/// `WITH a (x, y) AS (SELECT ...), b AS (...) SELECT`: marks where the bodies and the main SELECT start.
fn with_list(
    t: &[Tok],
    at: usize,
    partner: &[usize],
    starts: &mut [bool],
    listed: &mut [bool],
    parts: &mut Vec<usize>,
) -> std::result::Result<(), String> {
    let mut i = at + 1;
    if t.get(i).is_some_and(|x| x.is("RECURSIVE")) {
        i += 1;
    }
    let bad = || "a WITH that does not lead to a SELECT".to_string();
    loop {
        if !t.get(i).is_some_and(|x| x.name()) {
            return Err(bad());
        }
        parts.push(i);
        if t.get(i + 1).is_some_and(|x| x.is("(")) {
            if !plain_list(&t[i + 2..partner[i + 1]]) {
                return Err(bad());
            }
            listed[i] = true;
            i = partner[i + 1];
        }
        i += 1;
        if !t.get(i).is_some_and(|x| x.is("AS")) {
            return Err(bad());
        }
        i += 1;
        if t.get(i).is_some_and(|x| x.is("NOT")) {
            i += 1;
        }
        if t.get(i).is_some_and(|x| x.is("MATERIALIZED")) {
            i += 1;
        }
        if !t.get(i).is_some_and(|x| x.is("(")) || !t[i + 1].any(&["SELECT", "WITH", "VALUES", "("])
        {
            return Err(bad());
        }
        i = partner[i] + 1;
        match t.get(i) {
            Some(x) if x.is(",") => i += 1,
            Some(x) if x.is("SELECT") => {
                starts[i] = true;
                return Ok(());
            }
            _ => return Err(bad()),
        }
    }
}

fn push<'a>(
    sql: &'a str,
    out: &mut Vec<Tok<'a>>,
    k: K,
    a: usize,
    z: usize,
) -> std::result::Result<(), String> {
    let s = sql.get(a..z).ok_or("unreadable text")?;
    out.push(Tok { k, s, at: a });
    Ok(())
}
fn cut(sql: &str, dialect: Dialect) -> std::result::Result<Vec<Tok<'_>>, String> {
    let b = sql.as_bytes();
    let mut out: Vec<Tok> = Vec::new();
    let mut i = 0;
    let mut question = 0;
    while i < b.len() {
        let c = b[i];
        let after = b.get(i + 1).copied().unwrap_or(0);
        match c {
            b' ' | b'\t' | b'\n' | b'\r' => i += 1,
            b'-' if after == b'-' => return Err("a comment (--)".into()),
            b'/' if after == b'*' => return Err("a comment (/*)".into()),
            b'*' if after == b'/' => return Err("a comment (*/)".into()),
            b'\'' => {
                let end = quoted(b, i, b'\'', dialect == Dialect::MySql)?;
                push(sql, &mut out, K::Str, i, end)?;
                i = end;
            }
            b'"' if dialect == Dialect::MySql => {
                return Err("double quotes (use ` for names and ' for text)".into())
            }
            b'"' => {
                let end = quoted(b, i, b'"', false)?;
                push(sql, &mut out, K::Quoted, i, end)?;
                i = end;
            }
            b'`' if matches!(dialect, Dialect::MySql | Dialect::Sqlite) => {
                let end = quoted(b, i, b'`', false)?;
                push(sql, &mut out, K::Quoted, i, end)?;
                i = end;
            }
            b'[' if matches!(dialect, Dialect::SqlServer | Dialect::Sqlite) => {
                let end = if dialect == Dialect::SqlServer {
                    quoted(b, i, b']', false)?
                } else {
                    // SQLite knows no doubled ]
                    let n = b[i..].iter().position(|x| *x == b']');
                    i + 1 + n.ok_or("a name in [ ] that does not end")?
                };
                push(sql, &mut out, K::Quoted, i, end)?;
                i = end;
            }
            b'0'..=b'9' => {
                let a = i;
                if c == b'0' && (after == b'x' || after == b'X') {
                    i += 2;
                    while i < b.len() && b[i].is_ascii_hexdigit() {
                        i += 1;
                    }
                } else {
                    let digits = |i: &mut usize| {
                        while *i < b.len() && b[*i].is_ascii_digit() {
                            *i += 1;
                        }
                    };
                    digits(&mut i);
                    if b.get(i) == Some(&b'.') {
                        i += 1;
                        digits(&mut i);
                    }
                    if matches!(b.get(i), Some(b'e' | b'E')) {
                        let mut j = i + 1;
                        if matches!(b.get(j), Some(b'+' | b'-')) {
                            j += 1;
                        }
                        if b.get(j).is_some_and(u8::is_ascii_digit) {
                            i = j;
                            digits(&mut i);
                        }
                    }
                }
                if b.get(i).is_some_and(|x| {
                    x.is_ascii_alphanumeric() || *x == b'_' || *x == b'.' || *x >= 128
                }) {
                    return Err("a number that runs into a word".into());
                }
                push(sql, &mut out, K::Num, a, i)?;
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                let a = i;
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                    i += 1;
                }
                match b.get(i) {
                    Some(b'\'') => {
                        // N'text' is text; E'..', U&'..', _utf8'..' change what is inside
                        if !(sql[a..i].eq_ignore_ascii_case("n")
                            && matches!(dialect, Dialect::SqlServer | Dialect::MySql))
                            && !HARMLESS.contains(&sql[a..i].to_ascii_uppercase().as_str())
                            && !BEFORE_PAREN.contains(&sql[a..i].to_ascii_uppercase().as_str())
                        {
                            return Err(format!("text with a prefix ({}'...')", &sql[a..i]));
                        }
                    }
                    Some(b'"' | b'`' | b'$' | b'#' | b'@') => {
                        return Err(format!(
                            "the name after {} (put names in quotes)",
                            &sql[a..i]
                        ))
                    }
                    Some(x) if *x >= 128 => {
                        return Err("a letter outside a-z that is not in quotes".into())
                    }
                    _ => {}
                }
                push(sql, &mut out, K::Word, a, i)?;
            }
            b':' if after == b':' => {
                if dialect != Dialect::Postgres {
                    return Err("::".into());
                }
                push(sql, &mut out, K::Punct, i, i + 2)?;
                i += 2;
            }
            b':' | b'@' | b'$' | b'?' => {
                let a = i;
                i += 1;
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                    i += 1;
                }
                let m = match (&sql[a..i]).to_ascii_lowercase().as_str() {
                    ":from" | "@from" | "$1" | "?1" | "@p1" => Marker::From,
                    ":to" | "@to" | "$2" | "?2" | "@p2" => Marker::To,
                    "?" => {
                        question += 1;
                        match question {
                            1 => Marker::From,
                            2 => Marker::To,
                            _ => return Err("more than two ? (use :from and :to)".into()),
                        }
                    }
                    x => return Err(format!("the variable {x} (only :from and :to are known)")),
                };
                if b.get(i)
                    .is_some_and(|x| *x >= 128 || b"@$#:'\"`".contains(x))
                {
                    return Err("something stuck to a date marker".into());
                }
                push(sql, &mut out, K::Mark(m), a, i)?;
            }
            // U&'...' changes what is inside
            b'&' if matches!(after, b'\'' | b'"') && out.last().is_some_and(|t| t.is("U")) => {
                return Err("text with a prefix (U&'...')".into())
            }
            b'(' | b')' | b',' | b'.' | b';' | b'+' | b'-' | b'*' | b'/' | b'%' | b'=' | b'<'
            | b'>' | b'!' | b'|' | b'&' | b'^' | b'~' => {
                push(sql, &mut out, K::Punct, i, i + 1)?;
                i += 1;
            }
            _ => {
                let ch = sql[i..].chars().next().unwrap_or('?');
                return Err(if ch.is_control() {
                    "an invisible character".into()
                } else {
                    format!("the character {ch}")
                });
            }
        }
    }
    Ok(out)
}
/// End of a quoted piece that starts at `a`; the quote inside is written twice.
fn quoted(b: &[u8], a: usize, q: u8, slashes: bool) -> std::result::Result<usize, String> {
    let mut i = a + 1;
    while i < b.len() {
        if b[i] == 0 {
            return Err("an invisible character".into());
        }
        if b[i] == q {
            if slashes {
                // whether \' ends the text depends on a server setting
                let run = b[a + 1..i]
                    .iter()
                    .rev()
                    .take_while(|x| **x == b'\\')
                    .count();
                if run % 2 == 1 {
                    return Err("a \\ before a quote".into());
                }
            }
            if b.get(i + 1) == Some(&q) {
                i += 2;
                continue;
            }
            return Ok(i + 1);
        }
        i += 1;
    }
    Err("a quote that does not end".into())
}
