//! What people read: the statement and the sentences for an ordinary rule.
use model::*;
use sql::{explain, explain_rows, select, Dialect, Opts};

/// Column, declared type, kind; the first is the key. The cells are made here, from the row number.
type Made = (&'static str, &'static str, Kind, fn(usize) -> Value);
fn table(name: &str, rows: usize, columns: &[Made]) -> Table {
    Table {
        name: name.into(),
        columns: columns
            .iter()
            .enumerate()
            .map(|(i, (name, declared, kind, cell))| Column {
                name: name.to_string(),
                kind: *kind,
                declared: declared.to_string(),
                primary_key: i == 0,
                cells: (0..rows).map(cell).collect(),
            })
            .collect(),
        rows,
    }
}
fn number(i: usize) -> Value {
    Value::Int(i as i64)
}
fn day(i: usize) -> Value {
    let d = chrono::NaiveDate::from_ymd_opt(2024, 1, 1).unwrap() + chrono::Days::new(i as u64 / 4);
    Value::DateTime(d.and_hms_opt((i % 24) as u32, 0, 0).unwrap())
}
fn database() -> Database {
    Database {
        tables: vec![
            table(
                "dbo.Dispatch",
                200,
                &[
                    ("DispatchNo", "int", Kind::Int, number),
                    ("SentOn", "datetime", Kind::DateTime, day),
                    ("PartyCode", "varchar(10)", Kind::Text, |i| {
                        Value::text(format!("P{}", i % 9))
                    }),
                    ("Status", "varchar(3)", Kind::Text, |i| {
                        Value::text(["OK", "CAN"][i % 7 / 6])
                    }),
                    ("Gross", "decimal(18,3)", Kind::Num, |i| {
                        Value::Num(i as f64 / 8.0)
                    }),
                    ("Tare", "decimal(18,3)", Kind::Num, |i| {
                        Value::Num(i as f64 / 80.0)
                    }),
                ],
            ),
            table(
                "dbo.Party",
                9,
                &[
                    ("Code", "varchar(10)", Kind::Text, |i| {
                        Value::text(format!("P{i}"))
                    }),
                    ("Name", "varchar(60)", Kind::Text, |i| {
                        Value::text(format!("Party {i}"))
                    }),
                ],
            ),
            table(
                "dbo.DispatchLine",
                600,
                &[
                    ("LineNo", "int", Kind::Int, number),
                    ("DispatchNo", "int", Kind::Int, |i| number(i / 3)),
                    ("Pieces", "int", Kind::Int, |i| number(i % 5)),
                ],
            ),
        ],
        ..Default::default()
    }
}
fn col(alias: &str, column: &str) -> Expr {
    Expr::Col {
        alias: alias.into(),
        column: column.into(),
    }
}
fn call(f: Func, args: Vec<Expr>) -> Expr {
    Expr::Call { f, args }
}
fn rule() -> RowRule {
    RowRule {
        table: "dbo.Dispatch".into(),
        joins: vec![Join {
            alias: "party".into(),
            table: "dbo.Party".into(),
            on: vec![("Code".into(), col("row", "PartyCode"))],
            filter: Pred::True,
            pick: vec![],
            required: false,
        }],
        filter: Pred::Cmp {
            left: Box::new(col("row", "Status")),
            op: Op::Ne,
            right: Box::new(Expr::Const(Value::text("CAN"))),
        },
        group_by: vec![],
        having: Pred::True,
        day: Some(DayRule {
            date: col("row", "SentOn"),
            window: Window::Same,
        }),
        order_by: vec![],
    }
}
fn fields() -> Vec<(String, Expr)> {
    let pieces = Expr::Agg {
        f: AggFunc::Sum,
        of: Box::new(col("child", "Pieces")),
        filter: Pred::True,
        over: Some(Box::new(Over {
            table: "dbo.DispatchLine".into(),
            on: vec![("DispatchNo".into(), col("row", "DispatchNo"))],
            joins: vec![],
            order_by: vec![],
        })),
    };
    let net = call(Func::Sub, vec![col("row", "Gross"), col("row", "Tare")]);
    vec![
        ("NO".into(), col("row", "DispatchNo")),
        ("PARTY".into(), col("party", "Name")),
        ("NET WT.".into(), net),
        ("PCS".into(), pieces),
    ]
}

#[test]
fn sentences_a_clerk_can_read() {
    assert_eq!(
        explain_rows(&rule()),
        "One line for each row of Dispatch whose SentOn is the report date. \
         Only where Status of Dispatch is not \"CAN\"."
    );
    let said: Vec<String> = fields().iter().map(|(_, e)| explain(&rule(), e)).collect();
    assert_eq!(
        said,
        [
            "DispatchNo of Dispatch.",
            "Name of Party, from the row whose Code is PartyCode of Dispatch.",
            "Gross of Dispatch less Tare of Dispatch.",
            "The total of Pieces of DispatchLine over the matching rows of DispatchLine.",
        ]
    );
}
#[test]
fn the_period_reads_the_date_column_as_it_is() {
    let db = database();
    let write = |w: Window, d: Dialect| {
        let mut r = rule();
        r.day.as_mut().unwrap().window = w;
        select(&db, &r, &fields(), d, &Opts::default()).unwrap()
    };
    let q = write(Window::Same, Dialect::SqlServer);
    assert_eq!(q.columns, ["report date", "NO", "PARTY", "NET WT.", "PCS"]);
    let day = "[Dispatch].[SentOn]";
    assert!(q.sql.contains(&format!(
        "WHERE {day} >= @P1\n  AND {day} < DATEADD(day, 1, @P2)\n"
    )));
    assert!(q
        .sql
        .contains("LEFT JOIN [dbo].[Party] AS [party] ON [party].[Code] = [Dispatch].[PartyCode]"));
    let q = write(Window::PreviousWorkingDays, Dialect::SqlServer);
    assert!(q.sql.contains(&format!(
        "WHERE {day} >= DATEADD(day, -7, @P1)\n  AND {day} < @P2\n"
    )));
    let q = write(Window::Same, Dialect::Postgres);
    let day = "\"Dispatch\".\"SentOn\"";
    assert!(q.sql.contains(&format!(
        "WHERE {day} >= CAST($1 AS date)\n  AND {day} < CAST($2 AS date) + 1\n"
    )));
}
#[test]
fn a_name_or_a_text_cannot_leave_its_quotes() {
    let db = database();
    let mut r = rule();
    r.joins.clear();
    r.filter = Pred::Cmp {
        left: Box::new(col("row", "Status")),
        op: Op::Ne,
        right: Box::new(Expr::Const(Value::text("x'; DROP TABLE t --\\"))),
    };
    let f = [("a]b`c\"d".to_string(), col("row", "DispatchNo"))];
    let sql = |d| {
        let q = select(&db, &r, &f, d, &Opts::default()).unwrap();
        q.sql.split_once("SELECT").unwrap().1.to_string()
    };
    assert!(sql(Dialect::SqlServer).contains("AS [a]]b`c\"d]"));
    assert!(sql(Dialect::Postgres).contains("AS \"a]b`c\"\"d\""));
    assert!(sql(Dialect::MySql8).contains("AS `a]b``c\"d`"));
    for d in [Dialect::SqlServer, Dialect::Postgres] {
        assert!(sql(d).to_lowercase().contains("'x''; drop table t --"));
    }
    // What a backslash does depends on MySQL's settings.
    assert!(!sql(Dialect::MySql8).contains("DROP TABLE"));
}
