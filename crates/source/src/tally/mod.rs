//! Tally: an XML export (masters, day book) or the running program's own XML port, laid out as plain
//! tables: `ledger_group`, `ledger`, `party`, `opening_bill`, `stock_group`, `stock_category`, `stock_item`,
//! `opening_batch`, `unit`, `godown`, `cost_category`, `cost_centre`, `voucher_type`, `voucher`,
//! `voucher_ledger`, `voucher_item`, `voucher_batch`, `voucher_bill`, `voucher_cost`, `voucher_bank`,
//! `voucher_optional`, `hsn` and `gst_rate` (by the date they hold from). These tables and their usual columns are always there, empty or not, so a SELECT that
//! was right yesterday still runs today. Fields a company added itself come along under their own names.
//!
//! Amounts keep Tally's sign (minus is debit) and also stand in `debit` and `credit`. Quantities have no sign;
//! `direction` says `in` or `out`. Closing balances are left out: they are true only at the moment they are
//! read, while openings and movements give every date.
mod kept;
mod port;
mod xml;

use crate::addr::Address;
use crate::convert::number;
use crate::folder::Raw;
use crate::reader::Reader;
use crate::sqlite::{self, Sqlite};
use crate::{Error, Result};
use chrono::{Days, Months, NaiveDate};
pub(crate) use kept::Kept;
pub use kept::{copy, keep_only, Changes};
use model::{Kind, Value};
pub use port::{choose, companies, Company};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use xml::{said, Node};

