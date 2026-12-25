//! Formulas cut into the cells they point at and the words between.
#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    Word(String),
    Area(Area),
}
/// `Sheet!$A1:B2`. A row or column of 0 means the whole row or column.
#[derive(Clone, Debug, PartialEq)]
pub struct Area {
    pub sheet: Option<String>,
    pub from: Point,
    pub to: Option<Point>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub row: u32,
    pub col: u32,
    pub fixed_row: bool,
    pub fixed_col: bool,
}
impl Area {
    pub fn last(&self) -> Point {
        self.to.unwrap_or(self.from)
    }
}
pub fn letters(mut col: u32) -> String {
    let mut s = vec![];
    while col > 0 {
        s.push(b'A' + ((col - 1) % 26) as u8);
        col = (col - 1) / 26;
    }
    s.reverse();
    String::from_utf8(s).unwrap_or_default()
}
pub fn cell(s: &str) -> Option<(u32, u32)> {
    let (p, n) = point(s.as_bytes())?;
    (n == s.len() && p.row > 0 && p.col > 0).then_some((p.row, p.col))
}
/// A cell, `$A` or `$1` at the start of the text, and how long it is.
fn point(b: &[u8]) -> Option<(Point, usize)> {
    let mut i = 0;
    let dollar = |i: &mut usize| {
        let d = b.get(*i) == Some(&b'$');
        *i += d as usize;
        d
    };
    let first = dollar(&mut i);
    let start = i;
    let mut col = 0u32;
    while let Some(c) = b.get(i).filter(|c| c.is_ascii_alphabetic()) {
        if i - start == 3 {
            return None;
        }
        col = col * 26 + (c.to_ascii_uppercase() - b'A') as u32 + 1;
        i += 1;
    }
    let second = if col > 0 { dollar(&mut i) } else { first };
    let digits = i;
    let mut row = 0u32;
    while let Some(c) = b.get(i).filter(|c| c.is_ascii_digit()) {
        row = row.checked_mul(10)?.checked_add((c - b'0') as u32)?;
        i += 1;
    }
    if i == digits && col > 0 && second {
        return None;
    }
    (col <= 16384 && row <= 1_048_576 && i > 0 && (col > 0 || row > 0)).then_some((
        Point {
            row,
            col,
            fixed_row: second,
            fixed_col: first && col > 0,
        },
        i,
    ))
}
pub fn pieces(f: &str) -> Vec<Piece> {
    let b = f.as_bytes();
    let part =
        |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'$' | b'\\') || c >= 128;
    let mut out = vec![];
    let mut word = String::new();
    let mut i = 0;
    let quoted = |i: usize, q: u8| {
        let mut j = i + 1;
        while j < b.len() {
            if b[j] == q {
                if b.get(j + 1) != Some(&q) {
                    return j + 1;
                }
                j += 1;
            }
            j += 1;
        }
        b.len()
    };
    while i < b.len() {
        let start = i;
        let mut sheet = None;
        match b[i] {
            b'"' => {
                i = quoted(i, b'"');
                word.push_str(&f[start..i]);
                continue;
            }
            b'[' => {
                // a table's column, or another workbook
                while i < b.len() && b[i] != b']' {
                    i += 1;
                }
                i = (i + 1).min(b.len());
                word.push_str(&f[start..i]);
                continue;
            }
            b'\'' => {
                let j = quoted(i, b'\'');
                if b.get(j) != Some(&b'!') {
                    word.push_str(&f[start..j]);
                    i = j;
                    continue;
                }
                sheet = Some(f[i + 1..j - 1].replace("''", "'"));
                i = j + 1;
            }
            c if part(c) => {}
            _ => {
                let n = f[i..].chars().next().map_or(1, char::len_utf8);
                word.push_str(&f[i..i + n]);
                i += n;
                continue;
            }
        }
        let run = |i: usize| i + b[i..].iter().take_while(|c| part(**c)).count();
        let mut j = run(i);
        if sheet.is_none() && b.get(j) == Some(&b'!') {
            sheet = Some(f[i..j].to_string());
            i = j + 1;
            j = run(i);
        }
        let whole = |a: usize, z: usize| point(&b[a..z]).filter(|p| p.1 == z - a).map(|p| p.0);
        let from = whole(i, j).filter(|_| b.get(j) != Some(&b'('));
        let to = from.and_then(|p| {
            let z = (b.get(j) == Some(&b':')).then(|| run(j + 1))?;
            let q = whole(j + 1, z)?;
            ((p.row == 0) == (q.row == 0) && (p.col == 0) == (q.col == 0)).then_some((q, z))
        });
        match (from, to) {
            (Some(p), Some((q, z))) => {
                out.push(Piece::Word(std::mem::take(&mut word)));
                out.push(Piece::Area(Area {
                    sheet,
                    from: p,
                    to: Some(q),
                }));
                i = z;
            }
            (Some(p), None) if p.row > 0 && p.col > 0 => {
                out.push(Piece::Word(std::mem::take(&mut word)));
                out.push(Piece::Area(Area {
                    sheet,
                    from: p,
                    to: None,
                }));
                i = j;
            }
            _ => {
                i = j.max(start + 1);
                word.push_str(&f[start..i]);
            }
        }
    }
    out.push(Piece::Word(word));
    out
}
/// The formula as it reads some rows down and columns right.
pub fn moved(f: &str, down: i64, right: i64) -> String {
    let go = |p: Point| Point {
        row: match p.row {
            0 => 0,
            r if p.fixed_row => r,
            r => (r as i64 + down).max(1) as u32,
        },
        col: match p.col {
            0 => 0,
            c if p.fixed_col => c,
            c => (c as i64 + right).max(1) as u32,
        },
        ..p
    };
    pieces(f)
        .into_iter()
        .map(|p| match p {
            Piece::Word(w) => w,
            Piece::Area(a) => show(&Area {
                from: go(a.from),
                to: a.to.map(go),
                ..a
            }),
        })
        .collect()
}
pub fn show(a: &Area) -> String {
    let one = |p: Point| {
        let mut s = String::new();
        if p.col > 0 {
            s += if p.fixed_col { "$" } else { "" };
            s += &letters(p.col);
        }
        if p.row > 0 {
            s += if p.fixed_row { "$" } else { "" };
            s += &p.row.to_string();
        }
        s
    };
    let sheet = a
        .sheet
        .as_ref()
        .map_or(String::new(), |s| format!("'{}'!", s.replace('\'', "''")));
    format!(
        "{sheet}{}{}",
        one(a.from),
        a.to.map_or(String::new(), |t| format!(":{}", one(t)))
    )
}
/// How the formula looks from its own cell: the same text for the same pattern in every row.
pub fn pattern(f: &str, row: u32, col: u32) -> String {
    let one = |p: Point| {
        let r = match p.row {
            0 => String::new(),
            _ if p.fixed_row => "R$".into(),
            r => format!("R{}", r as i64 - row as i64),
        };
        let c = match p.col {
            0 => String::new(),
            c if p.fixed_col => format!("C${c}"),
            c => format!("C{}", c as i64 - col as i64),
        };
        r + &c
    };
    pieces(f)
        .into_iter()
        .map(|p| match p {
            Piece::Word(w) => w.split_whitespace().collect::<String>().to_uppercase(),
            Piece::Area(a) => {
                let s = a.sheet.map_or("", |_| "!");
                let t = a.to.map_or(String::new(), |t| format!(":{}", one(t)));
                format!("{s}{}{t}", one(a.from))
            }
        })
        .collect()
}
