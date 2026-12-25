//! A right file passes; the same file with one thing wrong is stopped, with the cell that is wrong.
use check::{check, Kind};
use chrono::NaiveDate;
use model::{Cell, Field, Layout, Record, Region, Value};
use rust_xlsxwriter::{Format, Formula, Workbook};

type Rows = Vec<Vec<String>>;
#[derive(Clone, Default)]
struct Sheet {
    name: String,
    rows: Rows,
    hidden: Vec<u32>,
    merged: Vec<(u32, u16, u32, u16)>,
}
fn serial(d: NaiveDate) -> i64 {
    (d - NaiveDate::from_ymd_opt(1899, 12, 30).unwrap()).num_days()
}
fn day(m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, m, d).unwrap()
}
fn bytes(sheets: &[Sheet]) -> Vec<u8> {
    let mut w = Workbook::new();
    for s in sheets {
        let x = w.add_worksheet().set_name(&s.name).unwrap();
        for (r, c, r2, c2) in &s.merged {
            x.merge_range(r - 1, *c, r2 - 1, *c2, "", &Format::new())
                .unwrap();
        }
        for (r, row) in s.rows.iter().enumerate() {
            for (c, v) in row.iter().enumerate().filter(|x| !x.1.is_empty()) {
                let (r, c) = (r as u32, c as u16);
                match (v.strip_prefix('='), v.parse::<f64>()) {
                    (Some(f), _) => x.write_formula(r, c, Formula::new(f).set_result("1")),
                    (_, Ok(n)) => x.write_number(r, c, n),
                    _ => x.write_string(r, c, v),
                }
                .unwrap();
            }
        }
        for r in &s.hidden {
            x.set_row_hidden(r - 1).unwrap();
        }
    }
    w.save_to_buffer().unwrap()
}
const HEADS: [&str; 5] = ["NO", "DATE", "PARTY", "QTY", "DOUBLE"];
/// A line on row `r`: number, day, party, quantity, and its double as a formula.
fn line(r: usize, n: i64, d: NaiveDate) -> Vec<String> {
    let party = ["Asha & Co", "Bina Traders", "Chand"][n as usize % 3];
    vec![
        n.to_string(),
        serial(d).to_string(),
        party.into(),
        qty(n).to_string(),
        format!("=D{r}*2"),
    ]
}
fn qty(n: i64) -> i64 {
    n * 7 + 3
}
fn meant(n: i64, d: NaiveDate) -> Record {
    let v = line(0, n, d);
    let cells = [
        Value::Int(n),
        Value::Date(d),
        Value::text(&v[2]),
        Value::Int(qty(n)),
        Value::Null,
    ];
    Record {
        cells: cells
            .map(|value| Cell {
                value,
                ..Cell::default()
            })
            .into(),
    }
}
fn total(word: &str, from: usize, to: usize) -> Vec<String> {
    vec![
        word.into(),
        String::new(),
        String::new(),
        format!("=SUM(D{from}:D{to})"),
        String::new(),
    ]
}
fn heads() -> Vec<String> {
    HEADS.iter().map(|h| h.to_string()).collect()
}
fn region(layout: Layout, sheets: &[Sheet], period: bool) -> Region {
    let field = |i: usize| Field {
        heading: HEADS[i].into(),
        letter: ["A", "B", "C", "D", "E"][i].into(),
        formula: (i == 4).then(|| ("RC[-1]*2".into(), 1.0)),
        ..Field::default()
    };
    let mut fields: Vec<Field> = (0..5).map(field).collect();
    if period {
        fields.push(Field {
            heading: "Month".into(),
            derived: true,
            ..Field::default()
        });
    }
    let zero = NaiveDate::from_ymd_opt(1899, 12, 30).unwrap();
    let mut rows = vec![];
    for s in sheets {
        for (r, row) in s.rows.iter().enumerate() {
            let Ok(n) = row.first().map_or("", |x| x).parse::<i64>() else {
                continue;
            };
            let d = zero + chrono::Duration::days(row[1].parse().unwrap());
            let mut x = meant(n, d);
            for (c, cell) in x.cells.iter_mut().enumerate() {
                cell.at = format!("{}!{}{}", s.name, ["A", "B", "C", "D", "E"][c], r + 1);
                cell.formula = c == 4;
            }
            if period {
                x.cells.push(month(d));
            }
            rows.push(x);
        }
    }
    Region {
        id: "Book / list / 1".into(),
        workbook: "Book.xlsx".into(),
        layout,
        fields,
        rows,
    }
}
fn month(d: NaiveDate) -> Cell {
    Cell {
        value: Value::Date(chrono::Datelike::with_day(&d, 1).unwrap()),
        ..Cell::default()
    }
}
/// One sheet: a title, the headings, then per month its lines, its total and an empty row.
fn year(months: &[(&str, u32, i64)]) -> Sheet {
    let mut rows = vec![vec!["Sales of the year".to_string()], heads()];
    let mut n = 0;
    for (word, m, lines) in months {
        let from = rows.len() + 1;
        for d in 1..=*lines {
            n += 1;
            rows.push(line(rows.len() + 1, n, day(*m, d as u32)));
        }
        rows.push(total(word, from, rows.len()));
        rows.push(vec![]);
    }
    Sheet {
        name: "Sales".into(),
        rows,
        ..Sheet::default()
    }
}
struct Case {
    old: Vec<Sheet>,
    right: Vec<Sheet>,
    region: Region,
    new: Vec<Record>,
}
impl Case {
    fn faults(&self, now: &[Sheet]) -> Vec<check::Fault> {
        check(&bytes(&self.old), &bytes(now), &self.region, &self.new).faults
    }
    fn stops(&self, what: &str, kind: Kind, cell: &str, hurt: impl FnOnce(&mut Vec<Sheet>)) {
        let mut now = self.right.clone();
        hurt(&mut now);
        let f = self.faults(&now);
        assert!(
            f.iter()
                .any(|f| f.kind == kind && (cell.is_empty() || f.cell == cell)),
            "{what}: {f:#?}"
        );
    }
}
/// May 1 to 4 on rows 3 to 6, June on 9 to 13, July (new) on 16 to 18 with its total on 19.
fn in_one_sheet() -> Case {
    let old = vec![year(&[("May total", 5, 4), ("June total", 6, 5)])];
    let right = vec![year(&[
        ("May total", 5, 4),
        ("June total", 6, 5),
        ("July total", 7, 3),
    ])];
    Case {
        region: region(Layout::List, &old, false),
        old,
        right,
        new: (1..=3).map(|d| meant(9 + d, day(7, d as u32))).collect(),
    }
}
/// A sheet a month; July is new.
fn a_sheet_each() -> Case {
    let sheet = |m: u32, first: i64, lines: i64| {
        let mut rows = vec![vec!["Sales".to_string()], heads()];
        for i in 0..lines {
            rows.push(line(rows.len() + 1, first + i, day(m, i as u32 + 1)));
        }
        rows.push(total("TOTAL", 3, rows.len()));
        Sheet {
            name: ["May 26", "June 26", "July 26"][m as usize - 5].into(),
            rows,
            ..Sheet::default()
        }
    };
    let old = vec![sheet(5, 1, 4), sheet(6, 5, 5)];
    let mut right = old.clone();
    right.push(sheet(7, 10, 3));
    let new = (0..3).map(|i| {
        let mut r = meant(10 + i, day(7, i as u32 + 1));
        r.cells.push(month(day(7, 1)));
        r
    });
    Case {
        region: region(Layout::SheetPerPeriod, &old, true),
        new: new.collect(),
        old,
        right,
    }
}

