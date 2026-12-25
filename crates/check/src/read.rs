//! The parts of an .xlsx file as plain grids: what is typed, what is a formula, what is hidden or merged.
use crate::refs;
use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Cursor, Read};

#[derive(Clone, Debug, Default, PartialEq)]
pub enum V {
    #[default]
    None,
    Num(f64),
    Text(String),
    Bool(bool),
    Error(String),
}
impl V {
    pub fn blank(&self) -> bool {
        match self {
            V::None => true,
            V::Text(t) => t.trim().is_empty(),
            _ => false,
        }
    }
    pub fn num(&self) -> Option<f64> {
        match self {
            V::Num(n) => Some(*n),
            _ => None,
        }
    }
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cell {
    /// What was typed, or the saved result of the formula.
    pub v: V,
    pub f: Option<String>,
}
impl Cell {
    pub fn empty(&self) -> bool {
        self.f.is_none() && self.v.blank()
    }
    pub fn typed(&self) -> bool {
        self.f.is_none() && !self.v.blank()
    }
}
/// Rows and columns count from 1.
#[derive(Clone, Debug, Default)]
pub struct Grid {
    pub name: String,
    pub rows: BTreeMap<u32, BTreeMap<u32, Cell>>,
    pub hidden: HashSet<u32>,
    /// first row, first column, last row, last column
    pub merges: Vec<[u32; 4]>,
}
static EMPTY: Cell = Cell {
    v: V::None,
    f: None,
};
impl Grid {
    pub fn at(&self, row: u32, col: u32) -> &Cell {
        self.rows
            .get(&row)
            .and_then(|r| r.get(&col))
            .unwrap_or(&EMPTY)
    }
    /// The last row that holds anything.
    pub fn end(&self) -> u32 {
        self.rows.keys().next_back().copied().unwrap_or(0)
    }
    /// The merged cell that covers this one, when it is not its first cell.
    pub fn under(&self, row: u32, col: u32) -> Option<[u32; 4]> {
        self.merges.iter().copied().find(|m| {
            (m[0]..=m[2]).contains(&row)
                && (m[1]..=m[3]).contains(&col)
                && (m[0], m[1]) != (row, col)
        })
    }
}
#[derive(Clone, Debug, Default)]
pub struct Workbook {
    pub sheets: Vec<Grid>,
    /// Days are counted from 1904, as old Macs did.
    pub late: bool,
}
impl Workbook {
    pub fn sheet(&self, name: &str) -> Option<&Grid> {
        self.sheets.iter().find(|s| s.name == name)
    }
}

type Zip<'a> = zip::ZipArchive<Cursor<&'a [u8]>>;
fn part(z: &mut Zip, name: &str) -> Option<String> {
    let name = name.trim_start_matches('/');
    let real = z
        .file_names()
        .flatten()
        .find(|n| n.eq_ignore_ascii_case(name))?
        .into_owned();
    let mut b = vec![];
    z.by_name(&real)
        .ok()?
        .take(1 << 30)
        .read_to_end(&mut b)
        .ok()?;
    let wide = |f: fn([u8; 2]) -> u16| -> Vec<u16> {
        b[2..].chunks_exact(2).map(|p| f([p[0], p[1]])).collect()
    };
    Some(if b.starts_with(&[0xFF, 0xFE]) {
        String::from_utf16_lossy(&wide(u16::from_le_bytes))
    } else if b.starts_with(&[0xFE, 0xFF]) {
        String::from_utf16_lossy(&wide(u16::from_be_bytes))
    } else {
        String::from_utf8_lossy(&b)
            .trim_start_matches('\u{feff}')
            .to_string()
    })
}
fn attr(e: &BytesStart, name: &str) -> Option<String> {
    e.attributes().with_checks(false).flatten().find_map(|a| {
        let ours = a.key.as_ref() == name
            || (name == "id" && a.key.local_name().as_ref() == "id" && a.key.prefix().is_some());
        ours.then(|| {
            let raw = a.value.to_string();
            quick_xml::escape::unescape(&raw).map_or(raw.clone(), |x| x.into_owned())
        })
    })
}
fn yes(e: &BytesStart, name: &str) -> bool {
    attr(e, name).is_some_and(|v| v == "1" || v == "true")
}
/// `_x000D_` is how the file writes a character XML cannot hold.
fn plain(s: String) -> String {
    if !s.contains("_x") {
        return s;
    }
    let mut out = String::new();
    let mut rest = s.as_str();
    while let Some(i) = rest.find("_x") {
        out.push_str(&rest[..i]);
        let code = rest
            .get(i + 2..i + 6)
            .and_then(|h| u32::from_str_radix(h, 16).ok());
        match code.and_then(char::from_u32) {
            Some(c) if rest[i + 6..].starts_with('_') => {
                out.push(c);
                rest = &rest[i + 7..];
            }
            _ => {
                out.push_str("_x");
                rest = &rest[i + 2..];
            }
        }
    }
    out + rest
}
/// Everything written between tags, joined; entities put back.
fn text_of(ev: &Event, into: &mut String) {
    match ev {
        Event::Text(t) => into.push_str(t.as_ref()),
        Event::CData(t) => into.push_str(t.as_ref()),
        Event::GeneralRef(r) => {
            let raw = format!("&{};", r.as_ref());
            match quick_xml::escape::unescape(&raw) {
                Ok(x) => into.push_str(&x),
                Err(_) => into.push_str(&raw),
            }
        }
        _ => {}
    }
}
fn relations(z: &mut Zip, of: &str) -> HashMap<String, (String, String)> {
    let (dir, file) = of.rsplit_once('/').unwrap_or(("", of));
    let Some(x) = part(z, &format!("{dir}/_rels/{file}.rels")) else {
        return HashMap::new();
    };
    let mut out = HashMap::new();
    let mut r = Reader::from_str(&x);
    while let Ok(ev) = r.read_event() {
        match ev {
            Event::Eof => break,
            Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == "Relationship" => {
                if let (Some(id), Some(t), Some(k)) =
                    (attr(&e, "Id"), attr(&e, "Target"), attr(&e, "Type"))
                {
                    let t = if let Some(t) = t.strip_prefix('/') {
                        t.to_string()
                    } else {
                        let mut v: Vec<&str> = dir.split('/').filter(|x| !x.is_empty()).collect();
                        for p in t.split('/') {
                            if p == ".." {
                                v.pop();
                            } else if p != "." {
                                v.push(p);
                            }
                        }
                        v.join("/")
                    };
                    out.insert(id, (k.rsplit('/').next().unwrap_or("").to_string(), t));
                }
            }
            _ => {}
        }
    }
    out
}
fn strings(x: &str) -> Vec<String> {
    let mut out = vec![];
    let (mut now, mut on, mut skip) = (String::new(), false, false);
    let mut r = Reader::from_str(x);
    while let Ok(ev) = r.read_event() {
        match &ev {
            Event::Eof => break,
            Event::Start(e) => match e.local_name().as_ref() {
                "si" => now.clear(),
                "t" => on = !skip,
                "rPh" => skip = true,
                _ => {}
            },
            Event::Empty(e) if e.local_name().as_ref() == "si" => out.push(String::new()),
            Event::End(e) => match e.local_name().as_ref() {
                "si" => out.push(plain(std::mem::take(&mut now))),
                "t" => on = false,
                "rPh" => skip = false,
                _ => {}
            },
            ev if on => text_of(ev, &mut now),
            _ => {}
        }
    }
    out
}
fn grid(x: &str, name: String, words: &[String]) -> Result<Grid, String> {
    let mut g = Grid {
        name,
        ..Grid::default()
    };
    let bad = |e: quick_xml::Error| format!("a sheet is not well formed ({e})");
    let mut shared: HashMap<String, (u32, u32, String)> = HashMap::new();
    let (mut row, mut col) = (0u32, 0u32);
    let (mut kind, mut v, mut f) = (String::new(), None::<String>, None::<String>);
    let (mut si, mut on) = (None::<String>, 0u8);
    let mut r = Reader::from_str(x);
    loop {
        let ev = r.read_event().map_err(bad)?;
        let empty = matches!(ev, Event::Empty(_));
        match &ev {
            Event::Eof => break,
            Event::Start(e) | Event::Empty(e) => match e.local_name().as_ref() {
                "row" => {
                    row = attr(e, "r").and_then(|r| r.parse().ok()).unwrap_or(row + 1);
                    col = 0;
                    let flat = attr(e, "ht").and_then(|h| h.parse::<f64>().ok()) == Some(0.0);
                    if yes(e, "hidden") || flat {
                        g.hidden.insert(row);
                    }
                }
                "c" => {
                    (row, col) = attr(e, "r")
                        .and_then(|a| refs::cell(&a))
                        .unwrap_or((row, col + 1));
                    kind = attr(e, "t").unwrap_or_default();
                    (v, f, si) = (None, None, None);
                }
                "v" if !empty => (v, on) = (Some(String::new()), 1),
                "t" if !empty && kind == "inlineStr" => {
                    v.get_or_insert_default();
                    on = 1;
                }
                "f" => {
                    // The other cells of an array or a data table hold only a result.
                    if attr(e, "t").as_deref() == Some("shared") {
                        si = attr(e, "si");
                    }
                    f = Some(String::new());
                    on = if empty { 0 } else { 2 };
                }
                "mergeCell" => {
                    let area = attr(e, "ref").unwrap_or_default();
                    if let Some((a, b)) = area.split_once(':') {
                        if let (Some(a), Some(b)) = (refs::cell(a), refs::cell(b)) {
                            g.merges.push([a.0, a.1, b.0, b.1]);
                        }
                    }
                }
                _ => {}
            },
            Event::End(e) => match e.local_name().as_ref() {
                "v" | "t" | "f" => on = 0,
                "c" => {
                    let mut c = Cell::default();
                    if let Some(own) = f.take() {
                        let whole = match &si {
                            Some(si) if !own.is_empty() => {
                                shared.insert(si.clone(), (row, col, own.clone()));
                                own
                            }
                            Some(si) => shared.get(si).map_or(String::new(), |(r, c, f)| {
                                refs::moved(f, row as i64 - *r as i64, col as i64 - *c as i64)
                            }),
                            None => own,
                        };
                        c.f = Some(whole);
                    }
                    if let Some(t) = v.take() {
                        c.v = match kind.as_str() {
                            "s" => t
                                .trim()
                                .parse::<usize>()
                                .ok()
                                .and_then(|i| words.get(i))
                                .map(|s| V::Text(s.clone()))
                                .ok_or("a cell points at a text that is not in the file")?,
                            "str" | "inlineStr" => V::Text(plain(t)),
                            "b" => V::Bool(t.trim() == "1"),
                            "e" => V::Error(t),
                            "d" => V::Text(t),
                            _ if t.trim().is_empty() => V::None,
                            _ => V::Num(
                                t.trim()
                                    .parse()
                                    .map_err(|_| "a number in a cell cannot be read")?,
                            ),
                        };
                    }
                    if c.f.is_some() || c.v != V::None {
                        g.rows.entry(row).or_default().insert(col, c);
                    }
                }
                _ => {}
            },
            ev => match on {
                1 => text_of(ev, v.get_or_insert_default()),
                2 => text_of(ev, f.get_or_insert_default()),
                _ => {}
            },
        }
    }
    Ok(g)
}
pub fn workbook(bytes: &[u8]) -> Result<Workbook, String> {
    let mut z = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|_| "it is not a whole Excel file".to_string())?;
    let main = relations(&mut z, "")
        .into_values()
        .find(|r| r.0 == "officeDocument")
        .map_or("xl/workbook.xml".to_string(), |r| r.1);
    let x = part(&mut z, &main).ok_or("the list of sheets is missing")?;
    let rel = relations(&mut z, &main);
    let words = rel
        .values()
        .find(|r| r.0 == "sharedStrings")
        .and_then(|r| part(&mut z, &r.1))
        .map_or(vec![], |x| strings(&x));
    let mut list = vec![];
    let mut late = false;
    let mut r = Reader::from_str(&x);
    loop {
        match r.read_event().map_err(|e| e.to_string())? {
            Event::Eof => break,
            Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == "workbookPr" => {
                late = attr(&e, "date1904").is_some_and(|v| v == "1" || v == "true");
            }
            Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == "sheet" => {
                list.push((
                    attr(&e, "name").unwrap_or_default(),
                    attr(&e, "id").unwrap_or_default(),
                ));
            }
            _ => {}
        }
    }
    let mut out = Workbook {
        late,
        ..Workbook::default()
    };
    for (name, id) in list {
        let Some((kind, target)) = rel.get(&id) else {
            return Err(format!("the sheet “{name}” is missing"));
        };
        if kind != "worksheet" {
            continue;
        }
        let x = part(&mut z, target).ok_or_else(|| format!("the sheet “{name}” is missing"))?;
        out.sheets.push(grid(&x, name, &words)?);
    }
    Ok(out)
}
