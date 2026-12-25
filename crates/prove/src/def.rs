//! A report definition: `reports/<name>.toml` with a verdict per heading, `reports/<name>.sql` with the SELECT.
use crate::mask::Mask;
use crate::work::Work;
use crate::{bare, Res};
use model::Value;

/// What the analyst says about one column.
#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    /// The SELECT gives it.
    Sql,
    /// The SELECT gives a first value, people change it on some rows.
    First,
    /// The workbook works it out; its formula stays.
    Formula,
    Typed,
    /// Not looked at yet: how a draft starts.
    Open,
    Constant(Value),
    /// 1, 2, 3 ...; starts again when this heading changes (`sheet`: on every sheet).
    Running(Option<String>),
    Blank,
}
impl Verdict {
    pub fn word(&self) -> &'static str {
        match self {
            Verdict::Sql => "sql",
            Verdict::First => "first",
            Verdict::Formula => "formula",
            Verdict::Typed => "typed",
            Verdict::Open => "open",
            Verdict::Constant(_) => "constant",
            Verdict::Running(_) => "running",
            Verdict::Blank => "blank",
        }
    }
    pub fn selects(&self) -> bool {
        matches!(self, Verdict::Sql | Verdict::First)
    }
}
#[derive(Clone, Debug)]
pub struct Def {
    /// Headings that tell lines apart.
    pub key: Vec<String>,
    /// Result column that holds the report date.
    pub day: Option<String>,
    /// People decide which lines there are; the SELECT only fills them.
    pub rows_by_people: bool,
    /// Why this list is no report to set up.
    pub skip: Option<String>,
    /// What to ask the client about the rows, where the workbook alone cannot settle them.
    pub rows_ask: Option<String>,
    pub columns: Vec<(String, Verdict, String)>,
    /// Columns the analyst vouches for though the workbook has many miscounts, and what to ask the client.
    pub ask: Vec<(String, String)>,
    /// As it goes to the database (made-up words turned back).
    pub sql: String,
    /// As the analyst wrote it.
    pub shown: String,
    pub source: String,
}

pub fn load(w: &Work, name: &str, m: &Mask) -> Res<Def> {
    let read = |ext: &str| {
        let p = w.dir.join("reports").join(format!("{name}.{ext}"));
        std::fs::read_to_string(&p).map_err(|e| format!("reports/{name}.{ext}: {e}"))
    };
    let source = read("toml")?;
    // a report whose columns are all typed needs no SELECT
    let shown = read("sql").unwrap_or_default();
    let mut d = parse(&source, m).map_err(|e| format!("reports/{name}.toml: {e}"))?;
    let shown = plain(&shown);
    d.sql = m.undo_sql(&shown);
    d.shown = shown;
    Ok(d)
}
/// The statement without its comments, which the guard does not let through.
pub fn plain(sql: &str) -> String {
    let c: Vec<char> = sql.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let mut end: Option<char> = None;
    while i < c.len() {
        if let Some(e) = end {
            if c[i] == e {
                end = None;
            }
        } else if c[i] == '-' && c.get(i + 1) == Some(&'-') {
            while i < c.len() && c[i] != '\n' {
                i += 1;
            }
            continue;
        } else if c[i] == '/' && c.get(i + 1) == Some(&'*') {
            i += 2;
            while i < c.len() && !(c[i] == '*' && c.get(i + 1) == Some(&'/')) {
                i += 1;
            }
            i += 2;
            out.push(' ');
            continue;
        } else {
            end = match c[i] {
                '[' => Some(']'),
                q @ ('\'' | '"' | '`') => Some(q),
                _ => None,
            };
        }
        out.push(c[i]);
        i += 1;
    }
    out.trim().to_string()
}
fn value(v: &toml::Value, m: &Mask) -> Value {
    match v {
        toml::Value::String(s) => find::cell::clean(&Value::text(m.undo(s))),
        toml::Value::Integer(i) => Value::Int(*i),
        toml::Value::Float(x) => Value::Num(*x),
        toml::Value::Boolean(b) => Value::Bool(*b),
        v => Value::text(v.to_string()),
    }
}
pub fn parse(s: &str, m: &Mask) -> Res<Def> {
    let t: toml::Table = toml::from_str(s).map_err(|e| e.to_string())?;
    if let Some(k) = t.keys().find(|k| {
        !["key", "day", "rows", "rows_ask", "columns", "note", "skip"].contains(&k.as_str())
    }) {
        return Err(format!(
            "{k} is not known; there are key, day, rows, rows_ask, skip, note and [columns]"
        ));
    }
    let list = |n: &str| -> Res<Vec<String>> {
        match t.get(n) {
            None => Ok(vec![]),
            Some(toml::Value::String(s)) => Ok(vec![s.clone()]),
            Some(toml::Value::Array(a)) => a
                .iter()
                .map(|x| {
                    x.as_str()
                        .map(String::from)
                        .ok_or(format!("{n} is a list of headings"))
                })
                .collect(),
            _ => Err(format!("{n} is a list of headings")),
        }
    };
    let rows_by_people = match t.get("rows").map(|r| r.as_str().unwrap_or("?")) {
        None | Some("sql") => false,
        Some("people") => true,
        _ => return Err("rows is \"sql\" or \"people\"".into()),
    };
    let skip = t.get("skip").and_then(|s| s.as_str()).map(String::from);
    let rows_ask = match t.get("rows_ask") {
        None => None,
        Some(q) => Some(
            q.as_str()
                .ok_or("rows_ask is a question in quotes")?
                .to_string(),
        ),
    };
    let mut columns = vec![];
    let mut ask = vec![];
    let none = toml::Table::new();
    let cols = t
        .get("columns")
        .and_then(|c| c.as_table())
        .or(skip.as_ref().map(|_| &none))
        .ok_or("[columns] is missing")?;
    for (h, v) in cols {
        let (word, more) = match v {
            toml::Value::String(s) => (s.as_str(), None),
            toml::Value::Table(t) => (
                t.get("is")
                    .and_then(|x| x.as_str())
                    .ok_or(format!("\"{h}\": is = ... is missing"))?,
                Some(t),
            ),
            _ => return Err(format!("\"{h}\": a word such as \"sql\"")),
        };
        let more = |k: &str| more.and_then(|t| t.get(k));
        let v = match word {
            "sql" => Verdict::Sql,
            "first" => Verdict::First,
            "formula" => Verdict::Formula,
            "typed" => Verdict::Typed,
            "open" => Verdict::Open,
            "blank" => Verdict::Blank,
            "constant" => Verdict::Constant(value(
                more("value").ok_or(format!("\"{h}\": {{ is = \"constant\", value = ... }}"))?,
                m,
            )),
            "running" => Verdict::Running(more("restart").and_then(|x| x.as_str()).map(String::from)),
            w => {
                return Err(format!(
                    "\"{h}\": {w} is no verdict; use sql, first, formula, typed, constant, running or blank"
                ))
            }
        };
        let note = more("note")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        if let Some(q) = more("ask").and_then(|x| x.as_str()) {
            ask.push((h.clone(), q.to_string()));
        }
        columns.push((h.clone(), v, note));
    }
    Ok(Def {
        key: list("key")?,
        day: list("day")?.pop(),
        rows_by_people,
        skip,
        rows_ask,
        columns,
        ask,
        sql: String::new(),
        shown: String::new(),
        source: s.to_string(),
    })
}

