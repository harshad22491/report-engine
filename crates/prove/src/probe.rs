//! What a statement does with the masked columns: does it cut their words into pieces, turn letters into
//! numbers, or compare them with letters somebody guessed? A careful reader of the statement, no proof
//! against somebody who wants the names at any price.
use std::collections::HashSet;

/// Functions that give a whole value back, or nothing of it.
#[rustfmt::skip]
const WHOLE: &[&str] = &[
    "trim", "ltrim", "rtrim", "btrim", "upper", "lower", "ucase", "lcase", "initcap", "coalesce", "ifnull", "isnull", "nvl",
    "nullif", "iif", "choose", "decode", "max", "min", "count", "count_big", "group_concat", "string_agg", "array_agg",
    "concat", "concat_ws", "first_value", "last_value", "nth_value", "lag", "lead", "any_value", "cast",
    "try_cast", "convert", "try_convert", "typeof", "row_number", "rank", "dense_rank", "length", "len", "char_length",
    "datalength", "octet_length", "greatest", "least", "sum", "avg", "total", "field", "isnumeric",
];
/// Letters as numbers, or a sign for how a word sounds.
#[rustfmt::skip]
const CODES: &[&str] = &["ascii", "unicode", "hex", "soundex", "ord", "to_hex", "encode", "to_base64", "md5", "difference"];
/// Words of the language that can stand before a bracket or beside a name.
#[rustfmt::skip]
const WORDS: &[&str] = &[
    "select", "distinct", "from", "where", "and", "or", "not", "in", "on", "as", "by", "group", "order", "having", "join",
    "left", "right", "inner", "outer", "full", "cross", "union", "all", "case", "when", "then", "else", "end", "is", "null",
    "like", "ilike", "glob", "regexp", "between", "exists", "with", "limit", "offset", "over", "partition", "values",
    "asc", "desc", "collate", "nocase", "escape", "using", "filter", "rows", "preceding", "following", "materialized",
];
#[derive(Clone, Debug, PartialEq)]
enum T {
    Name(String),
    Word(String),
    Text(String),
    Sign(char),
}
fn cut(sql: &str) -> Vec<T> {
    let c: Vec<char> = sql.chars().collect();
    let (mut i, mut out) = (0, vec![]);
    while i < c.len() {
        let end = match c[i] {
            '\'' => '\'',
            '"' => '"',
            '`' => '`',
            '[' => ']',
            x if x.is_alphanumeric() || x == '_' => {
                let a = i;
                while i < c.len() && (c[i].is_alphanumeric() || matches!(c[i], '_' | '$' | '#')) {
                    i += 1;
                }
                let w = c[a..i].iter().collect::<String>().to_lowercase();
                out.push(match WORDS.contains(&w.as_str()) {
                    // LEFT(x, 2) is a function, LEFT JOIN is not
                    true if !(matches!(w.as_str(), "left" | "right")
                        && next(&c, i) == Some('(')) =>
                    {
                        T::Word(w)
                    }
                    _ => T::Name(w),
                });
                continue;
            }
            x => {
                i += 1;
                if !x.is_whitespace() {
                    out.push(T::Sign(x));
                }
                continue;
            }
        };
        let text = c[i] == '\'';
        let mut t = String::new();
        i += 1;
        while i < c.len() {
            if c[i] == end {
                if c.get(i + 1) == Some(&end) && end != ']' {
                    i += 1;
                } else {
                    break;
                }
            }
            t.push(c[i]);
            i += 1;
        }
        i += 1;
        out.push(match text {
            true => T::Text(t),
            false => T::Name(t.to_lowercase()),
        });
    }
    out
}
fn next(c: &[char], i: usize) -> Option<char> {
    c[i..].iter().copied().find(|x| !x.is_whitespace())
}
/// What was found; `None`: nothing of the kind.
#[derive(Debug, Default, PartialEq)]
pub struct Probe {
    /// A function takes masked words apart: pieces of them can stand in the answer.
    pub cuts: bool,
    /// The same for a column of long numbers.
    pub digits: bool,
    /// A function that turns letters into numbers, on a masked column.
    pub codes: Option<String>,
    /// A masked column compared with letters that are no made-up word and no shown one.
    pub guess: Option<String>,
}
/// `masked`, `numbers`: names of columns, small letters. `strange`: would this text be a guess?
pub fn look(
    sql: &str,
    masked: &HashSet<String>,
    numbers: &HashSet<String>,
    strange: &dyn Fn(&str) -> bool,
) -> Probe {
    let t = cut(sql);
    let mut partner = vec![usize::MAX; t.len()];
    let mut open = vec![];
    for (i, x) in t.iter().enumerate() {
        match x {
            T::Sign('(') => open.push(i),
            T::Sign(')') => {
                if let Some(a) = open.pop() {
                    partner[a] = i;
                    partner[i] = a;
                }
            }
            _ => {}
        }
    }
    // a masked column under another name is masked
    let spread = |start: &HashSet<String>| -> HashSet<String> {
        let mut all = start.clone();
        loop {
            let before = all.len();
            let is = |x: &T, all: &HashSet<String>| matches!(x, T::Name(n) if all.contains(n));
            for i in 1..t.len() {
                let T::Name(new) = &t[i] else { continue };
                if all.contains(new) {
                    continue;
                }
                let from = match &t[i - 1] {
                    T::Word(w) if w == "as" && i > 1 => i - 2,
                    T::Name(_) | T::Text(_) | T::Sign(')') => i - 1,
                    T::Word(w) if w == "end" => i - 1,
                    _ => continue,
                };
                // back to the beginning of the expression
                let (mut j, mut deep, mut hit) = (from as i64, 0, false);
                while j >= 0 {
                    match &t[j as usize] {
                        T::Sign(')') => deep += 1,
                        T::Sign('(') if deep == 0 => break,
                        T::Sign('(') => deep -= 1,
                        T::Sign(',') if deep == 0 => break,
                        T::Word(w)
                            if deep == 0 && matches!(w.as_str(), "select" | "from" | "where") =>
                        {
                            break
                        }
                        x => hit |= is(x, &all),
                    }
                    j -= 1;
                }
                if hit {
                    all.insert(new.clone());
                }
            }
            // WITH a(x, y) AS (SELECT ...)
            for i in 0..t.len() {
                if t[i] != T::Sign('(') || partner[i] == usize::MAX {
                    continue;
                }
                let z = partner[i];
                let mut b = z + 1;
                if t.get(b) != Some(&T::Word("as".into())) {
                    continue;
                }
                b += 1;
                while matches!(t.get(b), Some(T::Word(_))) {
                    b += 1;
                }
                if t.get(b) == Some(&T::Sign('('))
                    && partner[b] != usize::MAX
                    && t[b..partner[b]].iter().any(|x| is(x, &all))
                {
                    for x in &t[i + 1..z] {
                        if let T::Name(n) = x {
                            all.insert(n.clone());
                        }
                    }
                }
            }
            if all.len() == before {
                return all;
            }
        }
    };
    let (names, long) = (spread(masked), spread(numbers));
    let has = |a: usize, z: usize, all: &HashSet<String>| {
        t[a..z]
            .iter()
            .any(|x| matches!(x, T::Name(n) if all.contains(n)))
    };
    let mut out = Probe::default();
    for i in 1..t.len() {
        let (T::Sign('('), T::Name(f)) = (&t[i], &t[i - 1]) else {
            continue;
        };
        if partner[i] == usize::MAX || WHOLE.contains(&f.as_str()) {
            continue;
        }
        // the name of a part of a WITH is no function
        if i > 1 && matches!(&t[i - 2], T::Word(w) if w == "with" || w == "from" || w == "join") {
            continue;
        }
        let (n, l) = (has(i, partner[i], &names), has(i, partner[i], &long));
        if (n || l) && CODES.contains(&f.as_str()) {
            out.codes = Some(f.clone());
        }
        out.cuts |= n;
        out.digits |= l;
    }
    // PostgreSQL and SQLite cut with signs too: x -> 1, x ~ 'r', x::bytea
    for i in 0..t.len() {
        let T::Text(s) = &t[i] else { continue };
        if !strange(s) {
            continue;
        }
        let beside = |i: usize| -> bool {
            match &t[i] {
                T::Name(n) => names.contains(n) || long.contains(n),
                T::Sign(')') if partner[i] != usize::MAX => {
                    has(partner[i], i, &names) || has(partner[i], i, &long)
                }
                T::Sign('(') if partner[i] != usize::MAX => {
                    has(i, partner[i], &names) || has(i, partner[i], &long)
                }
                _ => false,
            }
        };
        let joins = |x: &T| {
            matches!(
                x,
                T::Text(_) | T::Sign('=' | '<' | '>' | '!' | '~' | '|' | '(' | ',' | '*')
            ) || matches!(x, T::Word(w) if ["like", "ilike", "glob", "regexp", "in", "not", "between", "and", "collate", "nocase"].contains(&w.as_str()))
        };
        let (mut j, mut op, mut hit) = (i, false, false);
        while j > 0 {
            j -= 1;
            if !joins(&t[j]) {
                hit = op && beside(j);
                break;
            }
            // coalesce(x, 'none') asks nothing
            if t[j] == T::Sign('(') {
                match j.checked_sub(1).map(|k| &t[k]) {
                    Some(T::Name(f)) if WHOLE.contains(&f.as_str()) => break,
                    Some(T::Name(_)) => {
                        hit = has(j, partner[j].min(t.len()), &names);
                        break;
                    }
                    _ => {}
                }
            }
            if t[j] == T::Sign(',') {
                // in a list of IN, or an argument: of which function?
                let mut deep = 0;
                let mut k = j;
                while k > 0 {
                    k -= 1;
                    match t[k] {
                        T::Sign(')') => deep += 1,
                        T::Sign('(') if deep == 0 => break,
                        T::Sign('(') => deep -= 1,
                        _ => {}
                    }
                }
                match k.checked_sub(1).map(|k| &t[k]) {
                    Some(T::Word(w)) if w == "in" => {}
                    Some(T::Name(f)) if t[k] == T::Sign('(') && !WHOLE.contains(&f.as_str()) => {
                        hit = has(k, i, &names) || has(k, i, &long);
                        break;
                    }
                    _ => break,
                }
            }
            op |= !matches!(t[j], T::Text(_) | T::Sign('(' | ','));
        }
        // 'R' < x
        if let (Some(T::Sign('=' | '<' | '>' | '!')), false) = (t.get(i + 1), hit) {
            let k = (i + 1..t.len()).find(|k| !matches!(t[*k], T::Sign('=' | '<' | '>' | '!')));
            hit = k.is_some_and(beside);
        }
        if hit {
            out.guess = Some(s.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn p(sql: &str) -> Probe {
        let set = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<HashSet<_>>();
        // made-up words begin with X here
        let strange = |s: &str| {
            s.split(|c: char| !c.is_alphabetic())
                .any(|w| !w.is_empty() && !w.starts_with('X'))
        };
        look(sql, &set(&["nm", "party name"]), &set(&["tel"]), &strange)
    }
    #[test]
    fn pieces_and_codes() {
        for q in [
            "SELECT substr(nm, 1, 1) FROM a",
            "SELECT LEFT(\"Party Name\", 2) FROM a",
            "SELECT replace(upper(nm), 'Xa', '') FROM a",
            "WITH b AS (SELECT upper(nm) AS q FROM a) SELECT substr(q, 2, 1) FROM b",
            "WITH b(q) AS (SELECT nm FROM a) SELECT reverse(q) FROM b",
            "SELECT substr(z, 1, 1) FROM (SELECT nm || '' z FROM a)",
        ] {
            assert!(p(q).cuts, "{q}");
        }
        assert!(p("SELECT hex(nm) FROM a").codes.is_some());
        assert!(p("SELECT unicode(substr(nm, 1, 1)) FROM a").codes.is_some());
        assert!(p("SELECT substr(tel, 1, 3) FROM a").digits);
        for q in [
            "SELECT nm, substr(dt, 1, 7) FROM a",
            "SELECT max(nm), count(*) FROM a LEFT JOIN b ON a.id = b.id WHERE strftime('%Y', dt) = '2026'",
        ] {
            assert_eq!(p(q), Probe::default(), "{q}");
        }
    }
    #[test]
    fn guesses() {
        for q in [
            "SELECT count(*) FROM a WHERE nm LIKE 'R%'",
            "SELECT 1 FROM a WHERE upper(trim(nm)) = 'RAVI'",
            "SELECT 1 FROM a WHERE nm IN ('Xabeno', 'Ravi')",
            "SELECT 1 FROM a WHERE nm BETWEEN 'A' AND 'M'",
            "SELECT 1 FROM a WHERE 'R' < nm",
            "SELECT instr(nm, 'v') FROM a",
            "SELECT 1 FROM (SELECT nm q FROM a) WHERE q >= 'S'",
        ] {
            assert!(p(q).guess.is_some(), "{q}");
        }
        for q in [
            "SELECT nm FROM a WHERE kind LIKE 'S%' AND nm = 'Xabeno Xil'",
            "SELECT coalesce(nm, 'nobody') FROM a",
            "SELECT nm, CASE WHEN nm = 'Xabeno' THEN 'yes' ELSE 'no' END z FROM a WHERE strftime('%Y', dt) = '2026'",
        ] {
            assert!(p(q).guess.is_none(), "{q}: {:?}", p(q));
        }
    }
}
