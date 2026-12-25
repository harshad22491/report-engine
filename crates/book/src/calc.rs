//! The saved results of formulas after rows were added. Excel works them out when it opens the file, but a phone or
//! mail preview shows what is saved. So every formula that depends on a changed cell gets its right result here,
//! and one that cannot be worked out for certain loses its old one.
use crate::formula::{self, End, Part};
use crate::grid::{formula_of, sheet_of, CellX, SheetX};
use crate::pack::Pack;
use crate::text::{readings, MONTHS};
use crate::xml::{escape, Kind, Scan};
use chrono::{Datelike, NaiveDate};
use model::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Cells the writer changed, by the part of their sheet. `true`: a formula that was given its result.
#[derive(Default)]
pub(crate) struct Touched {
    pub cells: BTreeMap<String, BTreeMap<(u32, u32), bool>>,
    /// Sheets that were added: everything on them is new.
    pub new: BTreeSet<String>,
    /// The same sheets, with what each was made from.
    pub copied: Vec<crate::dress::Copied>,
    /// In plain words, what could not be worked out.
    pub notes: Vec<String>,
}

type Area = [u32; 4];
const ROWS: u32 = 1_048_575;
const COLS: u32 = 16_383;
/// Cells looked at in all, before the rest is left to Excel.
const BUDGET: u64 = 150_000_000;

