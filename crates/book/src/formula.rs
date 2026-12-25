//! Reading references inside formulas: move them, and write them relative to their own cell.

/// Column letters to a 0-based number.
pub fn col_no(s: &str) -> Option<u32> {
    if s.is_empty() || s.len() > 3 {
        return None;
    }
    let mut n = 0u32;
    for b in s.bytes() {
        if !b.is_ascii_alphabetic() {
            return None;
        }
        n = n * 26 + (b.to_ascii_uppercase() - b'A') as u32 + 1;
    }
    (n <= 16384).then_some(n - 1)
}
pub fn letters(mut c: u32) -> String {
    let mut v = vec![];
    c += 1;
    while c > 0 {
        v.push(b'A' + ((c - 1) % 26) as u8);
        c = (c - 1) / 26;
    }
    v.reverse();
    String::from_utf8(v).unwrap_or_default()
}
/// `C14` for 0-based (13, 2).
pub fn a1(r: u32, c: u32) -> String {
    format!("{}{}", letters(c), r + 1)
}
/// `C14` or `$C$14` to 0-based (row, column).
pub fn parse_a1(s: &str) -> Option<(u32, u32)> {
    let s = s.replace('$', "");
    let n = s.find(|c: char| c.is_ascii_digit())?;
    let r: u32 = s[n..].parse().ok()?;
    Some((r.checked_sub(1)?, col_no(&s[..n])?))
}
/// `A1:C5` (or a single cell) to 0-based inclusive (r1, c1, r2, c2).
pub fn parse_range(s: &str) -> Option<[u32; 4]> {
    let (a, b) = s.split_once(':').unwrap_or((s, s));
    let ((r1, c1), (r2, c2)) = (parse_a1(a)?, parse_a1(b)?);
    Some([r1.min(r2), c1.min(c2), r1.max(r2), c1.max(c2)])
}
pub fn range(r: [u32; 4]) -> String {
    if r[0] == r[2] && r[1] == r[3] {
        a1(r[0], r[1])
    } else {
        format!("{}:{}", a1(r[0], r[1]), a1(r[2], r[3]))
    }
}

