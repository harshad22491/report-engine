//! Exports as tables: a CSV file is a table, a sheet of a workbook is a table, the first full line names the columns.
use crate::convert::{loose, Filler, Order};
use calamine::{Data, Reader};
use chrono::NaiveTime;
use model::{Kind, Table, Value};

pub fn stem(name: &str) -> &str {
    let n = name.rsplit(['/', '\\']).next().unwrap_or(name);
    n.rsplit_once('.').map_or(n, |x| x.0)
}
fn text(b: &[u8]) -> String {
    if let Some((e, _)) = encoding_rs::Encoding::for_bom(b) {
        return e.decode(b).0.into_owned();
    }
    match std::str::from_utf8(b) {
        Ok(s) => s.into(),
        Err(_) => encoding_rs::WINDOWS_1252.decode(b).0.into_owned(),
    }
}
pub fn csv(name: &str, b: &[u8]) -> Result<Table, String> {
    let s = text(b);
    let head = s.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    let apart = [',', ';', '\t', '|']
        .into_iter()
        .max_by_key(|c| (head.matches(*c).count(), *c == ','))
        .unwrap_or(',');
    let mut r = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .delimiter(apart as u8)
        .from_reader(s.as_bytes());
    let mut rows = vec![];
    for x in r.records() {
        let x = x.map_err(|e| format!("{name}: {e}"))?;
        rows.push(x.iter().map(Value::text).collect());
    }
    table(stem(name), rows).ok_or_else(|| format!("{name} holds no table"))
}
pub fn workbook(name: &str, b: &[u8]) -> Result<Vec<Table>, String> {
    let bad = |e: calamine::Error| format!("{name}: {e}");
    let mut w = calamine::open_workbook_auto_from_rs(std::io::Cursor::new(b)).map_err(bad)?;
    let names = w.sheet_names().to_vec();
    let mut out = vec![];
    for s in &names {
        let range = w.worksheet_range(s).map_err(bad)?;
        let rows = range.rows().map(|r| r.iter().map(cell).collect()).collect();
        let title = if names.len() == 1 { stem(name) } else { s };
        out.extend(table(title, rows));
    }
    if out.is_empty() {
        return Err(format!("{name} holds no table"));
    }
    Ok(out)
}
fn cell(d: &Data) -> Value {
    match d {
        Data::Int(i) => Value::Int(*i),
        Data::Float(f) if f.fract() == 0.0 && f.abs() < 9e15 => Value::Int(*f as i64),
        Data::Float(f) => Value::Num(*f),
        Data::String(s) => Value::text(s),
        Data::Bool(b) => Value::Bool(*b),
        Data::DateTime(t) if t.is_datetime() => match t.as_datetime() {
            Some(t) if t.time() == NaiveTime::MIN => Value::Date(t.date()),
            Some(t) => Value::DateTime(t),
            None => Value::Null,
        },
        Data::DateTimeIso(s) => Value::text(s),
        _ => Value::Null,
    }
}
fn table(name: &str, mut rows: Vec<Vec<Value>>) -> Option<Table> {
    let filled = |r: &Vec<Value>| r.iter().filter(|v| !v.is_blank()).count();
    let widest = rows.iter().take(50).map(filled).max()?;
    let at = rows
        .iter()
        .position(|r| filled(r) * 2 >= widest && filled(r) > 0)?;
    let body = rows.split_off(at + 1);
    let head = rows.pop()?;
    let body: Vec<_> = body.into_iter().filter(|r| filled(r) > 0).collect();
    if body.is_empty() {
        return None;
    }
    let mut names: Vec<String> = vec![];
    let columns = (0..head.len())
        .filter(|c| {
            !head[*c].is_blank()
                || body
                    .iter()
                    .any(|r| r.get(*c).is_some_and(|v| !v.is_blank()))
        })
        .map(|c| {
            let base = match &head[c] {
                v if v.is_blank() => format!("column{}", c + 1),
                Value::Text(t) => t.trim().to_string(),
                v => app::desk::wire::say(v, app::desk::wire::DateStyle::Iso),
            };
            let mut n = base.clone();
            let mut k = 2;
            while names.iter().any(|x| x.eq_ignore_ascii_case(&n)) {
                n = format!("{base}_{k}");
                k += 1;
            }
            names.push(n.clone());
            let cells = body.iter().map(|r| r.get(c).unwrap_or(&Value::Null));
            column(&n, cells)
        })
        .collect::<Vec<_>>();
    Some(Table {
        name: name.trim().into(),
        rows: body.len(),
        columns,
    })
}
/// What the texts of a column all are. A code with a leading zero makes the column text.
fn column<'a>(name: &str, cells: impl Iterator<Item = &'a Value> + Clone) -> model::Column {
    let texts = || {
        cells.clone().filter_map(|v| match v {
            Value::Text(t) if !t.trim().is_empty() => Some(t.trim()),
            _ => None,
        })
    };
    let some = texts().next().is_some();
    let others = cells
        .clone()
        .any(|v| !matches!(v, Value::Text(_) | Value::Null));
    let number = |t: &str| {
        let d = t.trim_start_matches('-').replace(',', "");
        let code = d.len() > 1 && d.starts_with('0') && !d.starts_with("0.");
        let plain = d.chars().all(|c| c.is_ascii_digit() || c == '.') && d.len() < 16;
        (!code && plain)
            .then(|| d.parse::<f64>().ok())
            .flatten()
            .is_some()
    };
    let order = [Order::Dmy, Order::Mdy]
        .into_iter()
        .find(|o| texts().all(|t| t.len() >= 6 && loose(t, *o).is_some()));
    if some && !others && texts().all(number) {
        let whole = texts().all(|t| !t.contains('.'));
        let mut f = Filler::new(
            name,
            "",
            Some(if whole { Kind::Int } else { Kind::Num }),
            false,
        );
        for v in cells {
            match v {
                Value::Text(t) if !t.trim().is_empty() => {
                    let n: f64 = t.trim().replace(',', "").parse().unwrap_or_default();
                    f.num(n)
                }
                _ => f.put(Value::Null),
            }
        }
        return f.done();
    }
    if let (true, false, Some(o)) = (some, others, order) {
        let day_only = texts().all(|t| loose(t, o).is_some_and(|x| x.time() == NaiveTime::MIN));
        let kind = if day_only { Kind::Date } else { Kind::DateTime };
        let mut f = Filler::new(name, "", Some(kind), false);
        for v in cells {
            f.put(match v {
                Value::Text(t) if !t.trim().is_empty() => match loose(t.trim(), o) {
                    Some(x) if day_only => Value::Date(x.date()),
                    Some(x) => Value::DateTime(x),
                    None => Value::Null,
                },
                _ => Value::Null,
            });
        }
        return f.done();
    }
    let mut f = Filler::new(name, "", some.then_some(Kind::Text), false);
    for v in cells {
        match v {
            v if v.is_blank() => f.put(Value::Null),
            Value::Text(t) => f.text(t),
            v if some => f.text(&app::desk::wire::say(v, app::desk::wire::DateStyle::Iso)),
            v => f.value(v.clone()),
        }
    }
    f.done()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_csv_becomes_a_table_with_kinds() {
        let t = csv("a/Bills.csv", b"\xef\xbb\xbfNo;Code;Day;Amount;Note\r\n1;007;31/07/2026;1,250.5;x\r\n2;12;01/08/2026;3;\r\n\r\n").unwrap();
        assert_eq!((t.name.as_str(), t.rows), ("Bills", 2));
        let kinds: Vec<_> = t.columns.iter().map(|c| c.kind).collect();
        assert_eq!(
            kinds,
            [Kind::Int, Kind::Text, Kind::Date, Kind::Num, Kind::Text]
        );
        assert_eq!(t.columns[1].cells[0], Value::text("007"));
        assert_eq!(t.columns[3].cells[0], Value::Num(1250.5));
        assert_eq!(t.columns[4].cells[1], Value::Null);
        assert!(csv("x.csv", b"").is_err());
    }
}
