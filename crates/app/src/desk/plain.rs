//! A rule in the words of a clerk: "The date on the goods receipt". The exact wording, with the names of
//! tables and columns, stays one click away; this one may leave out how a table is reached, never what is used.
use super::text;
use model::*;

/// Longer than this nobody reads it: then only what goes in is named.
const LONG: usize = 230;

/// Abbreviations that office software uses everywhere.
fn full(w: &str) -> Option<&'static str> {
    Some(match w {
        "no" | "num" | "nr" | "nbr" => "number",
        "dt" => "date",
        "qty" => "quantity",
        "amt" => "amount",
        "val" => "value",
        "desc" | "descr" => "description",
        "nm" => "name",
        "cd" => "code",
        "cust" => "customer",
        "supp" => "supplier",
        "emp" => "employee",
        "dept" => "department",
        "acc" | "acct" => "account",
        "inv" => "invoice",
        "grn" => "goods receipt",
        "po" => "purchase order",
        "so" => "sales order",
        "ord" => "order",
        "bal" => "balance",
        "wt" => "weight",
        "disc" => "discount",
        "pct" | "perc" => "percent",
        "addr" => "address",
        "cat" => "category",
        "grp" => "group",
        "prod" => "product",
        "wh" => "warehouse",
        "loc" => "location",
        "pmt" | "pymt" => "payment",
        "rcpt" => "receipt",
        "chq" => "cheque",
        "veh" => "vehicle",
        "ref" => "reference",
        "stk" => "stock",
        "doc" => "document",
        "yr" => "year",
        "mth" => "month",
        "cnt" => "count",
        "pcs" => "pieces",
        "frt" => "freight",
        "dtl" | "det" | "detail" | "details" | "lines" => "line",
        "gst" => "GST",
        "vat" => "VAT",
        "mrp" => "MRP",
        "id" => "ID",
        _ => return None,
    })
}
/// Parts of a table's name that say what kind of table it is, not what is in it.
const KIND: [&str; 17] = [
    "tbl", "tb", "table", "mst", "mast", "master", "trn", "txn", "trans", "hdr", "head", "header",
    "data", "dbo", "public", "t", "m",
];
/// The same without a gap before them; `dtl` stays, because a line is not its paper.
const GLUED: [&str; 6] = ["mst", "mast", "hdr", "dtl", "trn", "tbl"];
/// Parts of a column's name that only say its type.
const TYPE: [&str; 9] = [
    "str", "int", "lng", "cur", "dbl", "bln", "txt", "dte", "var",
];

const LOOSE: [&str; 9] = ["on", "at", "by", "to", "from", "for", "in", "of", "till"];