/// One end of a reference; a missing row or column means a whole column or row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct End {
    pub row: Option<(u32, bool)>,
    pub col: Option<(u32, bool)>,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Part<'a> {
    Other(&'a str),
    /// Sheet prefix as written (`Jul!`, `'My sheet'!`) or empty, then one or two ends.
    Ref(&'a str, End, Option<End>),
}
pub(crate) fn end(s: &str) -> Option<(End, usize)> {
    let b = s.as_bytes();
    let mut i = 0;
    let da = b.first() == Some(&b'$');
    if da {
        i += 1
    }
    let cs = i;
    while i < b.len() && b[i].is_ascii_alphabetic() {
        i += 1
    }
    let col = if i > cs {
        Some((col_no(&s[cs..i])?, da))
    } else {
        None
    };
    let mut dr = da && col.is_none();
    if col.is_some() && b.get(i) == Some(&b'$') {
        dr = true;
        i += 1;
    }
    let rs = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1
    }
    let row = if i > rs {
        Some((
            s[rs..i]
                .parse::<u32>()
                .ok()
                .filter(|r| (1..=1_048_576).contains(r))?
                - 1,
            dr,
        ))
    } else {
        None
    };
    if row.is_none() && (col.is_none() || i > cs + 3 + 1) {
        return None;
    }
    if row.is_none() && b[i - 1] == b'$' {
        return None;
    }
    Some((End { row, col }, i))
}
fn word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'.' || c >= 128
}
/// Splits a formula (no leading `=`) into references and everything else.
pub fn parts(f: &str) -> Vec<Part<'_>> {
    let b = f.as_bytes();
    let mut out = vec![];
    let (mut from, mut i) = (0, 0);
    while i < b.len() {
        match b[i] {
            b'"' => {
                i += 1;
                while i < b.len() && b[i] != b'"' {
                    i += 1
                }
                i += 1;
            }
            b'[' => {
                let mut depth = 0;
                while i < b.len() {
                    if b[i] == b'[' {
                        depth += 1
                    }
                    if b[i] == b']' {
                        depth -= 1
                    }
                    i += 1;
                    if depth == 0 {
                        break;
                    }
                }
            }
            c if word(c) || c == b'$' || c == b'\'' => {
                let start = i;
                // a sheet name in front
                let mut j = i;
                if c == b'\'' {
                    j += 1;
                    while j < b.len() && !(b[j] == b'\'' && b.get(j + 1) != Some(&b'\'')) {
                        j += if b[j] == b'\'' { 2 } else { 1 }
                    }
                    j += 1;
                } else {
                    while j < b.len() && word(b[j]) {
                        j += 1
                    }
                }
                let at = if b.get(j) == Some(&b'!') {
                    j + 1
                } else {
                    start
                };
                let mut hit = None;
                if at <= b.len() && f.is_char_boundary(at) {
                    if let Some((e1, n)) = end(&f[at..]) {
                        let mut stop = at + n;
                        let mut e2 = None;
                        if b.get(stop) == Some(&b':') {
                            if let Some((e, m)) = end(&f[stop + 1..]) {
                                if e.row.is_some() == e1.row.is_some()
                                    && e.col.is_some() == e1.col.is_some()
                                {
                                    e2 = Some(e);
                                    stop += 1 + m;
                                }
                            }
                        }
                        let whole = e1.row.is_some() && e1.col.is_some();
                        let next = b.get(stop).copied().unwrap_or(b' ');
                        if (whole || e2.is_some()) && !word(next) && next != b'(' && next != b'!' {
                            hit = Some((e1, e2, stop));
                        }
                    }
                }
                if let Some((e1, e2, stop)) = hit {
                    if from < start {
                        out.push(Part::Other(&f[from..start]))
                    }
                    out.push(Part::Ref(&f[start..at], e1, e2));
                    from = stop;
                    i = stop;
                } else {
                    i = j.max(start + 1);
                    if c == b'$' {
                        i = start + 1
                    }
                }
            }
            _ => i += 1,
        }
    }
    if from < f.len() {
        out.push(Part::Other(&f[from..]))
    }
    out
}
fn show(e: End) -> String {
    let mut s = String::new();
    if let Some((c, a)) = e.col {
        if a {
            s.push('$')
        }
        s.push_str(&letters(c));
    }
    if let Some((r, a)) = e.row {
        if a {
            s.push('$')
        }
        s.push_str(&(r + 1).to_string());
    }
    s
}
/// Rewrites every reference. `f` gets the sheet prefix and both ends; `None` gives `#REF!`.
pub fn map_refs(
    formula: &str,
    mut f: impl FnMut(&str, End, Option<End>) -> Option<(End, Option<End>)>,
) -> String {
    let mut out = String::with_capacity(formula.len() + 8);
    for p in parts(formula) {
        match p {
            Part::Other(s) => out.push_str(s),
            Part::Ref(sheet, a, b) => {
                out.push_str(sheet);
                match f(sheet, a, b) {
                    Some((a, b)) => {
                        out.push_str(&show(a));
                        if let Some(b) = b {
                            out.push(':');
                            out.push_str(&show(b));
                        }
                    }
                    None => out.push_str("#REF!"),
                }
            }
        }
    }
    out
}
/// The formula as it reads after being copied `dr` rows down and `dc` columns right.
pub fn shift(formula: &str, dr: i64, dc: i64) -> String {
    let mv = |e: End| -> Option<End> {
        let go = |v: Option<(u32, bool)>, d: i64| match v {
            Some((n, false)) => {
                let n = n as i64 + d;
                (n >= 0).then_some(Some((n as u32, false)))
            }
            v => Some(v),
        };
        Some(End {
            row: go(e.row, dr)?,
            col: go(e.col, dc)?,
        })
    };
    map_refs(formula, |_, a, b| {
        Some((mv(a)?, b.map_or(Some(None), |b| mv(b).map(Some))?))
    })
}
/// Relative form: `B2*C2` in D2 is `RC[-2]*RC[-1]`.
pub fn relative(formula: &str, r: u32, c: u32) -> String {
    let one = |e: End| {
        let axis = |k: char, v: Option<(u32, bool)>, own: u32| match v {
            None => String::new(),
            Some((n, true)) => format!("{k}{}", n + 1),
            Some((n, false)) if n == own => k.to_string(),
            Some((n, false)) => format!("{k}[{}]", n as i64 - own as i64),
        };
        axis('R', e.row, r) + &axis('C', e.col, c)
    };
    let mut out = String::with_capacity(formula.len());
    for p in parts(formula) {
        match p {
            Part::Other(s) => out.push_str(s),
            Part::Ref(sheet, a, b) => {
                out.push_str(sheet);
                out.push_str(&one(a));
                if let Some(b) = b {
                    out.push(':');
                    out.push_str(&one(b));
                }
            }
        }
    }
    out
}
/// One cell's own formula out of an array formula that fills `area`.
pub fn array_element(formula: &str, area: [u32; 4], r: u32, c: u32) -> String {
    if area[0] == area[2] && area[1] == area[3] {
        return formula.to_string();
    }
    let (h, w) = (area[2] - area[0], area[3] - area[1]);
    map_refs(formula, |_, a, b| {
        let (Some(b2), Some((r1, _)), Some((c1, _))) = (b, a.row, a.col) else {
            return Some((a, b));
        };
        let (r2, c2) = (b2.row?.0, b2.col?.0);
        let rows = r2 - r1 == h;
        let cols = c2 - c1 == w;
        if (rows || r1 == r2) && (cols || c1 == c2) && (r2 > r1 || c2 > c1) {
            let row = if rows { r1 + r - area[0] } else { r1 };
            let col = if cols { c1 + c - area[1] } else { c1 };
            Some((
                End {
                    row: Some((row, false)),
                    col: Some((col, false)),
                },
                None,
            ))
        } else {
            Some((a, b))
        }
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refs() {
        assert_eq!(
            relative("B2*$C$1+LOG10(D2)", 1, 4),
            "RC[-3]*R1C3+LOG10(RC[-1])"
        );
        assert_eq!(
            shift("SUM(A1:A5)&\"A1\"&'My A1'!B2&Jul!$B3", 2, 1),
            "SUM(B3:B7)&\"A1\"&'My A1'!C4&Jul!$B5"
        );
        assert_eq!(
            shift("VLOOKUP(A2,Lists!A:B,2,0)", 1, 0),
            "VLOOKUP(A3,Lists!A:B,2,0)"
        );
        assert_eq!(shift("SUM(Table1[QTY])+1:1", 1, 0), "SUM(Table1[QTY])+2:2");
        assert_eq!(shift("A1", -1, 0), "#REF!");
        assert_eq!(array_element("B2:B9*C2:C9", [1, 3, 8, 3], 4, 3), "B5*C5");
        assert_eq!(letters(701), "ZZ");
        assert_eq!(col_no("AA"), Some(26));
        assert_eq!(relative("TRUE+PI()+A1B", 0, 0), "TRUE+PI()+A1B");
    }
}