#[test]
fn right_files_pass() {
    for c in [in_one_sheet(), a_sheet_each()] {
        assert_eq!(c.faults(&c.right), []);
    }
    // no total for the month that has just begun
    let c = in_one_sheet();
    let mut now = c.right.clone();
    now[0].rows.truncate(18);
    assert_eq!(c.faults(&now), []);
    // nothing new, nothing changed
    let c = Case {
        new: vec![],
        ..in_one_sheet()
    };
    assert_eq!(c.faults(&c.old), []);
}
#[test]
fn a_line_is_missing_twice_or_in_the_wrong_column() {
    let c = in_one_sheet();
    c.stops("value", Kind::Value, "D17", |s| {
        s[0].rows[16][3] = "999".into()
    });
    c.stops("two columns changed places", Kind::Value, "", |s| {
        s[0].rows[16].swap(0, 3)
    });
    c.stops("lost", Kind::Line, "", |s| s[0].rows[16] = vec![]);
    let twice = |s: &mut Vec<Sheet>| {
        s[0].rows[19] = line(20, 12, day(7, 3));
    };
    c.stops("twice", Kind::Line, "A20", twice);
}
#[test]
fn what_was_there_is_different() {
    let c = in_one_sheet();
    c.stops("old value", Kind::Changed, "D4", |s| {
        s[0].rows[3][3] = "1".into()
    });
    c.stops("old value gone", Kind::Changed, "C10", |s| {
        s[0].rows[9][2].clear()
    });
    c.stops("old formula", Kind::Changed, "E10", |s| {
        s[0].rows[9][4] = "=D9*2".into()
    });
    c.stops("old total", Kind::Changed, "D7", |s| {
        s[0].rows[6][3] = "=SUM(D3:D5)".into()
    });
    c.stops("sheet gone", Kind::Changed, "", |s| {
        s[0].name = "Other".into()
    });
}
#[test]
fn a_new_line_is_out_of_sight() {
    let c = in_one_sheet();
    c.stops("hidden", Kind::Hidden, "A17", |s| s[0].hidden = vec![17]);
    // the writer of this test writes into the merged cells, as a careless one would
    c.stops("merged", Kind::Hidden, "C17", |s| {
        s[0].merged = vec![(17, 0, 17, 4)]
    });
}
#[test]
fn a_total_takes_in_too_much_or_too_little() {
    let c = in_one_sheet();
    c.stops("one short", Kind::Total, "D19", |s| {
        s[0].rows[18][3] = "=SUM(D16:D17)".into()
    });
    // the fault of a real walk: the new month goes in over the total of the last one
    c.stops("last month's total grew", Kind::Total, "D17", |s| {
        let mut x = year(&[("May total", 5, 4), ("June total", 6, 5)]);
        for d in 1..=3 {
            x.rows
                .insert(12 + d, line(13 + d, 9 + d as i64, day(7, d as u32)));
        }
        x.rows[16] = total("June total", 9, 16);
        s[0] = x;
    });
    let c = a_sheet_each();
    c.stops("short on a new sheet", Kind::Total, "D6", |s| {
        s[2].rows[5][3] = "=SUM(D3:D4)".into()
    });
    c.stops("no total on a new sheet", Kind::Total, "", |s| {
        s[2].rows[5][3].clear()
    });
}
#[test]
fn typed_totals_are_the_sum() {
    let mut c = a_sheet_each();
    let sum = |s: &mut Sheet| {
        let n = s.rows.len();
        let add: i64 = s.rows[2..n - 1]
            .iter()
            .map(|r| r[3].parse::<i64>().unwrap())
            .sum();
        s.rows[n - 1][3] = add.to_string();
    };
    c.old.iter_mut().chain(&mut c.right).for_each(sum);
    assert_eq!(c.faults(&c.right), []);
    c.stops("typed total", Kind::Total, "D6", |s| {
        s[2].rows[5][3] = "5".into()
    });
}
#[test]
fn a_formula_of_a_new_line_is_not_like_those_above() {
    let c = in_one_sheet();
    c.stops("other row", Kind::Formula, "E17", |s| {
        s[0].rows[16][4] = "=D16*2".into()
    });
    c.stops("none", Kind::Formula, "E17", |s| s[0].rows[16][4].clear());
}
#[test]
fn a_line_stands_on_the_wrong_sheet() {
    let c = a_sheet_each();
    c.stops("name of the sheet", Kind::Place, "", |s| {
        s[2].name = "August 26".into()
    });
    c.stops("on last month's sheet", Kind::Line, "", |s| {
        let x = line(8, 12, day(7, 3));
        s[1].rows.insert(7, x);
        s[1].rows[8] = total("TOTAL", 3, 8);
        s[2].rows.remove(4);
        s[2].rows[4] = total("TOTAL", 3, 4);
    });
}
#[test]
fn a_damaged_file_is_not_handed_over() {
    let c = in_one_sheet();
    let f = check(&bytes(&c.old), b"PK not a workbook", &c.region, &c.new).faults;
    assert_eq!(f[0].kind, Kind::File);
}