/// `GrnDate`, `grn_date`, `GRN-DATE` -> grn, date
fn split(name: &str) -> Vec<String> {
    let name = name.rsplit('.').next().unwrap_or(name);
    let c: Vec<char> = name.chars().collect();
    let mut out = vec![String::new()];
    for (i, x) in c.iter().enumerate() {
        let before = i.checked_sub(1).map(|p| c[p]);
        let small_after = c.get(i + 1).is_some_and(|n| n.is_lowercase());
        let new = x.is_uppercase()
            && before.is_some_and(|b| b.is_lowercase() || (b.is_uppercase() && small_after));
        if !x.is_alphanumeric() || new {
            out.push(String::new());
        }
        if x.is_alphanumeric() {
            if let Some(w) = out.last_mut() {
                w.extend(x.to_lowercase());
            }
        }
    }
    out.retain(|w| !w.is_empty());
    out
}
fn words(w: &[String]) -> String {
    let one = |w: &String| match full(w) {
        Some(f) => f.to_string(),
        // Three letters that nobody can speak are said letter by letter.
        None if w.len() < 4
            && w.chars()
                .all(|c| c.is_ascii_alphabetic() && !"aeiouy".contains(c)) =>
        {
            w.to_uppercase()
        }
        None => w.clone(),
    };
    w.iter().map(one).collect::<Vec<_>>().join(" ")
}
/// `ordhdr`: the kind of table written without a gap.
fn unglued(w: Vec<String>) -> Vec<String> {
    let mut out = vec![];
    for x in w {
        let end = GLUED
            .iter()
            .find(|e| x.len() > e.len() + 1 && x.ends_with(**e));
        match end {
            Some(e) => {
                out.push(x[..x.len() - e.len()].to_string());
                out.push(e.to_string());
            }
            None => out.push(x),
        }
    }
    out
}
fn single(s: &str) -> String {
    let end = |x: &str| s.len() > x.len() + 1 && s.ends_with(x);
    if end("ies") {
        format!("{}y", &s[..s.len() - 3])
    } else if end("ches") || end("shes") || end("sses") || end("xes") {
        s[..s.len() - 2].into()
    } else if end("s") && !["ss", "us", "is"].iter().any(|x| s.ends_with(x)) {
        s[..s.len() - 1].into()
    } else {
        s.into()
    }
}
fn many(s: &str) -> String {
    match s.chars().last() {
        Some('y') if !s.ends_with("ay") && !s.ends_with("ey") => {
            format!("{}ies", &s[..s.len() - 1])
        }
        Some('s' | 'x') => format!("{s}es"),
        _ if s.ends_with("ch") || s.ends_with("sh") => format!("{s}es"),
        _ => format!("{s}s"),
    }
}
/// What one row of a table is: `mst_customers` -> customer.
fn thing(table: &str) -> String {
    let mut w = unglued(split(table));
    let all = w.clone();
    w.retain(|x| !KIND.contains(&x.as_str()));
    if w.is_empty() {
        w = all;
    }
    let s = single(&words(&w));
    // "t14" says nothing to anybody: better said as it stands.
    if s.chars().any(|c| c.is_ascii_digit()) || s.chars().count() < 3 && s.to_uppercase() != s {
        return format!("row of {}", table.rsplit('.').next().unwrap_or(table));
    }
    s
}
/// What a column holds, without the name of its own table: `grn_date` of grn -> date.
fn held(column: &str, table: &str) -> String {
    let mut w = split(column);
    let own = unglued(split(table));
    // `m_date`, `strName`: a letter for the table, or the type
    if w.len() > 1 && (w[0].len() == 1 || TYPE.contains(&w[0].as_str())) {
        w.remove(0);
    }
    while w.len() > 1 && own.iter().any(|t| *t == w[0] || single(t) == w[0]) {
        w.remove(0);
    }
    let s = words(&w);
    match s.as_str() {
        "" => column.into(),
        // "made on", "sent by": half a sentence, so it is given as a name.
        _ if w.len() > 1 && LOOSE.contains(&w[w.len() - 1].as_str()) => format!("“{s}”"),
        _ => s,
    }
}
fn list(v: &[String], word: &str) -> String {
    match v {
        [] => String::new(),
        [a] => a.clone(),
        [a @ .., b] => format!("{} {word} {b}", a.join(", ")),
    }
}
/// A date, a number or a sum stands on a paper; a name or a city belongs to somebody.
fn between(field: &str, thing: &str) -> &'static str {
    let last = |s: &str| s.rsplit(' ').next().unwrap_or("").to_string();
    let paper = [
        "receipt", "invoice", "bill", "order", "voucher", "challan", "note", "line", "slip",
        "entry", "booking", "document", "cheque",
    ];
    let written = [
        "date", "number", "amount", "quantity", "rate", "total", "remarks", "remark", "discount",
        "GST", "VAT", "tax", "weight", "price", "value", "freight",
    ];
    match paper.contains(&last(thing).as_str()) && written.contains(&last(field).as_str()) {
        true => "on",
        false => "of",
    }
}