#[derive(Clone, Debug, PartialEq)]
enum V {
    Blank,
    Num(f64),
    Str(String),
    Bool(bool),
    Err(String),
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Stop {
    /// Not something worked out here.
    Unknown,
    /// A long chain: again when the cells before it are done.
    Later,
}
type Got<T> = Result<T, Stop>;

#[derive(Clone, Debug)]
enum Ex {
    Val(V),
    Miss,
    Ref(usize, Area),
    Neg(Box<Ex>),
    Pct(Box<Ex>),
    Bin(&'static str, Box<Ex>, Box<Ex>),
    Call(String, Vec<Ex>),
    /// Something only Excel can work out, and the cells it looks at.
    Other(Vec<(usize, Area)>),
}

struct Cell {
    v: V,
    f: Option<usize>,
}
struct Form {
    sheet: usize,
    r: u32,
    c: u32,
    ex: Ex,
    given: bool,
    dirty: bool,
    saved: bool,
}
struct TableX {
    name: String,
    sheet: usize,
    area: Area,
    head: u32,
    totals: u32,
    cols: Vec<String>,
}
struct Names {
    sheets: Vec<String>,
    names: HashMap<String, String>,
    tables: Vec<TableX>,
}
struct Calc {
    /// Per sheet: column, then row.
    cells: Vec<BTreeMap<u32, BTreeMap<u32, Cell>>>,
    hidden: Vec<bool>,
    forms: Vec<Form>,
    done: Vec<Option<Got<V>>>,
    busy: Vec<bool>,
    left: u64,
    from1904: bool,
}

pub(crate) fn refresh(bytes: &[u8], touched: &Touched) -> Result<Vec<u8>, String> {
    let mut pack = Pack::open(bytes)?;
    let head = crate::xlsx::head(&mut pack.zip)?;
    let rels = pack.rels(&head.part);
    let shared = rels
        .iter()
        .find(|r| r.kind == "sharedStrings")
        .and_then(|r| pack.get(&r.target))
        .map_or(vec![], |x| crate::xlsx::strings(&x));
    let mut names = Names {
        sheets: head.sheets.iter().map(|s| s.0.to_lowercase()).collect(),
        names: defined(&head.xml),
        tables: vec![],
    };
    let mut open: Vec<Option<SheetX>> = vec![];
    for (i, s) in head.sheets.iter().enumerate() {
        let x = pack.get(&s.1);
        open.push(x.and_then(|x| SheetX::parse(&x)));
        for r in pack.rels(&s.1).iter().filter(|r| r.kind == "table") {
            names
                .tables
                .extend(pack.get(&r.target).and_then(|x| table(&x, i)));
        }
    }
    let mut calc = Calc {
        cells: vec![],
        hidden: vec![],
        forms: vec![],
        done: vec![],
        busy: vec![],
        left: BUDGET,
        from1904: head.from1904,
    };
    let none = BTreeMap::new();
    let mut seeds: Vec<BTreeMap<u32, BTreeSet<u32>>> = vec![];
    for (i, s) in open.iter().enumerate() {
        let part = &head.sheets[i].1;
        let mine = touched.cells.get(part).unwrap_or(&none);
        let all = touched.new.contains(part);
        let mut seed: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
        for (r, c) in mine.keys() {
            seed.entry(*c).or_default().insert(*r);
        }
        calc.cells.push(BTreeMap::new());
        calc.hidden.push(s.as_ref().is_some_and(|s| {
            s.rows
                .values()
                .any(|r| crate::xml::attrs(&r.attrs).any(|a| a.0 == "hidden" && a.1 != "0"))
        }));
        let Some(s) = s else {
            seeds.push(seed);
            continue;
        };
        let mut masters: HashMap<u32, (u32, u32, String)> = HashMap::new();
        let mut arrays: Vec<(Area, Ex)> = vec![];
        for (r, row) in &s.rows {
            for (c, x) in &row.cells {
                let (r, c) = (*r, *c);
                if all && !x.is_empty() {
                    seed.entry(c).or_default().insert(r);
                }
                let v = value(x, &shared);
                let mut ex = None;
                if let Some(f) = formula_of(&x.inner) {
                    let text = match f.shared {
                        Some(si) if f.text.is_empty() => masters.get(&si).map(|m| {
                            formula::shift(&m.2, r as i64 - m.0 as i64, c as i64 - m.1 as i64)
                        }),
                        Some(si) => {
                            masters.insert(si, (r, c, f.text.clone()));
                            Some(f.text.clone())
                        }
                        None => Some(f.text.clone()),
                    };
                    let e = parse(text.as_deref().unwrap_or(""), i, &names, 0);
                    let tag = Scan::new(&f.tag).next();
                    let kind = tag.as_ref().and_then(|t| t.attr("t"));
                    ex = Some(match kind.as_deref() {
                        Some("array" | "dataTable") => {
                            let e = Ex::Other(looks_at(&e));
                            let over = tag
                                .and_then(|t| t.attr("ref"))
                                .and_then(|a| formula::parse_range(&a));
                            if let Some(a) = over.filter(|a| a[0] != a[2] || a[1] != a[3]) {
                                arrays.push((a, e.clone()));
                            }
                            e
                        }
                        _ => e,
                    });
                } else if let Some(a) = arrays.iter().find(|a| within(&a.0, r, c)) {
                    ex = Some(a.1.clone());
                }
                if ex.is_none() && v == V::Blank {
                    continue;
                }
                let f = ex.map(|ex| {
                    calc.forms.push(Form {
                        sheet: i,
                        r,
                        c,
                        ex,
                        given: mine.get(&(r, c)).copied().unwrap_or(false),
                        dirty: all || mine.contains_key(&(r, c)),
                        saved: v != V::Blank,
                    });
                    calc.forms.len() - 1
                });
                calc.cells[i].entry(c).or_default().insert(r, Cell { v, f });
            }
        }
        seeds.push(seed);
    }
    calc.spread(&mut seeds);
    calc.run();
    let mut changed = vec![false; open.len()];
    for (f, got) in calc.forms.iter().zip(&calc.done) {
        if !f.dirty {
            continue;
        }
        let Some(s) = open[f.sheet].as_mut() else {
            continue;
        };
        let was = calc.cells[f.sheet].get(&f.c).and_then(|c| c.get(&f.r));
        let new = match got {
            Some(Ok(v)) => Some(v.clone()),
            _ if f.given => continue,
            _ => None,
        };
        if match (&new, was.map(|w| &w.v)) {
            (Some(V::Num(a)), Some(V::Num(b))) => (a - b).abs() <= a.abs().max(b.abs()) * 1e-14,
            (Some(a), Some(b)) => a == b,
            (None, _) => !f.saved,
            _ => false,
        } {
            continue;
        }
        changed[f.sheet] = true;
        s.result(f.r, f.c, new.map(show));
    }
    if !changed.contains(&true) {
        return Ok(bytes.to_vec());
    }
    for (i, s) in open.into_iter().enumerate() {
        if let (Some(s), true) = (s, changed[i]) {
            pack.set(&head.sheets[i].1, s.text());
        }
    }
    pack.save()
}
/// Type and text of a result as a cell keeps it.
fn show(v: V) -> (&'static str, String) {
    match v {
        V::Num(n) => ("", if n == 0.0 { "0".into() } else { n.to_string() }),
        V::Str(s) => (" t=\"str\"", escape(&s)),
        V::Bool(b) => (" t=\"b\"", (b as u8).to_string()),
        V::Err(e) => (" t=\"e\"", escape(&e)),
        V::Blank => ("", "0".into()),
    }
}
fn within(a: &Area, r: u32, c: u32) -> bool {
    a[0] <= r && r <= a[2] && a[1] <= c && c <= a[3]
}
fn value(x: &CellX, shared: &[Value]) -> V {
    if x.inner.is_empty() {
        return V::Blank;
    }
    let kind = crate::xml::attrs(&x.attrs)
        .find(|a| a.0 == "t")
        .map_or("", |a| a.1);
    let mut s = Scan::new(&x.inner);
    if kind == "inlineStr" {
        let mut out = String::new();
        let mut hint = false;
        while let Some(t) = s.next() {
            match (t.kind, t.name) {
                (Kind::Open, "rPh") => hint = true,
                (Kind::Close, "rPh") => hint = false,
                (Kind::Open, "t") if !hint => out.push_str(&s.text()),
                _ => {}
            }
        }
        return V::Str(out);
    }
    while let Some(t) = s.next() {
        if t.kind != Kind::Open || t.name != "v" {
            continue;
        }
        let v = s.text();
        return match kind {
            "s" => match v.trim().parse::<usize>().ok().and_then(|i| shared.get(i)) {
                Some(Value::Text(t)) => V::Str(t.to_string()),
                _ => V::Str(String::new()),
            },
            "str" => V::Str(v.into_owned()),
            "e" => V::Err(v.into_owned()),
            "b" => V::Bool(v.trim() == "1" || v.trim() == "true"),
            // a date as text of its own kind: seldom, and not a number here
            "d" => V::Str(v.into_owned()),
            _ => v.trim().parse().map_or(V::Blank, V::Num),
        };
    }
    V::Blank
}
/// Names of the workbook and what they stand for; a name that only one sheet knows is left out.
fn defined(x: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let mut twice = BTreeSet::new();
    let mut s = Scan::new(x);
    while let Some(t) = s.next() {
        if t.kind != Kind::Open || t.name != "definedName" {
            continue;
        }
        let name = t.attr("name").unwrap_or_default().to_lowercase();
        let local = t.attr("localSheetId").is_some();
        let text = s.text().into_owned();
        if local {
            twice.insert(name);
        } else {
            out.insert(name, text);
        }
    }
    out.retain(|k, _| !twice.contains(k));
    out
}
fn table(x: &str, sheet: usize) -> Option<TableX> {
    let mut s = Scan::new(x);
    let t = s.by_ref().find(|t| t.name == "table")?;
    let mut out = TableX {
        name: t.attr("displayName")?.to_lowercase(),
        sheet,
        area: formula::parse_range(&t.attr("ref")?)?,
        head: t.num("headerRowCount").unwrap_or(1),
        totals: t.num("totalsRowCount").unwrap_or(0),
        cols: vec![],
    };
    for t in s.filter(|t| t.name == "tableColumn" && t.kind != Kind::Close) {
        out.cols.push(t.attr("name")?.to_lowercase());
    }
    Some(out)
}

// ---------------------------------------------------------------- reading a formula
struct Read<'a> {
    f: &'a str,
    at: usize,
    sheet: usize,
    names: &'a Names,
    deep: u32,
}
fn parse(f: &str, sheet: usize, names: &Names, deep: u32) -> Ex {
    let mut p = Read {
        f,
        at: 0,
        sheet,
        names,
        deep,
    };
    let got = p.compare().filter(|_| {
        p.space();
        p.at == f.len()
    });
    got.unwrap_or_else(|| {
        let refs = formula::parts(f)
            .into_iter()
            .filter_map(|x| match x {
                Part::Ref(s, a, b) => Some((p.sheet_no(s)?, area(a, b))),
                Part::Other(_) => None,
            })
            .collect();
        Ex::Other(refs)
    })
}
fn area(a: End, b: Option<End>) -> Area {
    let b = b.unwrap_or(a);
    let (r1, r2) = match (a.row, b.row) {
        (Some(x), Some(y)) => (x.0.min(y.0), x.0.max(y.0)),
        _ => (0, ROWS),
    };
    let (c1, c2) = match (a.col, b.col) {
        (Some(x), Some(y)) => (x.0.min(y.0), x.0.max(y.0)),
        _ => (0, COLS),
    };
    [r1, c1, r2, c2]
}
impl Read<'_> {
    fn sheet_no(&self, prefix: &str) -> Option<usize> {
        if prefix.is_empty() {
            return Some(self.sheet);
        }
        let n = sheet_of(prefix).to_lowercase();
        self.names.sheets.iter().position(|s| *s == n)
    }
    fn rest(&self) -> &str {
        &self.f[self.at..]
    }
    fn space(&mut self) {
        let r = self.rest();
        self.at += r.len() - r.trim_start().len();
    }
    fn eat(&mut self, t: &str) -> bool {
        self.space();
        let hit = self.rest().starts_with(t);
        if hit {
            self.at += t.len();
        }
        hit
    }
    fn left(&mut self, ops: &[&'static str], next: fn(&mut Self) -> Option<Ex>) -> Option<Ex> {
        let mut a = next(self)?;
        while let Some(op) = ops.iter().find(|o| self.eat(o)) {
            let b = next(self)?;
            a = Ex::Bin(op, Box::new(a), Box::new(b));
        }
        Some(a)
    }
    fn compare(&mut self) -> Option<Ex> {
        self.left(&["<=", ">=", "<>", "=", "<", ">"], |s| {
            s.left(&["&"], |s| {
                s.left(&["+", "-"], |s| {
                    s.left(&["*", "/"], |s| s.left(&["^"], Self::signed))
                })
            })
        })
    }
    fn signed(&mut self) -> Option<Ex> {
        if self.eat("-") {
            return Some(Ex::Neg(Box::new(self.signed()?)));
        }
        if self.eat("+") {
            return self.signed();
        }
        let mut a = self.atom()?;
        while self.eat("%") {
            a = Ex::Pct(Box::new(a));
        }
        Some(a)
    }
    fn atom(&mut self) -> Option<Ex> {
        self.space();
        let b = self.rest().as_bytes();
        match *b.first()? {
            b'(' => {
                self.at += 1;
                self.deep += 1;
                if self.deep > 60 {
                    return None;
                }
                let e = self.compare()?;
                self.deep -= 1;
                self.eat(")").then_some(e)
            }
            b'"' => {
                let mut out = String::new();
                let mut rest = &self.rest()[1..];
                loop {
                    let i = rest.find('"')?;
                    out.push_str(&rest[..i]);
                    rest = &rest[i + 1..];
                    if !rest.starts_with('"') {
                        break;
                    }
                    out.push('"');
                    rest = &rest[1..];
                }
                self.at = self.f.len() - rest.len();
                Some(Ex::Val(V::Str(out)))
            }
            b'#' => {
                let all = [
                    "#REF!", "#N/A", "#DIV/0!", "#VALUE!", "#NAME?", "#NUM!", "#NULL!",
                ];
                let e = all.iter().find(|e| self.eat(e))?;
                Some(Ex::Val(V::Err(e.to_string())))
            }
            c if c.is_ascii_digit() && !self.whole_rows() || c == b'.' => self.number(),
            _ => self.named(),
        }
    }
    /// `3:7`
    fn whole_rows(&self) -> bool {
        formula::end(self.rest())
            .is_some_and(|(e, n)| e.col.is_none() && self.rest()[n..].starts_with(':'))
    }
    fn number(&mut self) -> Option<Ex> {
        let b = self.rest().as_bytes();
        let mut i = 0;
        while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
            i += 1;
        }
        if matches!(b.get(i), Some(b'E' | b'e')) {
            let sign = matches!(b.get(i + 1), Some(b'+' | b'-')) as usize;
            if b.get(i + 1 + sign).is_some_and(|c| c.is_ascii_digit()) {
                i += 1 + sign;
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
            }
        }
        let n = self.rest()[..i].parse().ok()?;
        self.at += i;
        Some(Ex::Val(V::Num(n)))
    }
    fn named(&mut self) -> Option<Ex> {
        let from = self.at;
        // a reference, with or without its sheet
        if let Some(Part::Ref(s, a, b)) = formula::parts(self.rest()).into_iter().next() {
            let len = {
                let r = self.rest();
                let mut i = s.len() + formula::end(&r[s.len()..])?.1;
                if b.is_some() {
                    i += 1 + formula::end(&r[i + 1..])?.1;
                }
                i
            };
            let over = area(a, b);
            let sheet = self.sheet_no(s);
            self.at += len;
            // `Jan:Dec!A1` and `A1:INDEX(..)` are more than one place
            if self.rest().starts_with([':', '#']) {
                return None;
            }
            return Some(match sheet {
                Some(i) => Ex::Ref(i, over),
                None => Ex::Other(vec![]),
            });
        }
        let r = self.rest();
        let n = r
            .char_indices()
            .find(|(_, c)| !c.is_alphanumeric() && !matches!(c, '_' | '.' | '\\'))
            .map_or(r.len(), |c| c.0);
        if n == 0 {
            return None;
        }
        let word = r[..n].to_string();
        self.at += n;
        if self.rest().starts_with('(') {
            self.at += 1;
            self.deep += 1;
            if self.deep > 60 {
                return None;
            }
            let mut args = vec![];
            if !self.eat(")") {
                loop {
                    self.space();
                    if self.rest().starts_with([',', ')']) {
                        args.push(Ex::Miss);
                    } else {
                        args.push(self.compare()?);
                    }
                    if self.eat(")") {
                        break;
                    }
                    if !self.eat(",") {
                        return None;
                    }
                }
            }
            self.deep -= 1;
            let name = word.to_uppercase();
            let name = name
                .trim_start_matches("_XLFN.")
                .trim_start_matches("_XLWS.");
            return Some(Ex::Call(name.to_string(), args));
        }
        let low = word.to_lowercase();
        if low == "true" || low == "false" {
            return Some(Ex::Val(V::Bool(low == "true")));
        }
        if let Some(t) = self.names.tables.iter().find(|t| t.name == low) {
            return self.in_table(t);
        }
        let text = self.names.names.get(&low)?;
        // a name that moves with the cell that uses it
        let fixed = formula::parts(text).iter().all(|p| match p {
            Part::Ref(s, a, b) => {
                let f = |e: &End| e.row.is_none_or(|r| r.1) && e.col.is_none_or(|c| c.1);
                !s.is_empty() && f(a) && b.as_ref().is_none_or(f)
            }
            Part::Other(_) => true,
        });
        if !fixed || self.deep > 20 || from == self.at {
            return None;
        }
        Some(parse(text, self.sheet, self.names, self.deep + 10))
    }
    /// `Sales[Qty]`, `Sales[[#Totals],[Qty]]`; the row of the cell itself is left to Excel.
    fn in_table(&mut self, t: &TableX) -> Option<Ex> {
        let [r1, c1, r2, c2] = t.area;
        let body = [r1 + t.head, c1, r2.checked_sub(t.totals)?, c2];
        if !self.rest().starts_with('[') {
            return Some(Ex::Ref(t.sheet, body));
        }
        let mut depth = 0;
        let r = self.rest();
        let end = r.char_indices().find_map(|(i, c)| {
            depth += (c == '[') as i32 - (c == ']') as i32;
            (depth == 0).then_some(i)
        })?;
        let inside = r[1..end].to_lowercase();
        self.at += end + 1;
        let col = |n: &str| {
            let i = t.cols.iter().position(|c| c == n)? as u32;
            Some([body[0], c1 + i, body[2], c1 + i])
        };
        if let Some(a) = col(&inside) {
            return Some(Ex::Ref(t.sheet, a));
        }
        Some(match inside.as_str() {
            "#data" => Ex::Ref(t.sheet, body),
            "#all" => Ex::Ref(t.sheet, t.area),
            _ => {
                // the columns named in it, or all of them
                let one = inside.split(['[', ']']).find_map(col);
                Ex::Other(vec![(
                    t.sheet,
                    one.map_or(t.area, |o| [r1, o[1], r2, o[3]]),
                )])
            }
        })
    }
}
/// Every place a formula looks at.
fn looks_at(e: &Ex) -> Vec<(usize, Area)> {
    fn walk(e: &Ex, out: &mut Vec<(usize, Area)>) {
        match e {
            Ex::Ref(s, a) => out.push((*s, *a)),
            Ex::Other(v) => out.extend(v),
            Ex::Neg(a) | Ex::Pct(a) => walk(a, out),
            Ex::Bin(_, a, b) => {
                walk(a, out);
                walk(b, out);
            }
            Ex::Call(_, v) => v.iter().for_each(|a| walk(a, out)),
            Ex::Val(_) | Ex::Miss => {}
        }
    }
    let mut out = vec![];
    walk(e, &mut out);
    out
}
/// The result hangs on where the cell stands, or on a place that is only known while working it out.
fn moves(e: &Ex) -> bool {
    match e {
        Ex::Call(n, v) => {
            matches!(
                n.as_str(),
                "ROW" | "ROWS" | "COLUMN" | "COLUMNS" | "COUNTBLANK" | "INDIRECT" | "OFFSET"
            ) || v.iter().any(moves)
        }
        Ex::Neg(a) | Ex::Pct(a) => moves(a),
        Ex::Bin(_, a, b) => moves(a) || moves(b),
        _ => false,
    }
}

