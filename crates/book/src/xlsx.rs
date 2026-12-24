//! .xlsx parts to cells.
use crate::xml::{Kind, Scan, Tag};
use crate::{formula, typed, Book, Format, Raw, Row, Sheet, Style};
use model::Value;
use std::collections::HashMap;
use std::io::{Cursor, Read};

pub(crate) type Zip<'a> = zip::ZipArchive<Cursor<&'a [u8]>>;

pub(crate) fn is_binary(bytes: &[u8]) -> bool {
    zip::ZipArchive::new(Cursor::new(bytes))
        .is_ok_and(|z| z.index_for_name("xl/workbook.bin").is_some())
}
pub(crate) fn part(z: &mut Zip, name: &str) -> Option<String> {
    let name = name.trim_start_matches('/');
    let i = z.index_for_name(name).or_else(|| {
        (0..z.len()).find(|i| {
            z.name_for_index(*i)
                .is_some_and(|n| n.is_ok_and(|n| n.eq_ignore_ascii_case(name)))
        })
    })?;
    let mut b = vec![];
    z.by_index(i).ok()?.take(1 << 30).read_to_end(&mut b).ok()?;
    if b.starts_with(&[0xFF, 0xFE]) || b.starts_with(&[0xFE, 0xFF]) {
        let le = b[0] == 0xFF;
        let u: Vec<u16> = b[2..]
            .chunks_exact(2)
            .map(|p| {
                if le {
                    u16::from_le_bytes([p[0], p[1]])
                } else {
                    u16::from_be_bytes([p[0], p[1]])
                }
            })
            .collect();
        return Some(String::from_utf16_lossy(&u));
    }
    Some(
        String::from_utf8(b).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()),
    )
}
/// `xl/worksheets` + `../tables/table1.xml`
pub(crate) fn resolve(dir: &str, target: &str) -> String {
    if let Some(t) = target.strip_prefix('/') {
        return t.to_string();
    }
    let mut v: Vec<&str> = dir.split('/').filter(|s| !s.is_empty()).collect();
    for p in target.split('/') {
        match p {
            ".." => {
                v.pop();
            }
            "." | "" => {}
            p => v.push(p),
        }
    }
    v.join("/")
}
pub(crate) struct Rel {
    pub id: String,
    pub kind: String,
    pub target: String,
}
/// The relations of a part, targets as full names.
pub(crate) fn rels(z: &mut Zip, of: &str) -> Vec<Rel> {
    let (dir, file) = of.rsplit_once('/').unwrap_or(("", of));
    let name = if dir.is_empty() {
        format!("_rels/{file}.rels")
    } else {
        format!("{dir}/_rels/{file}.rels")
    };
    let Some(x) = part(z, &name) else {
        return vec![];
    };
    Scan::new(&x)
        .filter(|t| t.name == "Relationship" && t.kind != Kind::Close)
        .filter_map(|t| {
            let outside = t.attr("TargetMode").as_deref() == Some("External");
            let target = t.attr("Target")?;
            Some(Rel {
                id: t.attr("Id")?.into_owned(),
                kind: t.attr("Type")?.rsplit('/').next()?.to_string(),
                target: if outside {
                    target.into_owned()
                } else {
                    resolve(dir, &target)
                },
            })
        })
        .collect()
}
pub(crate) fn workbook_part(z: &mut Zip) -> String {
    rels(z, "")
        .into_iter()
        .find(|r| r.kind == "officeDocument")
        .map_or("xl/workbook.xml".into(), |r| r.target)
}
pub(crate) struct Head {
    /// name, part, hidden
    pub sheets: Vec<(String, String, bool)>,
    pub from1904: bool,
    pub part: String,
    pub xml: String,
    pub rels: Vec<Rel>,
}
pub(crate) fn head(z: &mut Zip) -> Result<Head, String> {
    let wb = workbook_part(z);
    let x = part(z, &wb).ok_or("This is not an Excel workbook, or it is damaged.")?;
    let rs = rels(z, &wb);
    let mut h = Head {
        sheets: vec![],
        from1904: false,
        part: wb,
        xml: String::new(),
        rels: vec![],
    };
    for t in Scan::new(&x) {
        if t.kind == Kind::Close {
            continue;
        }
        if t.name == "workbookPr" {
            h.from1904 = t.flag("date1904");
        } else if t.name == "sheet" {
            let id = crate::xml::attrs(t.attrs)
                .find(|(n, _)| n.ends_with(":id") || *n == "id")
                .map(|x| x.1.to_string());
            if let Some(r) = rs
                .iter()
                .find(|r| Some(&r.id) == id.as_ref() && r.kind == "worksheet")
            {
                let hidden = t.attr("state").is_some_and(|s| s != "visible");
                h.sheets.push((
                    t.attr("name").unwrap_or_default().into_owned(),
                    r.target.clone(),
                    hidden,
                ));
            }
        }
    }
    h.xml = x;
    h.rels = rs;
    Ok(h)
}
/// The text of the element `t` just opened, without phonetic hints.
fn rich(s: &mut Scan, close: &str) -> String {
    let mut out = String::new();
    let mut skip = false;
    while let Some(t) = s.next() {
        match (t.kind, t.name) {
            (Kind::Close, n) if n == close => break,
            (Kind::Open, "rPh") => skip = true,
            (Kind::Close, "rPh") => skip = false,
            (Kind::Open, "t") if !skip => out.push_str(&s.text()),
            _ => {}
        }
    }
    out
}
pub(crate) fn strings(x: &str) -> Vec<Value> {
    let mut s = Scan::new(x);
    let mut v = vec![];
    while let Some(t) = s.next() {
        match (t.kind, t.name) {
            (Kind::Open, "si") => v.push(Value::text(rich(&mut s, "si"))),
            (Kind::Empty, "si") => v.push(Value::text("")),
            _ => {}
        }
    }
    v
}