/// Tally's element, its name in a question, and the table here.
const MASTERS: [(&str, &str, &str); 10] = [
    ("GROUP", "Group", "ledger_group"),
    ("LEDGER", "Ledger", "ledger"),
    ("STOCKGROUP", "StockGroup", "stock_group"),
    ("STOCKCATEGORY", "StockCategory", "stock_category"),
    ("STOCKITEM", "StockItem", "stock_item"),
    ("UNIT", "Unit", "unit"),
    ("GODOWN", "Godown", "godown"),
    ("COSTCATEGORY", "CostCategory", "cost_category"),
    ("COSTCENTRE", "CostCentre", "cost_centre"),
    ("VOUCHERTYPE", "VoucherType", "voucher_type"),
];
/// What Tally calls a field, and the word used here. Everything else keeps Tally's word in small letters.
const WORDS: [(&str, &str); 23] = [
    ("VOUCHERTYPENAME", "voucher_type"),
    ("VOUCHERNUMBER", "voucher_number"),
    ("PARTYLEDGERNAME", "party"),
    ("PARTYNAME", "party_name"),
    ("REFERENCEDATE", "reference_date"),
    ("EFFECTIVEDATE", "effective_date"),
    ("ISCANCELLED", "is_cancelled"),
    ("ISOPTIONAL", "is_optional"),
    ("ISPOSTDATED", "is_post_dated"),
    ("ISINVOICE", "is_invoice"),
    ("ENTEREDBY", "entered_by"),
    ("PLACEOFSUPPLY", "place_of_supply"),
    ("OPENINGBALANCE", "opening_balance"),
    ("OPENINGVALUE", "opening_value"),
    ("OPENINGRATE", "opening_rate"),
    ("BASEUNITS", "base_unit"),
    ("ADDITIONALUNITS", "second_unit"),
    ("PARTYGSTIN", "party_gstin"),
    ("LEDSTATENAME", "state"),
    ("STATENAME", "state_name"),
    ("LEDGERPHONE", "phone"),
    ("LEDGERMOBILE", "mobile"),
    ("BILLCREDITPERIOD", "credit_period"),
];
const T: Kind = Kind::Text;
const N: Kind = Kind::Num;
const I: Kind = Kind::Int;
const D: Kind = Kind::Date;
type Columns = &'static [(&'static str, Kind)];
/// The columns that are always there, and what they hold.
const TABLES: [(&str, Columns); 23] = [
    (
        "ledger_group",
        &[
            ("name", T),
            ("alias", T),
            ("parent", T),
            ("reserved_name", T),
            ("alterid", I),
        ],
    ),
    ("ledger", LEDGER),
    ("party", LEDGER),
    (
        "opening_bill",
        &[
            ("ledger", T),
            ("bill", T),
            ("bill_date", D),
            ("due_date", D),
            ("amount", N),
            ("debit", N),
            ("credit", N),
        ],
    ),
    (
        "stock_group",
        &[("name", T), ("alias", T), ("parent", T), ("alterid", I)],
    ),
    (
        "stock_category",
        &[("name", T), ("alias", T), ("parent", T), ("alterid", I)],
    ),
    (
        "stock_item",
        &[
            ("name", T),
            ("alias", T),
            ("parent", T),
            ("category", T),
            ("base_unit", T),
            ("second_unit", T),
            ("hsn_code", T),
            ("opening_balance", N),
            ("opening_rate", N),
            ("opening_value", N),
            ("alterid", I),
        ],
    ),
    (
        "opening_batch",
        &[
            ("stock_item", T),
            ("godown", T),
            ("batch", T),
            ("quantity", N),
            ("unit", T),
            ("rate", N),
            ("value", N),
        ],
    ),
    (
        "hsn",
        &[
            ("master", T),
            ("name", T),
            ("applicable_from", D),
            ("hsn_code", T),
            ("description", T),
        ],
    ),
    (
        "gst_rate",
        &[
            ("master", T),
            ("name", T),
            ("applicable_from", D),
            ("taxability", T),
            ("state", T),
            ("duty_head", T),
            ("rate", N),
        ],
    ),
    ("unit", &[("name", T), ("alterid", I)]),
    (
        "godown",
        &[("name", T), ("alias", T), ("parent", T), ("alterid", I)],
    ),
    (
        "cost_category",
        &[("name", T), ("alias", T), ("alterid", I)],
    ),
    (
        "cost_centre",
        &[
            ("name", T),
            ("alias", T),
            ("parent", T),
            ("category", T),
            ("alterid", I),
        ],
    ),
    (
        "voucher_type",
        &[
            ("name", T),
            ("alias", T),
            ("parent", T),
            ("voucher_class", T),
            ("alterid", I),
        ],
    ),
    (
        "voucher",
        &[
            ("voucher_id", I),
            ("date", D),
            ("voucher_type", T),
            ("voucher_class", T),
            ("affects_accounts", T),
            ("voucher_number", T),
            ("reference", T),
            ("reference_date", D),
            ("party", T),
            ("narration", T),
            ("amount", N),
            ("is_cancelled", T),
            ("is_post_dated", T),
            ("is_invoice", T),
            ("effective_date", D),
            ("alterid", I),
        ],
    ),
    (
        "voucher_ledger",
        &[
            ("voucher_id", I),
            ("line", I),
            ("ledger", T),
            ("amount", N),
            ("debit", N),
            ("credit", N),
            ("is_party", T),
        ],
    ),
    (
        "voucher_item",
        &[
            ("voucher_id", I),
            ("line", I),
            ("stock_item", T),
            ("ledger", T),
            ("direction", T),
            ("quantity", N),
            ("unit", T),
            ("billed_quantity", N),
            ("rate", N),
            ("rate_per", T),
            ("discount", N),
            ("amount", N),
        ],
    ),
    (
        "voucher_batch",
        &[
            ("voucher_id", I),
            ("line", I),
            ("stock_item", T),
            ("direction", T),
            ("godown", T),
            ("to_godown", T),
            ("batch", T),
            ("order_number", T),
            ("tracking_number", T),
            ("quantity", N),
            ("unit", T),
            ("amount", N),
        ],
    ),
    (
        "voucher_bill",
        &[
            ("voucher_id", I),
            ("line", I),
            ("ledger", T),
            ("bill", T),
            ("bill_type", T),
            ("credit_days", N),
            ("bill_date", D),
            ("due_date", D),
            ("amount", N),
        ],
    ),
    (
        "voucher_cost",
        &[
            ("voucher_id", I),
            ("line", I),
            ("ledger", T),
            ("category", T),
            ("cost_centre", T),
            ("amount", N),
        ],
    ),
    (
        "voucher_bank",
        &[
            ("voucher_id", I),
            ("line", I),
            ("ledger", T),
            ("transaction_type", T),
            ("instrument_number", T),
            ("instrument_date", D),
            ("bank_date", D),
            ("favouring", T),
            ("amount", N),
        ],
    ),
    (
        "voucher_optional",
        &[
            ("voucher_id", I),
            ("date", D),
            ("voucher_type", T),
            ("voucher_class", T),
            ("voucher_number", T),
            ("party", T),
            ("narration", T),
            ("amount", N),
        ],
    ),
];
const LEDGER: Columns = &[
    ("name", T),
    ("alias", T),
    ("parent", T),
    ("opening_balance", N),
    ("credit_period", T),
    ("isbillwiseon", T),
    ("party_gstin", T),
    ("state", T),
    ("alterid", I),
];
/// Voucher types Tally brings along; a company's own ones hang below them.
const CLASSES: [(&str, bool); 24] = [
    ("Attendance", false),
    ("Contra", true),
    ("Credit Note", true),
    ("Debit Note", true),
    ("Delivery Note", false),
    ("Job Work In Order", false),
    ("Job Work Out Order", false),
    ("Journal", true),
    ("Material In", false),
    ("Material Out", false),
    ("Memorandum", false),
    ("Payment", true),
    ("Payroll", true),
    ("Physical Stock", false),
    ("Purchase", true),
    ("Purchase Order", false),
    ("Receipt", true),
    ("Receipt Note", false),
    ("Rejections In", false),
    ("Rejections Out", false),
    ("Reversing Journal", false),
    ("Sales", true),
    ("Sales Order", false),
    ("Stock Journal", false),
];
fn class_named(s: &str) -> Option<&'static (&'static str, bool)> {
    CLASSES.iter().find(|c| c.0.eq_ignore_ascii_case(s))
}

