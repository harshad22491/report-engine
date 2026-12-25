//! The rule language as text a developer can read and correct, and back again.
//! `parse_expr(&expr(e)) == e` for every rule (see the tests).
use model::*;
use std::fmt::Write;

const FUNCS: &[(Func, &str, usize, usize)] = &[
    (Func::Add, "add", 1, 99),
    (Func::Sub, "sub", 1, 99),
    (Func::Mul, "mul", 1, 99),
    (Func::Div, "div", 1, 99),
    (Func::Neg, "neg", 1, 1),
    (Func::Abs, "abs", 1, 1),
    (Func::Round, "round", 1, 2),
    (Func::Trim, "trim", 1, 1),
    (Func::Upper, "upper", 1, 1),
    (Func::Lower, "lower", 1, 1),
    (Func::Concat, "concat", 1, 99),
    (Func::Left, "left", 2, 2),
    (Func::Right, "right", 2, 2),
    (Func::Mid, "mid", 3, 3),
    (Func::Before, "before", 2, 2),
    (Func::After, "after", 2, 2),
    (Func::PadLeft, "pad_left", 2, 3),
    (Func::Len, "len", 1, 1),
    (Func::ToText, "to_text", 1, 2),
    (Func::ToNumber, "to_number", 1, 1),
    (Func::DateOnly, "date_only", 1, 1),
    (Func::AddDays, "add_days", 2, 2),
    (Func::DaysBetween, "days_between", 2, 2),
    (Func::Year, "year", 1, 1),
    (Func::Month, "month", 1, 1),
    (Func::Day, "day", 1, 1),
    (Func::MonthName, "month_name", 1, 1),
    (Func::TimeText, "time_text", 2, 2),
    (Func::Coalesce, "coalesce", 1, 99),
    (Func::NullIf, "null_if", 2, 2),
];
const AGGS: &[(AggFunc, &str)] = &[
    (AggFunc::Sum, "sum"),
    (AggFunc::Count, "count"),
    (AggFunc::CountDistinct, "count_distinct"),
    (AggFunc::Min, "min"),
    (AggFunc::Max, "max"),
    (AggFunc::Avg, "avg"),
    (AggFunc::First, "first"),
    (AggFunc::Last, "last"),
    (AggFunc::JoinText, "join_text"),
];
const WORDS: &[&str] = &[
    "and",
    "or",
    "not",
    "in",
    "is",
    "blank",
    "true",
    "false",
    "from",
    "on",
    "where",
    "order",
    "by",
    "desc",
    "case",
    "when",
    "then",
    "else",
    "end",
    "map",
    "exists",
    "lookup",
    "pick",
    "required",
    "report_date",
    "starts_with",
    "contains",
];

// ---------------------------------------------------------------- writing