/// Which of `names` a heading means: the same words, else the same last part of stacked headings.
pub fn same_name<'a>(h: &str, names: impl Iterator<Item = &'a str> + Clone) -> Option<usize> {
    let last = |s: &str| bare(s.rsplit(" / ").next().unwrap_or(s));
    // PostgreSQL cuts names at 63 bytes
    let cut = |s: &str| bare(&s.chars().take(60).collect::<String>());
    names
        .clone()
        .position(|n| n == h)
        .or_else(|| names.clone().position(|n| bare(n) == bare(h)))
        .or_else(|| {
            (h.len() > 60)
                .then(|| names.clone().position(|n| cut(n) == cut(h)))
                .flatten()
        })
        .or_else(|| {
            let mut hit = names.enumerate().filter(|(_, n)| last(n) == last(h));
            hit.next().filter(|_| hit.next().is_none()).map(|x| x.0)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn verdicts() {
        let d = parse(
            "key = \"NO\"\nday = \"DATE\"\n[columns]\n\"A / B\" = \"sql\"\nC = { is = \"constant\", value = 5 }\nN = { is = \"running\", restart = \"sheet\" }\n",
            &Mask::off(),
        )
        .unwrap();
        assert_eq!(d.key, ["NO"]);
        assert_eq!(d.columns.len(), 3);
        assert!(d
            .columns
            .iter()
            .any(|c| c.1 == Verdict::Constant(Value::Int(5))));
        assert!(d
            .columns
            .iter()
            .any(|c| c.1 == Verdict::Running(Some("sheet".into()))));
        assert!(parse("[columns]\nA = \"guess\"", &Mask::off()).is_err());
        assert!(parse("sort = 1\n[columns]", &Mask::off()).is_err());
    }
    #[test]
    fn comments_go() {
        let q = "-- what it is\nSELECT '--x' a, \"/*\" /* no */ FROM t -- end";
        assert_eq!(plain(q), "SELECT '--x' a, \"/*\"   FROM t");
    }
    #[test]
    fn names() {
        let n = ["report date", "RATE", "Weight / Net", "Weight / Gross"];
        let f = |h: &str| same_name(h, n.iter().copied());
        assert_eq!(f("rate"), Some(1));
        assert_eq!(f("GROSS"), Some(3));
        assert_eq!(f("nothing"), None);
    }
}