pub(crate) fn format(code: &str) -> Format {
    let first = code.split(';').next().unwrap_or(code);
    let mut plain = String::new();
    let mut it = first.chars();
    let mut elapsed = false;
    while let Some(c) = it.next() {
        match c {
            '"' => {
                it.by_ref().find(|c| *c == '"');
            }
            '\\' | '_' | '*' => {
                it.next();
            }
            '[' => {
                let s: String = it.by_ref().take_while(|c| *c != ']').collect();
                elapsed |= matches!(
                    s.to_ascii_lowercase().as_str(),
                    "h" | "hh" | "m" | "mm" | "s" | "ss"
                );
            }
            c => plain.push(c.to_ascii_lowercase()),
        }
    }
    if elapsed {
        return Format::Time;
    }
    if plain.trim() == "@" {
        return Format::Text;
    }
    if plain.contains("general") || plain.trim().is_empty() {
        return Format::General;
    }
    let plain = plain.replace("am/pm", "h").replace("a/p", "h");
    let has = |s: &str| plain.chars().any(|c| s.contains(c));
    if !has("0#?") || has("ydh") {
        if has("ydm") && !(has("hs") && !has("yd")) {
            return if has("h") {
                Format::DateTime
            } else {
                Format::Date
            };
        }
        if has("hs") {
            return Format::Time;
        }
    }
    let decimals = plain.split_once('.').map_or(0, |(_, d)| {
        d.chars().take_while(|c| "0#?".contains(*c)).count()
    });
    Format::Number {
        decimals: decimals.min(30) as u8,
        percent: plain.contains('%'),
    }
}
fn builtin(id: u32) -> Format {
    let n = |decimals, percent| Format::Number { decimals, percent };
    match id {
        1 | 3 | 5 | 6 | 37 | 38 | 41 | 42 => n(0, false),
        2 | 4 | 7 | 8 | 39 | 40 | 43 | 44 => n(2, false),
        9 => n(0, true),
        10 => n(2, true),
        14..=17 | 27..=31 | 36 | 50..=54 | 57 | 58 => Format::Date,
        22 => Format::DateTime,
        18..=21 | 32..=35 | 45..=47 | 55 | 56 => Format::Time,
        49 => Format::Text,
        _ => Format::General,
    }
}
pub(crate) fn styles(x: &str) -> Vec<Style> {
    let mut codes: HashMap<u32, Format> = HashMap::new();
    let (mut bold, mut solid, mut out) = (vec![], vec![], vec![]);
    let mut inside = "";
    for t in Scan::new(x) {
        match (t.kind, t.name) {
            (
                Kind::Open,
                n @ ("fonts" | "fills" | "cellXfs" | "cellStyleXfs" | "dxfs" | "borders"
                | "numFmts"),
            ) => inside = n,
            (
                Kind::Close,
                "fonts" | "fills" | "cellXfs" | "cellStyleXfs" | "dxfs" | "borders" | "numFmts",
            ) => inside = "",
            (Kind::Open | Kind::Empty, n) => match (inside, n) {
                ("numFmts", "numFmt") => {
                    if let (Some(id), Some(c)) = (t.num("numFmtId"), t.attr("formatCode")) {
                        codes.insert(id, format(&c));
                    }
                }
                ("fonts", "font") => bold.push(false),
                ("fonts", "b") => {
                    if let Some(b) = bold.last_mut() {
                        *b = !matches!(t.attr("val").as_deref(), Some("0") | Some("false"));
                    }
                }
                ("fills", "fill") => solid.push(false),
                ("fills", "patternFill") => {
                    if let Some(f) = solid.last_mut() {
                        *f = !matches!(
                            t.attr("patternType").as_deref(),
                            None | Some("none") | Some("gray125")
                        );
                    }
                }
                ("fills", "gradientFill") => {
                    if let Some(f) = solid.last_mut() {
                        *f = true;
                    }
                }
                ("cellXfs", "xf") => {
                    let id = t.num("numFmtId").unwrap_or(0);
                    let fill = t.num("fillId").unwrap_or(0);
                    out.push(Style {
                        format: codes.get(&id).copied().unwrap_or_else(|| builtin(id)),
                        bold: bold
                            .get(t.num("fontId").unwrap_or(0) as usize)
                            .copied()
                            .unwrap_or(false),
                        fill: if solid.get(fill as usize).copied().unwrap_or(false) {
                            fill
                        } else {
                            0
                        },
                    });
                }
                _ => {}
            },
            _ => {}
        }
    }
    out
}

