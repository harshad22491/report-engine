//! Signs that a SELECT was fitted to the old rows instead of saying a rule.
use find::cell::{key, text_date, Key};
use model::Value;

#[derive(Clone, Debug, PartialEq)]
struct Lit {
    text: String,
    quoted: bool,
    /// Compared with something: after `=`, `<>`, `LIKE`, or in an `IN (...)`.
    compared: bool,
}
#[derive(Debug, Default)]
pub struct Shape {
    lits: Vec<Lit>,
    /// Lengths of the `IN (...)` lists of fixed values.
    lists: Vec<usize>,
    /// Most `WHEN`s in one `CASE`.
    whens: usize,
}

pub fn shape(sql: &str) -> Shape {
    let c: Vec<char> = sql.chars().collect();
    let mut s = Shape::default();
    let mut i = 0;
    let mut prev = String::new();
    let mut before = String::new();
    // open brackets: Some(n) inside IN (...)
    let mut open: Vec<Option<usize>> = vec![];
    let mut cases: Vec<usize> = vec![];
    while i < c.len() {
        let a = i;
        if c[i].is_whitespace() {
            i += 1;
            continue;
        }
        let quote = match c[i] {
            '\'' => Some('\''),
            '"' => Some('"'),
            '`' => Some('`'),
            '[' => Some(']'),
            _ => None,
        };
        let mut lit = None;
        let word: String;
        if let Some(q) = quote {
            i += 1;
            let mut t = String::new();
            while i < c.len() {
                if c[i] == q {
                    if c.get(i + 1) == Some(&q) {
                        i += 1;
                    } else {
                        break;
                    }
                }
                t.push(c[i]);
                i += 1;
            }
            i += 1;
            word = if q == '\'' { "'".into() } else { "name".into() };
            if q == '\'' {
                lit = Some((t, true));
            }
        } else if c[i].is_alphanumeric() || c[i] == '_' {
            while i < c.len() && (c[i].is_alphanumeric() || matches!(c[i], '_' | '.')) {
                i += 1;
            }
            word = c[a..i].iter().collect::<String>().to_uppercase();
            if c[a].is_ascii_digit() {
                lit = Some((word.clone(), false));
            }
        } else {
            i += 1;
            word = c[a].to_string();
        }
        match word.as_str() {
            "(" => open.push((prev == "IN").then_some(0)),
            ")" => {
                if let Some(Some(n)) = open.pop() {
                    s.lists.push(n);
                }
            }
            "CASE" => cases.push(0),
            "WHEN" => {
                if let Some(n) = cases.last_mut() {
                    *n += 1;
                    s.whens = s.whens.max(*n);
                }
            }
            "END" => {
                cases.pop();
            }
            _ => {}
        }
        if let Some((text, quoted)) = lit {
            let listed = matches!(open.last(), Some(Some(_)));
            if let Some(Some(n)) = open.last_mut() {
                *n += 1;
            }
            // `<>`, `<=` are two signs here, a comparison all the same; `WHEN 'x'` compares too
            let compared = listed
                || matches!(prev.as_str(), "=" | "LIKE" | "WHEN")
                || prev == ">" && before == "<";
            s.lits.push(Lit {
                text,
                quoted,
                compared,
            });
        }
        before = std::mem::replace(&mut prev, word);
    }
    s
}

/// `few`: values that stand on at most a few lines of the workbook, in headings that tell lines apart.
/// Returns (names single lines, the alarm in words).
pub fn alarms(sql: &str, few: &std::collections::HashSet<Key>) -> Vec<(bool, String)> {
    let s = shape(sql);
    let mut out = vec![];
    let mut named: Vec<&str> = s
        .lits
        .iter()
        .filter(|l| l.compared && text_date(&l.text, false).is_none())
        .filter(|l| {
            if l.quoted {
                l.text.trim().chars().count() >= 3
            } else {
                l.text.parse::<f64>().is_ok_and(|x| x >= 1000.0)
            }
        })
        .filter(|l| few.contains(&key(&Value::text(&l.text))))
        .map(|l| l.text.as_str())
        .collect();
    named.sort();
    named.dedup();
    if !named.is_empty() {
        out.push((
            true,
            format!(
                "the SELECT names single lines of the workbook ({}{}): that is a list of exceptions, no rule",
                named.iter().take(5).copied().collect::<Vec<_>>().join(", "),
                if named.len() > 5 { ", ..." } else { "" }
            ),
        ));
    }
    if let Some(n) = s.lists.iter().max().filter(|n| **n > 12) {
        out.push((
            false,
            format!("a list of {n} fixed values: is there no flag, type or group in the database that says the same?"),
        ));
    }
    if s.whens > 10 {
        out.push((
            false,
            format!(
                "a CASE with {} branches: look for the table that holds this list",
                s.whens
            ),
        ));
    }
    let mut dates: Vec<&str> = s
        .lits
        .iter()
        .filter(|l| l.quoted && text_date(&l.text, false).is_some())
        .map(|l| l.text.as_str())
        .collect();
    dates.sort();
    dates.dedup();
    if dates.len() > 3 {
        out.push((
            false,
            format!(
                "{} fixed dates: a rule changes once or twice, not {} times",
                dates.len(),
                dates.len()
            ),
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn counts() {
        let s = shape("SELECT CASE a WHEN 'x' THEN 1 WHEN 'y' THEN 2 END, CASE WHEN b <> 'it''s' THEN 0 END FROM t WHERE c IN (1, 2, 3) AND d IN (SELECT e FROM f)");
        assert_eq!(s.whens, 2);
        assert_eq!(s.lists, [3, 0]);
        assert!(s.lits.contains(&Lit {
            text: "it's".into(),
            quoted: true,
            compared: true
        }));
        assert!(s.lits.contains(&Lit {
            text: "0".into(),
            quoted: false,
            compared: false
        }));
    }
    #[test]
    fn single_lines_are_named() {
        let few = [key(&Value::text("A-1041")), key(&Value::Int(1000))]
            .into_iter()
            .collect();
        let hard = |q: &str| alarms(q, &few).iter().any(|a| a.0);
        assert!(hard("SELECT x FROM t WHERE no NOT IN ('A-1041')"));
        assert!(hard("SELECT x FROM t WHERE no <> 1000"));
        assert!(!hard("SELECT x / 1000 FROM t WHERE k = 'A'"));
    }
}