// ---------------------------------------------------------------- working it out
fn err(e: &str) -> V {
    V::Err(e.to_string())
}
fn num(v: &V) -> Got<Result<f64, V>> {
    Ok(match v {
        V::Blank => Ok(0.0),
        V::Num(n) => Ok(*n),
        V::Bool(b) => Ok(*b as u8 as f64),
        V::Err(_) => Err(v.clone()),
        V::Str(s) => {
            let t = s.trim();
            let plain = |c: char| c.is_ascii_digit() || matches!(c, '.' | '-' | '+');
            match t.parse::<f64>() {
                Ok(n) if t.chars().all(plain) => Ok(n),
                // a date, a time or 1,200 as text: Excel may read it as a number
                _ if t.chars().any(|c| c.is_ascii_digit()) => return Err(Stop::Unknown),
                _ => Err(err("#VALUE!")),
            }
        }
    })
}
fn text(v: &V) -> Got<Result<String, V>> {
    Ok(match v {
        V::Blank => Ok(String::new()),
        V::Num(n) if n.fract() == 0.0 && n.abs() < 1e15 => Ok(format!("{}", *n as i64)),
        // at most 15 digits, and no powers of ten
        V::Num(n) if (1e-4..1e15).contains(&n.abs()) => {
            let before = n.abs().log10().floor() as i32 + 1;
            let t = format!("{:.*}", (15 - before).max(0) as usize, n);
            Ok(t.trim_end_matches('0').trim_end_matches('.').to_string())
        }
        V::Num(_) => return Err(Stop::Unknown),
        V::Bool(b) => Ok(if *b { "TRUE" } else { "FALSE" }.into()),
        V::Str(s) => Ok(s.clone()),
        V::Err(_) => Err(v.clone()),
    })
}
fn order(a: &V, b: &V) -> std::cmp::Ordering {
    let rank = |v: &V| match v {
        V::Num(_) | V::Blank => 0,
        V::Str(_) => 1,
        _ => 2,
    };
    let like = |v: &V, o: &V| match (v, o) {
        (V::Blank, V::Str(_)) => V::Str(String::new()),
        (V::Blank, V::Bool(_)) => V::Bool(false),
        (V::Blank, _) => V::Num(0.0),
        _ => v.clone(),
    };
    let (a, b) = (like(a, b), like(b, a));
    match (&a, &b) {
        (V::Num(x), V::Num(y)) => x.total_cmp(y),
        (V::Str(x), V::Str(y)) => x.to_lowercase().cmp(&y.to_lowercase()),
        (V::Bool(x), V::Bool(y)) => x.cmp(y),
        _ => rank(&a).cmp(&rank(&b)),
    }
}
/// `1` or `-1` steps in the last place are no difference, as in Excel.
fn tidy(sum: f64, a: f64) -> f64 {
    if sum.abs() < a.abs() * 1e-15 {
        0.0
    } else {
        sum
    }
}
fn number(n: f64) -> V {
    if n.is_finite() {
        V::Num(n)
    } else {
        err("#NUM!")
    }
}
/// Rounds the way a person does: 2.675 to 2.68, although it is stored a little lower.
fn rounded(n: f64, d: f64, how: fn(f64) -> f64) -> f64 {
    let p = 10f64.powi(d.trunc().clamp(-15.0, 15.0) as i32);
    let x = n.abs() * p;
    let near = (x * (1.0 + 4e-16)).max(x);
    let x = if (x - x.round()).abs() < x.max(1.0) * 1e-14 {
        x.round()
    } else {
        how(near)
    };
    (x / p).copysign(n)
}
/// What SUMIF and COUNTIF look for.
enum Want {
    Is(&'static str, V),
    Like(bool, Vec<char>),
}
fn want(v: &V) -> Got<Want> {
    let V::Str(s) = v else {
        return match v {
            V::Blank => Ok(Want::Is("=", V::Num(0.0))),
            V::Err(_) => Err(Stop::Unknown),
            _ => Ok(Want::Is("=", v.clone())),
        };
    };
    let ops = ["<=", ">=", "<>", "=", "<", ">"];
    let op = ops.into_iter().find(|o| s.starts_with(o));
    let rest = &s[op.map_or(0, str::len)..];
    let is = op.unwrap_or("=");
    if let Ok(n) = rest.trim().parse::<f64>() {
        return Ok(Want::Is(is, V::Num(n)));
    }
    let letters = rest.chars().any(char::is_alphabetic);
    let digits = rest.chars().any(|c| c.is_ascii_digit());
    if digits && (!letters || !readings(rest).is_empty()) || rest.contains('~') {
        return Err(Stop::Unknown);
    }
    if matches!(rest.to_lowercase().as_str(), "true" | "false") {
        return Err(Stop::Unknown);
    }
    if rest.contains(['*', '?']) {
        return match is {
            "=" | "<>" => Ok(Want::Like(is == "=", rest.to_lowercase().chars().collect())),
            _ => Err(Stop::Unknown),
        };
    }
    Ok(Want::Is(is, V::Str(rest.to_string())))
}
fn like(t: &[char], p: &[char]) -> bool {
    match p.first() {
        None => t.is_empty(),
        Some('*') => (0..=t.len()).any(|i| like(&t[i..], &p[1..])),
        Some('?') => !t.is_empty() && like(&t[1..], &p[1..]),
        Some(c) => t.first() == Some(c) && like(&t[1..], &p[1..]),
    }
}
fn fits(v: &V, w: &Want) -> Got<bool> {
    let (op, w) = match w {
        Want::Like(yes, p) => {
            let hit =
                matches!(v, V::Str(s) if like(&s.to_lowercase().chars().collect::<Vec<_>>(), p));
            return Ok(hit == *yes);
        }
        Want::Is(op, w) => (*op, w),
    };
    let same_kind = match (v, w) {
        (V::Num(_), V::Num(_)) | (V::Bool(_), V::Bool(_)) => true,
        // a blank cell is found by "" and by nothing else
        (V::Blank, V::Str(s)) if s.is_empty() => return Ok(op == "="),
        (V::Str(t), V::Str(s)) if s.is_empty() => return Ok((op == "=") == t.is_empty()),
        (V::Str(_), V::Str(_)) => true,
        // 12 as text is found by 12 as a number
        (V::Str(s), V::Num(n)) if s.trim().parse::<f64>().is_ok() => {
            return match op {
                "=" => Ok(s.trim().parse::<f64>() == Ok(*n)),
                "<>" => Ok(s.trim().parse::<f64>() != Ok(*n)),
                _ => Err(Stop::Unknown),
            }
        }
        _ => false,
    };
    if !same_kind {
        return Ok(op == "<>");
    }
    Ok(holds(op, order(v, w)))
}
fn holds(op: &str, o: std::cmp::Ordering) -> bool {
    match op {
        "=" => o.is_eq(),
        "<>" => o.is_ne(),
        "<" => o.is_lt(),
        ">" => o.is_gt(),
        "<=" => o.is_le(),
        _ => o.is_ge(),
    }
}
/// The error in it leaves the function that is being worked out.
macro_rules! ok {
    ($e:expr) => {
        match $e? {
            Ok(v) => v,
            Err(e) => return Ok(e),
        }
    };
}
impl Calc {
    /// Marks every formula that looks at a changed cell, and those that look at them.
    fn spread(&mut self, seeds: &mut [BTreeMap<u32, BTreeSet<u32>>]) {
        for f in &mut self.forms {
            f.dirty |= moves(&f.ex);
            if f.dirty {
                seeds[f.sheet].entry(f.c).or_default().insert(f.r);
            }
        }
        let looks: Vec<Vec<(usize, Area)>> = self.forms.iter().map(|f| looks_at(&f.ex)).collect();
        let mut down = true;
        loop {
            let mut more = false;
            let n = self.forms.len();
            for k in 0..n {
                let i = if down { k } else { n - 1 - k };
                if self.forms[i].dirty {
                    continue;
                }
                let hit = looks[i].iter().any(|(s, a)| {
                    seeds[*s]
                        .range(a[1]..=a[3])
                        .any(|c| c.1.range(a[0]..=a[2]).next().is_some())
                });
                if hit {
                    let f = &mut self.forms[i];
                    f.dirty = true;
                    seeds[f.sheet].entry(f.c).or_default().insert(f.r);
                    more = true;
                }
            }
            if !more {
                break;
            }
            down = !down;
        }
    }
    fn run(&mut self) {
        self.done = vec![None; self.forms.len()];
        self.busy = vec![false; self.forms.len()];
        loop {
            let (mut later, mut more) = (false, false);
            for i in 0..self.forms.len() {
                if self.forms[i].dirty && self.done[i].is_none() {
                    match self.form(i, 0) {
                        Err(Stop::Later) => later = true,
                        _ => more = true,
                    }
                }
            }
            if !later || !more {
                break;
            }
        }
    }
    fn form(&mut self, i: usize, deep: u32) -> Got<V> {
        if let Some(v) = &self.done[i] {
            return v.clone();
        }
        // a formula that goes in a circle
        if self.busy[i] {
            return Err(Stop::Unknown);
        }
        if deep > 60 {
            return Err(Stop::Later);
        }
        self.busy[i] = true;
        let ex = std::mem::replace(&mut self.forms[i].ex, Ex::Miss);
        let at = (self.forms[i].r, self.forms[i].c);
        let mut got = self.one(&ex, at, deep + 1);
        self.forms[i].ex = ex;
        self.busy[i] = false;
        if got == Ok(V::Blank) {
            got = Ok(V::Num(0.0));
        }
        if got != Err(Stop::Later) {
            self.done[i] = Some(got.clone());
        }
        got
    }
    fn cell(&mut self, s: usize, r: u32, c: u32, deep: u32) -> Got<V> {
        self.left = self.left.checked_sub(1).ok_or(Stop::Unknown)?;
        let Some(x) = self.cells[s].get(&c).and_then(|c| c.get(&r)) else {
            return Ok(V::Blank);
        };
        let Some(i) =
            x.f.filter(|i| self.forms[*i].dirty || !self.forms[*i].saved)
        else {
            return Ok(x.v.clone());
        };
        match self.form(i, deep) {
            Err(Stop::Unknown) if self.forms[i].given => Ok(self.cells[s][&c][&r].v.clone()),
            v => v,
        }
    }
    /// The cells of an area that hold something, column by column.
    fn list(&self, s: usize, a: Area) -> Vec<(u32, u32)> {
        self.cells[s]
            .range(a[1]..=a[3])
            .flat_map(|(c, v)| v.range(a[0]..=a[2]).map(|r| (*r.0, *c)))
            .collect()
    }
    /// One value.
    fn one(&mut self, e: &Ex, at: (u32, u32), deep: u32) -> Got<V> {
        match e {
            Ex::Val(v) => Ok(v.clone()),
            Ex::Miss => Ok(V::Blank),
            Ex::Other(_) => Err(Stop::Unknown),
            Ex::Ref(s, a) if a[0] == a[2] && a[1] == a[3] => self.cell(*s, a[0], a[1], deep),
            Ex::Ref(..) => Err(Stop::Unknown),
            Ex::Neg(a) => {
                let v = self.one(a, at, deep)?;
                Ok(V::Num(-ok!(num(&v))))
            }
            Ex::Pct(a) => {
                let v = self.one(a, at, deep)?;
                Ok(V::Num(ok!(num(&v)) / 100.0))
            }
            Ex::Bin(op, a, b) => {
                let (a, b) = (self.one(a, at, deep)?, self.one(b, at, deep)?);
                if let V::Err(_) = a {
                    return Ok(a);
                }
                if let V::Err(_) = b {
                    return Ok(b);
                }
                match *op {
                    "&" => Ok(V::Str(ok!(text(&a)) + &ok!(text(&b)))),
                    "+" | "-" | "*" | "/" | "^" => {
                        let (x, y) = (ok!(num(&a)), ok!(num(&b)));
                        Ok(match *op {
                            "+" => number(tidy(x + y, x)),
                            "-" => number(tidy(x - y, x)),
                            "*" => number(x * y),
                            "/" if y == 0.0 => err("#DIV/0!"),
                            "/" => number(x / y),
                            _ => number(x.powf(y)),
                        })
                    }
                    op => Ok(V::Bool(holds(op, order(&a, &b)))),
                }
            }
            Ex::Call(n, v) => self.call(n, v, at, deep),
        }
    }
    /// The numbers a function such as SUM takes: text and truth in cells do not count.
    fn numbers(&mut self, args: &[Ex], at: (u32, u32), deep: u32) -> Got<Result<Vec<f64>, V>> {
        let mut out = vec![];
        for e in args {
            if let Ex::Ref(s, a) = e {
                for (r, c) in self.list(*s, *a) {
                    match self.cell(*s, r, c, deep)? {
                        V::Num(n) => out.push(n),
                        e @ V::Err(_) => return Ok(Err(e)),
                        _ => {}
                    }
                }
                continue;
            }
            let v = self.one(e, at, deep)?;
            // the result of a function that gives a place counts as a cell
            if matches!(e, Ex::Call(n, _) if matches!(n.as_str(), "INDEX" | "IF" | "CHOOSE" | "XLOOKUP"))
                && !matches!(v, V::Num(_) | V::Err(_))
            {
                return Err(Stop::Unknown);
            }
            match num(&v)? {
                Ok(n) => out.push(n),
                Err(e) => return Ok(Err(e)),
            }
        }
        Ok(Ok(out))
    }
    /// Which rows and columns of the first area meet every condition, as steps from its corner.
    fn meeting(&mut self, pairs: &[Ex], at: (u32, u32), deep: u32) -> Got<Vec<(u32, u32)>> {
        let mut left: Option<Vec<(u32, u32)>> = None;
        let mut size = None;
        for p in pairs.chunks(2) {
            let [Ex::Ref(s, a), w] = p else {
                return Err(Stop::Unknown);
            };
            let dim = (a[2] - a[0], a[3] - a[1]);
            if *size.get_or_insert(dim) != dim {
                return Err(Stop::Unknown);
            }
            let w = want(&self.one(w, at, deep)?)?;
            // blank cells would have to be counted one by one
            if fits(&V::Blank, &w)? {
                let last = self.cells[*s].range(a[1]..=a[3]);
                let last = last.filter_map(|c| c.1.keys().next_back()).max();
                if last.is_none_or(|l| *l < a[2]) || a[3] - a[1] > 200 || a[2] - a[0] > 100_000 {
                    if left.is_none() {
                        return Err(Stop::Unknown);
                    }
                }
                let all = match left.take() {
                    Some(l) => l,
                    None => (0..=dim.1)
                        .flat_map(|c| (0..=dim.0).map(move |r| (r, c)))
                        .collect(),
                };
                let mut keep = vec![];
                for (r, c) in all {
                    let v = self.cell(*s, a[0] + r, a[1] + c, deep)?;
                    if fits(&v, &w)? {
                        keep.push((r, c));
                    }
                }
                left = Some(keep);
                continue;
            }
            let mut keep = vec![];
            let all = match left.take() {
                Some(l) => l,
                None => {
                    let l = self.list(*s, *a);
                    l.into_iter().map(|(r, c)| (r - a[0], c - a[1])).collect()
                }
            };
            for (r, c) in all {
                let v = self.cell(*s, a[0] + r, a[1] + c, deep)?;
                if fits(&v, &w)? {
                    keep.push((r, c));
                }
            }
            left = Some(keep);
        }
        Ok(left.unwrap_or_default())
    }
    /// Row (or column) of the first cell of a line that equals `v`.
    fn find(&mut self, v: &V, s: usize, a: Area, deep: u32) -> Got<Option<u32>> {
        if matches!(v, V::Str(t) if t.contains(['*', '?', '~'])) || a[0] != a[2] && a[1] != a[3] {
            return Err(Stop::Unknown);
        }
        let v = if *v == V::Blank { &V::Num(0.0) } else { v };
        for (r, c) in self.list(s, a) {
            let x = self.cell(s, r, c, deep)?;
            let same = std::mem::discriminant(&x) == std::mem::discriminant(v);
            if same && order(&x, v).is_eq() {
                return Ok(Some((r - a[0]) + (c - a[1])));
            }
        }
        Ok(None)
    }
    fn call(&mut self, name: &str, args: &[Ex], at: (u32, u32), deep: u32) -> Got<V> {
        let n = args.len();
        let no = Err(Stop::Unknown);
        macro_rules! val {
            ($i:expr) => {
                match args.get($i) {
                    Some(e) => self.one(e, at, deep)?,
                    None => return no,
                }
            };
        }
        macro_rules! nr {
            ($i:expr) => {{
                let v = val!($i);
                ok!(num(&v))
            }};
        }
        macro_rules! st {
            ($i:expr) => {{
                let v = val!($i);
                ok!(text(&v))
            }};
        }
        let truth = |v: &V| -> Got<Result<bool, V>> {
            match v {
                V::Str(_) => Err(Stop::Unknown),
                v => Ok(num(v)?.map(|n| n != 0.0)),
            }
        };
        Ok(match (name, n) {
            ("SUM" | "AVERAGE" | "MIN" | "MAX" | "PRODUCT", 1..) => {
                let v = ok!(self.numbers(args, at, deep));
                total(name, &v)
            }
            ("COUNT", 1..) => {
                let mut k = 0;
                for e in args {
                    let Ex::Ref(s, a) = e else { return no };
                    for (r, c) in self.list(*s, *a) {
                        k += matches!(self.cell(*s, r, c, deep)?, V::Num(_)) as u32;
                    }
                }
                V::Num(k as f64)
            }
            ("COUNTA" | "COUNTBLANK", 1..) => {
                let (mut k, mut size) = (0u64, 0u64);
                for e in args {
                    let Ex::Ref(s, a) = e else { return no };
                    size += (a[2] - a[0] + 1) as u64 * (a[3] - a[1] + 1) as u64;
                    for (r, c) in self.list(*s, *a) {
                        let v = self.cell(*s, r, c, deep)?;
                        let empty =
                            v == V::Blank || name == "COUNTBLANK" && v == V::Str(String::new());
                        k += !empty as u64;
                    }
                }
                V::Num(if name == "COUNTA" { k } else { size - k } as f64)
            }
            ("SUBTOTAL", 2..) => {
                let code = nr!(0);
                let what = match code as u32 % 100 {
                    1 => "AVERAGE",
                    2 => "COUNT",
                    3 => "COUNTA",
                    4 => "MAX",
                    5 => "MIN",
                    6 => "PRODUCT",
                    9 => "SUM",
                    _ => return no,
                };
                let mut v = vec![];
                let mut full = 0;
                for e in &args[1..] {
                    let Ex::Ref(s, a) = e else { return no };
                    // rows a filter hides do not count
                    if self.hidden[*s] {
                        return no;
                    }
                    for (r, c) in self.list(*s, *a) {
                        let inner = self.cells[*s][&c][&r].f;
                        if inner.is_some_and(|i| nested(&self.forms[i].ex)) {
                            continue;
                        }
                        match self.cell(*s, r, c, deep)? {
                            V::Num(n) => v.push(n),
                            e @ V::Err(_) if !what.starts_with("COUNT") => return Ok(e),
                            V::Blank => continue,
                            _ => {}
                        }
                        full += 1;
                    }
                }
                match what {
                    "COUNT" => V::Num(v.len() as f64),
                    "COUNTA" => V::Num(full as f64),
                    w => total(w, &v),
                }
            }
            ("IF", 2..=3) => {
                let v = val!(0);
                if ok!(truth(&v)) {
                    val!(1)
                } else if n == 3 {
                    val!(2)
                } else {
                    V::Bool(false)
                }
            }
            ("IFERROR" | "IFNA", 2) => match val!(0) {
                V::Err(e) if name == "IFERROR" || e == "#N/A" => val!(1),
                v => v,
            },
            ("AND" | "OR", 1..) => {
                let mut all = vec![];
                for i in 0..n {
                    let v = val!(i);
                    if v == V::Blank {
                        return no;
                    }
                    all.push(ok!(truth(&v)));
                }
                V::Bool(if name == "AND" {
                    all.iter().all(|x| *x)
                } else {
                    all.contains(&true)
                })
            }
            ("NOT", 1) => {
                let v = val!(0);
                V::Bool(!ok!(truth(&v)))
            }
            ("ISNUMBER", 1) => V::Bool(matches!(val!(0), V::Num(_))),
            ("ISTEXT", 1) => V::Bool(matches!(val!(0), V::Str(_))),
            ("ISBLANK", 1) => V::Bool(val!(0) == V::Blank),
            ("ISERROR", 1) => V::Bool(matches!(val!(0), V::Err(_))),
            ("ISNA", 1) => V::Bool(val!(0) == err("#N/A")),
            ("NA", 0) => err("#N/A"),
            ("ABS", 1) => V::Num(nr!(0).abs()),
            ("INT", 1) => V::Num(nr!(0).floor()),
            ("SQRT", 1) => {
                let x = nr!(0);
                number(x.sqrt())
            }
            ("MOD", 2) => {
                let (a, b) = (nr!(0), nr!(1));
                if b == 0.0 {
                    err("#DIV/0!")
                } else {
                    V::Num(a - b * (a / b).floor())
                }
            }
            ("ROUND", 2) => V::Num(rounded(nr!(0), nr!(1), f64::round)),
            ("ROUNDUP", 2) => V::Num(rounded(nr!(0), nr!(1), f64::ceil)),
            ("ROUNDDOWN", 2) => V::Num(rounded(nr!(0), nr!(1), f64::floor)),
            ("SUMIF" | "AVERAGEIF", 2..=3) => {
                let rows = self.meeting(&args[..2], at, deep)?;
                let Ex::Ref(s, a) = &args[n - 1 - (n == 2) as usize] else {
                    return no;
                };
                let v = ok!(self.pick(*s, *a, &rows, deep));
                total(if name == "SUMIF" { "SUM" } else { "AVERAGE" }, &v)
            }
            ("SUMIFS" | "AVERAGEIFS", 3..) if n % 2 == 1 => {
                let (Ex::Ref(s, a), Ex::Ref(_, b)) = (&args[0], &args[1]) else {
                    return no;
                };
                if a[2] - a[0] != b[2] - b[0] || a[3] - a[1] != b[3] - b[1] {
                    return no;
                }
                let rows = self.meeting(&args[1..], at, deep)?;
                let v = ok!(self.pick(*s, *a, &rows, deep));
                total(if name == "SUMIFS" { "SUM" } else { "AVERAGE" }, &v)
            }
            ("COUNTIF" | "COUNTIFS", 2..) if n % 2 == 0 => {
                V::Num(self.meeting(args, at, deep)?.len() as f64)
            }
            ("SUMPRODUCT", 1..) => {
                let mut size = None;
                let mut sum = 0.0;
                let mut areas = vec![];
                for e in args {
                    let Ex::Ref(s, a) = e else { return no };
                    let dim = (a[2] - a[0], a[3] - a[1]);
                    if *size.get_or_insert(dim) != dim {
                        return no;
                    }
                    areas.push((*s, *a));
                }
                let (s, a) = areas[0];
                for (r, c) in self.list(s, a) {
                    let mut p = 1.0;
                    for (t, b) in &areas {
                        match self.cell(*t, b[0] + r - a[0], b[1] + c - a[1], deep)? {
                            V::Num(n) => p *= n,
                            e @ V::Err(_) => return Ok(e),
                            _ => p = 0.0,
                        }
                    }
                    sum += p;
                }
                number(sum)
            }
            ("MATCH", 3) => {
                let v = val!(0);
                let Ex::Ref(s, a) = &args[1] else { return no };
                if nr!(2) != 0.0 {
                    return no;
                }
                match self.find(&v, *s, *a, deep)? {
                    Some(i) => V::Num(i as f64 + 1.0),
                    None => err("#N/A"),
                }
            }
            ("INDEX", 2..=3) => {
                let Ex::Ref(s, a) = &args[0] else { return no };
                let (mut r, mut c) = (nr!(1), if n == 3 { nr!(2) } else { 1.0 });
                if n == 2 && a[0] == a[2] && a[1] != a[3] {
                    (r, c) = (1.0, r);
                }
                if r < 1.0 || c < 1.0 || n == 2 && a[1] != a[3] && a[0] != a[2] {
                    return no;
                }
                let (r, c) = (a[0] + r as u32 - 1, a[1] + c as u32 - 1);
                if r > a[2] || c > a[3] {
                    return Ok(err("#REF!"));
                }
                self.cell(*s, r, c, deep)?
            }
            ("VLOOKUP", 4) => {
                let v = val!(0);
                let Ex::Ref(s, a) = &args[1] else { return no };
                let (k, near) = (nr!(2), nr!(3));
                if near != 0.0 || k < 1.0 {
                    return no;
                }
                if let V::Err(_) = v {
                    return Ok(v);
                }
                let c = a[1] + k as u32 - 1;
                if c > a[3] {
                    return Ok(err("#REF!"));
                }
                match self.find(&v, *s, [a[0], a[1], a[2], a[1]], deep)? {
                    Some(i) => self.cell(*s, a[0] + i, c, deep)?,
                    None => err("#N/A"),
                }
            }
            ("XLOOKUP", 3..=4) => {
                let v = val!(0);
                let (Ex::Ref(s, a), Ex::Ref(t, b)) = (&args[1], &args[2]) else {
                    return no;
                };
                if a[1] != a[3] || b[1] != b[3] || a[2] - a[0] != b[2] - b[0] {
                    return no;
                }
                match self.find(&v, *s, *a, deep)? {
                    Some(i) => self.cell(*t, b[0] + i, b[1], deep)?,
                    None if n == 4 => val!(3),
                    None => err("#N/A"),
                }
            }
            ("ROW" | "COLUMN", 0..=1) => {
                let (r, c) = match args.first() {
                    None => at,
                    Some(Ex::Ref(_, a)) if a[0] == a[2] || a[1] == a[3] => (a[0], a[1]),
                    _ => return no,
                };
                V::Num(if name == "ROW" { r } else { c } as f64 + 1.0)
            }
            ("ROWS" | "COLUMNS", 1) => {
                let Ex::Ref(_, a) = &args[0] else { return no };
                let k = (name == "COLUMNS") as usize;
                V::Num((a[k + 2] - a[k] + 1) as f64)
            }
            ("CONCATENATE" | "CONCAT", 1..) => {
                let mut out = String::new();
                for i in 0..n {
                    out += &st!(i);
                }
                V::Str(out)
            }
            ("TRIM", 1) => V::Str(
                st!(0)
                    .split(' ')
                    .filter(|w| !w.is_empty())
                    .collect::<Vec<_>>()
                    .join(" "),
            ),
            ("UPPER", 1) => V::Str(st!(0).to_uppercase()),
            ("LOWER", 1) => V::Str(st!(0).to_lowercase()),
            ("LEN", 1) => V::Num(st!(0).encode_utf16().count() as f64),
            ("LEFT" | "RIGHT", 1..=2) => {
                let t: Vec<char> = st!(0).chars().collect();
                let k = if n == 2 { nr!(1) } else { 1.0 };
                if k < 0.0 {
                    return Ok(err("#VALUE!"));
                }
                let k = (k as usize).min(t.len());
                V::Str(if name == "LEFT" {
                    t[..k].iter().collect()
                } else {
                    t[t.len() - k..].iter().collect()
                })
            }
            ("MID", 3) => {
                let t: Vec<char> = st!(0).chars().collect();
                let (a, k) = (nr!(1), nr!(2));
                if a < 1.0 || k < 0.0 {
                    return Ok(err("#VALUE!"));
                }
                V::Str(t.iter().skip(a as usize - 1).take(k as usize).collect())
            }
            ("DAY" | "MONTH" | "YEAR" | "WEEKDAY" | "EOMONTH" | "EDATE" | "TEXT", 1..=2) => {
                let x = nr!(0);
                if name == "TEXT" {
                    let form = st!(1);
                    return self.written(x, &form).map(V::Str).ok_or(Stop::Unknown);
                }
                let Some(d) = self.day(x) else { return no };
                match name {
                    "DAY" => V::Num(d.day() as f64),
                    "MONTH" => V::Num(d.month() as f64),
                    "YEAR" => V::Num(d.year() as f64),
                    "WEEKDAY" => {
                        let from_monday = d.weekday().num_days_from_monday() as f64;
                        match if n == 2 { nr!(1) } else { 1.0 } as u32 {
                            1 => V::Num((from_monday + 1.0) % 7.0 + 1.0),
                            2 => V::Num(from_monday + 1.0),
                            3 => V::Num(from_monday),
                            _ => return no,
                        }
                    }
                    _ => {
                        if n != 2 {
                            return no;
                        }
                        let m = nr!(1).trunc() as i32 + (name == "EOMONTH") as i32;
                        let from = if name == "EOMONTH" {
                            d.with_day(1)
                        } else {
                            Some(d)
                        };
                        let by = chrono::Months::new(m.unsigned_abs());
                        let to = from.and_then(|d| {
                            if m < 0 {
                                d.checked_sub_months(by)
                            } else {
                                d.checked_add_months(by)
                            }
                        });
                        let to = match name {
                            "EOMONTH" => to.and_then(|d| d.pred_opt()),
                            _ => to,
                        };
                        match to.and_then(|d| self.serial(d)) {
                            Some(n) => V::Num(n),
                            None => return no,
                        }
                    }
                }
            }
            ("DATE", 3) => {
                let (y, m, d) = (nr!(0), nr!(1), nr!(2));
                if !(1901.0..9999.0).contains(&y) || !(1.0..=12.0).contains(&m) || d.abs() > 400.0 {
                    return no;
                }
                let day = NaiveDate::from_ymd_opt(y as i32, m as u32, 1)
                    .and_then(|x| x.checked_add_signed(chrono::Duration::days(d as i64 - 1)));
                match day.and_then(|d| self.serial(d)) {
                    Some(n) => V::Num(n),
                    None => return no,
                }
            }
            _ => return no,
        })
    }
    /// Numbers of the cells at these steps from the corner of an area.
    fn pick(
        &mut self,
        s: usize,
        a: Area,
        steps: &[(u32, u32)],
        deep: u32,
    ) -> Got<Result<Vec<f64>, V>> {
        let mut out = vec![];
        for (r, c) in steps {
            match self.cell(s, a[0] + r, a[1] + c, deep)? {
                V::Num(n) => out.push(n),
                e @ V::Err(_) => return Ok(Err(e)),
                _ => {}
            }
        }
        Ok(Ok(out))
    }
    fn day(&self, n: f64) -> Option<NaiveDate> {
        // the first weeks of 1900 have a day too many in Excel
        (self.from1904 || n >= 61.0).then_some(())?;
        crate::serial(n.floor(), self.from1904).map(|d| d.date())
    }
    fn serial(&self, d: NaiveDate) -> Option<f64> {
        let base = if self.from1904 {
            NaiveDate::from_ymd_opt(1904, 1, 1)?
        } else {
            NaiveDate::from_ymd_opt(1899, 12, 30)?
        };
        let n = (d - base).num_days();
        (n >= 61).then_some(n as f64)
    }
    /// `TEXT(day,"mmm")` and plain decimals.
    fn written(&self, x: f64, form: &str) -> Option<String> {
        let f = form.to_lowercase();
        if f.starts_with('0') && f.chars().all(|c| matches!(c, '0' | '.')) {
            let (whole, part) = f.split_once('.').unwrap_or((&f, ""));
            if whole.len() > 1 && !part.is_empty() || part.contains('.') || x < 0.0 {
                return None;
            }
            let x = rounded(x, part.len() as f64, f64::round);
            return Some(format!("{x:0w$.p$}", w = whole.len(), p = part.len()))
                .filter(|_| part.is_empty() || whole.len() == 1);
        }
        let d = self.day(x)?;
        let mut out = String::new();
        let mut rest = f.as_str();
        while let Some(c) = rest.chars().next() {
            let n = rest.len() - rest.trim_start_matches(c).len();
            let month = || {
                let long = MONTHS.get(d.month0() as usize)?;
                let mut c = long.chars();
                Some(c.next()?.to_uppercase().collect::<String>() + c.as_str())
            };
            match (c, n) {
                ('d', 1) => out += &d.day().to_string(),
                ('d', 2) => out += &format!("{:02}", d.day()),
                ('d', 3) => out += &d.format("%a").to_string(),
                ('d', 4) => out += &d.format("%A").to_string(),
                ('m', 1) => out += &d.month().to_string(),
                ('m', 2) => out += &format!("{:02}", d.month()),
                ('m', 3) => out += &month()?[..3],
                ('m', 4) => out += &d.format("%B").to_string(),
                ('y', 2) => out += &d.format("%y").to_string(),
                ('y', 4) => out += &d.format("%Y").to_string(),
                (' ' | '-' | '/' | '.' | ',', _) => out += &rest[..n],
                _ => return None,
            }
            rest = &rest[n..];
        }
        Some(out)
    }
}
fn nested(e: &Ex) -> bool {
    match e {
        Ex::Call(n, v) => n == "SUBTOTAL" || n == "AGGREGATE" || v.iter().any(nested),
        Ex::Neg(a) | Ex::Pct(a) => nested(a),
        Ex::Bin(_, a, b) => nested(a) || nested(b),
        _ => false,
    }
}
fn total(name: &str, v: &[f64]) -> V {
    let sum: f64 = v.iter().sum();
    match name {
        "AVERAGE" if v.is_empty() => err("#DIV/0!"),
        "AVERAGE" => number(sum / v.len() as f64),
        "MIN" => number(v.iter().copied().reduce(f64::min).unwrap_or(0.0)),
        "MAX" => number(v.iter().copied().reduce(f64::max).unwrap_or(0.0)),
        "PRODUCT" if v.is_empty() => V::Num(0.0),
        "PRODUCT" => number(v.iter().product()),
        _ => number(sum),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn work(f: &str) -> Got<V> {
        let names = Names {
            sheets: vec!["a".into(), "my list".into()],
            names: HashMap::from([("rate".into(), "'My list'!$A$1".into())]),
            tables: vec![],
        };
        let cells = |v: &[(u32, u32, V)]| {
            let mut out: BTreeMap<u32, BTreeMap<u32, Cell>> = BTreeMap::new();
            for (r, c, v) in v {
                let x = Cell {
                    v: v.clone(),
                    f: None,
                };
                out.entry(*c).or_default().insert(*r, x);
            }
            out
        };
        let s = |t: &str| V::Str(t.into());
        let mut c = Calc {
            cells: vec![
                cells(&[
                    (0, 0, s("x")),
                    (1, 0, s("Y")),
                    (2, 0, s("x")),
                    (0, 1, V::Num(1.1)),
                    (1, 1, V::Num(2.2)),
                    (2, 1, V::Num(4.0)),
                    (3, 1, s("-")),
                ]),
                cells(&[(0, 0, V::Num(5.0))]),
            ],
            hidden: vec![false; 2],
            forms: vec![],
            done: vec![],
            busy: vec![],
            left: 1000,
            from1904: false,
        };
        c.one(&parse(f, 0, &names, 0), (0, 5), 0)
    }
    #[test]
    fn simple_functions() {
        let n = |f: &str, x: f64| match work(f) {
            Ok(V::Num(y)) => assert!((x - y).abs() < 1e-12, "{f}: {y}"),
            o => panic!("{f}: {o:?}"),
        };
        n("SUM(B1:B4)", 7.3);
        n("SUM(B:B)-B3", 3.3);
        n("SUBTOTAL(109,B1:B3)", 7.3);
        n("SUMIF(A1:A3,\"X\",B1:B3)", 5.1);
        n("SUMIFS(B1:B3,A1:A3,\"y\",B1:B3,\">2\")", 2.2);
        n("COUNTIF(A1:A3,\"x\")+COUNTA(B1:B9)", 6.0);
        n("rate*2+'My list'!A1%", 10.05);
        n("ROUND(2.675,2)", 2.68);
        n("-2^2", 4.0);
        n("VLOOKUP(\"y\",A1:B3,2,FALSE)", 2.2);
        n("IFERROR(1/0,ROW())", 1.0);
        n("IF(ISNUMBER(B4),B4,0)", 0.0);
        n("EOMONTH(DATE(2026,2,10),0)-DATE(2026,2,1)", 27.0);
    }
    #[test]
    fn texts_and_errors() {
        let is = |f: &str, v: V| assert_eq!(work(f), Ok(v), "{f}");
        is("A1&\"-\"&B1", V::Str("x-1.1".into()));
        is(
            "TEXT(DATE(2026,8,5),\"dd-mmm-yy\")",
            V::Str("05-Aug-26".into()),
        );
        is("B1/0", err("#DIV/0!"));
        is("B4+1", err("#VALUE!"));
        is("A1=\"X\"", V::Bool(true));
    }
    #[test]
    fn left_to_excel() {
        for f in [
            "OFFSET(A1,1,0)",
            "TODAY()",
            "SUM(Jan:Dec!A1)",
            "[1]Jul!A1+1",
            "SUM((A1:A3=\"x\")*B1:B3)",
            "SUMIF(A1:A3,\"1/2/2026\",B1:B3)",
            "Unheard(B1)",
        ] {
            assert_eq!(work(f), Err(Stop::Unknown), "{f}");
        }
    }
}