fn name(s: &str) -> String {
    let plain = !s.is_empty()
        && s.chars().all(|c| c.is_alphanumeric() || c == '_')
        && !s.starts_with(|c: char| c.is_ascii_digit())
        && !WORDS.contains(&s.to_ascii_lowercase().as_str());
    if plain {
        s.into()
    } else {
        format!("[{}]", s.replace(']', "]]"))
    }
}
/// "1 list", "12 lists"
pub fn count(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}
pub fn value(v: &Value) -> String {
    match v {
        Value::Null => "blank".into(),
        Value::Bool(b) => b.to_string(),
        Value::Int(i) => i.to_string(),
        Value::Num(n) => {
            let s = n.to_string();
            if s.contains('.') || !n.is_finite() {
                s
            } else {
                s + ".0"
            }
        }
        Value::Text(t) => format!("'{}'", t.replace('\'', "''")),
        Value::Date(d) => format!("#{d}#"),
        Value::DateTime(d) => format!("#{}#", d.format("%Y-%m-%d %H:%M:%S%.f")),
    }
}
/// How tightly a piece holds together, so brackets appear only where they matter.
fn tight(e: &Expr) -> u8 {
    match e {
        Expr::Call { f, args } if args.len() == 2 => match f {
            Func::Add | Func::Sub => 1,
            Func::Mul | Func::Div => 2,
            _ => 9,
        },
        Expr::Call { f: Func::Neg, .. } => 3,
        Expr::Const(Value::Int(i)) if *i < 0 => 3,
        Expr::Const(Value::Num(n)) if *n < 0.0 => 3,
        _ => 9,
    }
}
fn at_least(e: &Expr, level: u8) -> String {
    if tight(e) < level {
        format!("({})", expr(e))
    } else {
        expr(e)
    }
}
pub fn expr(e: &Expr) -> String {
    match e {
        Expr::Col { alias, column } => format!("{}.{}", name(alias), name(column)),
        Expr::Const(v) => value(v),
        Expr::ReportDate => "report_date".into(),
        Expr::Call { f, args } => {
            let infix = match f {
                Func::Add => Some(("+", 1)),
                Func::Sub => Some(("-", 1)),
                Func::Mul => Some(("*", 2)),
                Func::Div => Some(("/", 2)),
                _ => None,
            };
            if let (Some((op, level)), [a, b]) = (infix, args.as_slice()) {
                return format!("{} {op} {}", at_least(a, level), at_least(b, level + 1));
            }
            let word = FUNCS.iter().find(|x| x.0 == *f).map_or("?", |x| x.1);
            format!("{word}({})", list(args))
        }
        Expr::Agg {
            f,
            of,
            filter,
            over,
        } => {
            let word = AGGS.iter().find(|x| x.0 == *f).map_or("?", |x| x.1);
            let mut s = format!("{word}({}", expr(of));
            if let Some(o) = over {
                let _ = write!(s, " from {}", over_text(o));
            }
            if *filter != Pred::True {
                let _ = write!(s, " where {}", pred(filter));
            }
            if let Some(o) = over {
                s += &order(&o.order_by);
            }
            s + ")"
        }
        Expr::Case { when, otherwise } => {
            let mut s = String::from("case");
            for (p, e) in when {
                let _ = write!(s, " when {} then {}", pred(p), expr(e));
            }
            format!("{s} else {} end", expr(otherwise))
        }
        Expr::Map {
            of,
            pairs,
            otherwise,
        } => {
            let mut s = format!("map({}", expr(of));
            for (a, b) in pairs {
                let _ = write!(s, ", {} => {}", value(a), value(b));
            }
            if let Some(o) = otherwise {
                let _ = write!(s, " else {}", expr(o));
            }
            s + ")"
        }
    }
}
fn list(args: &[Expr]) -> String {
    args.iter().map(expr).collect::<Vec<_>>().join(", ")
}
fn order(by: &[(Expr, bool)]) -> String {
    if by.is_empty() {
        return String::new();
    }
    let parts: Vec<_> = by
        .iter()
        .map(|(e, desc)| expr(e) + if *desc { " desc" } else { "" })
        .collect();
    format!(" order by {}", parts.join(", "))
}
fn on_text(on: &[(String, Expr)]) -> String {
    let parts: Vec<_> = on
        .iter()
        .map(|(c, e)| format!("{} = {}", name(c), expr(e)))
        .collect();
    if parts.is_empty() {
        String::new()
    } else {
        format!(" on {}", parts.join(" and "))
    }
}
fn table(t: &str) -> String {
    name(t)
}
fn over_text(o: &Over) -> String {
    let mut s = format!("{}{}", table(&o.table), on_text(&o.on));
    for j in &o.joins {
        let _ = write!(s, " lookup ({})", join(j));
    }
    s
}
/// `cust: Customers on code = row.cust where active = 'Y' pick since desc required`
pub fn join(j: &Join) -> String {
    let mut s = format!("{}: {}{}", name(&j.alias), table(&j.table), on_text(&j.on));
    if j.filter != Pred::True {
        let _ = write!(s, " where {}", pred(&j.filter));
    }
    if !j.pick.is_empty() {
        let parts: Vec<_> = j
            .pick
            .iter()
            .map(|(c, d)| name(c) + if *d { " desc" } else { "" })
            .collect();
        let _ = write!(s, " pick {}", parts.join(", "));
    }
    if j.required {
        s += " required";
    }
    s
}
pub fn pred(p: &Pred) -> String {
    match p {
        Pred::True => "true".into(),
        Pred::All(v) => many(v, "and", "all"),
        Pred::Any(v) => many(v, "or", "any"),
        Pred::Not(p) => format!("not ({})", pred(p)),
        Pred::Cmp { left, op, right } => {
            let o = match op {
                Op::Eq => "=",
                Op::Ne => "<>",
                Op::Lt => "<",
                Op::Le => "<=",
                Op::Gt => ">",
                Op::Ge => ">=",
            };
            format!("{} {o} {}", expr(left), expr(right))
        }
        Pred::In { of, values } => {
            let v: Vec<_> = values.iter().map(value).collect();
            format!("{} in ({})", expr(of), v.join(", "))
        }
        Pred::Blank(e) => format!("{} is blank", expr(e)),
        Pred::StartsWith { of, prefix } => {
            format!("starts_with({}, {})", expr(of), value(&Value::text(prefix)))
        }
        Pred::Contains { of, part } => {
            format!("contains({}, {})", expr(of), value(&Value::text(part)))
        }
        Pred::Exists(o, p) => {
            let mut s = format!("exists({}", over_text(o));
            if **p != Pred::True {
                let _ = write!(s, " where {}", pred(p));
            }
            s + &order(&o.order_by) + ")"
        }
    }
}
fn many(v: &[Pred], word: &str, call: &str) -> String {
    if v.len() < 2 {
        // `all()` and `any(x)` keep the exact shape; people rarely meet them.
        let parts: Vec<_> = v.iter().map(pred).collect();
        return format!("{call}({})", parts.join(", "));
    }
    let parts: Vec<_> = v
        .iter()
        .map(|p| match p {
            Pred::All(x) | Pred::Any(x) if x.len() > 1 => format!("({})", pred(p)),
            _ => pred(p),
        })
        .collect();
    parts.join(&format!(" {word} "))
}