/// Rows of one table while its columns are still coming. Hundreds of switches say `No` on every row, so of a
/// `No` only the number of the row is kept, with its column.
#[derive(Default)]
struct Grid {
    columns: Vec<(String, Option<Kind>, Vec<u32>)>,
    at: HashMap<String, usize>,
    rows: Vec<Vec<(u32, Value)>>,
    /// Columns that stay whatever stands in them.
    stay: HashSet<String>,
}
impl Grid {
    fn of(columns: Columns) -> Grid {
        Grid {
            columns: (columns.iter())
                .map(|c| (c.0.to_string(), Some(c.1), vec![]))
                .collect(),
            at: (columns.iter().enumerate())
                .map(|(i, c)| (c.0.to_string(), i))
                .collect(),
            ..Grid::default()
        }
    }
    fn row(&mut self, cells: Vec<(String, Value)>) {
        let mut r = Vec::new();
        for (k, v) in cells {
            let i = match self.at.get(&k) {
                Some(i) => *i,
                None => {
                    self.at.insert(k.clone(), self.columns.len());
                    self.columns.push((k, None, vec![]));
                    self.columns.len() - 1
                }
            };
            match &v {
                Value::Null => {}
                Value::Text(t) if t.eq_ignore_ascii_case("no") => {
                    self.columns[i].2.push(self.rows.len() as u32)
                }
                _ => r.push((i as u32, v)),
            }
        }
        self.rows.push(r);
    }
    /// Without the columns that say nothing more than `Yes`, `No` or 0 and the same on every row.
    fn done(self, name: &str) -> Raw {
        let mut seen: Vec<Option<&Value>> = vec![None; self.columns.len()];
        let mut telling = vec![false; self.columns.len()];
        for (i, v) in self.rows.iter().flatten() {
            let i = *i as usize;
            let dull = matches!(v, Value::Text(t) if t.eq_ignore_ascii_case("yes") || &**t == "0");
            telling[i] |= !dull || seen[i].is_some_and(|s| s != v) || !self.columns[i].2.is_empty();
            seen[i].get_or_insert(v);
        }
        let keep: Vec<usize> = (0..self.columns.len())
            .filter(|i| {
                let c = &self.columns[*i];
                c.1.is_some() || telling[*i] || self.stay.contains(&c.0)
            })
            .collect();
        let mut to = vec![usize::MAX; self.columns.len()];
        keep.iter().enumerate().for_each(|(n, i)| to[*i] = n);
        // the usual switches always say something
        let no = |i: &usize| match self.columns[*i].0.starts_with("is_") {
            true => Value::text("No"),
            false => Value::Null,
        };
        let blank: Vec<Value> = keep.iter().map(no).collect();
        let mut rows = vec![blank; self.rows.len()];
        for (row, r) in rows.iter_mut().zip(self.rows) {
            for (i, v) in r {
                if let Some(x) = row.get_mut(to[i as usize]) {
                    *x = v;
                }
            }
        }
        for (n, i) in keep.iter().enumerate() {
            for r in &self.columns[*i].2 {
                rows[*r as usize][n] = Value::text("No");
            }
        }
        Raw {
            name: name.to_string(),
            columns: keep.iter().map(|i| self.columns[*i].0.clone()).collect(),
            kinds: keep.iter().map(|i| self.columns[*i].1).collect(),
            rows,
        }
    }
}