/// `<c>` in raw form, before its number is given a type.
struct Shared {
    at: (u32, u32),
    text: String,
}
pub(crate) fn sheet(x: &str, strings: &[Value], styles: &[Style], from1904: bool) -> Sheet {
    let mut out = Sheet::default();
    let mut s = Scan::new(x);
    let mut shared: HashMap<u32, Shared> = HashMap::new();
    let mut arrays: Vec<([u32; 4], String)> = vec![];
    let (mut next_row, mut next_col) = (0u32, 0u32);
    let mut row = Row::default();
    while let Some(t) = s.next() {
        match (t.kind, t.name) {
            (Kind::Open, "row") => {
                row = Row {
                    r: t.num("r").map_or(next_row, |r| r.saturating_sub(1)),
                    cells: vec![],
                };
                next_row = row.r + 1;
                next_col = 0;
            }
            (Kind::Empty, "row") => {
                next_row = t.num("r").map_or(next_row, |r| r.saturating_sub(1)) + 1
            }
            (Kind::Close, "row") => {
                if !row.cells.is_empty() {
                    out.rows.push(std::mem::take(&mut row));
                }
            }
            (Kind::Open | Kind::Empty, "c") => {
                let c = t
                    .attr("r")
                    .and_then(|a| formula::parse_a1(&a))
                    .map_or(next_col, |(_, c)| c);
                next_col = c + 1;
                if t.kind == Kind::Empty {
                    continue;
                }
                if let Some(cell) = cell(
                    &mut s,
                    t,
                    (row.r, c),
                    strings,
                    styles,
                    from1904,
                    &mut shared,
                    &mut arrays,
                ) {
                    row.cells.push(cell);
                }
            }
            (Kind::Open | Kind::Empty, "mergeCell") => {
                if let Some(m) = t.attr("ref").and_then(|r| formula::parse_range(&r)) {
                    out.merges.push(m);
                }
            }
            (Kind::Open | Kind::Empty, "autoFilter") => {
                if let Some(m) = t.attr("ref").and_then(|r| formula::parse_range(&r)) {
                    out.known.push((m, false));
                }
            }
            _ => {}
        }
    }
    out.finish();
    // cells inside a many-cell array formula hold only a value
    for (area, text) in arrays {
        for r in area[0]..=area[2].min(area[0] + 200_000) {
            let Some(i) = out.index.get(&r) else { continue };
            for x in &mut out.rows[*i].cells {
                if x.c >= area[1] && x.c <= area[3] {
                    x.formula = Some(formula::array_element(&text, area, r, x.c).into());
                }
            }
        }
    }
    out
}
#[allow(clippy::too_many_arguments)]
fn cell(
    s: &mut Scan,
    tag: Tag,
    at: (u32, u32),
    strings: &[Value],
    styles: &[Style],
    from1904: bool,
    shared: &mut HashMap<u32, Shared>,
    arrays: &mut Vec<([u32; 4], String)>,
) -> Option<Raw> {
    let kind = tag.attr("t").unwrap_or_default();
    let style = tag.num("s").unwrap_or(0);
    let mut value = Value::Null;
    let mut form: Option<String> = None;
    while let Some(t) = s.next() {
        match (t.kind, t.name) {
            (Kind::Close, "c") => break,
            (Kind::Open, "is") => value = Value::text(rich(s, "is")),
            (Kind::Open | Kind::Empty, "f") => {
                let text = if t.kind == Kind::Open {
                    s.text().into_owned()
                } else {
                    String::new()
                };
                let si = t.num("si");
                match t.attr("t").as_deref() {
                    Some("shared") if text.is_empty() => {
                        form = si.and_then(|i| shared.get(&i)).map(|m| {
                            formula::shift(
                                &m.text,
                                at.0 as i64 - m.at.0 as i64,
                                at.1 as i64 - m.at.1 as i64,
                            )
                        });
                    }
                    Some("dataTable") => {}
                    k => {
                        if let (Some("shared"), Some(i)) = (k, si) {
                            shared.insert(
                                i,
                                Shared {
                                    at,
                                    text: text.clone(),
                                },
                            );
                        }
                        if let (Some("array"), Some(a)) =
                            (k, t.attr("ref").and_then(|r| formula::parse_range(&r)))
                        {
                            if a[0] != a[2] || a[1] != a[3] {
                                arrays.push((a, text.clone()));
                            }
                        }
                        form = Some(text).filter(|f| !f.is_empty());
                    }
                }
            }
            (Kind::Open, "v") => {
                let v = s.text();
                value = match kind.as_ref() {
                    "s" => v
                        .trim()
                        .parse::<usize>()
                        .ok()
                        .and_then(|i| strings.get(i))
                        .cloned()
                        .unwrap_or_default(),
                    "str" | "e" => Value::text(v.as_ref()),
                    "b" => Value::Bool(v.trim() == "1" || v.trim() == "true"),
                    "d" => crate::text::iso(v.trim()).unwrap_or_else(|| Value::text(v.as_ref())),
                    _ => match v.trim().parse::<f64>() {
                        Ok(n) => typed(
                            n,
                            styles
                                .get(style as usize)
                                .map_or(Format::General, |s| s.format),
                            from1904,
                        ),
                        Err(_) => Value::Null,
                    },
                };
            }
            _ => {}
        }
    }
    if let Value::Text(t) = &value {
        if t.is_empty() {
            value = Value::Null;
        }
    }
    if value == Value::Null && form.is_none() {
        return None;
    }
    Some(Raw {
        c: at.1,
        value,
        formula: form.map(Into::into),
        style,
    })
}

