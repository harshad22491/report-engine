//! Reads a SQLite file that is wholly in memory, in plain Rust, so that the page needs no C library.
//! Only reading, only tables. The file may be broken or hostile: every step is checked.
use crate::convert::{kind_of, Filler};
use model::{Database, Link, Table};

type Res<T> = Result<T, String>;
fn broken() -> String {
    "the SQLite file is damaged".into()
}
enum Cell {
    Null,
    Int(i64),
    Num(f64),
    Text(String),
    Blob,
}
struct File<'a> {
    b: &'a [u8],
    page: usize,
    usable: usize,
    /// 1 UTF-8, 2 UTF-16 little end first, 3 big end first.
    text: u8,
}
pub fn is_sqlite(b: &[u8]) -> bool {
    b.starts_with(b"SQLite format 3\0")
}
fn be(b: &[u8], at: usize, n: usize) -> Res<usize> {
    let s = b.get(at..at + n).ok_or_else(broken)?;
    Ok(s.iter().fold(0, |a, x| a << 8 | *x as usize))
}
fn varint(b: &[u8], at: &mut usize) -> Res<i64> {
    let mut v: u64 = 0;
    for i in 0..9 {
        let x = *b.get(*at).ok_or_else(broken)?;
        *at += 1;
        if i == 8 {
            return Ok((v << 8 | x as u64) as i64);
        }
        v = v << 7 | (x & 0x7f) as u64;
        if x & 0x80 == 0 {
            break;
        }
    }
    Ok(v as i64)
}
impl<'a> File<'a> {
    fn open(b: &'a [u8]) -> Res<Self> {
        let page = match be(b, 16, 2)? {
            1 => 65536,
            n if n >= 512 && n.is_power_of_two() => n,
            _ => return Err(broken()),
        };
        let usable = page - be(b, 20, 1)?;
        if usable < 480 {
            return Err(broken());
        }
        let text = be(b, 56, 4)?.clamp(1, 3) as u8;
        Ok(File {
            b,
            page,
            usable,
            text,
        })
    }
    fn page(&self, n: usize) -> Res<&'a [u8]> {
        let from = n.checked_sub(1).ok_or_else(broken)? * self.page;
        self.b.get(from..from + self.page).ok_or_else(broken)
    }
    /// Every row of a table, in rowid order.
    fn rows(&self, root: usize, f: &mut dyn FnMut(i64, &[u8]) -> Res<()>) -> Res<()> {
        let mut seen = 0;
        let mut todo = vec![root];
        while let Some(n) = todo.pop() {
            seen += 1;
            if seen > self.b.len() / self.page + 1 {
                return Err(broken()); // pages that point at each other
            }
            let p = self.page(n)?;
            let h = if n == 1 { 100 } else { 0 };
            let cells = be(p, h + 3, 2)?;
            match p[h] {
                5 => {
                    todo.push(be(p, h + 8, 4)?);
                    for i in (0..cells).rev() {
                        let at = be(p, h + 12 + 2 * i, 2)?;
                        todo.push(be(p, at, 4)?);
                    }
                }
                13 => {
                    for i in 0..cells {
                        let mut at = be(p, h + 8 + 2 * i, 2)?;
                        let size = usize::try_from(varint(p, &mut at)?).map_err(|_| broken())?;
                        let id = varint(p, &mut at)?;
                        if size <= self.usable - 35 {
                            f(id, p.get(at..at + size).ok_or_else(broken)?)?;
                        } else {
                            f(id, &self.long(p, at, size)?)?;
                        }
                    }
                }
                _ => return Err(broken()),
            }
        }
        Ok(())
    }
    /// A row that goes on in other pages.
    fn long(&self, p: &[u8], at: usize, size: usize) -> Res<Vec<u8>> {
        if size > self.b.len() {
            return Err(broken());
        }
        let least = (self.usable - 12) * 32 / 255 - 23;
        let k = least + (size - least) % (self.usable - 4);
        let here = if k <= self.usable - 35 { k } else { least };
        let mut out = p.get(at..at + here).ok_or_else(broken)?.to_vec();
        let mut next = be(p, at + here, 4)?;
        while out.len() < size {
            let q = self.page(next)?;
            next = be(q, 0, 4)?;
            let n = (size - out.len()).min(self.usable - 4);
            out.extend_from_slice(&q[4..4 + n]);
        }
        Ok(out)
    }
    fn record<'r>(&self, b: &'r [u8]) -> Res<Vec<Cell>> {
        let mut at = 0;
        let head = usize::try_from(varint(b, &mut at)?).map_err(|_| broken())?;
        let mut data = head;
        let mut out = vec![];
        while at < head {
            let t = varint(b, &mut at)?;
            let mut take = |n: usize| -> Res<&'r [u8]> {
                let end = data.checked_add(n).ok_or_else(broken)?;
                let s = b.get(data..end).ok_or_else(broken)?;
                data = end;
                Ok(s)
            };
            out.push(match t {
                0 => Cell::Null,
                1..=6 => {
                    let n = [1, 2, 3, 4, 6, 8][t as usize - 1];
                    let s = take(n)?;
                    let sign = if s[0] & 0x80 != 0 { -1i64 } else { 0 };
                    Cell::Int(s.iter().fold(sign, |a, x| a << 8 | *x as i64))
                }
                7 => {
                    let s: [u8; 8] = take(8)?.try_into().map_err(|_| broken())?;
                    Cell::Num(f64::from_be_bytes(s))
                }
                8 => Cell::Int(0),
                9 => Cell::Int(1),
                t if t >= 12 && t % 2 == 0 => {
                    take((t as usize - 12) / 2)?;
                    Cell::Blob
                }
                t if t >= 13 => {
                    let s = take((t as usize - 13) / 2)?;
                    Cell::Text(match self.text {
                        1 => String::from_utf8_lossy(s).into_owned(),
                        e => {
                            let u: Vec<u16> = s
                                .chunks_exact(2)
                                .map(|c| {
                                    if e == 2 {
                                        u16::from_le_bytes([c[0], c[1]])
                                    } else {
                                        u16::from_be_bytes([c[0], c[1]])
                                    }
                                })
                                .collect();
                            String::from_utf16_lossy(&u)
                        }
                    })
                }
                _ => return Err(broken()),
            });
        }
        Ok(out)
    }
}

