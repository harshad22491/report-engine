//! .xls and .xlsb through calamine: values, formulas and merged cells; no fonts or number formats.
use crate::{Book, Format, Raw, Row, Sheet, Style};
use calamine::{Data, Reader};
use model::Value;
use std::collections::BTreeMap;
use std::io::Cursor;

pub(crate) fn read(_name: &str, bytes: &[u8]) -> Result<Book, String> {
    let bad = |_| {
        "This file is not an Excel workbook, is locked with a password, or is damaged.".to_string()
    };
    let mut wb = calamine::open_workbook_auto_from_rs(Cursor::new(bytes)).map_err(bad)?;
    let mut book = Book {
        styles: vec![
            Style::default(),
            Style {
                format: Format::Date,
                ..Default::default()
            },
            Style {
                format: Format::DateTime,
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let meta: Vec<_> = wb
        .sheets_metadata()
        .iter()
        .map(|m| {
            (
                m.name.clone(),
                m.visible != calamine::SheetVisible::Visible,
                m.typ,
            )
        })
        .collect();
    for (name, hidden, typ) in meta {
        if typ != calamine::SheetType::WorkSheet {
            continue;
        }
        let Ok(range) = wb.worksheet_range(&name) else {
            book.problem = Some(format!("The sheet {name} could not be read."));
            continue;
        };
        let mut rows: BTreeMap<u32, BTreeMap<u32, Raw>> = BTreeMap::new();
        let (r0, c0) = range.start().unwrap_or((0, 0));
        for (r, c, d) in range.used_cells() {
            let (r, c) = (r as u32 + r0, c as u32 + c0);
            let (value, style) = match d {
                Data::Int(i) => (Value::Int(*i), 0),
                Data::Float(f) => (crate::typed(*f, Format::General, false), 0),
                Data::String(s) if s.is_empty() => continue,
                Data::String(s) => (Value::text(s), 0),
                Data::Bool(b) => (Value::Bool(*b), 0),
                Data::DateTime(d) if d.is_datetime() => match d.as_datetime() {
                    Some(_) if d.as_f64() == 0.0 => (Value::Null, 1),
                    Some(t) if t.time() == chrono::NaiveTime::MIN => (Value::Date(t.date()), 1),
                    Some(t) => (Value::DateTime(t), 2),
                    None => continue,
                },
                Data::DateTime(d) => (crate::typed(d.as_f64(), Format::Time, false), 0),
                Data::DateTimeIso(s) => (crate::text::iso(s).unwrap_or(Value::text(s)), 1),
                Data::DurationIso(s) => (Value::text(s), 0),
                Data::Error(e) => (Value::text(e.to_string()), 0),
                _ => continue,
            };
            rows.entry(r).or_default().insert(
                c,
                Raw {
                    c,
                    value,
                    formula: None,
                    style,
                },
            );
        }
        if let Ok(f) = wb.worksheet_formula(&name) {
            let (r0, c0) = f.start().unwrap_or((0, 0));
            for (r, c, t) in f.used_cells() {
                if t.is_empty() {
                    continue;
                }
                let (r, c) = (r as u32 + r0, c as u32 + c0);
                let cell = rows.entry(r).or_default().entry(c).or_insert(Raw {
                    c,
                    ..Default::default()
                });
                cell.formula = Some(t.trim_start_matches('=').into());
            }
        }
        let mut sh = Sheet {
            name: name.clone(),
            hidden,
            ..Default::default()
        };
        if let calamine::Sheets::Xls(x) = &mut wb {
            if let Ok(m) = x.merge_cells_by_sheet_name(&name) {
                sh.merges = m
                    .iter()
                    .map(|d| [d.start.0, d.start.1, d.end.0, d.end.1])
                    .collect();
            }
        }
        sh.rows = rows
            .into_iter()
            .map(|(r, m)| Row {
                r,
                cells: m.into_values().collect(),
            })
            .collect();
        sh.finish();
        book.sheets.push(sh);
    }
    Ok(book)
}