fn word(tag: &str) -> String {
    match WORDS.iter().find(|w| w.0 == tag) {
        Some(w) => w.1.to_string(),
        None => tag
            .trim_end_matches(".LIST")
            .trim_start_matches("UDF:")
            .to_lowercase(),
    }
}
fn yes(s: &str) -> bool {
    s.eq_ignore_ascii_case("yes")
}
/// `20260701`, and `1-Apr-26` as people see it.
fn day(s: &str) -> Option<NaiveDate> {
    match s.len() {
        8 if s.bytes().all(|b| b.is_ascii_digit()) => NaiveDate::parse_from_str(s, "%Y%m%d").ok(),
        8..=11 => (NaiveDate::parse_from_str(s, "%d-%b-%y").ok())
            .or_else(|| NaiveDate::parse_from_str(s, "%d-%b-%Y").ok()),
        _ => None,
    }
}
fn text(s: &str) -> Value {
    let s: String = said(s).chars().filter(|c| *c != '\u{4}').collect();
    match s.is_empty() {
        true => Value::Null,
        false => Value::text(s),
    }
}
fn date(s: &str) -> Value {
    day(said(s)).map_or(Value::Null, Value::Date)
}
fn whole(s: &str) -> Value {
    (said(s).parse().ok()).map_or(Value::Null, Value::Int)
}
/// The number at the end of `-Rs. 1,250.00`, with the minus that may stand before the currency.
fn amount(s: &str) -> Value {
    // foreign money: `-$ 100.00 @ 83.10/$ = -8310.00`: the last one is in the company's own
    let s = s.rsplit('=').next().unwrap_or(s).trim();
    let end = s.rfind(|c: char| c.is_ascii_digit()).map_or(0, |i| i + 1);
    let from = s[..end]
        .rfind(|c: char| !(c.is_ascii_digit() || c == '.' || c == ','))
        .map_or(0, |i| i + s[i..].chars().next().map_or(1, char::len_utf8));
    let mut digits = &s[from..end];
    if s[..from].ends_with(char::is_alphabetic) {
        digits = digits.trim_start_matches('.');
    }
    let sign = if s[..from].contains('-') { -1.0 } else { 1.0 };
    (number(digits, false).and_then(|v| v.as_f64())).map_or(Value::Null, |n| {
        Value::Num(if n == 0.0 { 0.0 } else { sign * n })
    })
}
/// ` 10.500 Nos` is 10.5 and `Nos`; ` 50 Nos = 5 Box` is 50 `Nos`. A quantity in two units at once
/// (`2 Box 5 Nos`) is not guessed at: no number, and the unit says what stood there.
fn measured(s: &str) -> (Value, Value) {
    let s = said(s).split('=').next().unwrap_or("").trim();
    let cut = s
        .find(|c: char| !(c.is_ascii_digit() || ".,-".contains(c)))
        .unwrap_or(s.len());
    let unit = s[cut..].trim();
    let two = (unit.split_whitespace().nth(1))
        .is_some_and(|w| w.starts_with(|c: char| c.is_ascii_digit()));
    let n = number(s[..cut].trim(), false).and_then(|v| v.as_f64());
    match n {
        Some(n) if !two => (Value::Num(n), text(unit)),
        _ => (Value::Null, text(if two { s } else { unit })),
    }
}
/// `120.00/Nos` is 120 and `Nos`; `$ 1.50/Nos = Rs. 120.00/Nos` the same.
fn price(s: &str) -> (Value, Value) {
    let s = said(s).rsplit('=').next().unwrap_or("").trim();
    let (n, per) = s.split_once('/').unwrap_or((s, ""));
    (amount(n), text(per))
}
fn sides(v: &Value) -> (Value, Value) {
    match v {
        Value::Num(n) if *n < 0.0 => (Value::Num(-n), Value::Null),
        Value::Num(n) if *n > 0.0 => (Value::Null, Value::Num(*n)),
        _ => (Value::Null, Value::Null),
    }
}
/// `30 Days`, `2 Weeks`, `3 Months` or a date, counted from the day of the bill.
fn due(period: &str, from: Option<NaiveDate>) -> (Value, Value) {
    let p = said(period);
    if let Some(d) = day(p) {
        let n = from.map_or(Value::Null, |f| Value::Num((d - f).num_days() as f64));
        return (n, Value::Date(d));
    }
    let (n, of) = p.split_once(' ').unwrap_or((p, ""));
    let (Ok(n), of) = (n.trim().parse::<u32>(), of.trim().to_lowercase()) else {
        return (Value::Null, from.map_or(Value::Null, Value::Date));
    };
    let end = |d: Option<NaiveDate>| d.map_or(Value::Null, Value::Date);
    let days = |n: u32| {
        (
            Value::Num(n.into()),
            end(from.and_then(|f| f.checked_add_days(Days::new(n.into())))),
        )
    };
    let months = |n: u32| {
        let d = from.and_then(|f| f.checked_add_months(Months::new(n)));
        let n = d
            .zip(from)
            .map(|(d, f)| Value::Num((d - f).num_days() as f64));
        (n.unwrap_or_default(), end(d))
    };
    match of.trim_end_matches('s') {
        "" | "day" => days(n),
        "week" => days(n.saturating_mul(7)),
        "month" => months(n),
        "year" => months(n.saturating_mul(12)),
        _ => (Value::Null, Value::Null),
    }
}