/// The parts of a CREATE TABLE: words, quoted names, and brackets with their inside.
#[derive(Debug, Clone, PartialEq)]
enum Part {
    Word(String),
    Name(String),
    Group(Vec<Part>),
    Comma,
}
fn parts(c: &[char], i: &mut usize, deep: usize) -> Vec<Part> {
    let mut out = vec![];
    while *i < c.len() {
        let x = c[*i];
        *i += 1;
        match x {
            ')' => break,
            '(' if deep < 50 => out.push(Part::Group(parts(c, i, deep + 1))),
            ',' => out.push(Part::Comma),
            '-' if c.get(*i) == Some(&'-') => {
                while *i < c.len() && c[*i] != '\n' {
                    *i += 1;
                }
            }
            '/' if c.get(*i) == Some(&'*') => {
                while *i < c.len() && !(c[*i] == '/' && c[*i - 1] == '*') {
                    *i += 1;
                }
                *i += 1;
            }
            '"' | '`' | '[' | '\'' => {
                let end = if x == '[' { ']' } else { x };
                let mut s = String::new();
                while *i < c.len() {
                    if c[*i] == end {
                        if end != ']' && c.get(*i + 1) == Some(&end) {
                            *i += 1;
                        } else {
                            break;
                        }
                    }
                    s.push(c[*i]);
                    *i += 1;
                }
                *i += 1;
                out.push(Part::Name(s));
            }
            x if x.is_whitespace() || x == ';' => {}
            x => {
                let mut s = x.to_string();
                while *i < c.len() && !c[*i].is_whitespace() && !"(),;\"`[]'".contains(c[*i]) {
                    s.push(c[*i]);
                    *i += 1;
                }
                out.push(Part::Word(s));
            }
        }
    }
    out
}
#[derive(Debug, Default)]
struct Shape {
    /// Name, declared type, part of the primary key.
    columns: Vec<(String, String, bool)>,
    links: Vec<Link>,
    /// The column that is the row number itself.
    rowid: Option<usize>,
}
fn shape(table: &str, sql: &str) -> Option<Shape> {
    let c: Vec<char> = sql.chars().collect();
    let all = parts(&c, &mut 0, 0);
    let at = all.iter().position(|p| matches!(p, Part::Group(_)))?;
    let without = all[at + 1..]
        .windows(2)
        .any(|w| matches!(&w[0], Part::Word(a) if a.eq_ignore_ascii_case("without")));
    if without {
        return None;
    }
    let Part::Group(body) = &all[at] else {
        return None;
    };
    let word = |p: &Part, w: &str| matches!(p, Part::Word(x) if x.eq_ignore_ascii_case(w));
    let named = |p: &Part| match p {
        Part::Word(s) | Part::Name(s) => Some(s.clone()),
        _ => None,
    };
    let names = |p: Option<&Part>| -> Vec<String> {
        match p {
            Some(Part::Group(g)) => g
                .split(|x| *x == Part::Comma)
                .filter_map(|x| x.first().and_then(named))
                .collect(),
            _ => vec![],
        }
    };
    let mut out = Shape::default();
    let link = |from: Vec<String>, rest: &[Part]| -> Option<Link> {
        let i = rest.iter().position(|p| word(p, "references"))?;
        Some(Link {
            from_table: table.into(),
            from_columns: from,
            to_table: named(rest.get(i + 1)?)?,
            to_columns: names(rest.get(i + 2)),
        })
    };
    let mut keys = vec![];
    for item in body.split(|x| *x == Part::Comma) {
        let Some(first) = item.first() else { continue };
        let rule = ["constraint", "primary", "unique", "check", "foreign"];
        if rule.iter().any(|w| word(first, w)) {
            if let Some(i) = item.iter().position(|p| word(p, "primary")) {
                keys = names(item.get(i + 2));
            }
            if let Some(i) = item.iter().position(|p| word(p, "foreign")) {
                out.links.extend(link(names(item.get(i + 2)), item));
            }
            continue;
        }
        let name = named(first)?;
        let stop = [
            "constraint",
            "primary",
            "not",
            "null",
            "unique",
            "check",
            "default",
            "collate",
            "references",
            "generated",
            "as",
        ];
        let mut declared = String::new();
        for p in &item[1..] {
            match p {
                Part::Word(w) if stop.iter().any(|s| w.eq_ignore_ascii_case(s)) => break,
                Part::Word(w) | Part::Name(w) => {
                    if !declared.is_empty() {
                        declared.push(' ');
                    }
                    declared += w;
                }
                Part::Group(g) => {
                    let inner: Vec<_> = g
                        .split(|x| *x == Part::Comma)
                        .filter_map(|x| x.first().and_then(named))
                        .collect();
                    declared += &format!("({})", inner.join(","));
                }
                Part::Comma => {}
            }
        }
        let own = item.iter().any(|p| word(p, "primary"));
        if own {
            keys = vec![name.clone()];
        }
        out.links.extend(link(vec![name.clone()], &item[1..]));
        out.columns.push((name, declared, false));
    }
    for (i, c) in out.columns.iter_mut().enumerate() {
        c.2 = keys.iter().any(|k| k.eq_ignore_ascii_case(&c.0));
        if c.2 && keys.len() == 1 && c.1.eq_ignore_ascii_case("integer") {
            out.rowid = Some(i);
        }
    }
    Some(out)
}

