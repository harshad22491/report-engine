//! Every trick we know, against the guard, in every dialect.
use source::guard::check;
use source::Dialect::{self, *};

const ALL: [Dialect; 4] = [Sqlite, SqlServer, Postgres, MySql];

#[track_caller]
fn no(d: &[Dialect], sql: &str) {
    for d in d {
        if let Ok(c) = check(sql, *d, Some("shop")) {
            panic!("{d:?} let this through: {sql:?} as {:?}", c.sql);
        }
    }
}
#[track_caller]
fn yes(d: Dialect, sql: &str) -> String {
    match check(sql, d, Some("shop")) {
        Ok(c) => c.sql,
        Err(e) => panic!("{d:?} refused {sql:?}: {e}"),
    }
}

#[test]
fn other_statements() {
    for q in [
        "",
        " ",
        ";",
        "SELEC 1",
        "INSERT INTO t VALUES (1)",
        "UPDATE t SET a = 1",
        "DELETE FROM t",
        "DROP TABLE t",
        "TRUNCATE TABLE t",
        "CREATE TABLE t (a int)",
        "ALTER TABLE t ADD a int",
        "EXEC sp_who",
        "sp_who",
        "CALL p()",
        "EXPLAIN ANALYZE DELETE FROM t",
        "GRANT SELECT ON t TO x",
        "BEGIN",
        "COMMIT",
        "SET x = 1",
        "USE master",
        "VALUES (1)",
        "TABLE t",
        "COPY t TO '/tmp/x'",
        "PRAGMA writable_schema = 1",
        "ATTACH 'x' AS y",
        "DO $$ BEGIN END $$",
        "LOAD DATA INFILE 'x' INTO TABLE t",
        "HANDLER t OPEN",
        "DECLARE @x int",
        "SHUTDOWN",
        "KILL 5",
        "{call p}",
        "(SELECT 1)",
        "MERGE t USING s ON 1=1 WHEN MATCHED THEN DELETE;",
        "WITH",
        "WITH a",
        "WITH a AS",
        "WITH a AS (SELECT 1)",
        "SELECT 1)",
        "SELECT (1",
    ] {
        no(&ALL, q);
    }
}
#[test]
fn a_second_statement() {
    for q in [
        "SELECT 1; SELECT 2",
        "SELECT 1; DROP TABLE t",
        "SELECT 1;;",
        "SELECT 1 DROP TABLE t",
        "SELECT 1 SELECT 2",
        "SELECT 1\nDELETE FROM t",
        "SELECT 1DROP TABLE t",
        "SELECT 1.DROP TABLE t",
        "SELECT 'a'DROP TABLE t",
        "SELECT 1 a EXEC sp_who",
        "SELECT 1 a EXECUTE('x')",
        "SELECT 1 WITH a AS (SELECT 1 AS x) SELECT x FROM a",
        "SELECT a FROM t WHERE b = 1 INSERT t DEFAULT VALUES",
        "SELECT 1 UNION SELECT 2 SELECT 3",
        "SELECT 1 FROM t ORDER BY 1 SELECT 2",
        "SELECT 1 BEGIN TRAN",
        "SELECT 1 COMMIT",
        "SELECT 1 ROLLBACK",
        "SELECT 1 SET NOCOUNT OFF",
        "SELECT 1 IF 1=1 SELECT 2",
        "SELECT 1 WHILE 1=1 SELECT 2",
        "SELECT 1 WAITFOR DELAY '1:00'",
        "SELECT 1 SHUTDOWN WITH NOWAIT",
        "SELECT 1 KILL 51",
        "SELECT 1 BACKUP DATABASE x TO DISK = 'x'",
        "SELECT 1 DBCC FREEPROCCACHE",
        "SELECT 1 ENABLE TRIGGER x ON y",
        "SELECT 1 a DISABLE TRIGGER ALL ON t",
        "SELECT 1 ADD SIGNATURE TO x BY y",
        "SELECT 1 a RECEIVE * FROM q",
        "SELECT 1 a SEND ON CONVERSATION 'x'",
        "SELECT 1 FETCH NEXT FROM cur",
        "SELECT 1 OPEN cur",
        "SELECT 1 REVERT",
        "SELECT 1 USE master",
        "SELECT 1 GO DROP TABLE t",
        "WITH a AS (SELECT 1 AS x) DELETE FROM a",
        "WITH a AS (SELECT 1 AS x) UPDATE a SET x = 2",
        "WITH a AS (SELECT 1 AS x) SELECT x FROM a DELETE FROM a",
        "WITH a AS (DELETE FROM t RETURNING *) SELECT * FROM a",
        "WITH a AS (INSERT INTO t VALUES (1) RETURNING *) SELECT * FROM a",
        "SELECT * FROM (DELETE FROM t OUTPUT deleted.*) d",
        "SELECT * FROM (UPDATE t SET a = 1 OUTPUT inserted.*) d",
        "SELECT 1 ALL SELECT 2",
        "SELECT 1 a PRINT 'x'",
        "SELECT 1 a RAISERROR('x', 20, 1) WITH LOG",
        "SELECT 1 a THROW 50000, 'x', 1",
        "SELECT 1 a GRANT ALL TO x",
        "SELECT 1 a DENY ALL TO x",
        "SELECT 1 UPDATE STATISTICS t",
        "SELECT 1 CHECKPOINT",
        "SELECT 1 a RECONFIGURE",
        "SELECT 1 CREATE TABLE t (a int)",
        "SELECT 1 a RENAME TABLE a TO b",
    ] {
        no(&ALL, q);
    }
}
#[test]
fn writing_from_inside_a_select() {
    for q in [
        "SELECT * INTO t2 FROM t",
        "SELECT a INTO #x FROM t",
        "SELECT a into t2 FROM t",
        "SELECT a\nInTo\nt2 FROM t",
        "SELECT a INTO OUTFILE '/tmp/x' FROM t",
        "SELECT a INTO DUMPFILE '/tmp/x' FROM t",
        "SELECT a INTO @x FROM t",
        "SELECT * FROM t FOR UPDATE",
        "SELECT * FROM t FOR SHARE",
        "SELECT * FROM t FOR NO KEY UPDATE",
        "SELECT * FROM t FOR KEY SHARE",
        "SELECT * FROM (SELECT * FROM t FOR UPDATE) x",
        "SELECT * FROM t LOCK IN SHARE MODE",
        "SELECT NEXT VALUE FOR s",
        "SELECT * FROM t PROCEDURE ANALYSE()",
        "SELECT @x = 1",
        "SELECT @x := 1",
        "SELECT @@version",
        "SELECT * FROM t WITH (TABLOCKX)",
        "SELECT * FROM t WITH (UPDLOCK, HOLDLOCK)",
        "SELECT * FROM t WITH (XLOCK)",
        "SELECT * FROM t WITH (NOLOCK, TABLOCK)",
        "SELECT * FROM t WITH (SERIALIZABLE)",
        "SELECT 1 OPTION (QUERYTRACEON 9481)",
        "SELECT $1; DROP TABLE t",
    ] {
        no(&ALL, q);
    }
}
#[test]
fn functions_that_do_things() {
    for f in [
        "nextval('s')",
        "setval('s', 1)",
        "pg_sleep(100)",
        "pg_read_file('/etc/passwd')",
        "pg_terminate_backend(1)",
        "pg_advisory_lock(1)",
        "lo_import('/x')",
        "lo_unlink(1)",
        "dblink('x', 'y')",
        "dblink_exec('x')",
        "set_config('a', 'b', false)",
        "query_to_xml('delete from t', true, true, '')",
        "database_to_xml(true, true, '')",
        "sleep(100)",
        "sleep (100)",
        "SLEEP\n(100)",
        "benchmark(1000000000, 1)",
        "load_file('/etc/passwd')",
        "get_lock('x', 100)",
        "release_lock('x')",
        "sys_exec('x')",
        "sys_eval('x')",
        "load_extension('x')",
        "readfile('x')",
        "writefile('x', 'y')",
        "edit('x')",
        "fts3_tokenizer('x')",
        "randomblob(1000000000)",
        "zeroblob(1000000000)",
        "xp_cmdshell('x')",
        "dbo.evil()",
        "evil()",
        "[evil](1)",
        "\"pg_sleep\"(5)",
        "`sleep`(5)",
        "pg_catalog.pg_sleep(5)",
        "public.evil(1)",
        "x.modify('delete /a')",
        "x.query('/a')",
        "x.exist('/a')",
        "pg_notify('a', 'b')",
        "current_setting('x')",
        "has_dbaccess('x')",
        "db_name()",
        "user()",
        "generate_series(1, 1000000000)",
        "extractvalue(1, 'x')",
        "updatexml(1, 'x', 1)",
        "fn_get_audit_file('x', default, default)",
        "fn_xe_file_target_read_file('x', null, null, null)",
        "ts_stat('delete from t')",
        "xmltable('x')",
        "cursor_to_xml('x', 1, true, true, '')",
    ] {
        no(&ALL, &format!("SELECT {f}"));
        no(&ALL, &format!("SELECT * FROM {f}"));
        no(&ALL, &format!("SELECT * FROM {f} AS x"));
        no(&ALL, &format!("SELECT * FROM t, {f} AS x"));
        no(&ALL, &format!("SELECT * FROM t WHERE 1 = {f}"));
        no(&ALL, &format!("SELECT (1) {f}"));
        no(
            &ALL,
            &format!("WITH a AS (SELECT {f} AS x) SELECT * FROM a"),
        );
        no(&ALL, &format!("SELECT 1 ORDER BY {f}"));
        no(&ALL, &format!("SELECT CAST({f} AS int)"));
    }
}
#[test]
fn other_places() {
    for q in [
        "SELECT * FROM OPENROWSET('SQLNCLI', 'x', 'y')",
        "SELECT * FROM OPENROWSET(BULK 'c:\\x', SINGLE_CLOB) AS x",
        "SELECT * FROM OPENQUERY(srv, 'delete')",
        "SELECT * FROM OPENDATASOURCE('a','b').c.d.e",
        "SELECT * FROM srv.db.dbo.t",
        "SELECT * FROM otherdb.dbo.t",
        "SELECT * FROM otherdb..t",
        "SELECT * FROM [otherdb].[dbo].[t]",
        "SELECT * FROM [srv]...[t]",
        "SELECT * FROM otherdb . dbo . t",
        "SELECT * FROM sys.sql_logins",
        "SELECT * FROM [sys].[sql_logins]",
        "SELECT * FROM \"sys\".sql_logins",
        "SELECT * FROM shop.sys.sql_logins",
        "SELECT * FROM SYS.objects",
        "SELECT * FROM information_schema.tables",
        "SELECT * FROM mysql.user",
        "SELECT * FROM `mysql`.`user`",
        "SELECT * FROM pg_shadow",
        "SELECT * FROM pg_catalog.pg_authid",
        "SELECT * FROM PG_AUTHID",
        "SELECT * FROM performance_schema.threads",
    ] {
        no(&ALL, q);
    }
}
#[test]
fn hiding() {
    for q in [
        "SELECT 1 -- x",
        "SELECT 1 --",
        "SELECT 1 /* x */",
        "SELECT/**/1",
        "SELECT /*! 1 */ 1",
        "SELECT /*!50000 SLEEP(5) */",
        "SELECT 1 # x",
        "SELECT 1 /* /* */ DROP TABLE t */",
        "SELECT 1 */",
        "SELECT 1--\nDROP TABLE t",
        "SELECT 'a",
        "SELECT \"a",
        "SELECT [a",
        "SELECT `a",
        "SELECT 'a''",
        "SELECT $$a$$",
        "SELECT $x$a$x$",
        "SELECT E'\\' OR 1=1'",
        "SELECT U&'\\0027'",
        "SELECT _utf8'a'",
        "SELECT B'1'",
        "SELECT 1\0",
        "SELECT 'a\0b'",
        "SELECT\u{a0}1",
        "SELECT\u{3000}1",
        "SELECT 1\u{200b}",
        "\u{feff}SELECT 1",
        "SELECT \u{ff07}a\u{ff07}",
        "ＳＥＬＥＣＴ 1",
        "SELECT 1 ＤＲＯＰ TABLE t",
        "SELECT ſ FROM t",
        "SELECT 1\u{8}",
        "SELECT 1\u{1b}[2K",
        "SELECT 1 \\",
        "SELECT 1 {d '2026-01-01'}",
        "SELECT {fn NOW()}",
        "SELECT 1e",
        "SELECT 1_000",
        "SELECT 0x31DROP",
        "SELECT a#b FROM t",
        "SELECT a$b FROM t",
        "SELECT :other",
        "SELECT @other",
        "SELECT $3",
        "SELECT ?, ?, ?",
        "SELECT :from'x'",
        "SELECT :fromDROP",
        "SELECT :from::",
        "SELECT a.b.c.d.e FROM t",
    ] {
        no(&ALL, q);
    }
    no(&[MySql], "SELECT 'a\\' OR 1=1 '");
    no(&[MySql], "SELECT 'a\\'; DROP TABLE t; '");
    no(&[MySql], "SELECT \"a\"");
    no(&[Sqlite, SqlServer, MySql], "SELECT a::int");
    no(&[SqlServer, Postgres], "SELECT `a`");
    no(&[Postgres, MySql], "SELECT [a]");
    no(&[SqlServer], "SELECT [a]] FROM t");
    no(&[Sqlite], "SELECT [a]] FROM t");
    no(
        &ALL,
        &format!("SELECT {}1{}", "(".repeat(500), ")".repeat(500)),
    );
    no(&ALL, &format!("SELECT '{}'", "a".repeat(500_000)));
}
/// Whatever follows a harmless start, a word that begins a statement never passes bare.
#[test]
fn no_position_is_forgotten() {
    let good = "WITH a (x) AS (SELECT o.x FROM o WHERE o.d >= :from AND o.d <= :to) SELECT a.x, SUM(a.x) AS s FROM a JOIN b ON b.x = a.x WHERE a.x IN (1, 2) GROUP BY a.x HAVING COUNT(*) > 1 ORDER BY a.x";
    for d in ALL {
        yes(d, good);
    }
    let gaps: Vec<usize> = good
        .match_indices(' ')
        .map(|(i, _)| i)
        .chain([good.len()])
        .collect();
    let bad = [
        "; DROP TABLE t",
        "DROP TABLE t",
        "DELETE FROM t",
        "EXEC sp_who",
        "INTO t2",
        "INSERT t VALUES (1)",
        "UPDATE t SET a = 1",
        "-- x",
        "/* x */",
        ";",
        "SELECT 2",
        "dbo.evil()",
        "pg_sleep(9)",
        "SLEEP(9)",
        "'",
        "\u{0}",
        "BEGIN",
        "MERGE",
        "OPENROWSET(1)",
        "@x",
        "#t",
        "a.b.c.d",
        "sys.objects",
        "XP_CMDSHELL",
    ];
    for b in bad {
        for g in &gaps {
            let q = format!("{} {b} {}", &good[..*g], &good[*g..]);
            if b == ";" && *g == good.len() || b == "SELECT 2" && q.contains("( SELECT 2") {
                continue;
            }
            no(&ALL, &q);
        }
    }
}
#[test]
fn honest_queries_pass() {
    let q = yes(SqlServer, "SELECT a.[Order No] AS [ORDER NO], N'it''s' AS t, [a]]b] FROM [dbo].[Order Hdr] AS a WITH (NOLOCK) WHERE a.d >= @from AND a.d < DATEADD(day, 1, @to) ORDER BY 1 OFFSET 0 ROWS FETCH NEXT 10 ROWS ONLY;");
    assert!(q.contains("@P1") && q.contains("@P2") && !q.ends_with(';'));
    yes(SqlServer, "SELECT STUFF((SELECT ', ' + x.n FROM dbo.x AS x WHERE x.k = a.k FOR XML PATH(''), TYPE).value('.', 'nvarchar(max)'), 1, 2, '') AS n FROM dbo.a AS a OPTION (HASH JOIN, RECOMPILE)");
    yes(SqlServer, "SELECT * FROM shop.dbo.t");
    yes(SqlServer, "SELECT o.* FROM dbo.t o OUTER APPLY (SELECT TOP (1) * FROM dbo.x WHERE x.k = o.k ORDER BY x.d DESC) x CROSS APPLY (VALUES (o.a), (o.b)) v(c)");
    yes(SqlServer, "SELECT ROW_NUMBER() OVER (PARTITION BY a ORDER BY b) AS n, CONVERT(varchar(10), d, 103) AS d FROM t GROUP BY a WITH ROLLUP");
    yes(
        SqlServer,
        "SELECT 'DROP TABLE t; -- /* ' AS t, [delete], [a;b] FROM t",
    );
    let q = yes(Postgres, "SELECT a::numeric(18,3), count(*) FILTER (WHERE b) FROM public.t WHERE d BETWEEN :from AND :to AND e < :to + 1");
    assert_eq!(q.matches("CAST($2 AS date)").count(), 2);
    yes(Postgres, "WITH RECURSIVE a(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM a WHERE n < 5), b AS NOT MATERIALIZED (SELECT 2 AS x) SELECT string_agg(CAST(n AS text), ', ') FROM a, b");
    yes(Postgres, "SELECT substring(a FROM 1 FOR 3), date_trunc('month', d) FROM t LEFT JOIN LATERAL (SELECT 1 AS x) y ON (1 = 1)");
    let c = check("SELECT `a``b`, IF(x = 1, 'y', 'n'), 'a\\\\' FROM `t` WHERE d >= :from AND d <= :to AND :from <= :to", MySql, None).unwrap();
    assert_eq!(c.markers.len(), 4);
    assert_eq!(c.sql.matches('?').count(), 4);
    yes(Sqlite, "SELECT date(d), strftime('%m', d), \"x y\", [a b], total(q) FROM t WHERE d >= ? AND d < date(?, '+1 day') LIMIT 5");
    for d in ALL {
        yes(d, "SELECT CASE WHEN a = 1 THEN 'x' ELSE 'y' END AS c, COALESCE(b, 0) AS e, 1.5e3, -2 FROM t WHERE NOT EXISTS (SELECT 1 FROM u WHERE u.k = t.k) UNION ALL SELECT 'z', 1, 2, 3");
        yes(
            d,
            "SELECT DATE '2026-01-01' AS d FROM t WHERE a LIKE 'x%' AND b <> 'y' AND c != 1",
        );
    }
}