/// The tables while objects come in: every object once, masters before vouchers.
pub(crate) struct Tally {
    grids: HashMap<&'static str, Grid>,
    /// Voucher types and groups by name in capitals: parent, and what Tally itself calls them.
    types: HashMap<String, (String, String)>,
    groups: HashMap<String, (String, String)>,
    ids: HashSet<i64>,
    next: i64,
}
impl Default for Tally {
    fn default() -> Tally {
        Tally {
            grids: TABLES.iter().map(|t| (t.0, Grid::of(t.1))).collect(),
            types: HashMap::new(),
            groups: HashMap::new(),
            ids: HashSet::new(),
            next: 1 << 40,
        }
    }
}
impl Tally {
    /// A column that was there before stays, even when nothing stands in it any more.
    pub fn expect(&mut self, table: &str, column: &str) {
        if let Some(g) = self.grids.get_mut(table) {
            if !g.at.contains_key(column) {
                g.at.insert(column.into(), g.columns.len());
                g.columns.push((column.into(), None, vec![]));
            }
            g.stay.insert(column.into());
        }
    }
    fn add(&mut self, table: &'static str, cells: Vec<(&str, Value)>) {
        let cells = cells.into_iter().map(|(k, v)| (k.to_string(), v));
        self.grids.entry(table).or_default().row(cells.collect());
    }
    /// The fields that stand directly in an element.
    fn fields(n: &Node) -> Vec<(String, Value)> {
        let mut out: Vec<(String, Value)> = Vec::new();
        for c in &n.inside {
            // numbers of Tally's own that say nothing and change with every release
            if ["VOUCHERKEY", "VOUCHERRETAINKEY", "REUSEHOLEID"].contains(&c.tag.as_str()) {
                continue;
            }
            // a company's own field: a list of one value with the same name
            let own = c.tag.starts_with("UDF:") && c.inside.iter().all(|x| x.inside.is_empty());
            let address = c.tag == "ADDRESS.LIST";
            let s = if c.inside.is_empty() {
                c.text.clone()
            } else if own || address {
                let texts: Vec<&str> = (c.inside.iter())
                    .map(|x| said(&x.text))
                    .filter(|t| !t.is_empty())
                    .collect();
                texts.join(", ")
            } else {
                continue;
            };
            let v = match c.tag.as_str() {
                "OPENINGBALANCE" if n.tag == "STOCKITEM" => measured(&s).0,
                "OPENINGBALANCE" | "OPENINGVALUE" => amount(&s),
                "OPENINGRATE" => price(&s).0,
                "ALTERID" | "MASTERID" => whole(&s),
                // true only at the moment of reading
                t if t.starts_with("CLOSING") || t.starts_with("TBALCLOSING") => continue,
                t if t.ends_with("DATE") => match date(&s) {
                    Value::Null => text(&s),
                    d => d,
                },
                _ => text(&s),
            };
            let k = word(&c.tag);
            match out.iter_mut().find(|x| x.0 == k) {
                Some(x) if x.1.is_blank() => x.1 = v,
                Some(_) => {}
                None => out.push((k, v)),
            }
        }
        out
    }
    pub fn object(&mut self, n: &Node) {
        if n.tag == "VOUCHER" {
            return self.voucher(n);
        }
        let Some((_, _, table)) = MASTERS.iter().find(|m| m.0 == n.tag) else {
            return;
        };
        let name = name_of(n);
        let mut row = vec![("name".to_string(), Value::text(&name))];
        let alias = n
            .lists(&["LANGUAGENAME.LIST"])
            .flat_map(|l| l.lists(&["NAME.LIST"]))
            .flat_map(|l| &l.inside)
            .map(|x| said(&x.text))
            .find(|a| !a.is_empty() && *a != name);
        row.push(("alias".into(), alias.map_or(Value::Null, Value::text)));
        let up = || (n.get("PARENT").to_uppercase(), n.reserved.clone());
        match n.tag.as_str() {
            "GROUP" => {
                row.push(("reserved_name".into(), text(&n.reserved)));
                self.groups.insert(name.to_uppercase(), up());
            }
            "VOUCHERTYPE" => {
                self.types.insert(name.to_uppercase(), up());
            }
            "LEDGER" => {
                for b in n.lists(&["BILLALLOCATIONS.LIST"]) {
                    let v = amount(b.get("OPENINGBALANCE"));
                    let on = day(b.get("BILLDATE"));
                    let (debit, credit) = sides(&v);
                    self.add(
                        "opening_bill",
                        vec![
                            ("ledger", Value::text(&name)),
                            ("bill", text(b.get("NAME"))),
                            ("bill_date", on.map_or(Value::Null, Value::Date)),
                            ("due_date", due(b.get("BILLCREDITPERIOD"), on).1),
                            ("amount", v),
                            ("debit", debit),
                            ("credit", credit),
                        ],
                    );
                }
            }
            "STOCKITEM" => {
                for b in n.lists(&["BATCHALLOCATIONS.LIST"]) {
                    let (quantity, unit) = measured(b.get("OPENINGBALANCE"));
                    self.add(
                        "opening_batch",
                        vec![
                            ("stock_item", Value::text(&name)),
                            ("godown", text(b.get("GODOWNNAME"))),
                            ("batch", text(b.get("BATCHNAME"))),
                            ("quantity", quantity),
                            ("unit", unit),
                            ("rate", price(b.get("OPENINGRATE")).0),
                            ("value", amount(b.get("OPENINGVALUE"))),
                        ],
                    );
                }
            }
            _ => {}
        }
        let last = self.tax(n, &name, table);
        if n.tag == "STOCKITEM" {
            row.push(("hsn_code".into(), last));
        }
        let rest = Self::fields(n).into_iter();
        row.extend(rest.filter(|(k, _)| k != "name" && k != "alias"));
        self.grids.entry(table).or_default().row(row);
    }
    /// HSN codes and GST rates change on a date; gives the last code. Before release 3 the code stood
    /// beside the rate.
    fn tax(&mut self, n: &Node, name: &str, table: &str) -> Value {
        let master = || Value::text(table);
        let from = |e: &Node| date(e.get("APPLICABLEFROM"));
        let mut last = (Value::Null, String::new());
        for e in n.lists(&["HSNDETAILS.LIST", "GSTDETAILS.LIST"]) {
            let code = text(e.get("HSNCODE"));
            if code.is_blank() {
                continue;
            }
            if e.get("APPLICABLEFROM") >= last.1.as_str() {
                last = (code.clone(), e.get("APPLICABLEFROM").to_string());
            }
            self.add(
                "hsn",
                vec![
                    ("master", master()),
                    ("name", Value::text(name)),
                    ("applicable_from", from(e)),
                    ("hsn_code", code),
                    ("description", text(e.get("HSN"))),
                ],
            );
        }
        for e in n.lists(&["GSTDETAILS.LIST"]) {
            for s in e.lists(&["STATEWISEDETAILS.LIST"]) {
                for r in s.lists(&["RATEDETAILS.LIST"]) {
                    self.add(
                        "gst_rate",
                        vec![
                            ("master", master()),
                            ("name", Value::text(name)),
                            ("applicable_from", from(e)),
                            ("taxability", text(e.get("TAXABILITY"))),
                            ("state", text(s.get("STATENAME"))),
                            ("duty_head", text(r.get("GSTRATEDUTYHEAD"))),
                            ("rate", amount(r.get("GSTRATE"))),
                        ],
                    );
                }
            }
        }
        last.0
    }
    /// The type Tally itself knows, above a company's own one.
    fn class(&self, name: &str) -> Option<&'static (&'static str, bool)> {
        let mut at = name.to_uppercase();
        for _ in 0..20 {
            let up = self.types.get(&at);
            if let Some(c) = up.and_then(|u| class_named(&u.1)) {
                return Some(c);
            }
            match up {
                // the name alone decides only when nothing else is known
                Some((parent, _)) if !parent.is_empty() && *parent != at => at = parent.clone(),
                _ => return class_named(&at),
            }
        }
        None
    }
    fn voucher(&mut self, n: &Node) {
        if yes(n.get("ISDELETED")) {
            return;
        }
        // Tally's own number for a voucher stays when it is altered, and ends its GUID
        let own = n.get("MASTERID").parse::<i64>().ok().or_else(|| {
            let end = guid_of(n).rsplit_once('-')?.1.to_string();
            (end.len() == 8).then(|| i64::from_str_radix(&end, 16).ok())?
        });
        let own = own.filter(|i| self.ids.insert(*i)).unwrap_or_else(|| {
            self.next += 1;
            self.next
        });
        let id = Value::Int(own);
        let on = day(n.get("DATE"));
        let class = self.class(n.get("VOUCHERTYPENAME"));
        let mut row = vec![("voucher_id".to_string(), id.clone())];
        row.push((
            "voucher_class".into(),
            class.map_or(Value::Null, |c| text(c.0)),
        ));
        let mut lines = Lines {
            id,
            on,
            line: 0,
            total: 0.0,
            rows: vec![],
        };
        // some exports write the same lines under both names
        let mut ledgers: Vec<&Node> = n.lists(&["ALLLEDGERENTRIES.LIST"]).collect();
        if ledgers.is_empty() {
            ledgers = n.lists(&["LEDGERENTRIES.LIST"]).collect();
        }
        for e in &ledgers {
            lines.ledger(e);
        }
        let sum: f64 = ledgers
            .iter()
            .filter_map(|e| amount(e.get("AMOUNT")).as_f64())
            .sum();
        let balanced = !ledgers.is_empty() && sum.abs() < 0.005;
        // the goods stand under one name, and some answers repeat them under others
        const PLACES: [&[&str]; 3] = [
            &["ALLINVENTORYENTRIES.LIST"],
            &["INVENTORYENTRIES.LIST"],
            &["INVENTORYENTRIESIN.LIST", "INVENTORYENTRIESOUT.LIST"],
        ];
        let mut items: Vec<(&Node, &str)> = vec![];
        for p in PLACES {
            if items.is_empty() {
                items = n.lists(p).map(|e| (e, "")).collect();
            }
        }
        if items.is_empty() {
            // the goods stand under the ledger they are booked to
            for l in &ledgers {
                let here = l.lists(&["INVENTORYALLOCATIONS.LIST"]);
                items.extend(here.map(|e| (e, l.get("LEDGERNAME"))));
            }
        }
        // or a file has that ledger under every item, where Tally itself has it once
        let mut booked: Vec<Node> = vec![];
        for (i, (e, ledger)) in items.into_iter().enumerate() {
            let mut own = e.lists(&["ACCOUNTINGALLOCATIONS.LIST"]).peekable();
            let first = own.peek().map_or(ledger, |a| a.get("LEDGERNAME"));
            lines.item(e, i as i64 + 1, first);
            for a in own.filter(|_| !balanced) {
                let same = |b: &&mut Node| b.get("LEDGERNAME") == a.get("LEDGERNAME");
                match booked.iter_mut().find(same) {
                    Some(b) => b.join(a),
                    None => booked.push(a.clone()),
                }
            }
        }
        for a in &booked {
            lines.ledger(a);
        }
        row.extend(Self::fields(n));
        row.push((
            "amount".into(),
            Value::Num((lines.total * 100.0).round() / 100.0),
        ));
        if yes(n.get("ISOPTIONAL")) {
            // an optional voucher counts nowhere until somebody makes it a regular one
            let known = TABLES.iter().find(|t| t.0 == "voucher_optional");
            row.retain(|c| known.is_some_and(|k| k.1.iter().any(|x| x.0 == c.0)));
            self.grids.entry("voucher_optional").or_default().row(row);
            return;
        }
        let says = class.map_or(Value::Null, |c| text(if c.1 { "Yes" } else { "No" }));
        row.push(("affects_accounts".into(), says));
        row.retain(|c| c.0 != "is_optional" && c.0 != "isdeleted");
        self.grids.entry("voucher").or_default().row(row);
        for (table, cells) in lines.rows {
            self.grids.entry(table).or_default().row(cells);
        }
    }
    pub fn done(mut self) -> Vec<Raw> {
        self.parties();
        let mut out: Vec<Raw> = (self.grids.into_iter()).map(|(n, g)| g.done(n)).collect();
        let place = |n: &str| TABLES.iter().position(|t| t.0 == n);
        out.sort_by_key(|r| place(&r.name));
        out
    }
    /// Ledgers under the debtors and creditors, however deep and whatever a company calls them.
    fn parties(&mut self) {
        let of = |name: &str| {
            let mut at = name.to_uppercase();
            for _ in 0..20 {
                let up = self.groups.get(&at);
                let own = up.map(|u| u.1.to_uppercase()).filter(|r| !r.is_empty());
                let own = own.unwrap_or_else(|| at.clone());
                if own == "SUNDRY DEBTORS" || own == "SUNDRY CREDITORS" {
                    return true;
                }
                match up {
                    Some(u) => at = u.0.clone(),
                    None => return false,
                }
            }
            false
        };
        let Some(l) = self.grids.get("ledger") else {
            return;
        };
        let parent = l.at.get("parent").map(|p| *p as u32);
        let is = |r: &Vec<(u32, Value)>| {
            r.iter()
                .any(|c| Some(c.0) == parent && matches!(&c.1, Value::Text(t) if of(t)))
        };
        let mut to = HashMap::new();
        let mut rows = vec![];
        for (i, r) in l.rows.iter().enumerate().filter(|r| is(r.1)) {
            to.insert(i as u32, rows.len() as u32);
            rows.push(r.clone());
        }
        let own = |c: &(String, Option<Kind>, Vec<u32>)| {
            let no = c.2.iter().filter_map(|r| to.get(r).copied());
            (c.0.clone(), c.1, no.collect())
        };
        let party = Grid {
            columns: l.columns.iter().map(own).collect(),
            at: l.at.clone(),
            rows,
            stay: l.stay.clone(),
        };
        self.grids.insert("party", party);
    }
}
/// The lines of one voucher.
struct Lines {
    id: Value,
    on: Option<NaiveDate>,
    line: i64,
    total: f64,
    rows: Vec<(&'static str, Vec<(String, Value)>)>,
}
impl Lines {
    fn add(&mut self, table: &'static str, line: &Value, cells: Vec<(&str, Value)>) {
        let first = [("voucher_id", self.id.clone()), ("line", line.clone())];
        let cells = first.into_iter().chain(cells);
        self.rows
            .push((table, cells.map(|(k, v)| (k.to_string(), v)).collect()));
    }
    fn item(&mut self, e: &Node, line: i64, ledger: &str) {
        let no = Value::Int(line);
        let item = text(e.get("STOCKITEMNAME"));
        let (quantity, unit) = measured(e.get("ACTUALQTY"));
        let (rate, per) = price(e.get("RATE"));
        let value = amount(e.get("AMOUNT"));
        let inward = match (e.tag.as_str(), e.get("ISDEEMEDPOSITIVE")) {
            ("INVENTORYENTRIESIN.LIST", _) => true,
            ("INVENTORYENTRIESOUT.LIST", _) => false,
            (_, "") => value.as_f64().is_some_and(|v| v < 0.0),
            (_, s) => yes(s),
        };
        let direction = Value::text(if inward { "in" } else { "out" });
        let mut cells = vec![
            ("stock_item", item.clone()),
            ("ledger", text(ledger)),
            ("direction", direction.clone()),
            ("quantity", quantity),
            ("unit", unit),
            ("billed_quantity", measured(e.get("BILLEDQTY")).0),
            ("rate", rate),
            ("rate_per", per),
            ("discount", amount(e.get("DISCOUNT"))),
            ("amount", value),
        ];
        const SAID: [&str; 5] = [
            "stockitemname",
            "actualqty",
            "billedqty",
            "isdeemedpositive",
            "islastdeemedpositive",
        ];
        let more = Tally::fields(e);
        for (k, v) in &more {
            if !SAID.contains(&k.as_str()) && !cells.iter().any(|c| c.0 == k) {
                cells.push((k, v.clone()));
            }
        }
        self.add("voucher_item", &no, cells);
        for b in e.lists(&["BATCHALLOCATIONS.LIST"]) {
            let (quantity, unit) = measured(b.get("ACTUALQTY"));
            self.add(
                "voucher_batch",
                &no,
                vec![
                    ("stock_item", item.clone()),
                    ("direction", direction.clone()),
                    ("godown", text(b.get("GODOWNNAME"))),
                    ("to_godown", text(b.get("DESTINATIONGODOWNNAME"))),
                    ("batch", text(b.get("BATCHNAME"))),
                    ("order_number", text(b.get("ORDERNO"))),
                    ("tracking_number", text(b.get("TRACKINGNUMBER"))),
                    ("quantity", quantity),
                    ("unit", unit),
                    ("amount", amount(b.get("AMOUNT"))),
                ],
            );
        }
    }
    fn ledger(&mut self, e: &Node) {
        self.line += 1;
        let no = Value::Int(self.line);
        let v = amount(e.get("AMOUNT"));
        let (debit, credit) = sides(&v);
        self.total += debit.as_f64().unwrap_or(0.0);
        let ledger = text(e.get("LEDGERNAME"));
        self.add(
            "voucher_ledger",
            &no,
            vec![
                ("ledger", ledger.clone()),
                ("amount", v),
                ("debit", debit),
                ("credit", credit),
                ("is_party", text(e.get("ISPARTYLEDGER"))),
            ],
        );
        for b in e.lists(&["BILLALLOCATIONS.LIST"]) {
            let on = day(b.get("BILLDATE")).or(self.on);
            let period = b.get("BILLCREDITPERIOD");
            let (days, end) = due(period, on);
            // only a new bill has a due date of its own
            let new = matches!(b.get("BILLTYPE"), "New Ref" | "Advance");
            self.add(
                "voucher_bill",
                &no,
                vec![
                    ("ledger", ledger.clone()),
                    ("bill", text(b.get("NAME"))),
                    ("bill_type", text(b.get("BILLTYPE"))),
                    ("credit_days", days),
                    ("bill_date", date(b.get("BILLDATE"))),
                    (
                        "due_date",
                        if new || !period.is_empty() {
                            end
                        } else {
                            Value::Null
                        },
                    ),
                    ("amount", amount(b.get("AMOUNT"))),
                ],
            );
        }
        for b in e.lists(&["BANKALLOCATIONS.LIST"]) {
            self.add(
                "voucher_bank",
                &no,
                vec![
                    ("ledger", ledger.clone()),
                    ("transaction_type", text(b.get("TRANSACTIONTYPE"))),
                    ("instrument_number", text(b.get("INSTRUMENTNUMBER"))),
                    ("instrument_date", date(b.get("INSTRUMENTDATE"))),
                    ("bank_date", date(b.get("BANKERSDATE"))),
                    ("favouring", text(b.get("PAYMENTFAVOURING"))),
                    ("amount", amount(b.get("AMOUNT"))),
                ],
            );
        }
        // every category divides the whole amount anew, so sums are right only within one category
        let of = |c: &Node, k: Value| (k, text(c.get("NAME")), amount(c.get("AMOUNT")));
        const CENTRE: [&str; 1] = ["COSTCENTREALLOCATIONS.LIST"];
        let mut costs: Vec<_> = (e.lists(&CENTRE)).map(|c| of(c, Value::Null)).collect();
        let deeper = e.lists(&["INVENTORYALLOCATIONS.LIST"]);
        let mut places: Vec<&Node> = std::iter::once(e).chain(deeper).collect();
        if e.lists(&["CATEGORYALLOCATIONS.LIST"]).next().is_some() {
            places.truncate(1);
        }
        for p in places {
            for k in p.lists(&["CATEGORYALLOCATIONS.LIST"]) {
                costs.extend(k.lists(&CENTRE).map(|c| of(c, text(k.get("CATEGORY")))));
            }
        }
        for (category, centre, v) in costs {
            self.add(
                "voucher_cost",
                &no,
                vec![
                    ("ledger", ledger.clone()),
                    ("category", category),
                    ("cost_centre", centre),
                    ("amount", v),
                ],
            );
        }
    }
}
fn is_object(tag: &str) -> bool {
    tag == "VOUCHER" || MASTERS.iter().any(|m| m.0 == tag)
}
fn name_of(n: &Node) -> String {
    match n.name.is_empty() {
        true => n.get("NAME").to_string(),
        false => n.name.clone(),
    }
}
fn guid_of(n: &Node) -> &str {
    match n.get("GUID") {
        "" => &n.remote,
        g => g,
    }
}

pub(crate) fn looks_like(head: &str) -> bool {
    let h = head.to_uppercase();
    h.contains("<ENVELOPE") || h.contains("TALLY")
}
/// One XML file.
pub(crate) fn open(path: &Path, text: &str) -> Result<Reader<Sqlite>> {
    let mut k = Kept::nowhere()?;
    k.file(text)?;
    if k.is_empty()? {
        return Err(Error::Open(
            "no Tally masters or vouchers in this file".into(),
        ));
    }
    let label = format!(
        "Tally export {}",
        path.file_name().unwrap_or_default().to_string_lossy()
    );
    sqlite::finish(crate::folder::lay_out(k.tables()?)?, label)
}
/// `tally://localhost:9000/Company name?from=2026-04-01`: the running program, read into memory. Without a
/// company the one that is open; without a date the books from their beginning.
pub(crate) fn open_port(a: &Address) -> Result<Reader<Sqlite>> {
    let mut k = Kept::nowhere()?;
    let c = k.renew(a, false, &mut |_| true)?;
    sqlite::finish(
        crate::folder::lay_out(k.tables()?)?,
        format!("Tally on {}, {}", a.place(), c.company),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn figures() {
        let n = |s: &str| amount(s).as_f64();
        assert_eq!(n("-1,250.50"), Some(-1250.5));
        assert_eq!(n("-$ 10.00 @ 80.00/$ = -800.00"), Some(-800.0));
        assert_eq!(
            n("-$10.00 @ \u{20b9} 80/$ = -\u{20b9} 800.00"),
            Some(-800.0)
        );
        assert_eq!(n("$5 @ Rs.80/$ = Rs.400"), Some(400.0));
        assert_eq!(n(""), None);
        let q = |s: &str| {
            let (a, b) = measured(s);
            (a.as_f64(), b)
        };
        assert_eq!(q(" 10.500 Nos"), (Some(10.5), Value::text("Nos")));
        assert_eq!(q(" 50 Nos =  5 Box"), (Some(50.0), Value::text("Nos")));
        assert_eq!(q(" 3 Nos of 10 Box").0, Some(3.0));
        assert_eq!(q(" 2 Box 5 Nos").0, None);
        assert_eq!(
            price("$ 1.50/Nos = \u{20b9} 120.00/Nos").0.as_f64(),
            Some(120.0)
        );
        let d = |s: &str| day(s).unwrap();
        let from = Some(d("20260131"));
        assert_eq!(
            due("1 Months", from),
            (Value::Num(28.0), Value::Date(d("20260228")))
        );
        assert_eq!(due("2 Weeks", from).0, Value::Num(14.0));
        assert_eq!(due("9-Mar-26", from).1, Value::Date(d("20260309")));
        assert_eq!(due("", from).1, Value::Date(d("20260131")));
        assert_eq!(due("soon", from).0, Value::Null);
    }
}
