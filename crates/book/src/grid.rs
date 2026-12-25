//! One sheet's XML, opened for changes: rows that nobody touches keep their exact text.
use crate::formula::{self, End};
use crate::pack::with_attr;
use crate::xml::{escape, Kind, Scan};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Room made (or taken away) in a sheet, along rows or columns.
#[derive(Clone, Debug)]
pub(crate) struct Shift {
    pub sheet: String,
    /// Columns move instead of rows.
    pub columns: bool,
    /// First row or column that moves.
    pub at: u32,
    /// How far: negative takes lines away, starting with `at`.
    pub n: i64,
    /// Ranges that end right before `at` grow by this much.
    pub grow: u32,
    /// First line of the data, so that a formula inside the data is not mistaken for a total.
    pub first: u32,
    /// Only these columns (or rows) move.
    pub lo: u32,
    pub hi: u32,
}
impl Shift {
    fn point(&self, v: u32) -> Option<u32> {
        let v = v as i64;
        let at = self.at as i64;
        if v < at {
            Some(v as u32)
        } else if self.n < 0 && v < at - self.n {
            None
        } else {
            Some((v + self.n) as u32)
        }
    }
    fn range(&self, a: u32, b: u32, grow: bool) -> Option<(u32, u32)> {
        if grow && self.grow > 0 && b + 1 == self.at {
            return Some((a, b + self.grow));
        }
        let x = self.point(a).unwrap_or(self.at);
        let y = match self.point(b) {
            Some(y) => y,
            None => self.at.checked_sub(1)?,
        };
        (y >= x).then_some((x, y))
    }
    /// Whether a range stands beside what moves. When a list only gets rows, a range over all of it and more grows too.
    fn beside(&self, a: u32, b: u32) -> bool {
        (a < self.lo || b > self.hi) && !(self.n == 0 && a <= self.lo && b >= self.hi)
    }
    /// `[row, column, row, column]` after the change.
    pub fn area(&self, m: [u32; 4], grow: bool) -> Option<[u32; 4]> {
        let k = usize::from(self.columns);
        let o = 1 - k;
        if self.beside(m[o], m[o + 2]) {
            return Some(m);
        }
        let mut out = m;
        let (a, b) = if m[k] == m[k + 2] && !(grow && self.first == m[k]) {
            let p = self.point(m[k])?;
            (p, p)
        } else {
            self.range(m[k], m[k + 2], grow)?
        };
        out[k] = a;
        out[k + 2] = b;
        Some(out)
    }
    /// A formula that stands at `from` on `sheet`, after the change.
    pub fn formula(&self, f: &str, sheet: &str, from: Option<(u32, u32)>) -> String {
        let own = sheet.eq_ignore_ascii_case(&self.sheet);
        let inside = own
            && from.is_some_and(|(r, c)| {
                let v = if self.columns { c } else { r };
                v >= self.first && v < self.at
            });
        let out = formula::map_refs(f, |prefix, a, b| {
            let here = if prefix.is_empty() {
                own
            } else {
                sheet_of(prefix).eq_ignore_ascii_case(&self.sheet)
            };
            if !here {
                return Some((a, b));
            }
            let pick = |e: End| {
                if self.columns {
                    (e.col, e.row)
                } else {
                    (e.row, e.col)
                }
            };
            let put = |e: End, v: u32| {
                if self.columns {
                    End {
                        col: e.col.map(|c| (v, c.1)),
                        ..e
                    }
                } else {
                    End {
                        row: e.row.map(|r| (v, r.1)),
                        ..e
                    }
                }
            };
            let (Some((x, fix_a)), other) = pick(a) else {
                return Some((a, b));
            };
            let (oa, ob) = match (other, b.map(pick)) {
                (Some(p), Some((_, Some(q)))) => (p.0, q.0),
                (Some(p), _) => (p.0, p.0),
                _ => (self.lo, self.hi),
            };
            if self.beside(oa.min(ob), oa.max(ob)) {
                return Some((a, b));
            }
            match b {
                None => Some((put(a, self.point(x)?), None)),
                Some(e) => {
                    let (Some((y, fix_b)), _) = pick(e) else {
                        return Some((a, b));
                    };
                    let grow = !inside || (fix_a && fix_b);
                    // the total right under the last row, over that row alone
                    let under = own
                        && !self.columns
                        && y + 1 == self.at
                        && from.is_some_and(|f| f.0 == self.at);
                    let (p, q) = if x == y && !(grow && (x == self.first || under)) {
                        let p = self.point(x)?;
                        (p, p)
                    } else {
                        self.range(x.min(y), x.max(y), grow)?
                    };
                    Some((put(a, p), Some(put(e, q))))
                }
            }
        });
        if self.n < 0 && out.contains("#REF!") && !f.contains("#REF!") {
            without_terms(&out)
        } else {
            out
        }
    }
}
/// `'My sheet'!` to `My sheet`.
pub(crate) fn sheet_of(prefix: &str) -> String {
    let p = prefix.trim_end_matches('!');
    p.strip_prefix('\'')
        .and_then(|p| p.strip_suffix('\''))
        .map_or(p.to_string(), |p| p.replace("''", "'"))
}
/// The prefix a formula needs for a sheet name.
pub(crate) fn prefix_of(name: &str) -> String {
    let plain = name.chars().all(|c| c.is_alphanumeric() || c == '_')
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && formula::parse_a1(name).is_none();
    if plain {
        format!("{name}!")
    } else {
        format!("'{}'!", name.replace('\'', "''"))
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct CellX {
    /// Attributes without `r`.
    pub attrs: String,
    pub inner: String,
}
impl CellX {
    pub fn style(&self) -> Option<u32> {
        crate::xml::attrs(&self.attrs)
            .find(|a| a.0 == "s")
            .and_then(|a| a.1.parse().ok())
    }
    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }
    pub fn has_formula(&self) -> bool {
        Scan::new(&self.inner).any(|t| t.name == "f")
    }
}
#[derive(Clone, Debug, Default)]
pub(crate) struct RowX {
    /// Attributes without `r` and `spans`.
    pub attrs: String,
    pub cells: BTreeMap<u32, CellX>,
    /// The text as it was, until something changes.
    raw: Option<String>,
}
#[derive(Clone, Debug)]
pub(crate) struct SheetX {
    pub head: String,
    pub rows: BTreeMap<u32, RowX>,
    pub tail: String,
    /// Namespace prefix some programs write: `x:`.
    p: String,
    /// Cells that were changed; `true` for a formula that was given its result.
    pub touched: BTreeMap<(u32, u32), bool>,
}
fn without(attrs: &str, names: &[&str]) -> String {
    crate::xml::attrs(attrs)
        .filter(|a| !names.contains(&a.0))
        .map(|(n, v)| format!(" {n}=\"{v}\""))
        .collect()
}
impl SheetX {
    pub fn parse(x: &str) -> Option<SheetX> {
        let mut s = Scan::new(x);
        let open = s.by_ref().find(|t| t.name == "sheetData")?;
        let tag = &x[open.start + 1..open.end];
        let p = tag
            .find("sheetData")
            .map_or(String::new(), |i| tag[..i].to_string());
        if open.kind == Kind::Empty {
            return Some(SheetX {
                head: format!("{}<{p}sheetData>", &x[..open.start]),
                rows: BTreeMap::new(),
                tail: format!("</{p}sheetData>{}", &x[open.end..]),
                p,
                touched: BTreeMap::new(),
            });
        }
        let mut out = SheetX {
            head: x[..open.end].to_string(),
            rows: BTreeMap::new(),
            tail: String::new(),
            p,
            touched: BTreeMap::new(),
        };
        let (mut next_r, mut next_c) = (0u32, 0u32);
        let mut row: Option<(u32, usize, RowX)> = None;
        let mut cell: Option<(u32, usize, String)> = None;
        while let Some(t) = s.next() {
            match (t.kind, t.name) {
                (Kind::Close, "sheetData") => {
                    out.tail = x[t.start..].to_string();
                    return Some(out);
                }
                (Kind::Open | Kind::Empty, "row") => {
                    let r = t.num("r").map_or(next_r, |r| r.saturating_sub(1));
                    next_r = r + 1;
                    next_c = 0;
                    let new = RowX {
                        attrs: without(t.attrs, &["r", "spans"]),
                        ..Default::default()
                    };
                    if t.kind == Kind::Empty {
                        out.rows.insert(
                            r,
                            RowX {
                                raw: Some(x[t.start..t.end].to_string()),
                                ..new
                            },
                        );
                    } else {
                        row = Some((r, t.start, new));
                    }
                }
                (Kind::Close, "row") => {
                    if let Some((r, start, mut x_row)) = row.take() {
                        x_row.raw = Some(x[start..t.end].to_string());
                        out.rows.insert(r, x_row);
                    }
                }
                (Kind::Open | Kind::Empty, "c") => {
                    let c = t
                        .attr("r")
                        .and_then(|a| formula::parse_a1(&a))
                        .map_or(next_c, |a| a.1);
                    next_c = c + 1;
                    let attrs = without(t.attrs, &["r"]);
                    if t.kind == Kind::Empty {
                        if let Some(r) = &mut row {
                            r.2.cells.insert(
                                c,
                                CellX {
                                    attrs,
                                    inner: String::new(),
                                },
                            );
                        }
                    } else {
                        cell = Some((c, t.end, attrs));
                    }
                }
                (Kind::Close, "c") => {
                    if let (Some((c, start, attrs)), Some(r)) = (cell.take(), &mut row) {
                        r.2.cells.insert(
                            c,
                            CellX {
                                attrs,
                                inner: x[start..t.start].to_string(),
                            },
                        );
                    }
                }
                _ => {}
            }
        }
        None
    }
    pub fn text(&self) -> String {
        let p = &self.p;
        let mut out =
            String::with_capacity(self.head.len() + self.tail.len() + self.rows.len() * 200);
        out.push_str(&self.head);
        for (r, row) in &self.rows {
            if let Some(raw) = &row.raw {
                out.push_str(raw);
                continue;
            }
            out.push_str(&format!("<{p}row r=\"{}\"{}", r + 1, row.attrs));
            if row.cells.is_empty() {
                out.push_str("/>");
                continue;
            }
            out.push('>');
            for (c, x) in &row.cells {
                let at = formula::a1(*r, *c);
                if x.inner.is_empty() {
                    out.push_str(&format!("<{p}c r=\"{at}\"{}/>", x.attrs));
                } else {
                    out.push_str(&format!("<{p}c r=\"{at}\"{}>{}</{p}c>", x.attrs, x.inner));
                }
            }
            out.push_str(&format!("</{p}row>"));
        }
        out.push_str(&self.tail);
        out
    }
    pub fn row(&mut self, r: u32) -> &mut RowX {
        let row = self.rows.entry(r).or_default();
        row.raw = None;
        row
    }
    pub fn cell(&self, r: u32, c: u32) -> Option<&CellX> {
        self.rows.get(&r)?.cells.get(&c)
    }
    pub fn put(&mut self, r: u32, c: u32, x: CellX) {
        self.row(r).cells.insert(c, x);
        self.touched.insert((r, c), false);
    }
    /// Saves the result of a formula, given as type and text, or takes the old one away.
    pub fn result(&mut self, r: u32, c: u32, v: Option<(&str, String)>) {
        let p = self.p.clone();
        let Some(x) = self.row(r).cells.get_mut(&c) else {
            return;
        };
        let f = formula_of(&x.inner).map_or(String::new(), |f| x.inner[f.at.0..f.at.1].into());
        x.attrs = without(&x.attrs, &["t"]);
        x.inner = f;
        if let Some((kind, text)) = v {
            x.attrs += kind;
            x.inner += &format!("<{p}v>{text}</{p}v>");
        }
    }
    /// Empties a cell but keeps its look.
    pub fn clear(&mut self, r: u32, c: u32) {
        if self.cell(r, c).is_some_and(|x| !x.inner.is_empty()) {
            if let Some(x) = self.row(r).cells.get_mut(&c) {
                x.inner.clear();
                x.attrs = without(&x.attrs, &["t"]);
            }
            self.touched.insert((r, c), false);
        }
    }
    /// Writes every shared formula out for the cells whose group `which` names; all groups when `None`.
    fn unshare(&mut self, which: Option<&HashSet<u32>>) {
        let mut master: HashMap<u32, (u32, u32, String)> = HashMap::new();
        let mut new: Vec<(u32, u32, String)> = vec![];
        for (r, row) in &self.rows {
            for (c, x) in &row.cells {
                if !x.inner.contains("shared") {
                    continue;
                }
                let Some(f) = formula_of(&x.inner) else {
                    continue;
                };
                let Some(si) = f.shared else { continue };
                if which.is_some_and(|w| !w.contains(&si)) {
                    continue;
                }
                let text = if f.text.is_empty() {
                    let Some((r0, c0, t)) = master.get(&si) else {
                        continue;
                    };
                    formula::shift(t, *r as i64 - *r0 as i64, *c as i64 - *c0 as i64)
                } else {
                    master.insert(si, (*r, *c, f.text.clone()));
                    f.text.clone()
                };
                new.push((
                    *r,
                    *c,
                    format!(
                        "{}<{}f>{}</{}f>{}",
                        &x.inner[..f.at.0],
                        self.p,
                        escape(&text),
                        self.p,
                        &x.inner[f.at.1..]
                    ),
                ));
            }
        }
        for (r, c, inner) in new {
            if let Some(x) = self.row(r).cells.get_mut(&c) {
                x.inner = inner;
            }
        }
    }
    /// Follows a change on this or another sheet: formulas here, and the cells themselves when it is this sheet.
    pub fn shift(&mut self, sh: &Shift, name: &str) {
        let own = name.eq_ignore_ascii_case(&sh.sheet);
        if own
            && self
                .rows
                .values()
                .any(|r| r.cells.values().any(|c| c.inner.contains("shared")))
        {
            self.unshare(None);
        } else if !own {
            // a shared formula that points at the changed sheet
            let mut hit = HashSet::new();
            for (r, row) in &self.rows {
                for (c, x) in &row.cells {
                    if let Some(f) =
                        formula_of(&x.inner).filter(|f| f.shared.is_some() && f.text.contains('!'))
                    {
                        if sh.formula(&f.text, name, Some((*r, *c))) != f.text
                            || f.text.contains(sh.sheet.as_str())
                        {
                            hit.extend(f.shared);
                        }
                    }
                }
            }
            if !hit.is_empty() {
                self.unshare(Some(&hit));
            }
        }
        let mut new = vec![];
        for (r, row) in &self.rows {
            for (c, x) in &row.cells {
                let Some(f) = formula_of(&x.inner).filter(|f| !f.text.is_empty()) else {
                    continue;
                };
                let text = sh.formula(&f.text, name, Some((*r, *c)));
                let mut tag = f.tag.clone();
                if own {
                    if let Some(m) = Scan::new(&f.tag)
                        .next()
                        .and_then(|t| t.attr("ref"))
                        .and_then(|a| formula::parse_range(&a))
                    {
                        if let Some(m) = sh.area(m, false) {
                            tag = with_attr(&tag, "ref", Some(&formula::range(m)));
                        }
                    }
                }
                if text != f.text || tag != f.tag {
                    new.push((
                        *r,
                        *c,
                        format!(
                            "{}{}{}</{}f>{}",
                            &x.inner[..f.at.0],
                            tag,
                            escape(&text),
                            self.p,
                            &x.inner[f.at.1..]
                        ),
                    ));
                }
            }
        }
        for (r, c, inner) in new {
            if let Some(x) = self.row(r).cells.get_mut(&c) {
                x.inner = inner;
            }
        }
        if own && sh.n != 0 {
            self.move_cells(sh);
        }
        self.tail = follow(&self.tail, sh, name, own);
        if own && sh.columns && sh.n != 0 {
            self.move_widths(sh);
        }
    }
    fn move_cells(&mut self, sh: &Shift) {
        self.touched = std::mem::take(&mut self.touched)
            .into_iter()
            .filter_map(|((r, c), v)| {
                let (at, other) = if sh.columns { (c, r) } else { (r, c) };
                if other < sh.lo || other > sh.hi {
                    return Some(((r, c), v));
                }
                let to = sh.point(at)?;
                Some((if sh.columns { (r, to) } else { (to, c) }, v))
            })
            .collect();
        let old = std::mem::take(&mut self.rows);
        let whole = sh.lo == 0 && sh.hi >= 16_383;
        for (r, mut row) in old {
            if sh.columns {
                if r < sh.lo || r > sh.hi || row.cells.keys().next_back().is_none_or(|c| *c < sh.at)
                {
                    self.rows.insert(r, row);
                    continue;
                }
                row.raw = None;
                row.cells = row
                    .cells
                    .into_iter()
                    .filter_map(|(c, x)| Some((sh.point(c)?, x)))
                    .collect();
                self.rows.insert(r, row);
            } else if r < sh.at {
                self.rows.insert(r, row);
            } else if whole {
                let Some(to) = sh.point(r) else { continue };
                row.raw = None;
                self.rows.insert(to, row);
            } else {
                // only the cells of one list move; its neighbours stay
                let (mine, stay): (BTreeMap<_, _>, BTreeMap<_, _>) = std::mem::take(&mut row.cells)
                    .into_iter()
                    .partition(|(c, _)| *c >= sh.lo && *c <= sh.hi);
                row.raw = None;
                let kept = self.rows.entry(r).or_default();
                kept.raw = None;
                if kept.attrs.is_empty() {
                    kept.attrs = row.attrs.clone();
                }
                kept.cells.extend(stay);
                if let Some(to) = sh.point(r) {
                    let t = self.rows.entry(to).or_default();
                    t.raw = None;
                    t.cells.extend(mine);
                }
            }
        }
    }
    /// `<cols>`: widths go with their columns.
    fn move_widths(&mut self, sh: &Shift) {
        let mut out = String::new();
        let mut last = 0;
        for t in Scan::new(&self.head).filter(|t| t.name == "col" && t.kind != Kind::Close) {
            out.push_str(&self.head[last..t.start]);
            last = t.end;
            let (Some(a), Some(b)) = (t.num("min"), t.num("max")) else {
                continue;
            };
            let (a, b) = (a.max(1) - 1, b.max(1) - 1);
            let tag = &self.head[t.start..t.end];
            let mut add = |a: u32, b: u32| {
                out.push_str(&with_attr(
                    &with_attr(tag, "min", Some(&(a + 1).to_string())),
                    "max",
                    Some(&(b.min(16_383) + 1).to_string()),
                ))
            };
            if b < sh.at {
                add(a, b);
            } else if sh.n > 0 {
                if a < sh.at {
                    add(a, sh.at - 1);
                }
                let n = sh.n as u32;
                if a.max(sh.at) + n <= 16_383 {
                    add(a.max(sh.at) + n, b + n);
                }
            } else {
                if a < sh.at {
                    add(a, sh.at - 1);
                }
                let end = (sh.at as i64 - sh.n) as u32;
                if b >= end {
                    add((a.max(end) as i64 + sh.n) as u32, (b as i64 + sh.n) as u32);
                }
            }
        }
        out.push_str(&self.head[last..]);
        self.head = out;
    }
    /// Gives columns `to..` the widths of `from..`.
    pub fn copy_widths(&mut self, from: u32, to: u32, n: u32) {
        let cols: Vec<(u32, u32, String)> = Scan::new(&self.head)
            .filter(|t| t.name == "col" && t.kind != Kind::Close)
            .filter_map(|t| {
                Some((
                    t.num("min")? - 1,
                    t.num("max")? - 1,
                    self.head[t.start..t.end].to_string(),
                ))
            })
            .collect();
        if cols.is_empty() {
            return;
        }
        let mut all: BTreeMap<u32, (u32, String)> =
            cols.iter().map(|(a, b, t)| (*a, (*b, t.clone()))).collect();
        for i in 0..n {
            let Some(tag) = cols
                .iter()
                .find(|c| from + i >= c.0 && from + i <= c.1)
                .map(|c| c.2.clone())
            else {
                continue;
            };
            if !cols.iter().any(|c| to + i >= c.0 && to + i <= c.1) {
                all.insert(to + i, (to + i, tag));
            }
        }
        let body: String = all
            .into_iter()
            .map(|(a, (b, t))| {
                with_attr(
                    &with_attr(&t, "min", Some(&(a + 1).to_string())),
                    "max",
                    Some(&(b + 1).to_string()),
                )
            })
            .collect();
        let find = |k: Kind| {
            Scan::new(&self.head)
                .find(|t| t.name == "cols" && t.kind == k)
                .map(|t| (t.start, t.end))
        };
        if let (Some(a), Some(z)) = (find(Kind::Open), find(Kind::Close)) {
            self.head = self.head[..a.1].to_string() + &body + &self.head[z.0..];
        }
    }
    pub fn merges(&self) -> Vec<[u32; 4]> {
        Scan::new(&self.tail)
            .filter(|t| t.name == "mergeCell")
            .filter_map(|t| formula::parse_range(&t.attr("ref")?))
            .collect()
    }
    /// Merged headings that end right before `at` and are wider than one block reach over the new block.
    pub fn widen_merges(&mut self, at: u32, block: u32, width: u32, bottom: u32) {
        let mut out = String::new();
        let mut last = 0;
        for t in Scan::new(&self.tail).filter(|t| t.name == "mergeCell") {
            let Some(m) = t.attr("ref").and_then(|r| formula::parse_range(&r)) else {
                continue;
            };
            if m[0] <= bottom && m[3] + 1 == at && m[1] < block {
                out.push_str(&self.tail[last..t.start]);
                out.push_str(&with_attr(
                    &self.tail[t.start..t.end],
                    "ref",
                    Some(&formula::range([m[0], m[1], m[2], m[3] + width])),
                ));
                last = t.end;
            }
        }
        out.push_str(&self.tail[last..]);
        self.tail = out;
    }
    pub fn add_merges(&mut self, new: &[[u32; 4]]) {
        let have = self.merges();
        let new: Vec<_> = new.iter().filter(|m| !have.contains(m)).collect();
        if new.is_empty() {
            return;
        }
        let p = &self.p;
        let text: String = new
            .iter()
            .map(|m| format!("<{p}mergeCell ref=\"{}\"/>", formula::range(**m)))
            .collect();
        let close = Scan::new(&self.tail)
            .find(|t| t.name == "mergeCells" && t.kind == Kind::Close)
            .map(|t| t.start);
        if let Some(i) = close {
            self.tail = self.tail[..i].to_string() + &text + &self.tail[i..];
            let open = Scan::new(&self.tail)
                .find(|t| t.name == "mergeCells")
                .map(|t| (t.start, t.end));
            if let Some((a, b)) = open {
                let tag = with_attr(
                    &self.tail[a..b],
                    "count",
                    Some(&(have.len() + new.len()).to_string()),
                );
                self.tail = self.tail[..a].to_string() + &tag + &self.tail[b..];
            }
        } else {
            let all = format!(
                "<{p}mergeCells count=\"{}\">{text}</{p}mergeCells>",
                new.len()
            );
            // the order of the parts of a sheet is fixed
            let early = [
                "sheetData",
                "sheetCalcPr",
                "sheetProtection",
                "protectedRanges",
                "scenarios",
                "autoFilter",
                "sortState",
                "dataConsolidate",
                "customSheetViews",
            ];
            let mut at = 0;
            let mut deep = 0i32;
            for t in Scan::new(&self.tail) {
                match t.kind {
                    Kind::Close => {
                        deep -= 1;
                        if early.contains(&t.name) && deep <= 0 {
                            at = t.end;
                        }
                    }
                    Kind::Empty if deep <= 0 && early.contains(&t.name) => at = t.end,
                    Kind::Open => deep += 1,
                    _ => {}
                }
                if t.name == "sheetData" {
                    deep = 0;
                }
            }
            self.tail = self.tail[..at].to_string() + &all + &self.tail[at..];
        }
    }
    pub fn set_dimension(&mut self) {
        let mut m = [u32::MAX, u32::MAX, 0, 0];
        for (r, row) in &self.rows {
            if let (Some(a), Some(b)) = (row.cells.keys().next(), row.cells.keys().next_back()) {
                m = [m[0].min(*r), m[1].min(*a), m[2].max(*r), m[3].max(*b)];
            }
        }
        if m[0] == u32::MAX {
            return;
        }
        let hit = Scan::new(&self.head)
            .find(|t| t.name == "dimension" && t.kind != Kind::Close)
            .map(|t| (t.start, t.end));
        if let Some((a, b)) = hit {
            let tag = with_attr(&self.head[a..b], "ref", Some(&formula::range(m)));
            self.head = self.head[..a].to_string() + &tag + &self.head[b..];
        }
    }
}

pub(crate) struct FormulaX {
    /// Bytes of `<f ...>..</f>` inside the cell.
    pub at: (usize, usize),
    pub tag: String,
    pub text: String,
    pub shared: Option<u32>,
}
pub(crate) fn formula_of(inner: &str) -> Option<FormulaX> {
    if !inner.contains('f') {
        return None;
    }
    let mut s = Scan::new(inner);
    let t = s.by_ref().find(|t| t.name == "f")?;
    let shared = if t.attr("t").as_deref() == Some("shared") {
        t.num("si")
    } else {
        None
    };
    let tag = inner[t.start..t.end].to_string();
    if t.kind == Kind::Empty {
        return Some(FormulaX {
            at: (t.start, t.end),
            tag,
            text: String::new(),
            shared,
        });
    }
    let text = s.text().into_owned();
    let end = s.next()?.end;
    Some(FormulaX {
        at: (t.start, end),
        tag,
        text,
        shared,
    })
}

/// `D5+#REF!+L5`, `SUM(D5,#REF!)`: a term whose cell is gone leaves the sum. Everything else stays broken, to be seen.
fn without_terms(f: &str) -> String {
    const GONE: &str = "#REF!";
    let mut out = f.to_string();
    let mut from = 0;
    while let Some(k) = out[from..].find(GONE).map(|k| k + from) {
        let end = k + GONE.len();
        let before = out[..k].chars().next_back();
        let after = out[end..].chars().next();
        let plain = out[..k].chars().all(|c| c != '-' && c != '*' && c != '/');
        match (before, after) {
            (Some('+' | ','), None | Some('+' | ',' | ')')) if k >= 2 => {
                out.replace_range(k - 1..end, "")
            }
            (None | Some('(' | '='), Some('+' | ',')) if plain => out.replace_range(k..end + 1, ""),
            _ => from = end,
        }
        from = from.min(out.len());
    }
    out
}
/// What stands on cells alone and goes when its cells go: the element, and the one that holds them all.
const HOLDERS: [(&str, &str); 6] = [
    ("mergeCell", "mergeCells"),
    ("hyperlink", "hyperlinks"),
    ("conditionalFormatting", "conditionalFormattings"),
    ("dataValidation", "dataValidations"),
    ("ignoredError", "ignoredErrors"),
    ("protectedRange", "protectedRanges"),
];
/// Where an element ends that starts with `t`; the reader stands right behind the tag.
fn end_of(x: &str, t: &crate::xml::Tag) -> usize {
    if t.kind == Kind::Empty {
        return t.end;
    }
    let mut deep = 1;
    let mut s = Scan::new(x);
    s.at = t.end;
    while let Some(n) = s.next() {
        if n.name == t.name {
            match n.kind {
                Kind::Open => deep += 1,
                Kind::Close => deep -= 1,
                Kind::Empty => {}
            }
            if deep == 0 {
                return n.end;
            }
        }
    }
    t.end
}
/// Takes out what stands on cells that are gone with a change: merged cells, rules, drop-downs, links, page breaks.
fn without_gone(x: &str, sh: &Shift) -> String {
    let left = |v: &str| {
        v.split(' ')
            .any(|p| formula::parse_range(p).is_none_or(|m| sh.area(m, true).is_some()))
    };
    let mut out = String::with_capacity(x.len());
    let mut last = 0;
    let mut s = Scan::new(x);
    while let Some(t) = s.next() {
        if t.kind == Kind::Close {
            continue;
        }
        let gone = if t.name == "brk" && !sh.columns {
            // a break stands above the row with its number
            t.num("id")
                .is_some_and(|id| id > sh.at && (id as i64) <= sh.at as i64 - sh.n)
        } else if t.name == "mergeCell" {
            let m = t.attr("ref").and_then(|v| formula::parse_range(&v));
            m.is_some_and(|m| {
                sh.area(m, false)
                    .is_none_or(|m| m[0] == m[2] && m[1] == m[3])
            })
        } else if t.name == "autoFilter" || HOLDERS.iter().any(|h| h.0 == t.name) {
            match t.attr("sqref").or_else(|| t.attr("ref")) {
                Some(v) => !left(&v),
                None => {
                    // the newer kind has its cells in a tag of its own
                    let mut inner = Scan::new(&x[t.end..end_of(x, &t)]);
                    let at = inner.by_ref().find(|t| t.name == "sqref");
                    at.is_some() && !left(&inner.text())
                }
            }
        } else {
            false
        };
        if gone {
            out.push_str(&x[last..t.start]);
            last = end_of(x, &t);
            s.at = last;
        }
    }
    if last == 0 {
        return x.to_string();
    }
    out.push_str(&x[last..]);
    // the count of what is left, and nothing around nothing
    for name in HOLDERS.iter().map(|h| h.1).chain(["rowBreaks"]) {
        let Some((a, b, end)) = Scan::new(&out)
            .find(|t| t.name == name && t.kind == Kind::Open)
            .map(|t| (t.start, t.end, end_of(&out, &t)))
        else {
            continue;
        };
        let item = HOLDERS.iter().find(|h| h.1 == name).map_or("brk", |h| h.0);
        let inside = Scan::new(&out[b..end]).filter(|t| t.name == item && t.kind != Kind::Close);
        let n = inside.count();
        let tag = &out[a..b];
        let tag = match n {
            0 => String::new(),
            _ if tag.contains(" count=") => with_attr(tag, "count", Some(&n.to_string())),
            _ => continue,
        };
        out = if n == 0 {
            out[..a].to_string() + &out[end..]
        } else {
            out[..a].to_string() + &tag + &out[b..]
        };
    }
    out
}

/// Moves every `ref`, `sqref` and formula in a piece of XML that is not cells: rules, filters, links, tables, charts.
pub(crate) fn follow(x: &str, sh: &Shift, name: &str, own: bool) -> String {
    let kept = (own && sh.n < 0).then(|| without_gone(x, sh));
    let x = kept.as_deref().unwrap_or(x);
    let mut out = String::with_capacity(x.len() + 64);
    let mut last = 0;
    let mut s = Scan::new(x);
    while let Some(t) = s.next() {
        if t.kind == Kind::Close {
            continue;
        }
        let mut tag = x[t.start..t.end].to_string();
        if own {
            for a in ["ref", "sqref"] {
                let Some(v) = t.attr(a) else { continue };
                let grow = t.name != "mergeCell" && t.name != "hyperlink" && t.name != "comment";
                let new: Vec<String> = v
                    .split(' ')
                    .filter_map(|p| {
                        formula::parse_range(p).map_or(Some(p.to_string()), |m| {
                            sh.area(m, grow).map(formula::range)
                        })
                    })
                    .collect();
                let new = new.join(" ");
                if new.is_empty() {
                    // nothing left of it; keep the element valid on the first line
                    continue;
                }
                if new != v {
                    tag = with_attr(&tag, a, Some(&new));
                }
            }
            if t.name == "brk" {
                let rows = !sh.columns;
                if let (true, Some(id)) = (rows, t.num("id")) {
                    if id > sh.at {
                        tag = with_attr(&tag, "id", Some(&((id as i64 + sh.n).max(1)).to_string()));
                    }
                }
            }
        }
        if tag != x[t.start..t.end] {
            out.push_str(&x[last..t.start]);
            out.push_str(&tag);
            last = t.end;
        }
        let holds = matches!(
            t.name,
            "formula"
                | "formula1"
                | "formula2"
                | "f"
                | "definedName"
                | "calculatedColumnFormula"
                | "totalsRowFormula"
        );
        if holds && t.kind == Kind::Open {
            let from = s.at;
            let text = s.text().into_owned();
            let new = sh.formula(&text, name, None);
            if new != text {
                out.push_str(&x[last..from]);
                out.push_str(&escape(&new));
                last = s.at;
            }
        } else if t.name == "sqref" && t.kind == Kind::Open && own {
            let from = s.at;
            let text = s.text().into_owned();
            let new: Vec<String> = text
                .split(' ')
                .filter_map(|p| {
                    formula::parse_range(p)
                        .and_then(|m| sh.area(m, true))
                        .map(formula::range)
                })
                .collect();
            let new = new.join(" ");
            if new != text && !new.is_empty() {
                out.push_str(&x[last..from]);
                out.push_str(&new);
                last = s.at;
            }
        }
    }
    out.push_str(&x[last..]);
    out
}
