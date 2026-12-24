//! What the two SQL Server clients (native and ODBC) share: the questions about the catalog.
use crate::convert::kind_of;
use crate::{Access, Catalog, ColumnInfo, Result, Rows, TableInfo};
use model::{Link, Value};
use std::collections::HashMap;

/// Reading never waits for others, others never wait for us, and nothing we do can stay.
pub(crate) fn settings(lock_seconds: u32) -> String {
    format!(
        "SET NOCOUNT ON; SET TRANSACTION ISOLATION LEVEL READ UNCOMMITTED; SET LOCK_TIMEOUT {}; \
         SET XACT_ABORT ON; SET DEADLOCK_PRIORITY LOW; SET IMPLICIT_TRANSACTIONS OFF; \
         SET QUOTED_IDENTIFIER ON; SET ANSI_NULLS ON; SET ANSI_WARNINGS ON; SET ANSI_PADDING ON; \
         SET CONCAT_NULL_YIELDS_NULL ON; SET ARITHABORT ON; SET DATEFORMAT ymd; SET DATEFIRST 7; \
         SET TEXTSIZE 1048576;",
        lock_seconds as u64 * 1000
    )
}
pub(crate) const BEGIN: &str = "BEGIN TRANSACTION";
pub(crate) const END: &str = "IF @@TRANCOUNT > 0 ROLLBACK TRANSACTION";

pub(crate) const VERSION: &str =
    "SELECT CAST(SERVERPROPERTY('ProductVersion') AS nvarchar(40)) AS v, DB_NAME() AS d";
/// Whether this login could change data.
pub(crate) const RIGHTS: &str = "SELECT CASE WHEN IS_SRVROLEMEMBER('sysadmin') = 1 OR \
    HAS_PERMS_BY_NAME(DB_NAME(), 'DATABASE', 'INSERT') = 1 OR HAS_PERMS_BY_NAME(DB_NAME(), 'DATABASE', 'UPDATE') = 1 OR \
    HAS_PERMS_BY_NAME(DB_NAME(), 'DATABASE', 'DELETE') = 1 OR HAS_PERMS_BY_NAME(DB_NAME(), 'DATABASE', 'ALTER') = 1 \
    THEN 1 ELSE 0 END AS w";
const TABLES: &str = "SELECT o.object_id AS id, s.name AS sch, o.name AS tab, \
    CASE WHEN o.type = 'V' THEN 1 ELSE 0 END AS vw, p.n AS n, p.b AS b \
    FROM sys.objects o JOIN sys.schemas s ON s.schema_id = o.schema_id \
    LEFT JOIN (SELECT object_id, SUM(CASE WHEN index_id IN (0, 1) THEN row_count ELSE 0 END) AS n, \
      SUM(CASE WHEN index_id IN (0, 1) THEN used_page_count ELSE 0 END) * 8192 AS b \
      FROM sys.dm_db_partition_stats GROUP BY object_id) p ON p.object_id = o.object_id \
    WHERE o.type IN ('U', 'V') AND o.is_ms_shipped = 0 ORDER BY s.name, o.name";
/// The same for a login that may not see the statistics view.
const TABLES_PLAIN: &str = "SELECT o.object_id AS id, s.name AS sch, o.name AS tab, \
    CASE WHEN o.type = 'V' THEN 1 ELSE 0 END AS vw, p.n AS n, CAST(NULL AS bigint) AS b \
    FROM sys.objects o JOIN sys.schemas s ON s.schema_id = o.schema_id \
    LEFT JOIN (SELECT object_id, SUM(rows) AS n FROM sys.partitions WHERE index_id IN (0, 1) GROUP BY object_id) p \
      ON p.object_id = o.object_id \
    WHERE o.type IN ('U', 'V') AND o.is_ms_shipped = 0 ORDER BY s.name, o.name";
const COLUMNS: &str = "SELECT c.object_id AS id, c.name AS col, COALESCE(b.name, t.name) AS typ, \
    CAST(c.max_length AS int) AS len, CAST(c.precision AS int) AS prec, CAST(c.scale AS int) AS scl, \
    CASE WHEN k.column_id IS NULL THEN 0 ELSE 1 END AS pk \
    FROM sys.columns c JOIN sys.objects o ON o.object_id = c.object_id AND o.type IN ('U', 'V') AND o.is_ms_shipped = 0 \
    LEFT JOIN sys.types t ON t.user_type_id = c.user_type_id \
    LEFT JOIN sys.types b ON b.user_type_id = c.system_type_id \
    LEFT JOIN (SELECT ic.object_id, ic.column_id FROM sys.index_columns ic JOIN sys.indexes i \
      ON i.object_id = ic.object_id AND i.index_id = ic.index_id AND i.is_primary_key = 1) k \
      ON k.object_id = c.object_id AND k.column_id = c.column_id \
    ORDER BY c.object_id, c.column_id";
const INDEXES: &str = "SELECT ic.object_id AS id, CAST(ic.index_id AS int) AS ix, c.name AS col \
    FROM sys.index_columns ic JOIN sys.objects o ON o.object_id = ic.object_id AND o.type = 'U' AND o.is_ms_shipped = 0 \
    JOIN sys.columns c ON c.object_id = ic.object_id AND c.column_id = ic.column_id \
    WHERE ic.key_ordinal > 0 ORDER BY ic.object_id, ic.index_id, ic.key_ordinal";