pub(crate) fn read(bytes: &[u8]) -> Result<Book, String> {
    let mut z = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|_| "This is not an Excel workbook, or it is damaged.".to_string())?;
    let h = head(&mut z)?;
    let find = |k: &str| {
        h.rels
            .iter()
            .find(|r| r.kind == k)
            .map(|r| r.target.clone())
    };
    let strs = find("sharedStrings")
        .and_then(|p| part(&mut z, &p))
        .map_or(vec![], |x| strings(&x));
    let styles = find("styles")
        .and_then(|p| part(&mut z, &p))
        .map_or(vec![], |x| styles(&x));
    let mut book = Book::default();
    for (name, p, hidden) in &h.sheets {
        let Some(x) = part(&mut z, p) else {
            book.problem = Some(format!("The sheet {name} could not be read."));
            continue;
        };
        let mut sh = sheet(&x, &strs, &styles, h.from1904);
        drop(x);
        for r in rels(&mut z, p).into_iter().filter(|r| r.kind == "table") {
            let Some(x) = part(&mut z, &r.target) else {
                continue;
            };
            if let Some(t) = Scan::new(&x).find(|t| t.name == "table") {
                if let (Some(a), true) = (
                    t.attr("ref").and_then(|r| formula::parse_range(&r)),
                    t.attr("headerRowCount").as_deref() != Some("0"),
                ) {
                    sh.known.push((a, t.num("totalsRowCount").unwrap_or(0) > 0));
                }
            }
        }
        sh.name = name.clone();
        sh.hidden = *hidden;
        book.sheets.push(sh);
    }
    book.styles = styles;
    book.saved = part(&mut z, "docProps/core.xml").and_then(|x| {
        let mut s = Scan::new(&x);
        let mut y = None;
        while let Some(t) = s.next() {
            if t.kind == Kind::Open && (t.name == "modified" || t.name == "created") {
                y = y.max(s.text().get(..4).and_then(|y| y.parse().ok()));
            }
        }
        y
    });
    Ok(book)
}