// ---------------------------------------------------------------- reading

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Name(String),
    /// `[name with spaces]`: never a word of the language.
    Quoted(String),
    Num(String),
    Text(String),
    Date(String),
    Sign(&'static str),
}
fn tokens(s: &str) -> Result<Vec<(Tok, usize)>, String> {
    const SIGNS: &[&str] = &[
        "=>", "<>", "!=", "<=", ">=", "=", "<", ">", "+", "-", "*", "/", "(", ")", ",", ".", ":",
    ];
    let c: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut out = vec![];
    while i < c.len() {
        let at = i;
        let closed = |i: &mut usize, end: char| -> Result<String, String> {
            let mut t = String::new();
            *i += 1;
            loop {
                match c.get(*i) {
                    None => {
                        return Err(format!(
                            "the {end} that ends position {} is missing",
                            at + 1
                        ))
                    }
                    Some(x) if *x == end => {
                        if c.get(*i + 1) == Some(&end) && end != '#' {
                            t.push(end);
                            *i += 2;
                        } else {
                            *i += 1;
                            return Ok(t);
                        }
                    }
                    Some(x) => {
                        t.push(*x);
                        *i += 1;
                    }
                }
            }
        };
        let tok = match c[i] {
            x if x.is_whitespace() => {
                i += 1;
                continue;
            }
            '\'' => Tok::Text(closed(&mut i, '\'')?),
            '[' => Tok::Quoted(closed(&mut i, ']')?),
            '#' => Tok::Date(closed(&mut i, '#')?),
            x if x.is_ascii_digit() => {
                while i < c.len() && (c[i].is_ascii_digit() || c[i] == '.') {
                    i += 1;
                }
                Tok::Num(c[at..i].iter().collect())
            }
            x if x.is_alphabetic() || x == '_' => {
                while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_') {
                    i += 1;
                }
                Tok::Name(c[at..i].iter().collect())
            }
            _ => {
                let rest: String = c[i..(i + 2).min(c.len())].iter().collect();
                let sign = SIGNS
                    .iter()
                    .find(|x| rest.starts_with(**x))
                    .ok_or_else(|| {
                        format!("{:?} at position {} means nothing here", c[i], at + 1)
                    })?;
                i += sign.len();
                Tok::Sign(sign)
            }
        };
        out.push((tok, at + 1));
    }
    Ok(out)
}
struct Reader {
    t: Vec<(Tok, usize)>,
    i: usize,
    depth: usize,
}
type Res<T> = Result<T, String>;
impl Reader {
    fn new(s: &str) -> Res<Self> {
        Ok(Reader {
            t: tokens(s)?,
            i: 0,
            depth: 0,
        })
    }
    fn here(&self) -> String {
        match self.t.get(self.i) {
            None => "at the end".into(),
            Some((t, at)) => {
                let shown = match t {
                    Tok::Name(s) | Tok::Quoted(s) | Tok::Num(s) | Tok::Text(s) | Tok::Date(s) => s,
                    Tok::Sign(s) => *s,
                };
                format!("at position {at} ({shown})")
            }
        }
    }
    fn sign(&mut self, s: &str) -> bool {
        let yes = matches!(self.t.get(self.i), Some((Tok::Sign(x), _)) if *x == s);
        self.i += yes as usize;
        yes
    }
    fn need(&mut self, s: &str) -> Res<()> {
        if self.sign(s) {
            Ok(())
        } else {
            Err(format!("expected {s} {}", self.here()))
        }
    }
    fn is_word(&self, ahead: usize, w: &str) -> bool {
        matches!(self.t.get(self.i + ahead), Some((Tok::Name(x), _)) if x.eq_ignore_ascii_case(w))
    }
    fn word(&mut self, w: &str) -> bool {
        let yes = self.is_word(0, w);
        self.i += yes as usize;
        yes
    }
    fn need_word(&mut self, w: &str) -> Res<()> {
        if self.word(w) {
            Ok(())
        } else {
            Err(format!("expected the word {w} {}", self.here()))
        }
    }
    fn name(&mut self) -> Res<String> {
        match self.t.get(self.i) {
            Some((Tok::Name(s), _)) if !WORDS.contains(&s.to_ascii_lowercase().as_str()) => {
                self.i += 1;
                Ok(s.clone())
            }
            Some((Tok::Quoted(s), _)) => {
                self.i += 1;
                Ok(s.clone())
            }
            _ => Err(format!("expected a name {}", self.here())),
        }
    }
    /// A table may be typed `dbo.Orders` without brackets.
    fn table(&mut self) -> Res<String> {
        let mut s = self.name()?;
        while self.sign(".") {
            s = s + "." + &self.name()?;
        }
        Ok(s)
    }
    fn deeper(&mut self) -> Res<()> {
        self.depth += 1;
        if self.depth > 200 {
            return Err("the rule is nested too deep".into());
        }
        Ok(())
    }
    fn expr(&mut self) -> Res<Expr> {
        self.deeper()?;
        let mut a = self.term()?;
        loop {
            let f = if self.sign("+") {
                Func::Add
            } else if self.sign("-") {
                Func::Sub
            } else {
                self.depth -= 1;
                return Ok(a);
            };
            let b = self.term()?;
            a = Expr::Call {
                f,
                args: vec![a, b],
            };
        }
    }
    fn term(&mut self) -> Res<Expr> {
        let mut a = self.unary()?;
        loop {
            let f = if self.sign("*") {
                Func::Mul
            } else if self.sign("/") {
                Func::Div
            } else {
                return Ok(a);
            };
            let b = self.unary()?;
            a = Expr::Call {
                f,
                args: vec![a, b],
            };
        }
    }
    fn unary(&mut self) -> Res<Expr> {
        if self.sign("-") {
            if let Some((Tok::Num(_), _)) = self.t.get(self.i) {
                return match self.value()? {
                    Value::Int(i) => Ok(Expr::Const(Value::Int(-i))),
                    Value::Num(n) => Ok(Expr::Const(Value::Num(-n))),
                    _ => Err("a number was expected".into()),
                };
            }
            self.deeper()?;
            let x = self.unary()?;
            self.depth -= 1;
            return Ok(Expr::Call {
                f: Func::Neg,
                args: vec![x],
            });
        }
        self.atom()
    }
    fn value(&mut self) -> Res<Value> {
        let minus = self.sign("-");
        let v = match self.t.get(self.i).map(|t| t.0.clone()) {
            Some(Tok::Num(s)) => {
                let bad = || format!("{s} is not a number");
                if s.contains('.') {
                    let n: f64 = s.parse().map_err(|_| bad())?;
                    Value::Num(if minus { -n } else { n })
                } else {
                    let n: i64 = format!("{}{s}", if minus { "-" } else { "" })
                        .parse()
                        .map_err(|_| bad())?;
                    Value::Int(n)
                }
            }
            _ if minus => return Err(format!("expected a number {}", self.here())),
            Some(Tok::Text(s)) => Value::text(s),
            Some(Tok::Date(s)) => {
                if let Ok(d) = s.parse::<chrono::NaiveDate>() {
                    Value::Date(d)
                } else {
                    chrono::NaiveDateTime::parse_from_str(&s, "%Y-%m-%d %H:%M:%S%.f")
                        .map(Value::DateTime)
                        .map_err(|_| format!("#{s}# is not a date; write #2026-07-31#"))?
                }
            }
            Some(Tok::Name(s)) if s.eq_ignore_ascii_case("blank") => Value::Null,
            Some(Tok::Name(s)) if s.eq_ignore_ascii_case("true") => Value::Bool(true),
            Some(Tok::Name(s)) if s.eq_ignore_ascii_case("false") => Value::Bool(false),
            _ => return Err(format!("expected a value {}", self.here())),
        };
        self.i += 1;
        Ok(v)
    }
    fn atom(&mut self) -> Res<Expr> {
        if self.sign("(") {
            let e = self.expr()?;
            self.need(")")?;
            return Ok(e);
        }
        if self.word("report_date") {
            return Ok(Expr::ReportDate);
        }
        if self.word("case") {
            let mut when = vec![];
            while self.word("when") {
                let p = self.pred()?;
                self.need_word("then")?;
                when.push((p, self.expr()?));
            }
            self.need_word("else")?;
            let otherwise = Box::new(self.expr()?);
            self.need_word("end")?;
            return Ok(Expr::Case { when, otherwise });
        }
        let called = matches!(self.t.get(self.i + 1), Some((Tok::Sign("("), _)));
        if let (true, Some((Tok::Name(w), _))) = (called, self.t.get(self.i).cloned()) {
            let w = w.to_ascii_lowercase();
            self.i += 2;
            if w == "map" {
                return self.map();
            }
            if let Some(a) = AGGS.iter().find(|a| a.1 == w) {
                return self.agg(a.0);
            }
            let f = FUNCS
                .iter()
                .find(|f| f.1 == w)
                .ok_or_else(|| format!("there is no function called {w}"))?;
            let mut args = vec![];
            if !self.sign(")") {
                loop {
                    args.push(self.expr()?);
                    if !self.sign(",") {
                        break;
                    }
                }
                self.need(")")?;
            }
            if args.len() < f.2 || args.len() > f.3 {
                return Err(format!("{w} takes {} value(s), {} given", f.2, args.len()));
            }
            return Ok(Expr::Call { f: f.0, args });
        }
        match self.t.get(self.i) {
            Some((Tok::Num(_) | Tok::Text(_) | Tok::Date(_), _)) => {
                return Ok(Expr::Const(self.value()?))
            }
            Some((Tok::Name(s), _))
                if ["blank", "true", "false"].contains(&s.to_ascii_lowercase().as_str()) =>
            {
                return Ok(Expr::Const(self.value()?))
            }
            _ => {}
        }
        let alias = self.name()?;
        if !self.sign(".") {
            return Err(format!(
                "write the column as table.column, for example row.{alias} ({})",
                self.here()
            ));
        }
        Ok(Expr::Col {
            alias,
            column: self.name()?,
        })
    }
    fn map(&mut self) -> Res<Expr> {
        let of = Box::new(self.expr()?);
        let mut pairs = vec![];
        while self.sign(",") {
            let a = self.value()?;
            self.need("=>")?;
            pairs.push((a, self.value()?));
        }
        let otherwise = if self.word("else") {
            Some(Box::new(self.expr()?))
        } else {
            None
        };
        self.need(")")?;
        Ok(Expr::Map {
            of,
            pairs,
            otherwise,
        })
    }
    fn agg(&mut self, f: AggFunc) -> Res<Expr> {
        let of = Box::new(self.expr()?);
        let mut over = if self.word("from") {
            Some(Box::new(self.over()?))
        } else {
            None
        };
        let filter = if self.word("where") {
            self.pred()?
        } else {
            Pred::True
        };
        let by = self.order()?;
        match &mut over {
            Some(o) => o.order_by = by,
            None if !by.is_empty() => return Err("order by needs a from".into()),
            None => {}
        }
        self.need(")")?;
        Ok(Expr::Agg {
            f,
            of,
            filter,
            over,
        })
    }
    fn order(&mut self) -> Res<Vec<(Expr, bool)>> {
        let mut by = vec![];
        if self.word("order") {
            self.need_word("by")?;
            loop {
                let e = self.expr()?;
                by.push((e, self.word("desc")));
                if !self.sign(",") {
                    break;
                }
            }
        }
        Ok(by)
    }
    fn on(&mut self) -> Res<Vec<(String, Expr)>> {
        let mut on = vec![];
        if self.word("on") {
            loop {
                let c = self.name()?;
                self.need("=")?;
                on.push((c, self.expr()?));
                if !self.word("and") {
                    break;
                }
            }
        }
        Ok(on)
    }
    fn over(&mut self) -> Res<Over> {
        self.deeper()?;
        let table = self.table()?;
        let on = self.on()?;
        let mut joins = vec![];
        while self.word("lookup") {
            // Brackets, so that the lookup's own `where` is not taken for the fold's.
            self.need("(")?;
            joins.push(self.join()?);
            self.need(")")?;
        }
        self.depth -= 1;
        Ok(Over {
            table,
            on,
            joins,
            order_by: vec![],
        })
    }
    fn join(&mut self) -> Res<Join> {
        let alias = self.name()?;
        self.need(":")?;
        let table = self.table()?;
        let on = self.on()?;
        let filter = if self.word("where") {
            self.pred()?
        } else {
            Pred::True
        };
        let mut pick = vec![];
        if self.word("pick") {
            loop {
                let c = self.name()?;
                pick.push((c, self.word("desc")));
                if !self.sign(",") {
                    break;
                }
            }
        }
        Ok(Join {
            alias,
            table,
            on,
            filter,
            pick,
            required: self.word("required"),
        })
    }
    fn pred(&mut self) -> Res<Pred> {
        self.deeper()?;
        let first = self.pred_and()?;
        let mut v = vec![first];
        while self.word("or") {
            v.push(self.pred_and()?);
        }
        self.depth -= 1;
        Ok(if v.len() == 1 {
            v.remove(0)
        } else {
            Pred::Any(v)
        })
    }
    fn pred_and(&mut self) -> Res<Pred> {
        let mut v = vec![self.pred_one()?];
        while self.word("and") {
            v.push(self.pred_one()?);
        }
        Ok(if v.len() == 1 {
            v.remove(0)
        } else {
            Pred::All(v)
        })
    }
    fn pred_one(&mut self) -> Res<Pred> {
        if self.word("not") {
            self.deeper()?;
            let p = self.pred_one()?;
            self.depth -= 1;
            return Ok(Pred::Not(Box::new(p)));
        }
        let called = matches!(self.t.get(self.i + 1), Some((Tok::Sign("("), _)));
        for (w, all) in [("all", true), ("any", false)] {
            if called && self.is_word(0, w) {
                self.i += 2;
                let mut v = vec![];
                if !self.sign(")") {
                    loop {
                        v.push(self.pred()?);
                        if !self.sign(",") {
                            break;
                        }
                    }
                    self.need(")")?;
                }
                return Ok(if all { Pred::All(v) } else { Pred::Any(v) });
            }
        }
        for (w, starts) in [("starts_with", true), ("contains", false)] {
            if called && self.is_word(0, w) {
                self.i += 2;
                let of = Box::new(self.expr()?);
                self.need(",")?;
                let Value::Text(t) = self.value()? else {
                    return Err(format!("{w} needs a text in quotes"));
                };
                self.need(")")?;
                return Ok(if starts {
                    Pred::StartsWith {
                        of,
                        prefix: t.to_string(),
                    }
                } else {
                    Pred::Contains {
                        of,
                        part: t.to_string(),
                    }
                });
            }
        }
        if called && self.is_word(0, "exists") {
            self.i += 2;
            let mut o = self.over()?;
            let p = if self.word("where") {
                self.pred()?
            } else {
                Pred::True
            };
            o.order_by = self.order()?;
            self.need(")")?;
            return Ok(Pred::Exists(Box::new(o), Box::new(p)));
        }
        // `true` alone, or a comparison that happens to start with it.
        if self.is_word(0, "true") && !self.compares(1) {
            self.i += 1;
            return Ok(Pred::True);
        }
        // A bracket may hold a condition or a sum: try the comparison first.
        let start = (self.i, self.depth);
        let tried = self.comparison();
        if tried.is_ok() || !matches!(self.t.get(start.0), Some((Tok::Sign("("), _))) {
            return tried;
        }
        (self.i, self.depth) = start;
        self.need("(")?;
        let p = self.pred()?;
        self.need(")")?;
        Ok(p)
    }
    fn compares(&self, ahead: usize) -> bool {
        self.is_word(ahead, "is")
            || self.is_word(ahead, "in")
            || matches!(self.t.get(self.i + ahead), Some((Tok::Sign(s), _))
                if ["=", "<>", "!=", "<", "<=", ">", ">=", "+", "-", "*", "/"].contains(s))
    }
    fn comparison(&mut self) -> Res<Pred> {
        let left = Box::new(self.expr()?);
        if self.word("is") {
            let not = self.word("not");
            self.need_word("blank")?;
            let p = Pred::Blank(left);
            return Ok(if not { Pred::Not(Box::new(p)) } else { p });
        }
        if self.word("in") {
            self.need("(")?;
            let mut values = vec![];
            if !self.sign(")") {
                loop {
                    values.push(self.value()?);
                    if !self.sign(",") {
                        break;
                    }
                }
                self.need(")")?;
            }
            return Ok(Pred::In { of: left, values });
        }
        for (s, op) in [
            ("=", Op::Eq),
            ("<>", Op::Ne),
            ("!=", Op::Ne),
            ("<=", Op::Le),
            (">=", Op::Ge),
            ("<", Op::Lt),
            (">", Op::Gt),
        ] {
            if self.sign(s) {
                let right = Box::new(self.expr()?);
                return Ok(Pred::Cmp { left, op, right });
            }
        }
        Err(format!("expected a comparison such as = {}", self.here()))
    }
    fn done<T>(&self, v: T) -> Res<T> {
        if self.i == self.t.len() {
            Ok(v)
        } else {
            Err(format!("this part was not understood, {}", self.here()))
        }
    }
}
pub fn parse_expr(s: &str) -> Result<Expr, String> {
    let mut r = Reader::new(s)?;
    let e = r.expr()?;
    r.done(e)
}
pub fn parse_pred(s: &str) -> Result<Pred, String> {
    let mut r = Reader::new(s)?;
    let e = r.pred()?;
    r.done(e)
}
/// One lookup per line; empty lines are skipped.
pub fn parse_joins(s: &str) -> Result<Vec<Join>, String> {
    s.lines()
        .filter(|l| !l.trim().is_empty())
        .enumerate()
        .map(|(n, l)| {
            let read = || {
                let mut r = Reader::new(l)?;
                let j = r.join()?;
                r.done(j)
            };
            read().map_err(|e| format!("lookup {}: {e}", n + 1))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    /// A small fixed-seed generator: enough to build every shape of rule.
    struct Dice(u64);
    impl Dice {
        fn roll(&mut self, n: u64) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (self.0 >> 33) % n
        }
        fn name(&mut self) -> String {
            let v = [
                "row",
                "cust",
                "Net Wt",
                "a]b",
                "order",
                "dbo.Orders",
                "9x",
                "É",
                "blank",
            ];
            v[self.roll(v.len() as u64) as usize].into()
        }
        fn value(&mut self) -> Value {
            match self.roll(8) {
                0 => Value::Null,
                1 => Value::Bool(self.roll(2) == 0),
                2 => Value::Int(self.roll(900) as i64 - 450),
                3 => Value::Num(self.roll(9000) as f64 / 8.0 - 500.0),
                4 => Value::text("it's 'x' = [1]"),
                5 => Value::Date("2026-07-31".parse().unwrap()),
                6 => Value::DateTime("2026-07-31T09:30:15".parse().unwrap()),
                _ => Value::text(""),
            }
        }
        fn col(&mut self) -> Expr {
            Expr::Col {
                alias: self.name(),
                column: self.name(),
            }
        }
        fn over(&mut self, d: u64) -> Over {
            Over {
                table: self.name(),
                on: (0..self.roll(3))
                    .map(|_| (self.name(), self.expr(d)))
                    .collect(),
                joins: (0..self.roll(2)).map(|_| self.join(d)).collect(),
                order_by: (0..self.roll(3))
                    .map(|_| (self.expr(d), self.roll(2) == 0))
                    .collect(),
            }
        }
        fn join(&mut self, d: u64) -> Join {
            Join {
                alias: self.name(),
                table: self.name(),
                on: (0..self.roll(3))
                    .map(|_| (self.name(), self.expr(d)))
                    .collect(),
                filter: self.pred(d),
                pick: (0..self.roll(3))
                    .map(|_| (self.name(), self.roll(2) == 0))
                    .collect(),
                required: self.roll(2) == 0,
            }
        }
        fn expr(&mut self, d: u64) -> Expr {
            if d == 0 {
                return self.col();
            }
            match self.roll(8) {
                0 => self.col(),
                1 => Expr::Const(self.value()),
                2 => Expr::ReportDate,
                3 | 4 => {
                    let f = FUNCS[self.roll(FUNCS.len() as u64) as usize];
                    let n = (f.2 as u64 + self.roll(3)).min(f.3 as u64);
                    let args: Vec<_> = (0..n).map(|_| self.expr(d - 1)).collect();
                    // Minus a plain number reads back as the number itself.
                    if f.0 == Func::Neg
                        && matches!(args[0], Expr::Const(Value::Int(_) | Value::Num(_)))
                    {
                        return self.col();
                    }
                    Expr::Call { f: f.0, args }
                }
                5 => Expr::Agg {
                    f: AGGS[self.roll(AGGS.len() as u64) as usize].0,
                    of: Box::new(self.expr(d - 1)),
                    filter: self.pred(d - 1),
                    over: (self.roll(2) == 0).then(|| Box::new(self.over(d - 1))),
                },
                6 => Expr::Case {
                    when: (0..=self.roll(2))
                        .map(|_| (self.pred(d - 1), self.expr(d - 1)))
                        .collect(),
                    otherwise: Box::new(self.expr(d - 1)),
                },
                _ => Expr::Map {
                    of: Box::new(self.expr(d - 1)),
                    pairs: (0..self.roll(3))
                        .map(|_| (self.value(), self.value()))
                        .collect(),
                    otherwise: (self.roll(2) == 0).then(|| Box::new(self.expr(d - 1))),
                },
            }
        }
        fn pred(&mut self, d: u64) -> Pred {
            if d == 0 {
                return Pred::True;
            }
            let ops = [Op::Eq, Op::Ne, Op::Lt, Op::Le, Op::Gt, Op::Ge];
            match self.roll(9) {
                0 => Pred::True,
                1 => Pred::All((0..self.roll(4)).map(|_| self.pred(d - 1)).collect()),
                2 => Pred::Any((0..self.roll(4)).map(|_| self.pred(d - 1)).collect()),
                3 => Pred::Not(Box::new(self.pred(d - 1))),
                4 => Pred::In {
                    of: Box::new(self.expr(d - 1)),
                    values: (0..self.roll(4)).map(|_| self.value()).collect(),
                },
                5 => Pred::Blank(Box::new(self.expr(d - 1))),
                6 => Pred::Contains {
                    of: Box::new(self.expr(d - 1)),
                    part: "o'k".into(),
                },
                7 => Pred::Exists(Box::new(self.over(d - 1)), Box::new(self.pred(d - 1))),
                _ => Pred::Cmp {
                    left: Box::new(self.expr(d - 1)),
                    op: ops[self.roll(6) as usize],
                    right: Box::new(self.expr(d - 1)),
                },
            }
        }
    }
    #[test]
    fn every_rule_survives_the_round_trip() {
        let mut d = Dice(7);
        for i in 0..20_000 {
            let e = d.expr(1 + i % 4);
            let s = expr(&e);
            assert_eq!(parse_expr(&s).as_ref(), Ok(&e), "{s}");
            let p = d.pred(1 + i % 4);
            let s = pred(&p);
            assert_eq!(parse_pred(&s).as_ref(), Ok(&p), "{s}");
            let j = d.join(1 + i % 3);
            assert_eq!(parse_joins(&join(&j)), Ok(vec![j]));
        }
    }
    #[test]
    fn the_time_of_a_moment_in_every_form() {
        for form in model::TIME_FORMS {
            let e = Expr::Call {
                f: Func::TimeText,
                args: vec![
                    Expr::Col {
                        alias: "row".into(),
                        column: "left at".into(),
                    },
                    Expr::Const(Value::text(form)),
                ],
            };
            let s = expr(&e);
            assert_eq!(s, format!("time_text(row.[left at], '{form}')"));
            assert_eq!(parse_expr(&s), Ok(e));
        }
        let e = parse_expr("TIME_TEXT(row.a)").unwrap_err();
        assert!(e.contains("takes 2"), "{e}");
    }
    #[test]
    fn reads_what_a_developer_types() {
        let e = parse_expr("ROUND(row.qty*row.rate, 2)").unwrap();
        assert_eq!(expr(&e), "round(row.qty * row.rate, 2)");
        let e = parse_expr("sum(child.wt from dbo.Lines on ord = row.ord where child.kind<>'X' and (child.a=1 or child.b=2))").unwrap();
        assert!(expr(&e).contains("from [dbo.Lines] on ord = row.ord where"));
    }
    #[test]
    fn says_what_is_wrong() {
        for (s, part) in [
            ("qty", "row.qty"),
            ("round(row.a", "expected )"),
            ("foo(1)", "no function called foo"),
            ("row.a +", "at the end"),
            ("'abc", "missing"),
            ("row.a row.b", "not understood"),
            ("left(row.a)", "takes 2"),
        ] {
            let e = parse_expr(s).unwrap_err();
            assert!(e.contains(part), "{s}: {e}");
        }
        assert!(parse_expr(&"(".repeat(100_000)).is_err());
    }
}
