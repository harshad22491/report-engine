//! From some day on the workbook writes other words for the same values (`NEAR` for `N`), one for each. The rule
//! is right, but which words the next workbook gets is for the client to say.
use chrono::NaiveDate;
use find::cell::{key, show, Key};
use model::{Expr, Op, Pred, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

/// One cell of the workbook and what the SELECT gives for it.
pub struct Cell<'a> {
    pub day: Option<NaiveDate>,
    pub book: &'a Value,
    pub made: &'a Value,
    pub ok: bool,
    pub kept: bool,
}
#[derive(Clone, Debug)]
pub struct Words {
    /// What the SELECT gives, the workbook's new word, and the lines that show it.
    pub pairs: Vec<(Value, Value, usize)>,
    /// The first day the new words can have begun: the one after the last old word.
    pub from: Option<NaiveDate>,
    /// Lines kept aside that agree once the new words are put in, and all of them.
    pub right: usize,
    pub all: usize,
    /// Values of the SELECT from that day on whose new word was not seen twice.
    pub unknown: Vec<Value>,
}
/// The table of new words the lines kept aside show; None when they show none, or not one for each.
/// A value that stands once shows nothing.
pub fn find(cells: &[Cell]) -> Option<Words> {
    let kept: Vec<&Cell> = cells.iter().filter(|s| s.kept).collect();
    let mut by: HashMap<Key, HashMap<Key, Vec<&Cell>>> = HashMap::new();
    for s in &kept {
        if !s.ok && !s.book.is_blank() && !s.made.is_blank() {
            let v = by.entry(key(s.made)).or_default();
            v.entry(key(s.book)).or_default().push(s);
        }
    }
    let (mut words, mut table) = (HashSet::new(), HashMap::new());
    let (mut pairs, mut told) = (vec![], 0);
    let mut from: Option<NaiveDate> = None;
    for (code, v) in &by {
        let (word, seen) = v.iter().max_by_key(|x| x.1.len())?;
        if seen.len() < 2 {
            continue;
        }
        // two values under one word are no other writing
        if !words.insert(*word) || by.contains_key(word) {
            return None;
        }
        table.insert(*code, *word);
        told += seen.len();
        pairs.push((seen[0].made.clone(), seen[0].book.clone(), seen.len()));
        from = seen.iter().filter_map(|s| s.day).chain(from).min();
    }
    if pairs.len() < 2 || told < pairs.len() + 4 {
        return None;
    }
    let old = cells
        .iter()
        .filter(|s| s.ok && table.contains_key(&key(s.made)));
    let last = from.and_then(|a| old.filter_map(|s| s.day).filter(|d| *d < a).max());
    from = last.and_then(|d| d.succ_opt()).or(from);
    pairs.sort_by_key(|p| show(&p.0));
    // as the rule would write it: the old words before that day, the new ones from then on
    let new = |s: &Cell| from.is_none_or(|a| s.day.is_none_or(|d| d >= a));
    let right = |s: &&&Cell| match table.get(&key(s.made)).filter(|_| new(s)) {
        Some(w) => key(s.book) == *w,
        None => s.ok,
    };
    let right = kept.iter().filter(right).count();
    if right * 100 < kept.len() * 95 {
        return None;
    }
    let late = cells.iter().filter(|s| new(s) && !s.made.is_blank());
    let unknown: BTreeMap<String, Value> = late
        .filter(|s| !table.contains_key(&key(s.made)))
        .map(|s| (show(s.made), s.made.clone()))
        .collect();
    Some(Words {
        pairs,
        from,
        right,
        all: kept.len(),
        unknown: unknown.into_values().collect(),
    })
}
impl Words {
    /// The rule that writes the new words from that day on and the old ones before it.
    pub fn rule(&self, of: Expr) -> Expr {
        let map = Expr::Map {
            of: Box::new(of.clone()),
            pairs: (self.pairs.iter())
                .map(|p| (p.0.clone(), p.1.clone()))
                .collect(),
            otherwise: Some(Box::new(of.clone())),
        };
        match self.from {
            None => map,
            Some(d) => Expr::Case {
                when: vec![(
                    Pred::Cmp {
                        left: Box::new(Expr::ReportDate),
                        op: Op::Ge,
                        right: Box::new(Expr::Const(Value::Date(d))),
                    },
                    map,
                )],
                otherwise: Box::new(of),
            },
        }
    }
    /// For the administrator, with real values: never for the analyst.
    pub fn tell(&self) -> String {
        let one = |p: &(Value, Value, usize)| {
            let (a, b) = (show(&p.0), show(&p.1));
            format!("\"{a}\" became \"{b}\" ({} lines)", p.2)
        };
        let table: Vec<String> = self.pairs.iter().map(one).collect();
        let mut out = format!(
            "The workbook writes other words{}: {}. With them it is right on {} of the {} latest lines, which were kept aside. Yes means: write the new words.",
            self.from.map_or(String::new(), |d| format!(" from {} on", d.format("%d/%m/%Y"))),
            table.join(", "),
            self.right,
            self.all
        );
        if !self.unknown.is_empty() {
            let v: Vec<String> = self.unknown.iter().map(show).collect();
            out += &format!(
                " No new word was seen often enough for: {}. They stay as they are.",
                v.join(", ")
            );
        }
        out
    }
}
/// The result column an expression reads gets another heading.
pub fn renamed(e: &mut Expr, alias: &str, to: &str) {
    match e {
        Expr::Col { alias: a, column } if a == alias => *column = to.into(),
        Expr::Case { when, otherwise } => {
            when.iter_mut().for_each(|w| renamed(&mut w.1, alias, to));
            renamed(otherwise, alias, to);
        }
        Expr::Map { of, otherwise, .. } => {
            renamed(of, alias, to);
            if let Some(o) = otherwise {
                renamed(o, alias, to);
            }
        }
        _ => {}
    }
}
