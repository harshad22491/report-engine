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
fn the_last_day_is_whole_however_days_are_stored() {
    let write = |kind: Kind, declared: &str, cell: fn(usize) -> Value, d: Dialect| {
        let mut db = database();
        let c = &mut db.tables[0].columns[1];
        (c.kind, c.declared) = (kind, declared.into());
        c.cells = (0..200).map(cell).collect();
        let f = [("NO".to_string(), col("row", "DispatchNo"))];
        select(&db, &rule(), &f, d, &Opts::default()).unwrap().sql
    };
    let a_day = |i: usize| match day(i) {
        Value::DateTime(t) => Value::Date(t.date()),
        v => v,
    };
    // A DATE column of SQLite may hold `2026-06-01 00:00:00`.
    let sql = write(Kind::Date, "date", a_day, Dialect::Sqlite);
    let c = "\"Dispatch\".\"SentOn\"";
    assert!(
        sql.contains(&format!("{c} >= ?1\n  AND {c} < date(?2, '+1 days')")),
        "{sql}"
    );
    assert!(
        sql.contains(&format!("date({c}) AS \"report date\"")),
        "{sql}"
    );
    // Days as text or as a number: the column itself is held to the period too.
    let text = |i: usize| match day(i) {
        Value::DateTime(t) => Value::text(t.date().to_string()),
        v => v,
    };
    let c = "[Dispatch].[SentOn]";
    let sql = write(Kind::Text, "varchar(20)", text, Dialect::SqlServer);
    assert!(
        sql.contains(&format!("{c} >= CONVERT(varchar(10), @P1, 23)")),
        "{sql}"
    );
    assert!(sql.contains(&format!(
        "{c} < CONVERT(varchar(10), DATEADD(day, 1, @P2), 23)"
    )));
    let number = |i: usize| match day(i) {
        Value::DateTime(t) => Value::Int(t.format("%Y%m%d").to_string().parse().unwrap()),
        v => v,
    };
    let sql = write(Kind::Int, "int", number, Dialect::SqlServer);
    assert!(
        sql.contains(&format!(
            "{c} >= CAST(CONVERT(varchar(8), @P1, 112) AS int)"
        )),
        "{sql}"
    );
}
#[test]
fn a_time_of_day_in_every_form() {
    let at = |h, m, s| {
        let d = chrono::NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
        d.and_hms_milli_opt(h, m, s, 999).unwrap()
    };
    let write = |t| TIME_FORMS.map(|f| eval::semantics::Clock::of(f).unwrap().write(t));
    let said = [
        (
            at(0, 0, 0),
            [
                "00:00",
                "00:00:00",
                "12:00 AM",
                "12:00:00 AM",
                "12:00 AM",
                "12:00:00 AM",
            ],
        ),
        (
            at(9, 5, 59),
            [
                "09:05",
                "09:05:59",
                "09:05 AM",
                "09:05:59 AM",
                "9:05 AM",
                "9:05:59 AM",
            ],
        ),
        (
            at(12, 0, 0),
            [
                "12:00",
                "12:00:00",
                "12:00 PM",
                "12:00:00 PM",
                "12:00 PM",
                "12:00:00 PM",
            ],
        ),
        (
            at(23, 59, 59),
            [
                "23:59",
                "23:59:59",
                "11:59 PM",
                "11:59:59 PM",
                "11:59 PM",
                "11:59:59 PM",
            ],
        ),
    ];
    for (t, forms) in said {
        assert_eq!(write(t), forms);
    }
    let db = database();
    let time = |of: Expr, form: &str| {
        let e = call(Func::TimeText, vec![of, Expr::Const(Value::text(form))]);
        select(
            &db,
            &rule(),
            &[("AT".to_string(), e)],
            Dialect::SqlServer,
            &Opts::default(),
        )
    };
    assert!(time(col("row", "SentOn"), "HH:MM").is_ok());
    // A form nobody knows, and a day or a text, whose time would be made up.
    assert!(time(col("row", "SentOn"), "hh:mm").is_err());
    assert!(time(Expr::ReportDate, "HH:MM").is_err());
    assert!(time(col("row", "Status"), "HH:MM").is_err());
    let e = call(
        Func::TimeText,
        vec![col("row", "SentOn"), Expr::Const(Value::text("HH:MM"))],
    );
    assert_eq!(
        explain(&rule(), &e),
        "The time (HH:MM) of SentOn of Dispatch."
    );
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