struct Names<'r> {
    row: &'r str,
    joins: Vec<&'r Join>,
    child: Option<&'r str>,
}
impl<'r> Names<'r> {
    fn of(rule: &'r RowRule) -> Self {
        Names {
            row: &rule.table,
            joins: rule.joins.iter().collect(),
            child: None,
        }
    }
    fn under(&self, o: &'r Over) -> Names<'r> {
        Names {
            row: self.row,
            joins: self.joins.iter().copied().chain(&o.joins).collect(),
            child: Some(&o.table),
        }
    }
    fn join(&self, alias: &str) -> Option<&'r Join> {
        let same = |j: &&&Join| j.alias.eq_ignore_ascii_case(alias);
        self.joins.iter().rev().find(same).copied()
    }
    fn table(&self, alias: &str) -> &'r str {
        match self.join(alias) {
            Some(j) => &j.table,
            None if alias.eq_ignore_ascii_case("child") => self.child.unwrap_or(self.row),
            None => self.row,
        }
    }
    /// "the customer", "the city of the customer", "the branch in “to branch”".
    fn owner(&self, alias: &str, deep: usize) -> String {
        let me = format!("the {}", thing(self.table(alias)));
        let Some(j) = self.join(alias) else { return me };
        let Some(Expr::Col {
            alias: from,
            column,
        }) = j.on.first().map(|x| &x.1)
        else {
            return me;
        };
        let twin = |x: &&&Join| x.table.eq_ignore_ascii_case(&j.table);
        if self.joins.iter().filter(twin).count() > 1 {
            let by = held(column, self.table(from));
            return format!("{me} in “{}”", by.trim_matches(['“', '”']));
        }
        // The header of a line, and what a line points to, need no more words.
        let looked_up = self.join(from).is_some_and(|p| !self.header(p));
        match looked_up && deep < 2 {
            true => format!("{me} of {}", self.owner(from, deep + 1)),
            false => me,
        }
    }
    /// A paper that the row is a line of.
    fn header(&self, j: &Join) -> bool {
        let (up, down) = (thing(&j.table), thing(self.row));
        down.starts_with(&up) && down != up
    }
    fn col(&self, alias: &str, column: &str) -> String {
        let table = self.table(alias);
        let field = held(column, table);
        let owner = self.owner(alias, 0);
        format!("the {field} {} {owner}", between(&field, &thing(table)))
    }
    fn expr(&self, e: &'r Expr) -> String {
        match e {
            Expr::Col { alias, column } => self.col(alias, column),
            Expr::ReportDate => "the report date".into(),
            Expr::Const(v) => constant(v),
            Expr::Call { f, args } => self.call(*f, args),
            // A sum over the lines of each paper, then over the papers: one sum to a reader.
            Expr::Agg {
                f: AggFunc::Sum,
                of,
                filter: Pred::True,
                over: None,
            } if matches!(
                **of,
                Expr::Agg {
                    f: AggFunc::Sum,
                    over: Some(_),
                    ..
                }
            ) =>
            {
                self.expr(of)
            }
            Expr::Agg {
                f,
                of,
                filter,
                over,
            } => {
                let under = over
                    .as_ref()
                    .map(|o| (self.under(o), many(&thing(&o.table))));
                let (n, place) = match &under {
                    Some((n, p)) => (n, format!("the {p}")),
                    None => (self, format!("the {}", many(&thing(self.row)))),
                };
                let mut what = match (&**of, over) {
                    (Expr::Col { alias, column }, _) => held(column, n.table(alias)),
                    (e, _) => n.expr(e),
                };
                if let Some(x) = what.strip_prefix("the ") {
                    what = x.into();
                }
                let s = match f {
                    AggFunc::Sum => format!("the {what} of all {} added up", &place[4..]),
                    AggFunc::Count => format!("how many {} there are", &place[4..]),
                    AggFunc::CountDistinct => {
                        format!("how many different kinds of {what} there are on {place}")
                    }
                    AggFunc::Min if what.ends_with("date") => {
                        format!("the earliest {what} on {place}")
                    }
                    AggFunc::Max if what.ends_with("date") => {
                        format!("the latest {what} on {place}")
                    }
                    AggFunc::Min => format!("the smallest {what} on {place}"),
                    AggFunc::Max => format!("the largest {what} on {place}"),
                    AggFunc::Avg => format!("the average {what} on {place}"),
                    AggFunc::First => format!("the {what} on the first of {place}"),
                    AggFunc::Last => format!("the {what} on the last of {place}"),
                    AggFunc::JoinText => format!("every {what} on {place}, one after the other"),
                };
                match n.pred(filter, true) {
                    None => s,
                    Some(p) => format!("{s} (only where {p})"),
                }
            }
            Expr::Case { when, otherwise } => {
                let one = |(p, e): &'r (Pred, Expr)| {
                    let p = self.pred(p, true).unwrap_or_else(|| "always".into());
                    format!("{} where {p}", self.expr(e))
                };
                let parts: Vec<String> = when.iter().map(one).collect();
                format!("{}; otherwise {}", parts.join("; "), self.expr(otherwise))
            }
            Expr::Map { of, pairs, .. } => {
                let one = |(a, b): &(Value, Value)| format!("{} as {}", constant(a), constant(b));
                let shown: Vec<String> = pairs.iter().take(2).map(one).collect();
                let more = if pairs.len() > 2 { " and so on" } else { "" };
                format!("{} in words ({}{more})", self.expr(of), shown.join(", "))
            }
        }
    }
    fn call(&self, f: Func, args: &'r [Expr]) -> String {
        let a: Vec<String> = args.iter().map(|e| self.expr(e)).collect();
        let x = |i: usize| a.get(i).cloned().unwrap_or_default();
        let nothing = |e: Option<&Expr>| match e {
            Some(Expr::Const(v)) => v.is_blank() || v.as_f64() == Some(0.0),
            _ => false,
        };
        match f {
            Func::Add => list(&a, "plus"),
            Func::Sub => format!("{} less {}", x(0), x(1)),
            Func::Mul => a.join(" times "),
            Func::Div => format!("{} divided by {}", x(0), x(1)),
            // How it is written down is a matter for the exact wording.
            Func::Trim
            | Func::ToText
            | Func::ToNumber
            | Func::DateOnly
            | Func::Upper
            | Func::Lower => x(0),
            Func::Neg | Func::Abs => format!(
                "{}, {}",
                x(0),
                if f == Func::Neg {
                    "with the sign turned"
                } else {
                    "without its sign"
                }
            ),
            Func::Round => format!("{}, rounded", x(0)),
            Func::Coalesce if nothing(args.get(1)) => x(0),
            Func::Coalesce => a.join(", or if that is blank "),
            Func::Concat => {
                let parts: Vec<String> = args
                    .iter()
                    .zip(&a)
                    .filter(|p| !matches!(p.0, Expr::Const(_)))
                    .map(|p| p.1.clone())
                    .collect();
                format!("{} written together", list(&parts, "and"))
            }
            Func::Year => format!("the year of {}", x(0)),
            Func::TimeText => format!("the time of {}", x(0)),
            Func::Month | Func::MonthName => format!("the month of {}", x(0)),
            Func::Day => format!("the day of the month of {}", x(0)),
            Func::DaysBetween => format!("the days from {} to {}", x(1), x(0)),
            Func::AddDays => match args.get(1) {
                Some(Expr::Const(Value::Int(n))) if *n < 0 => {
                    format!("{} days before {}", -n, x(0))
                }
                Some(Expr::Const(_)) => format!("{} days after {}", x(1), x(0)),
                _ => format!("{}, later by {} in days", x(0), x(1)),
            },
            Func::Left | Func::Right | Func::Mid | Func::Before | Func::After => {
                format!("a part of {}", x(0))
            }
            Func::PadLeft => x(0),
            Func::Len => format!("the number of letters in {}", x(0)),
            Func::NullIf => format!("{}, blank where it is {}", x(0), x(1)),
        }
    }
    fn pred(&self, p: &'r Pred, yes: bool) -> Option<String> {
        let is = if yes { "is" } else { "is not" };
        Some(match p {
            Pred::True => return (!yes).then(|| "never".into()),
            Pred::Not(p) => return self.pred(p, !yes),
            Pred::All(v) | Pred::Any(v) => {
                let all = matches!(p, Pred::All(_)) == yes;
                let parts: Vec<String> = v.iter().filter_map(|p| self.pred(p, yes)).collect();
                if parts.is_empty() {
                    return None;
                }
                parts.join(if all { " and " } else { " or " })
            }
            Pred::Cmp {
                left,
                op: op @ (Op::Eq | Op::Ne),
                right,
            } if self.flag(left, right).is_some() => {
                let (whose, flag, on) = self.flag(left, right)?;
                let on = on == ((*op == Op::Eq) == yes);
                format!("{whose} is {}marked “{flag}”", if on { "" } else { "not " })
            }
            Pred::Cmp { left, op, right } => {
                let op = match (op, yes) {
                    (Op::Eq, true) | (Op::Ne, false) => "is",
                    (Op::Ne, true) | (Op::Eq, false) => "is not",
                    (Op::Lt, true) | (Op::Ge, false) => "is less than",
                    (Op::Le, true) | (Op::Gt, false) => "is at most",
                    (Op::Gt, true) | (Op::Le, false) => "is more than",
                    (Op::Ge, true) | (Op::Lt, false) => "is at least",
                };
                format!("{} {op} {}", self.expr(left), self.expr(right))
            }
            Pred::In { of, values } => {
                let v: Vec<String> = values.iter().map(constant).collect();
                format!("{} {is} {}", self.expr(of), list(&v, "or"))
            }
            Pred::Blank(e) => format!(
                "{} is {}",
                self.expr(e),
                if yes { "blank" } else { "filled in" }
            ),
            Pred::StartsWith { of, prefix } => {
                let does = if yes { "starts" } else { "does not start" };
                format!("{} {does} with “{prefix}”", self.expr(of))
            }
            Pred::Contains { of, part } => {
                let does = if yes { "contains" } else { "does not contain" };
                format!("{} {does} “{part}”", self.expr(of))
            }
            Pred::Exists(o, p) => {
                let n = self.under(o);
                let s = format!(
                    "there is {} {}",
                    if yes { "a" } else { "no" },
                    thing(&o.table)
                );
                match n.pred(p, true) {
                    Some(t) => format!("{s} where {t}"),
                    None => s,
                }
            }
        })
    }
    /// `is_optional = 0`: the voucher, optional, no.
    fn flag(&self, e: &Expr, v: &Expr) -> Option<(String, String, bool)> {
        let (Expr::Col { alias, column }, Expr::Const(v)) = (e, v) else {
            return None;
        };
        let on = match v {
            Value::Bool(b) => *b,
            Value::Int(0) => false,
            Value::Int(1 | -1) => true,
            _ => return None,
        };
        let mut w = split(column);
        let i = w
            .iter()
            .position(|x| x == "is" || x == "has")
            .filter(|i| *i < 2 && i + 1 < w.len())?;
        w.drain(..=i);
        Some((self.owner(alias, 0), words(&w), on))
    }
    /// Every column a rule reads, in the order it reads them.
    fn read(&self, e: &'r Expr, out: &mut Vec<String>) {
        let mut add = |s: String| {
            if !out.contains(&s) {
                out.push(s);
            }
        };
        match e {
            Expr::Col { alias, column } => add(self.col(alias, column)),
            Expr::Const(_) | Expr::ReportDate => {}
            Expr::Call { args, .. } => args.iter().for_each(|a| self.read(a, out)),
            Expr::Agg { of, over, .. } => match over {
                Some(o) => self.under(o).read(of, out),
                None => self.read(of, out),
            },
            Expr::Case { when, otherwise } => {
                when.iter().for_each(|w| self.read(&w.1, out));
                self.read(otherwise, out);
            }
            Expr::Map { of, .. } => self.read(of, out),
        }
    }
}
/// 184000.0 -> 184,000
pub fn number(x: f64) -> String {
    let s = x.abs().to_string();
    let (whole, rest) = s.split_once('.').map_or((s.as_str(), ""), |p| p);
    let mut out = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 && whole.len() > 4 {
            out.push(',');
        }
        out.push(c);
    }
    if !rest.is_empty() && rest != "0" {
        out = format!("{out}.{rest}");
    }
    if x < 0.0 {
        out.insert(0, '-');
    }
    out
}
fn constant(v: &Value) -> String {
    match v {
        Value::Int(i) => number(*i as f64),
        Value::Num(x) => number(*x),
        v if v.is_blank() => "blank".into(),
        Value::Text(t) => format!("“{}”", t.trim()),
        Value::Date(d) => d.format("%d/%m/%Y").to_string(),
        v => text::value(v),
    }
}
fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| {
        f.to_uppercase().collect::<String>() + c.as_str()
    })
}