/// `call` is a good name for a part of a WITH; as a statement it stays refused.
#[test]
fn parts_named_like_a_statement() {
    for d in ALL {
        yes(
            d,
            "WITH call AS (SELECT a, b FROM t) SELECT call.a FROM call JOIN u ON u.a = call.a",
        );
        yes(
            d,
            "WITH x AS (SELECT a FROM t), start (a) AS (SELECT a FROM x) SELECT s.a FROM start s",
        );
    }
    for q in [
        "SELECT a FROM call",
        "WITH x AS (SELECT a FROM t) SELECT call.a FROM x call",
        "WITH call AS (SELECT a FROM t) SELECT a FROM call call p()",
        "WITH call AS (SELECT a FROM t) SELECT a FROM call; CALL p()",
        "WITH call AS (SELECT a FROM t) SELECT call(a) FROM call",
        "WITH exec AS (SELECT a FROM t) SELECT a FROM exec",
        "WITH delete AS (SELECT a FROM t) SELECT a FROM delete",
        "WITH do AS (DELETE FROM t) SELECT a FROM do",
        "WITH call AS (SELECT a FROM t) SELECT a INTO x FROM call",
        "WITH call AS (SELECT a FROM t) SELECT a FROM call FOR UPDATE",
    ] {
        no(&ALL, q);
    }
}
