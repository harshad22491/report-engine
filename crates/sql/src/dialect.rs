//! What differs between the databases: names, literals, dates, conversions.
use crate::write::{Num, S};
use chrono::{NaiveDate, NaiveDateTime};
use eval::semantics::{Clock, Ty};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Dialect {
    /// 2012 and later (compatibility level 110).
    SqlServer,
    /// 9.6 and later.
    Postgres,
    /// 8.0.14 and later.
    MySql8,
    MySql57,
    Sqlite,
}
use Dialect::*;
/// An expression longer than this is not written twice.
pub const LONG: usize = 90;
impl Dialect {
    pub const ALL: [Dialect; 5] = [SqlServer, Postgres, MySql8, MySql57, Sqlite];
    pub fn mysql(self) -> bool {
        matches!(self, MySql8 | MySql57)
    }
    pub fn name(self, n: &str) -> String {
        match self {
            SqlServer => format!("[{}]", n.replace(']', "]]")),
            MySql8 | MySql57 => format!("`{}`", n.replace('`', "``")),
            _ => format!("\"{}\"", n.replace('"', "\"\"")),
        }
    }
    /// `dbo.Orders` is a schema and a table, but not in SQLite.
    pub fn table(self, n: &str) -> String {
        match n.split_once('.') {
            Some((schema, t)) if self != Sqlite && !schema.is_empty() && !t.is_empty() => {
                format!("{}.{}", self.name(schema), self.name(t))
            }
            _ => self.name(n),
        }
    }
    pub fn text(self, t: &str) -> String {
        let quoted = t.replace('\'', "''");
        match self {
            SqlServer => {
                let n = if t.is_ascii() { "" } else { "N" };
                // A backslash at the end of a line would join the lines.
                if t.contains("\\\n") || t.contains("\\\r") {
                    let q = quoted
                        .replace("\\\r", "\\' + CHAR(13) + '")
                        .replace("\\\n", "\\' + CHAR(10) + '");
                    return format!("({n}'{q}')");
                }
                format!("{n}'{quoted}'")
            }
            // A backslash means different things under different settings, so no text is written with one.
            MySql8 | MySql57 if t.contains('\\') => {
                let hex: String = t.bytes().map(|b| format!("{b:02X}")).collect();
                format!("CONVERT(X'{hex}' USING utf8mb4)")
            }
            _ => format!("'{quoted}'"),
        }
    }
    pub fn date(self, d: NaiveDate) -> String {
        match self {
            SqlServer => format!("CAST('{}' AS date)", d.format("%Y%m%d")),
            Sqlite => format!("'{}'", d.format("%Y-%m-%d")),
            _ => format!("DATE '{}'", d.format("%Y-%m-%d")),
        }
    }
    pub fn time(self, t: NaiveDateTime) -> String {
        match self {
            SqlServer => format!(
                "CAST('{}' AS datetime2(3))",
                t.format("%Y-%m-%dT%H:%M:%S%.3f")
            ),
            Sqlite => format!("'{}'", t.format("%Y-%m-%d %H:%M:%S")),
            _ => format!("TIMESTAMP '{}'", t.format("%Y-%m-%d %H:%M:%S%.f")),
        }
    }
    pub fn null(self, ty: Ty) -> String {
        let t = match (self, ty) {
            (Sqlite, _) => return "NULL".into(),
            (SqlServer, Ty::Bool) => "bit",
            (SqlServer, Ty::Num) => "float",
            (SqlServer, Ty::Text | Ty::Null) => "varchar(1)",
            (SqlServer, Ty::DateTime) => "datetime2(3)",
            (Postgres, Ty::Bool) => "boolean",
            (Postgres, Ty::Num) => "numeric",
            (Postgres, Ty::Text | Ty::Null) => "text",
            (Postgres, Ty::DateTime) => "timestamp",
            (MySql8 | MySql57, Ty::Bool | Ty::Int) => "SIGNED",
            (MySql8 | MySql57, Ty::Num) => "DECIMAL(38,6)",
            (MySql8 | MySql57, Ty::Text | Ty::Null) => "CHAR",
            (MySql8 | MySql57, Ty::DateTime) => "DATETIME",
            (_, Ty::Int) => "int",
            (_, Ty::Date) => "date",
        };
        format!("CAST(NULL AS {t})")
    }
    pub fn day(self, x: &S) -> S {
        S::atom(match self {
            SqlServer | Postgres => format!("CAST({} AS date)", x.s),
            MySql8 | MySql57 => format!("DATE({})", x.s),
            Sqlite => format!("date({})", x.s),
        })
    }
    /// The first moment of a day.
    pub fn midnight(self, x: &S) -> S {
        S::atom(match self {
            SqlServer => format!("CAST({} AS datetime2(3))", x.s),
            Postgres => format!("CAST({} AS timestamp)", x.s),
            MySql8 | MySql57 => format!("CAST({} AS DATETIME)", x.s),
            Sqlite => format!("datetime({})", x.s),
        })
    }
    /// `n` is a whole number: a constant, or an expression.
    pub fn add_days(self, x: &S, n: &S, with_time: bool) -> S {
        let fixed: Option<i64> = n.s.parse().ok();
        if fixed == Some(0) {
            return x.clone();
        }
        // The day after the day before.
        if let (Some(k), false) = (fixed, with_time) {
            let inner = match self {
                SqlServer => {
                    x.s.strip_prefix(&format!("DATEADD(day, {}, ", -k))
                        .and_then(|s| s.strip_suffix(')'))
                        .filter(|s| !s.contains([' ', '(']))
                }
                Postgres if k > 0 => x.s.strip_suffix(&format!(" - {k}")),
                _ => None,
            };
            if let Some(inner) = inner {
                return S::new(6, inner);
            }
        }
        match self {
            SqlServer => S::atom(format!("DATEADD(day, {}, {})", n.s, x.s)),
            MySql8 | MySql57 => S::atom(format!("DATE_ADD({}, INTERVAL {} DAY)", x.s, n.wrap(9))),
            Postgres if with_time => S::new(
                6,
                format!("{} + {} * INTERVAL '1 day'", x.wrap(6), n.wrap(7)),
            ),
            Postgres => match fixed {
                Some(k) if k < 0 => S::new(6, format!("{} - {}", x.wrap(6), -k)),
                Some(k) => S::new(6, format!("{} + {k}", x.wrap(6))),
                None => S::new(6, format!("{} + CAST({} AS int)", x.wrap(6), n.s)),
            },
            Sqlite => {
                let f = if with_time { "datetime" } else { "date" };
                S::atom(match fixed {
                    Some(k) => format!("{f}({}, '{k:+} days')", x.s),
                    None => format!("{f}({}, {} || ' days')", x.s, n.wrap(8)),
                })
            }
        }
    }
    pub fn days_between(self, later: &S, earlier: &S) -> S {
        match self {
            SqlServer => S::atom(format!("DATEDIFF(day, {}, {})", earlier.s, later.s)),
            MySql8 | MySql57 => S::atom(format!("DATEDIFF({}, {})", later.s, earlier.s)),
            Postgres => S::new(6, format!("{} - {}", later.wrap(6), earlier.wrap(7))),
            Sqlite => S::atom(format!(
                "CAST(julianday({}) - julianday({}) AS INTEGER)",
                later.s, earlier.s
            )),
        }
    }
    /// `part` is year, month or day.
    pub fn date_part(self, part: &str, x: &S) -> S {
        S::atom(match self {
            Postgres => format!("CAST(EXTRACT({} FROM {}) AS int)", part.to_uppercase(), x.s),
            Sqlite => {
                let f = match part {
                    "year" => "%Y",
                    "month" => "%m",
                    _ => "%d",
                };
                format!("CAST(strftime('{f}', {}) AS INTEGER)", x.s)
            }
            _ => format!("{}({})", part.to_uppercase(), x.s),
        })
    }
    pub fn month_start(self, x: &S) -> S {
        match self {
            Sqlite => S::atom(format!("date({}, 'start of month')", x.s)),
            Postgres => S::atom(format!("CAST(DATE_TRUNC('month', {}) AS date)", x.s)),
            SqlServer => S::atom(format!("DATEADD(day, 1 - DAY({0}), {0})", x.s)),
            MySql8 | MySql57 => S::atom(format!("DATE_SUB({0}, INTERVAL DAY({0}) - 1 DAY)", x.s)),
        }
    }
    pub fn next_month_start(self, x: &S) -> S {
        let m = self.month_start(x);
        match self {
            Sqlite => S::atom(format!("date({}, 'start of month', '+1 month')", x.s)),
            Postgres => S::atom(format!("CAST({} + INTERVAL '1 month' AS date)", m.s)),
            SqlServer => S::atom(format!("DATEADD(month, 1, {})", m.s)),
            MySql8 | MySql57 => S::atom(format!("DATE_ADD({}, INTERVAL 1 MONTH)", m.s)),
        }
    }
    /// 0 is Monday.
    pub fn weekday(self, x: &S) -> S {
        match self {
            SqlServer => S::new(7, format!("DATEDIFF(day, '19000101', {}) % 7", x.s)),
            Postgres => S::new(6, format!("CAST(EXTRACT(ISODOW FROM {}) AS int) - 1", x.s)),
            MySql8 | MySql57 => S::atom(format!("WEEKDAY({})", x.s)),
            Sqlite => S::new(
                7,
                format!("(CAST(strftime('%w', {}) AS INTEGER) + 6) % 7", x.s),
            ),
        }
    }
    pub fn len(self, x: &S) -> String {
        match self {
            SqlServer => format!("LEN({})", x.s),
            MySql8 | MySql57 => format!("CHAR_LENGTH({})", x.s),
            _ => format!("LENGTH({})", x.s),
        }
    }
    pub fn int(self) -> &'static str {
        match self {
            MySql8 | MySql57 => "SIGNED",
            Sqlite => "INTEGER",
            _ => "int",
        }
    }
    /// Text to a number read to six decimals; blank when it is none.
    pub fn text_number(self, x: &S) -> (S, Num) {
        let kind = match self {
            Sqlite => Num::Float { clean: true },
            _ => Num::Dec(28, 6),
        };
        let long = self != SqlServer && x.s.len() > LONG;
        (self.once(x, long, |x| self.short_text_number(x).0), kind)
    }
    /// `make(x)` with a long `x` written once, because `make` repeats it. MySQL 5.7 has no way to.
    pub fn once(self, x: &S, long: bool, make: impl Fn(&S) -> S) -> S {
        if long && self != MySql57 {
            let inner = make(&S::atom("v.t"));
            // Without OFFSET 0 PostgreSQL puts `x` back in every place, and in the places within those.
            let fence = if self == Postgres { " OFFSET 0" } else { "" };
            S::atom(format!(
                "(SELECT {} FROM (SELECT {} AS t{fence}) AS v)",
                inner.s, x.s
            ))
        } else {
            make(x)
        }
    }
    fn short_text_number(self, x: &S) -> (S, Num) {
        match self {
            SqlServer => (
                S::atom(format!("TRY_CONVERT(decimal(28, 6), {})", x.s)),
                Num::Dec(28, 6),
            ),
            Postgres => (
                S::atom(format!(
                    "CASE WHEN {} ~ '^ *[+-]?([0-9]+[.]?[0-9]*|[.][0-9]+) *$' THEN ROUND(CAST({} AS numeric), 6) END",
                    x.wrap(8), x.s
                )),
                Num::Dec(28, 6),
            ),
            MySql8 | MySql57 => (
                S::atom(format!(
                    "CASE WHEN {} REGEXP '^ *[+-]?([0-9]+[.]?[0-9]*|[.][0-9]+) *$' THEN CAST(TRIM({}) AS DECIMAL(28, 6)) END",
                    x.wrap(8), x.s
                )),
                Num::Dec(28, 6),
            ),
            Sqlite => {
                let t = format!("TRIM({})", x.s);
                let bare = format!("LTRIM({t}, '+-')");
                (
                    S::atom(format!(
                        "CASE WHEN {bare} GLOB '*[0-9]*' AND {bare} NOT GLOB '*[^0-9.]*' AND {bare} NOT GLOB '*.*.*' \
                         AND LENGTH({t}) - LENGTH({bare}) <= 1 THEN ROUND(CAST({t} AS REAL), 6) END"
                    )),
                    Num::Float { clean: true },
                )
            }
        }
    }
    /// Number to text: up to six decimals, no zeros at the end.
    pub fn number_text(self, x: &S, num: Num) -> S {
        if num == Num::Int {
            return S::atom(match self {
                SqlServer => format!("CAST({} AS varchar(20))", x.s),
                // Not CAST: its text would clash with the collation of a column.
                MySql8 | MySql57 => format!("CONCAT({})", x.s),
                Postgres | Sqlite => format!("CAST({} AS text)", x.s),
            });
        }
        let strip = |t: String| S::atom(format!("RTRIM(RTRIM({t}, '0'), '.')"));
        match self {
            SqlServer => S::atom(format!(
                "FORMAT(CAST({} AS decimal(28, 6)), '0.######', 'en-US')",
                x.s
            )),
            Postgres => strip(format!("CAST(CAST({} AS numeric(38, 6)) AS text)", x.s)),
            // printf makes 0 of a blank.
            Sqlite => S::atom(format!(
                "CASE WHEN {} IS NOT NULL THEN {} END",
                x.wrap(5),
                strip(format!("printf('%.6f', ROUND({}, 6) + 0.0)", x.s)).s
            )),
            MySql8 | MySql57 => S::atom(format!(
                "TRIM(TRAILING '.' FROM TRIM(TRAILING '0' FROM CONCAT(CAST({} AS DECIMAL(38, 6)))))",
                x.s
            )),
        }
    }
    pub fn day_text(self, x: &S) -> S {
        S::atom(match self {
            SqlServer => format!("CONVERT(varchar(10), {}, 23)", x.s),
            Postgres => format!("TO_CHAR({}, 'YYYY-MM-DD')", x.s),
            MySql8 | MySql57 => format!("DATE_FORMAT({}, '%Y-%m-%d')", x.s),
            Sqlite => format!("date({})", x.s),
        })
    }
    /// The time of day of a moment, cut and not rounded.
    pub fn time_text(self, x: &S, form: Clock) -> S {
        let Clock {
            noon,
            padded,
            seconds,
        } = form;
        S::atom(match self {
            Postgres => {
                let h = match (noon, padded) {
                    (false, _) => "HH24",
                    (_, true) => "HH12",
                    _ => "FMHH12",
                };
                let s = if seconds { ":SS" } else { "" };
                let am = if noon { " AM" } else { "" };
                format!("TO_CHAR({}, '{h}:MI{s}{am}')", x.s)
            }
            MySql8 | MySql57 => {
                let h = match (noon, padded) {
                    (false, _) => "%H",
                    (_, true) => "%h",
                    _ => "%l",
                };
                let s = if seconds { ":%s" } else { "" };
                let am = if noon { " %p" } else { "" };
                format!("DATE_FORMAT({}, '{h}:%i{s}{am}')", x.s)
            }
            _ => {
                // The 24-hour text, whose first two characters are the hour.
                let (all, hour, rest, join) = if self == SqlServer {
                    let n = if seconds { 8 } else { 5 };
                    (
                        format!("CONVERT(varchar({n}), {}, 108)", x.s),
                        format!("DATEPART(hour, {})", x.s),
                        format!("SUBSTRING(CONVERT(varchar(8), {}, 108), 3, {})", x.s, n - 2),
                        "+",
                    )
                } else {
                    let s = if seconds { ":%S" } else { "" };
                    (
                        format!("strftime('%H:%M{s}', {})", x.s),
                        format!("CAST(strftime('%H', {}) AS INTEGER)", x.s),
                        format!("strftime(':%M{s}', {})", x.s),
                        "||",
                    )
                };
                if !noon {
                    return S::atom(all);
                }
                let twelve = format!("({hour} + 11) % 12 + 1");
                let h = match (self, padded) {
                    (SqlServer, true) => format!("RIGHT('0' + CAST({twelve} AS varchar(2)), 2)"),
                    (SqlServer, false) => format!("CAST({twelve} AS varchar(2))"),
                    (_, true) => format!("SUBSTR('0' || ({twelve}), -2)"),
                    _ => format!("({twelve})"),
                };
                format!(
                    "({h} {join} {rest} {join} CASE WHEN {hour} < 12 THEN ' AM' ELSE ' PM' END)"
                )
            }
        })
    }
    /// A day as the text 20260601.
    pub fn day_digits(self, x: &S) -> S {
        S::atom(match self {
            SqlServer => format!("CONVERT(varchar(8), {}, 112)", x.s),
            Postgres => format!("TO_CHAR({}, 'YYYYMMDD')", x.s),
            MySql8 | MySql57 => format!("DATE_FORMAT({}, '%Y%m%d')", x.s),
            Sqlite => format!("strftime('%Y%m%d', {})", x.s),
        })
    }
    /// A day as the number 20260601.
    pub fn day_number(self, x: &S) -> S {
        let t = self.day_digits(x).s;
        S::atom(match self {
            MySql8 | MySql57 => format!("CAST({t} AS SIGNED)"),
            Sqlite => format!("CAST({t} AS INTEGER)"),
            _ => format!("CAST({t} AS int)"),
        })
    }
    /// Text to a day. `forms`: which of ISO, eight digits, day first may occur.
    pub fn text_day(self, x: &S, forms: [bool; 3]) -> S {
        let t = S::atom(match self {
            SqlServer => format!("LTRIM({})", x.s),
            _ => format!("TRIM({})", x.s),
        });
        let long = x.s.len() > LONG || forms.iter().filter(|f| **f).count() > 1;
        let iso = self.once(&t, long, |t| self.iso_text(&t.s, forms));
        self.once(&iso, long, |iso| self.checked_day(&iso.s))
    }
    /// The digits of a day written in one of the forms, in the order year, month, day.
    fn iso_text(self, t: &str, forms: [bool; 3]) -> S {
        let cut = |a: u8, n: u8| match self {
            Sqlite => format!("SUBSTR({t}, {a}, {n})"),
            _ => format!("SUBSTRING({t}, {a}, {n})"),
        };
        let glue = |p: [String; 3]| match self {
            SqlServer => p.join(" + "),
            Postgres | Sqlite => p.join(" || '-' || "),
            _ => format!("CONCAT_WS('-', {})", p.join(", ")),
        };
        let like = |lens: &[(u8, char)]| {
            // (count, separator after)
            let digit = "[0-9]";
            match self {
                SqlServer => {
                    let p: String = lens
                        .iter()
                        .map(|(n, c)| digit.repeat(*n as usize) + &c.to_string())
                        .collect();
                    format!("{t} LIKE '{}'", p.trim_end_matches('$'))
                }
                Sqlite => {
                    let p: String = lens
                        .iter()
                        .map(|(n, c)| digit.repeat(*n as usize) + &c.to_string())
                        .collect();
                    format!("{t} GLOB '{}'", p.trim_end_matches('$'))
                }
                _ => {
                    let p: String = lens
                        .iter()
                        .map(|(n, c)| {
                            format!("[0-9]{{{n}}}")
                                + &(if *c == '.' {
                                    "[.]".into()
                                } else {
                                    c.to_string()
                                })
                        })
                        .collect();
                    let op = if self == Postgres { "~" } else { "REGEXP" };
                    format!("{t} {op} '^{p}'")
                }
            }
        };
        let mut arms = vec![];
        if forms[0] {
            let exact = like(&[(4, '-'), (2, '-'), (2, '$')]);
            let more = match self {
                SqlServer => format!("{t} LIKE '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9][ Tt]%'"),
                Sqlite => format!("{t} GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9][ Tt]*'"),
                Postgres => format!("{t} ~ '^[0-9]{{4}}-[0-9]{{2}}-[0-9]{{2}}[ Tt]'"),
                _ => format!("{t} REGEXP '^[0-9]{{4}}-[0-9]{{2}}-[0-9]{{2}}[ Tt]'"),
            };
            arms.push((
                format!("{exact} OR {more}"),
                glue([cut(1, 4), cut(6, 2), cut(9, 2)]),
            ));
        }
        if forms[1] {
            arms.push((like(&[(8, '$')]), glue([cut(1, 4), cut(5, 2), cut(7, 2)])));
        }
        if forms[2] {
            let test = ['/', '-', '.']
                .map(|c| like(&[(2, c), (2, c), (4, '$')]))
                .join(" OR ");
            arms.push((test, glue([cut(7, 4), cut(4, 2), cut(1, 2)])));
        }
        let whens: String = arms
            .iter()
            .map(|(p, v)| format!(" WHEN {p} THEN {v}"))
            .collect();
        S::atom(if arms.is_empty() {
            self.null(Ty::Text)
        } else {
            format!("CASE{whens} END")
        })
    }
    /// Text `yyyy-mm-dd` (`yyyymmdd` for SQL Server) to a day; blank when there is no such day.
    fn checked_day(self, iso: &str) -> S {
        S::atom(match self {
            SqlServer => format!("CASE WHEN LEFT({iso}, 1) IN ('1', '2') THEN TRY_CONVERT(date, {iso}, 112) END"),
            Sqlite => format!("CASE WHEN SUBSTR({iso}, 1, 1) IN ('1', '2') AND date({iso}) = {iso} THEN {iso} END"),
            Postgres => format!(
                "CASE WHEN {iso} ~ '^[12][0-9]{{3}}-(0[1-9]|1[0-2])-(0[1-9]|[12][0-9]|3[01])$' THEN \
                 CASE WHEN CAST(RIGHT({iso}, 2) AS int) <= EXTRACT(DAY FROM TO_DATE(LEFT({iso}, 7), 'YYYY-MM') + INTERVAL '1 month' - INTERVAL '1 day') \
                 THEN CAST({iso} AS date) END END"
            ),
            _ => format!(
                "CASE WHEN {iso} REGEXP '^[12][0-9]{{3}}-(0[1-9]|1[0-2])-(0[1-9]|[12][0-9]|3[01])$' \
                 AND RIGHT({iso}, 2) + 0 <= DAY(LAST_DAY(CONCAT(LEFT({iso}, 8), '01'))) THEN CAST({iso} AS DATE) END"
            ),
        })
    }
    /// 20260731 to a day.
    pub fn number_day(self, x: &S, whole: bool) -> S {
        self.once(x, x.s.len() > LONG, |x| self.short_number_day(x, whole))
    }
    fn short_number_day(self, x: &S, whole: bool) -> S {
        let whole = if whole {
            String::new()
        } else {
            let n = x.wrap(5);
            match self {
                Sqlite => format!(" AND {n} = CAST({n} AS INTEGER)"),
                _ => format!(" AND {n} = FLOOR({})", x.s),
            }
        };
        let text = match self {
            SqlServer => format!("CAST(CAST({} AS int) AS varchar(8))", x.s),
            Sqlite => format!("CAST(CAST({} AS INTEGER) AS text)", x.s),
            Postgres => format!("CAST(CAST({} AS int) AS text)", x.s),
            _ => format!("CONCAT(CAST({} AS SIGNED))", x.s),
        };
        let day = if self == SqlServer {
            format!("TRY_CONVERT(date, {text}, 112)")
        } else {
            let sub = if self == Sqlite {
                "SUBSTR"
            } else {
                "SUBSTRING"
            };
            let p = [(1, 4), (5, 2), (7, 2)].map(|(a, n)| format!("{sub}({text}, {a}, {n})"));
            let iso = if self.mysql() {
                format!("CONCAT_WS('-', {})", p.join(", "))
            } else {
                format!("({})", p.join(" || '-' || "))
            };
            self.checked_day(&iso).s
        };
        S::atom(format!(
            "CASE WHEN {} BETWEEN 10000101 AND 29991231{whole} THEN {day} END",
            x.wrap(5)
        ))
    }
    /// The order texts stand in: by the characters of the lower-case text, whatever the database prefers.
    pub fn text_order(self, x: &S) -> S {
        S::atom(match self {
            SqlServer => format!("LOWER({}) COLLATE Latin1_General_BIN2", x.s),
            Postgres => format!("LOWER({}) COLLATE \"C\"", x.s),
            MySql8 | MySql57 => format!("CAST(LOWER({}) AS BINARY)", x.s),
            Sqlite => format!("LOWER({})", x.s),
        })
    }
    /// `x LIKE pattern` with everything in `part` taken as it stands.
    pub fn like(self, x: &S, before: bool, part: &str, not: bool) -> String {
        let mut p = String::new();
        let mut escaped = false;
        for c in part.chars() {
            let special = matches!(c, '%' | '_') || c == '[' && self == SqlServer;
            if self == SqlServer && special {
                p.push_str(&format!("[{c}]"));
            } else {
                if special || c == '!' && self != SqlServer {
                    p.push('!');
                    escaped = true;
                }
                p.push(c);
            }
        }
        let lit = self.text(&format!("{}{p}%", if before { "%" } else { "" }));
        let op = match (self, not) {
            (Postgres, false) => "ILIKE",
            (Postgres, true) => "NOT ILIKE",
            (_, false) => "LIKE",
            (_, true) => "NOT LIKE",
        };
        // PostgreSQL and MySQL take a backslash as the escape character unless told otherwise.
        let esc = if escaped || self != SqlServer && part.contains(['\\', '!']) {
            " ESCAPE '!'"
        } else {
            ""
        };
        format!("{} {op} {lit}{esc}", x.wrap(6))
    }
}