/// One column.
pub fn column(rule: &RowRule, e: &Expr) -> String {
    let n = Names::of(rule);
    let s = n.expr(e);
    if s.chars().count() <= LONG {
        return capital(&s) + ".";
    }
    let mut from = vec![];
    n.read(e, &mut from);
    let more = from.len().saturating_sub(5);
    from.truncate(5);
    if more > 0 {
        from.push(format!("{more} more"));
    }
    match from.is_empty() {
        true => "Worked out by the rule below.".into(),
        false => format!("Worked out from {}.", list(&from, "and")),
    }
}
/// Which rows the report has.
pub fn rows(rule: &RowRule) -> String {
    let n = Names::of(rule);
    let one = thing(&rule.table);
    let mut s = if rule.group_by.is_empty() {
        format!("One line for each {one}.")
    } else {
        let bare = |s: String| s.strip_prefix("the ").map(String::from).unwrap_or(s);
        let by: Vec<String> = rule.group_by.iter().map(|e| bare(n.expr(e))).collect();
        format!(
            "The {} added up, one line for each {}.",
            many(&one),
            list(&by, "and")
        )
    };
    if let Some(d) = rule
        .day
        .as_ref()
        .filter(|d| !matches!(d.date, Expr::Const(_)))
    {
        let date = capital(&n.expr(&d.date));
        s += &match &d.window {
            Window::Same => format!(" {date} is the report date."),
            Window::Offset(-1) => format!(" {date} is the day before the report date."),
            Window::Offset(1) => format!(" {date} is the day after the report date."),
            Window::Offset(k) if *k < 0 => {
                format!(" {date} is {} days before the report date.", -k)
            }
            Window::Offset(k) => format!(" {date} is {k} days after the report date."),
            Window::PreviousWorkingDays => format!(
                " {date} is the working day before the report date, or a day off since then."
            ),
            Window::SameMonth => format!(" {date} is in the month of the report."),
            Window::MonthToDate => {
                format!(" {date} is from the first of the month up to the report date.")
            }
            _ => format!(" {date} is on or before the report date."),
        };
    }
    if let Some(p) = n.pred(&rule.filter, true) {
        s += &match p.chars().count() <= LONG {
            true => format!(" Only where {p}."),
            false => " Only some of them, by the condition below.".into(),
        };
    }
    if n.pred(&rule.having, true).is_some() {
        s += " Lines that do not meet a condition on their total are left out.";
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    fn col(alias: &str, column: &str) -> Expr {
        Expr::Col {
            alias: alias.into(),
            column: column.into(),
        }
    }
    fn join(alias: &str, table: &str, key: &str, on: Expr) -> Join {
        Join {
            alias: alias.into(),
            table: table.into(),
            on: vec![(key.into(), on)],
            filter: Pred::True,
            pick: vec![],
            required: false,
        }
    }
    fn rule() -> RowRule {
        RowRule {
            table: "grn_line".into(),
            joins: vec![
                join("g", "dbo.grn", "grn_id", col("row", "grn_id")),
                join("s", "mst_suppliers", "id", col("g", "supplier_id")),
                join("c", "CityMaster", "CityId", col("s", "city_id")),
                join("a", "users", "id", col("g", "made_by")),
                join("b", "users", "id", col("g", "checked_by")),
            ],
            filter: Pred::Cmp {
                left: Box::new(col("g", "status")),
                op: Op::Ne,
                right: Box::new(Expr::Const(Value::text("X"))),
            },
            group_by: vec![],
            having: Pred::True,
            day: Some(DayRule {
                date: col("g", "GrnDate"),
                window: Window::Same,
            }),
            order_by: vec![],
        }
    }
    #[test]
    fn a_clerk_reads_what_the_column_is() {
        let r = rule();
        let say = |e: Expr| column(&r, &e);
        assert_eq!(say(col("g", "grn_date")), "The date on the goods receipt.");
        assert_eq!(
            say(col("row", "qty")),
            "The quantity on the goods receipt line."
        );
        assert_eq!(say(col("s", "SupplierName")), "The name of the supplier.");
        assert_eq!(
            say(col("c", "strCityName")),
            "The name of the city of the supplier."
        );
        assert_eq!(
            say(col("b", "name")),
            "The name of the user in “checked by”."
        );
        let call = |f, args| Expr::Call { f, args };
        let money = call(Func::Mul, vec![col("row", "qty"), col("row", "rate")]);
        assert_eq!(
            say(call(Func::Round, vec![money, Expr::Const(Value::Int(2))])),
            "The quantity on the goods receipt line times the rate on the goods receipt line, rounded."
        );
        let time = vec![col("g", "grn_date"), Expr::Const(Value::text("HH:MM"))];
        assert_eq!(
            say(call(Func::TimeText, time)),
            "The time of the date on the goods receipt."
        );
        assert_eq!(
            rows(&r),
            "One line for each goods receipt line. The date on the goods receipt is the report date. Only where the status of the goods receipt is not “X”."
        );
    }
    #[test]
    fn sums_say_what_is_added_and_long_rules_name_what_goes_in() {
        let mut r = rule();
        r.table = "invoice".into();
        let over = Over {
            table: "invoice_line".into(),
            on: vec![],
            joins: vec![],
            order_by: vec![],
        };
        let sum = |filter| Expr::Agg {
            f: AggFunc::Sum,
            of: Box::new(col("child", "qty")),
            filter,
            over: Some(Box::new(over.clone())),
        };
        assert_eq!(
            column(&r, &sum(Pred::True)),
            "The quantity of all invoice lines added up."
        );
        let part = Expr::Call {
            f: Func::Mul,
            args: vec![col("row", "net_amount"), sum(Pred::True)],
        };
        let long = Expr::Call {
            f: Func::Add,
            args: vec![part; 6],
        };
        assert_eq!(
            column(&r, &long),
            "Worked out from the net amount on the invoice and the quantity on the invoice line."
        );
    }
    #[test]
    fn yes_and_no_and_amounts_read_as_words() {
        let mut r = rule();
        let cmp = |c, op, v| Pred::Cmp {
            left: Box::new(col("g", c)),
            op,
            right: Box::new(Expr::Const(v)),
        };
        r.day = None;
        r.filter = Pred::All(vec![
            cmp("is_cancelled", Op::Eq, Value::Int(0)),
            cmp("total", Op::Le, Value::Num(-184000.0)),
        ]);
        assert_eq!(
            rows(&r),
            "One line for each goods receipt line. Only where the goods receipt is not marked “cancelled” and the total on the goods receipt is at most -184,000."
        );
        assert_eq!(
            (number(1234.5), number(56789.25), number(0.0)),
            ("1234.5".into(), "56,789.25".into(), "0".into())
        );
    }
    #[test]
    fn names_that_say_nothing_stay_as_they_are() {
        let mut r = rule();
        r.table = "T14".into();
        assert_eq!(column(&r, &col("row", "F3")), "The f3 of the row of T14.");
        r.table = "BKGMST".into();
        r.group_by = vec![col("row", "B_DATE"), col("row", "B_DPT")];
        assert_eq!(column(&r, &col("row", "B_DATE")), "The date of the BKG.");
        assert!(rows(&r).starts_with(
            "The BKGs added up, one line for each date of the BKG and DPT of the BKG."
        ));
        r.table = "orddtl".into();
        assert_eq!(
            column(&r, &col("row", "qty")),
            "The quantity on the order line."
        );
        assert_eq!(
            (single("cities"), single("bus"), many("entry")),
            ("city".into(), "bus".into(), "entries".into())
        );
    }
}