const LINKS: &str = "SELECT f.constraint_object_id AS fk, f.parent_object_id AS a, ca.name AS ac, \
    f.referenced_object_id AS b, cb.name AS bc FROM sys.foreign_key_columns f \
    JOIN sys.columns ca ON ca.object_id = f.parent_object_id AND ca.column_id = f.parent_column_id \
    JOIN sys.columns cb ON cb.object_id = f.referenced_object_id AND cb.column_id = f.referenced_column_id \
    ORDER BY f.constraint_object_id, f.constraint_column_id";

fn int(v: &Value) -> i64 {
    v.as_f64().unwrap_or(0.0) as i64
}
fn text(v: &Value) -> String {
    match v {
        Value::Text(t) => t.to_string(),
        _ => String::new(),
    }
}
fn declared(typ: &str, len: i64, prec: i64, scale: i64) -> String {
    let size = |n: i64| {
        if n < 0 {
            "max".to_string()
        } else {
            n.to_string()
        }
    };
    match typ {
        "decimal" | "numeric" => format!("{typ}({prec},{scale})"),
        "char" | "varchar" | "binary" | "varbinary" => format!("{typ}({})", size(len)),
        "nchar" | "nvarchar" => format!("{typ}({})", size(if len < 0 { len } else { len / 2 })),
        "datetime2" | "datetimeoffset" | "time" => format!("{typ}({scale})"),
        // a row counter, not a time
        "timestamp" => "rowversion".into(),
        _ => typ.into(),
    }
}

/// `ask` runs one of the constant questions above.
pub(crate) fn catalog(mut ask: impl FnMut(&'static str) -> Result<Rows>) -> Result<Catalog> {
    let mut out = Catalog::default();
    let mut at: HashMap<i64, usize> = HashMap::new();
    let t = match ask(TABLES) {
        Ok(t) => t,
        Err(_) => ask(TABLES_PLAIN)?,
    }
    .table;
    for i in 0..t.rows {
        let c = |k: usize| &t.columns[k].cells[i];
        at.insert(int(c(0)), out.tables.len());
        let view = int(c(3)) == 1;
        let (schema, table) = (text(c(1)), text(c(2)));
        out.tables.push(TableInfo {
            name: format!("{schema}.{table}"),
            schema: Some(schema),
            table,
            view,
            rows: (!view && !c(4).is_blank()).then(|| int(c(4)) as u64),
            bytes: (!view && !c(5).is_blank()).then(|| int(c(5)) as u64),
            ..TableInfo::default()
        });
    }
    let t = ask(COLUMNS)?.table;
    for i in 0..t.rows {
        let c = |k: usize| &t.columns[k].cells[i];
        let Some(x) = at.get(&int(c(0))) else {
            continue;
        };
        let d = declared(&text(c(2)), int(c(3)), int(c(4)), int(c(5)));
        out.tables[*x].columns.push(ColumnInfo {
            name: text(c(1)),
            kind: kind_of(&d).unwrap_or_default(),
            declared: d,
            primary_key: int(c(6)) == 1,
        });
    }
    let t = ask(INDEXES)?.table;
    let mut last = (0, 0);
    for i in 0..t.rows {
        let c = |k: usize| &t.columns[k].cells[i];
        let Some(x) = at.get(&int(c(0))) else {
            continue;
        };
        let list = &mut out.tables[*x].indexes;
        if last != (int(c(0)), int(c(1))) {
            last = (int(c(0)), int(c(1)));
            list.push(vec![]);
        }
        if let Some(l) = list.last_mut() {
            l.push(text(c(2)));
        }
    }
    let t = ask(LINKS)?.table;
    let mut last = 0;
    for i in 0..t.rows {
        let c = |k: usize| &t.columns[k].cells[i];
        let (Some(a), Some(b)) = (at.get(&int(c(1))), at.get(&int(c(3)))) else {
            continue;
        };
        if last != int(c(0)) || out.links.is_empty() {
            last = int(c(0));
            out.links.push(Link {
                from_table: out.tables[*a].name.clone(),
                from_columns: vec![],
                to_table: out.tables[*b].name.clone(),
                to_columns: vec![],
            });
        }
        let l = out.links.last_mut().unwrap();
        l.from_columns.push(text(c(2)));
        l.to_columns.push(text(c(4)));
    }
    Ok(out)
}
pub(crate) fn rights(r: Rows) -> Access {
    match r.table.columns.first().and_then(|c| c.cells.first()) {
        Some(v) if int(v) == 1 => Access::CanWrite,
        Some(_) => Access::ReadOnly,
        None => Access::Unknown,
    }
}
/// `11.0.2100` -> `SQL Server 2012`.
pub(crate) fn product(version: &str) -> String {
    let n: u32 = version
        .split('.')
        .next()
        .and_then(|x| x.parse().ok())
        .unwrap_or(0);
    match n {
        9 => "SQL Server 2005",
        10 => "SQL Server 2008",
        11 => "SQL Server 2012",
        12 => "SQL Server 2014",
        13 => "SQL Server 2016",
        14 => "SQL Server 2017",
        15 => "SQL Server 2019",
        16 => "SQL Server 2022",
        17 => "SQL Server 2025",
        _ => "SQL Server",
    }
    .into()
}
