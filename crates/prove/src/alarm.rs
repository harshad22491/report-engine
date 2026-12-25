//! Signs that a SELECT was fitted to the old rows instead of saying a rule.
use find::cell::{key, text_date, Key};
use model::Value;

#[derive(Clone, Debug, PartialEq)]
struct Lit {
    text: String,
    quoted: bool,
    /// Compared with something: after `=`, `<>`, `LIKE`, or in an `IN (...)`.
    compared: bool,
    /// What a `CASE` gives: after `THEN` or `ELSE`.
    given: bool,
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
                given: matches!(prev.as_str(), "THEN" | "ELSE"),
            });
        }
        before = std::mem::replace(&mut prev, word);
    }
    s
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The SELECT names single lines of the workbook.
    Lines,
    /// It holds a list where a rule should be.
    List,
    /// Worth a look.
    Note,
}

/// `few`: values that stand on at most a few lines of the workbook, in headings that tell lines apart.
/// Returns each alarm in words.
pub fn alarms(sql: &str, few: &std::collections::HashSet<Key>) -> Vec<(Kind, String)> {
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
            Kind::Lines,
            format!(
                "the SELECT names single lines of the workbook ({}{}): that is a list of exceptions, no rule",
                named.iter().take(5).map(|t| format!("\"{t}\"")).collect::<Vec<_>>().join(", "),
                if named.len() > 5 { ", ..." } else { "" }
            ),
        ));
    }
    match s.lists.iter().max().copied().unwrap_or(0) {
        n if n > 12 => out.push((
            Kind::List,
            format!("a list of {n} fixed values where a rule should be: look for a flag, a type or a group in the database; if there is none, ask the client"),
        )),
        n if n >= 4 => out.push((
            Kind::Note,
            format!("a list of {n} fixed values: fine for types or codes, wrong for customers, items or people. Ask the client whether it is complete"),
        )),
        _ => {}
    }
    if s.whens > 10 {
        out.push((
            Kind::Note,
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
            Kind::Note,
            format!(
                "{} fixed dates: a rule changes once or twice, not {} times",
                dates.len(),
                dates.len()
            ),
        ));
    }
    out
}

/// A heading's own values written into the SELECT: a list copied from the workbook, whatever form it has
/// (`IN`, a chain of `OR`, `VALUES`). `headings`: name and distinct values. Returns the alarm in words.
pub fn copied(sql: &str, headings: &[(String, std::collections::HashSet<Key>)]) -> Vec<String> {
    let s = shape(sql);
    let mut l: Vec<&str> = s
        .lits
        .iter()
        .filter(|l| l.quoted && !l.given && l.text.trim().chars().count() >= 3)
        .filter(|l| text_date(&l.text, false).is_none())
        .map(|l| l.text.trim())
        .collect();
    l.sort();
    l.dedup();
    headings
        .iter()
        .filter_map(|(h, v)| {
            let n = l.iter().filter(|x| v.contains(&key(&Value::text(x)))).count();
            (n >= 4 && n * 2 >= v.len()).then(|| {
                format!(
                    "the SELECT lists {n} of the {} values under {h}: copied from the workbook, no rule. What do these have in common in the database (a flag, a group, a salesman, a branch)? If nothing, ask the client",
                    v.len()
                )
            })
        })
        .collect()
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
            compared: true,
            given: false
        }));
        assert!(s.lits.contains(&Lit {
            text: "0".into(),
            quoted: false,
            compared: false,
            given: true
        }));
    }
    #[test]
    fn single_lines_are_named() {
        let few = [key(&Value::text("A-1041")), key(&Value::Int(1000))]
            .into_iter()
            .collect();
        let hard = |q: &str| alarms(q, &few).iter().any(|a| a.0 == Kind::Lines);
        assert!(hard("SELECT x FROM t WHERE no NOT IN ('A-1041')"));
        assert!(hard("SELECT x FROM t WHERE no <> 1000"));
        assert!(!hard("SELECT x / 1000 FROM t WHERE k = 'A'"));
    }
    #[test]
    fn a_heading_written_into_the_select() {
        let v: std::collections::HashSet<Key> = (0..6)
            .map(|i| key(&Value::text(format!("Firm {i}"))))
            .collect();
        let h = [("FIRM".to_string(), v)];
        let list = "'Firm 1', 'Firm 2', 'FIRM 3', 'Firm 4'";
        assert_eq!(
            copied(&format!("SELECT x FROM t WHERE nm IN ({list})"), &h).len(),
            1
        );
        assert_eq!(copied("SELECT x FROM t WHERE nm = 'Firm 1' OR nm = 'Firm 2' OR nm = 'Firm 3' OR nm = 'Firm 5'", &h).len(), 1);
        // a code turned into a word gives values of the workbook too
        assert!(copied("SELECT CASE c WHEN 1 THEN 'Firm 1' WHEN 2 THEN 'Firm 2' WHEN 3 THEN 'Firm 3' ELSE 'Firm 4' END FROM t", &h).is_empty());
        assert!(alarms(
            &format!("SELECT x FROM t WHERE id IN ({})", vec!["7"; 13].join(",")),
            &Default::default()
        )
        .iter()
        .any(|a| a.0 == Kind::List));
    }
}