/// Every table, up to `most` rows in all. The second answer names tables that could not be read.
#[cfg(test)]
pub fn read(b: &[u8], most: usize) -> Res<(Database, Vec<String>)> {
    let mut tables = vec![];
    let (links, left_out) = each(b, most, &mut |t| tables.push(t))?;
    let db = Database {
        tables,
        declared_links: links,
    };
    Ok((db, left_out))
}
/// One table after another; the links and the tables that cannot be read come at the end.
pub fn each(b: &[u8], most: usize, take: &mut dyn FnMut(Table)) -> Res<(Vec<Link>, Vec<String>)> {
    let f = File::open(b)?;
    let mut found = vec![];
    f.rows(1, &mut |_, r| {
        let c = f.record(r)?;
        if let [Cell::Text(t), Cell::Text(name), _, Cell::Int(root), Cell::Text(sql), ..] = &c[..] {
            if t == "table" && !name.starts_with("sqlite_") && *root > 0 {
                found.push((name.clone(), *root as usize, sql.clone()));
            }
        }
        Ok(())
    })?;
    let mut links: Vec<Link> = vec![];
    let mut keys: Vec<(String, Vec<String>)> = vec![];
    let mut left_out = vec![];
    let mut rows = 0;
    for (name, root, sql) in found {
        let Some(shape) = shape(&name, &sql) else {
            left_out.push(name);
            continue;
        };
        let mut columns: Vec<Filler> = shape
            .columns
            .iter()
            .map(|(n, d, k)| Filler::new(n, d, kind_of(d), *k))
            .collect();
        let mut n = 0;
        f.rows(root, &mut |id, r| {
            rows += 1;
            if rows > most {
                return Err(format!("this file holds more than {most} rows, too many for a page in the browser; the installed app reads it"));
            }
            n += 1;
            let mut cells = f.record(r)?.into_iter();
            for (i, c) in columns.iter_mut().enumerate() {
                match cells.next().unwrap_or(Cell::Null) {
                    Cell::Null if shape.rowid == Some(i) => c.int(id),
                    Cell::Null => c.put(model::Value::Null),
                    Cell::Int(x) => c.int(x),
                    Cell::Num(x) => c.num(x),
                    Cell::Text(s) => c.text(&s),
                    Cell::Blob => c.text("(file)"),
                }
            }
            Ok(())
        })
        .map_err(|e| format!("{name}: {e}"))?;
        let t = Table {
            name,
            columns: columns.into_iter().map(Filler::done).collect(),
            rows: n,
        };
        let key = t.columns.iter().filter(|c| c.primary_key);
        keys.push((t.name.clone(), key.map(|c| c.name.clone()).collect()));
        links.extend(shape.links);
        take(t);
    }
    // `REFERENCES party` without columns means its primary key.
    for l in links.iter_mut().filter(|l| l.to_columns.is_empty()) {
        let t = keys.iter().find(|t| t.0.eq_ignore_ascii_case(&l.to_table));
        l.to_columns = t.map(|t| t.1.clone()).unwrap_or_default();
    }
    links.retain(|l| l.to_columns.len() == l.from_columns.len());
    Ok((links, left_out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::Value;

    fn file(sql: &str) -> Vec<u8> {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("report-engine-{}-{n}.db", std::process::id()));
        let _ = std::fs::remove_file(&p);
        rusqlite::Connection::open(&p)
            .unwrap()
            .execute_batch(sql)
            .unwrap();
        let b = std::fs::read(&p).unwrap();
        std::fs::remove_file(&p).unwrap();
        b
    }
    const MANY: &str =
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 5000) ";

    #[test]
    fn reads_what_sqlite_wrote() {
        for page in [512, 4096, 65536] {
            let b = file(&format!(
                "PRAGMA page_size = {page};
                CREATE TABLE party(code INTEGER PRIMARY KEY, title TEXT);
                CREATE TABLE \"bill head\" (id INTEGER PRIMARY KEY AUTOINCREMENT, -- a note, with a comma
                    no VARCHAR(10) NOT NULL UNIQUE, made DATE, amount DECIMAL(12, 2) DEFAULT (0),
                    party INTEGER REFERENCES party, big TEXT, pic BLOB, CHECK (amount <> -1));
                INSERT INTO party VALUES(1, 'Ünal'), (2, 'Bo');
                {MANY} INSERT INTO \"bill head\" SELECT i * 3, 'B' || i, date('2026-01-01', '+' || (i % 90) || ' days'),
                    i * 1.25 - 300, CASE WHEN i % 7 THEN i % 2 + 1 END, substr(replace(hex(zeroblob(i)), '00', 'xy'), 1, i), x'00ff' FROM n;
                DELETE FROM \"bill head\" WHERE id = 6;
                CREATE INDEX x ON \"bill head\"(made); CREATE VIEW v AS SELECT 1;
                CREATE TABLE odd(a TEXT PRIMARY KEY, b) WITHOUT ROWID;"
            ));
            let (db, left) = read(&b, 100_000).unwrap();
            assert_eq!(left, ["odd"]);
            let t = db.tables.iter().find(|t| t.name == "bill head").unwrap();
            assert_eq!(t.rows, 4999);
            let names: Vec<_> = t.columns.iter().map(|c| c.name.as_str()).collect();
            assert_eq!(names, ["id", "no", "made", "amount", "party", "big", "pic"]);
            assert_eq!(t.columns[0].cells[4998], Value::Int(15000));
            assert_eq!(t.columns[1].cells[1], Value::text("B3"));
            assert_eq!(
                t.columns[2].cells[0],
                Value::Date(chrono::NaiveDate::from_ymd_opt(2026, 1, 2).unwrap())
            );
            assert_eq!(t.columns[3].cells[0].as_f64(), Some(-298.75));
            assert!(t.columns[4].cells.iter().any(|v| v.is_blank()));
            let Value::Text(long) = &t.columns[5].cells[4998] else {
                panic!()
            };
            assert_eq!((long.len(), &long[..4]), (5000, "xyxy"));
            assert_eq!(db.declared_links.len(), 1);
            assert_eq!(db.declared_links[0].to_columns, ["code"]);
            assert!(read(&b, 1000).unwrap_err().contains("too many"));
        }
    }
    #[test]
    fn reads_utf16_and_columns_added_later() {
        let b = file("PRAGMA encoding = 'UTF-16le'; CREATE TABLE t(a TEXT); INSERT INTO t VALUES('नमस्ते'); ALTER TABLE t ADD COLUMN b INTEGER; INSERT INTO t VALUES('x', -70000);");
        let (db, _) = read(&b, 10).unwrap();
        assert_eq!(db.tables[0].columns[0].cells[0], Value::text("नमस्ते"));
        assert_eq!(
            db.tables[0].columns[1].cells,
            [Value::Null, Value::Int(-70000)]
        );
    }
    #[test]
    fn a_broken_file_is_an_error_not_a_fault() {
        let b = file(&format!(
            "CREATE TABLE t(a TEXT, b REAL); {MANY} INSERT INTO t SELECT 'v' || i, i FROM n;"
        ));
        for cut in [0, 15, 99, 100, 101, 4095, 4096, 5000, b.len() - 1] {
            let _ = read(&b[..cut], 1_000_000);
        }
        let mut seed = 7u64;
        for _ in 0..3000 {
            let mut x = b[..b.len().min(40_000)].to_vec();
            for _ in 0..4 {
                seed = seed
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                let at = (seed >> 33) as usize % x.len();
                x[if seed & 1 == 0 { at } else { at % 200 }] = (seed >> 20) as u8;
            }
            let _ = read(&x, 100_000);
        }
    }
}
