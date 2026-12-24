//! Tally: an XML export (masters, day book) or the running program's own XML port, laid out as plain
//! tables: `group`, `ledger`, `party`, `stock_group`, `stock_item`, `unit`, `godown`, `cost_centre`,
//! `voucher_type`, `voucher`, `voucher_ledger`, `voucher_item`, `voucher_batch`, `voucher_bill`,
//! `voucher_cost`. Amounts keep Tally's sign (minus is debit) and also stand in `debit` and `credit`.
//! Fields a company added itself come along under their own names.
use crate::addr::Address;
use crate::convert::number;
use crate::folder::{lay_out, Raw};
use crate::reader::Reader;
use crate::sqlite::{self, Sqlite};
use crate::{Error, Result};
use chrono::{Datelike, Months, NaiveDate};
use model::Value;
use quick_xml::events::Event;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::Path;
use std::time::{Duration, Instant};

/// One element with what is in it.
#[derive(Default, Debug)]
struct Node {
    tag: String,
    /// The NAME attribute.
    name: String,
    text: String,
    inside: Vec<Node>,
}
impl Node {
    fn get(&self, tag: &str) -> &str {
        self.inside
            .iter()
            .find(|n| n.tag == tag)
            .map_or("", |n| n.text.trim())
    }
    fn lists<'a>(&'a self, tags: &'a [&str]) -> impl Iterator<Item = &'a Node> {
        self.inside
            .iter()
            .filter(move |n| tags.contains(&n.tag.as_str()) && !n.inside.is_empty())
    }
}

const MASTERS: [(&str, &str); 9] = [
    ("GROUP", "group"),
    ("LEDGER", "ledger"),
    ("STOCKGROUP", "stock_group"),
    ("STOCKCATEGORY", "stock_category"),
    ("STOCKITEM", "stock_item"),
    ("UNIT", "unit"),
    ("GODOWN", "godown"),
    ("COSTCENTRE", "cost_centre"),
    ("VOUCHERTYPE", "voucher_type"),
];
/// What Tally calls a field, and the word used here. Everything else keeps Tally's word in small letters.
const WORDS: [(&str, &str); 22] = [
    ("VOUCHERTYPENAME", "voucher_type"),
    ("VOUCHERNUMBER", "voucher_number"),
    ("PARTYLEDGERNAME", "party"),
    ("PARTYNAME", "party_name"),
    ("REFERENCEDATE", "reference_date"),
    ("EFFECTIVEDATE", "effective_date"),
    ("ISCANCELLED", "is_cancelled"),
    ("ISOPTIONAL", "is_optional"),
    ("ISINVOICE", "is_invoice"),
    ("ENTEREDBY", "entered_by"),
    ("PLACEOFSUPPLY", "place_of_supply"),
    ("OPENINGBALANCE", "opening_balance"),
    ("CLOSINGBALANCE", "closing_balance"),
    ("OPENINGVALUE", "opening_value"),
    ("OPENINGRATE", "opening_rate"),
    ("BASEUNITS", "base_unit"),
    ("ADDITIONALUNITS", "second_unit"),
    ("PARTYGSTIN", "party_gstin"),
    ("LEDSTATENAME", "state"),
    ("STATENAME", "state_name"),
    ("LEDGERPHONE", "phone"),
    ("LEDGERMOBILE", "mobile"),
];

/// Rows of one table while its columns are still coming.
#[derive(Default)]
struct Grid {
    columns: Vec<String>,
    at: HashMap<String, usize>,
    rows: Vec<Vec<Value>>,
}
impl Grid {
    fn row(&mut self, cells: Vec<(String, Value)>) {
        let mut r = vec![Value::Null; self.columns.len()];
        for (k, v) in cells {
            let n = self.columns.len();
            let i = *self.at.entry(k.clone()).or_insert(n);
            if i == n {
                self.columns.push(k);
                r.push(Value::Null);
            }
            r[i] = v;
        }
        self.rows.push(r);
    }
}
#[derive(Default)]
pub(crate) struct Tally {
    grids: HashMap<&'static str, Grid>,
    masters: HashSet<(String, String)>,
    vouchers: HashSet<String>,
    next: i64,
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
/// `20260701`
fn day(s: &str) -> Option<NaiveDate> {
    (s.len() == 8).then(|| NaiveDate::parse_from_str(s, "%Y%m%d").ok())?
}
fn cell(tag: &str, s: &str) -> Value {
    let s = s.trim();
    if s.is_empty() {
        return Value::Null;
    }
    if tag.ends_with("DATE") {
        if let Some(d) = day(s) {
            return Value::Date(d);
        }
    }
    Value::text(s)
}
fn amount(s: &str) -> Value {
    // foreign money: `$ 100.00 @ 83.10/$ = 8310.00`: the last one is in the company's own
    let s = s.rsplit('=').next().unwrap_or(s).trim();
    let bare: String = s
        .chars()
        .filter(|c| c.is_ascii_digit() || ".,-".contains(*c))
        .collect();
    number(&bare, false)
        .and_then(|v| v.as_f64())
        .map_or(Value::Null, Value::Num)
}
/// ` 10.500 Nos` -> 10.5 and `Nos`; `5 Box = 50 Nos` -> 5 `Box`; `120.00/Nos` -> 120 and `Nos`.
fn measured(s: &str) -> (Value, Value) {
    let s = s.split('=').next().unwrap_or("").trim();
    let cut = s
        .find(|c: char| !(c.is_ascii_digit() || ".,-".contains(c)))
        .unwrap_or(s.len());
    let unit = s[cut..].trim().trim_start_matches('/').trim();
    let unit = if unit.is_empty() {
        Value::Null
    } else {
        Value::text(unit)
    };
    (
        number(s[..cut].trim(), false)
            .and_then(|v| v.as_f64())
            .map_or(Value::Null, Value::Num),
        unit,
    )
}
fn sides(v: &Value) -> (Value, Value) {
    match v {
        Value::Num(n) if *n < 0.0 => (Value::Num(-n), Value::Null),
        Value::Num(n) if *n > 0.0 => (Value::Null, Value::Num(*n)),
        _ => (Value::Null, Value::Null),
    }
}

impl Tally {
    /// Take in one file or answer.
    pub fn take(&mut self, xml: &str) -> Result<()> {
        let clean = clean(xml);
        let mut r = quick_xml::Reader::from_str(&clean);
        r.config_mut().check_end_names = false;
        r.config_mut().allow_unmatched_ends = true;
        let bad = |e: quick_xml::Error| Error::Open(format!("this is not a Tally export: {e}"));
        // open elements inside an object; empty while outside of one
        let mut open: Vec<Node> = Vec::new();
        loop {
            match r.read_event().map_err(bad)? {
                Event::Start(e) | Event::Empty(e)
                    if open.is_empty() && !object(e.name().as_ref()) => {}
                Event::Start(e) => open.push(node(&e)),
                Event::Empty(e) => {
                    let n = node(&e);
                    if let Some(up) = open.last_mut() {
                        up.inside.push(n);
                    }
                }
                Event::Text(t) => {
                    if let Some(n) = open.last_mut() {
                        n.text.push_str(&t);
                    }
                }
                Event::CData(t) => {
                    if let Some(n) = open.last_mut() {
                        n.text.push_str(&t);
                    }
                }
                Event::GeneralRef(t) => {
                    if let Some(n) = open.last_mut() {
                        n.text.push_str(&entity(&t));
                    }
                }
                Event::End(_) => {
                    if let Some(n) = open.pop() {
                        match open.last_mut() {
                            Some(up) => up.inside.push(n),
                            None => self.object(n),
                        }
                    }
                }
                Event::Eof => break,
                _ => {}
            }
        }
        Ok(())
    }
    fn add(&mut self, table: &'static str, cells: Vec<(&str, Value)>) {
        self.grids
            .entry(table)
            .or_default()
            .row(cells.into_iter().map(|(k, v)| (k.to_string(), v)).collect());
    }
    /// The fields that stand directly in an element.
    fn fields(n: &Node) -> Vec<(String, Value)> {
        let mut out: Vec<(String, Value)> = Vec::new();
        for c in &n.inside {
            // a company's own field: a list of one value with the same name
            let own = c.tag.starts_with("UDF:") && c.inside.iter().all(|x| x.inside.is_empty());
            let address = c.tag == "ADDRESS.LIST";
            let v = if c.inside.is_empty() {
                cell(&c.tag, &c.text)
            } else if own || address {
                let texts: Vec<&str> = c
                    .inside
                    .iter()
                    .map(|x| x.text.trim())
                    .filter(|t| !t.is_empty())
                    .collect();
                cell(&c.tag, &texts.join(", "))
            } else {
                continue;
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
    fn object(&mut self, n: Node) {
        if n.tag == "VOUCHER" {
            return self.voucher(n);
        }
        let Some((_, table)) = MASTERS.iter().find(|m| m.0 == n.tag) else {
            return;
        };
        let name = if n.name.is_empty() {
            n.get("NAME")
        } else {
            n.name.trim()
        }
        .to_string();
        // exports of several files repeat the masters
        if name.is_empty() || !self.masters.insert((n.tag.clone(), name.to_uppercase())) {
            return;
        }
        let mut row = vec![("name".to_string(), Value::text(&name))];
        let names = n
            .lists(&["LANGUAGENAME.LIST"])
            .flat_map(|l| l.lists(&["NAME.LIST"]));
        let alias = names
            .flat_map(|l| &l.inside)
            .map(|x| x.text.trim())
            .find(|a| !a.is_empty() && *a != name);
        row.push(("alias".into(), alias.map_or(Value::Null, Value::text)));
        for (k, v) in Self::fields(&n) {
            let text = if let Value::Text(t) = &v {
                t.to_string()
            } else {
                String::new()
            };
            match k.as_str() {
                "name" | "alias" => {}
                "opening_balance" | "closing_balance" if n.tag == "STOCKITEM" => {
                    row.push((k, measured(&text).0))
                }
                "opening_balance" | "closing_balance" | "opening_value" => {
                    row.push((k, amount(&text)))
                }
                "opening_rate" => row.push((k, measured(&text).0)),
                _ => row.push((k, v)),
            }
        }
        self.grids.entry(table).or_default().row(row);
    }
    fn voucher(&mut self, n: Node) {
        let guid = n.get("GUID").to_string();
        if !guid.is_empty() && !self.vouchers.insert(guid) {
            return;
        }
        self.next += 1;
        let id = Value::Int(self.next);
        let mut row = vec![("voucher_id".to_string(), id.clone())];
        row.extend(Self::fields(&n));
        const ITEMS: [&str; 4] = [
            "ALLINVENTORYENTRIES.LIST",
            "INVENTORYENTRIES.LIST",
            "INVENTORYENTRIESIN.LIST",
            "INVENTORYENTRIESOUT.LIST",
        ];
        let mut line = 0;
        let mut total = 0.0;
        // some exports write the same lines under both names
        let mut ledgers: Vec<&Node> = n.lists(&["ALLLEDGERENTRIES.LIST"]).collect();
        if ledgers.is_empty() {
            ledgers = n.lists(&["LEDGERENTRIES.LIST"]).collect();
        }
        for e in &ledgers {
            self.ledger_line(&id, &mut line, e, Value::Null, &mut total);
        }
        let sum: f64 = ledgers
            .iter()
            .filter_map(|e| amount(e.get("AMOUNT")).as_f64())
            .sum();
        let balanced = !ledgers.is_empty() && sum.abs() < 0.005;
        let mut items: Vec<&Node> = n.lists(&ITEMS).collect();
        if items.is_empty() {
            // entered by ledger: the goods stand under the ledger's line
            items = ledgers
                .iter()
                .flat_map(|e| e.lists(&["INVENTORYALLOCATIONS.LIST"]))
                .collect();
        }
        for (i, e) in items.into_iter().enumerate() {
            let no = Value::Int(i as i64 + 1);
            let (qty, unit) = measured(e.get("ACTUALQTY"));
            let (billed, _) = measured(e.get("BILLEDQTY"));
            let (rate, per) = measured(e.get("RATE"));
            let inward = match e.tag.as_str() {
                "INVENTORYENTRIESIN.LIST" => true,
                "INVENTORYENTRIESOUT.LIST" => false,
                _ => yes(e.get("ISDEEMEDPOSITIVE")),
            };
            let mut cells = vec![
                ("voucher_id".to_string(), id.clone()),
                ("line".into(), no.clone()),
                ("stock_item".into(), cell("", e.get("STOCKITEMNAME"))),
                (
                    "direction".into(),
                    Value::text(if inward { "in" } else { "out" }),
                ),
                ("quantity".into(), qty),
                ("unit".into(), unit),
                ("billed_quantity".into(), billed),
                ("rate".into(), rate),
                ("rate_per".into(), per),
                ("discount".into(), amount(e.get("DISCOUNT"))),
                ("amount".into(), amount(e.get("AMOUNT"))),
            ];
            const SAID: [&str; 7] = [
                "stockitemname",
                "actualqty",
                "billedqty",
                "rate",
                "discount",
                "amount",
                "isdeemedpositive",
            ];
            for (k, v) in Self::fields(e) {
                if !SAID.contains(&k.as_str()) && !cells.iter().any(|c| c.0 == k) {
                    cells.push((k, v));
                }
            }
            self.grids.entry("voucher_item").or_default().row(cells);
            for b in e.lists(&["BATCHALLOCATIONS.LIST"]) {
                let (qty, unit) = measured(b.get("ACTUALQTY"));
                self.add(
                    "voucher_batch",
                    vec![
                        ("voucher_id", id.clone()),
                        ("line", no.clone()),
                        ("stock_item", cell("", e.get("STOCKITEMNAME"))),
                        ("godown", cell("", b.get("GODOWNNAME"))),
                        ("to_godown", cell("", b.get("DESTINATIONGODOWNNAME"))),
                        ("batch", cell("", b.get("BATCHNAME"))),
                        ("order_number", cell("", b.get("ORDERNO"))),
                        ("quantity", qty),
                        ("unit", unit),
                        ("amount", amount(b.get("AMOUNT"))),
                    ],
                );
            }
            // an invoice books its sales ledger under each item, unless the ledger lines are complete already
            for a in e
                .lists(&["ACCOUNTINGALLOCATIONS.LIST"])
                .filter(|_| !balanced)
            {
                self.ledger_line(&id, &mut line, a, no.clone(), &mut total);
            }
        }
        row.push(("amount".into(), Value::Num((total * 100.0).round() / 100.0)));
        self.grids.entry("voucher").or_default().row(row);
    }
    fn ledger_line(&mut self, id: &Value, line: &mut i64, e: &Node, item: Value, total: &mut f64) {
        *line += 1;
        let no = Value::Int(*line);
        let v = amount(e.get("AMOUNT"));
        let (debit, credit) = sides(&v);
        *total += debit.as_f64().unwrap_or(0.0);
        let ledger = cell("", e.get("LEDGERNAME"));
        self.add(
            "voucher_ledger",
            vec![
                ("voucher_id", id.clone()),
                ("line", no.clone()),
                ("ledger", ledger.clone()),
                ("amount", v),
                ("debit", debit),
                ("credit", credit),
                ("item_line", item),
                ("is_party", cell("", e.get("ISPARTYLEDGER"))),
            ],
        );
        for b in e.lists(&["BILLALLOCATIONS.LIST"]) {
            let (days, _) = measured(b.get("BILLCREDITPERIOD"));
            self.add(
                "voucher_bill",
                vec![
                    ("voucher_id", id.clone()),
                    ("line", no.clone()),
                    ("ledger", ledger.clone()),
                    ("bill", cell("", b.get("NAME"))),
                    ("bill_type", cell("", b.get("BILLTYPE"))),
                    ("credit_days", days),
                    ("amount", amount(b.get("AMOUNT"))),
                ],
            );
        }
        let within = e
            .lists(&["CATEGORYALLOCATIONS.LIST"])
            .flat_map(|c| c.lists(&["COSTCENTREALLOCATIONS.LIST"]));
        let costs: Vec<(Value, Value)> = within
            .chain(e.lists(&["COSTCENTREALLOCATIONS.LIST"]))
            .map(|c| (cell("", c.get("NAME")), amount(c.get("AMOUNT"))))
            .collect();
        for (centre, v) in costs {
            self.add(
                "voucher_cost",
                vec![
                    ("voucher_id", id.clone()),
                    ("line", no.clone()),
                    ("ledger", ledger.clone()),
                    ("cost_centre", centre),
                    ("amount", v),
                ],
            );
        }
    }
    fn is_empty(&self) -> bool {
        self.grids.is_empty()
    }
    /// The tables, without the hundred switches that say `No` everywhere.
    pub fn done(mut self) -> Vec<Raw> {
        self.parties();
        let mut out = Vec::new();
        for (name, mut g) in self.grids {
            for r in &mut g.rows {
                r.resize(g.columns.len(), Value::Null);
            }
            let keep: Vec<usize> = (0..g.columns.len())
                .filter(|c| {
                    let mut seen: Vec<&Value> = Vec::new();
                    for r in &g.rows {
                        let v = &r[*c];
                        if !v.is_blank() && !seen.contains(&v) {
                            seen.push(v);
                            if seen.len() > 1 {
                                break;
                            }
                        }
                    }
                    let switch = |v: &Value| matches!(v, Value::Text(t) if t.eq_ignore_ascii_case("no") || t.eq_ignore_ascii_case("yes"));
                    match seen.as_slice() {
                        [] => false,
                        [one] => !switch(one),
                        _ => true,
                    }
                })
                .collect();
            out.push(Raw {
                name: name.to_string(),
                columns: keep.iter().map(|c| g.columns[*c].clone()).collect(),
                rows: g
                    .rows
                    .into_iter()
                    .map(|r| keep.iter().map(|c| r[*c].clone()).collect())
                    .collect(),
            });
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }
    /// Ledgers under the debtors and creditors, however deep.
    fn parties(&mut self) {
        let Some(l) = self.grids.get("ledger") else {
            return;
        };
        let mut up: HashMap<String, String> = HashMap::new();
        let text = |v: Option<&Value>| match v {
            Some(Value::Text(t)) => t.trim().to_uppercase(),
            _ => String::new(),
        };
        if let Some(g) = self.grids.get("group") {
            if let (Some(n), Some(p)) = (g.at.get("name"), g.at.get("parent")) {
                for r in &g.rows {
                    up.insert(text(r.get(*n)), text(r.get(*p)));
                }
            }
        }
        let Some(p) = l.at.get("parent") else { return };
        let mut out = Grid {
            columns: l.columns.clone(),
            at: l.at.clone(),
            rows: vec![],
        };
        for r in &l.rows {
            let mut g = text(r.get(*p));
            for _ in 0..20 {
                if g == "SUNDRY DEBTORS" || g == "SUNDRY CREDITORS" {
                    let mut r = r.clone();
                    r.resize(l.columns.len(), Value::Null);
                    out.rows.push(r);
                    break;
                }
                match up.get(&g) {
                    Some(x) => g = x.clone(),
                    None => break,
                }
            }
        }
        if !out.rows.is_empty() {
            self.grids.insert("party", out);
        }
    }
}
fn object(tag: &str) -> bool {
    tag == "VOUCHER" || MASTERS.iter().any(|m| m.0 == tag)
}
fn node(e: &quick_xml::events::BytesStart) -> Node {
    let name = e
        .attributes()
        .with_checks(false)
        .flatten()
        .find(|a| a.key.as_ref() == "NAME")
        .map(|a| spelled(&a.value));
    Node {
        tag: e.name().as_ref().to_uppercase(),
        name: name.unwrap_or_default(),
        ..Node::default()
    }
}
fn entity(e: &str) -> String {
    let code = match e.strip_prefix('#') {
        Some(n) => match n.strip_prefix(['x', 'X']) {
            Some(h) => u32::from_str_radix(h, 16).ok(),
            None => n.parse().ok(),
        },
        None => {
            return match e {
                "amp" => "&",
                "lt" => "<",
                "gt" => ">",
                "quot" => "\"",
                "apos" => "'",
                _ => "",
            }
            .into()
        }
    };
    // Tally marks its own words with character 4
    code.and_then(char::from_u32)
        .filter(|c| !c.is_control())
        .map_or(String::new(), |c| c.to_string())
}
fn spelled(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        match rest[i..].find(';').filter(|n| *n < 12) {
            Some(n) => {
                out.push_str(&entity(&rest[i + 1..i + n]));
                rest = &rest[i + n + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[i + 1..];
            }
        }
    }
    out + rest
}
/// Tally writes characters XML does not allow, and sometimes a bare `&`.
fn clean(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for (i, c) in s.char_indices() {
        if c == '&' {
            let name: String = s[i + 1..]
                .chars()
                .take(10)
                .take_while(|c| *c != ';')
                .collect();
            let known = ["amp", "lt", "gt", "quot", "apos"].contains(&name.as_str())
                || name.len() < 10
                    && name.starts_with('#')
                    && name[1..].chars().all(|c| c.is_ascii_alphanumeric());
            out.push_str(if known { "&" } else { "&amp;" });
        } else if !c.is_control() || matches!(c, '\n' | '\r' | '\t') {
            out.push(c);
        }
    }
    out
}

pub(crate) fn looks_like(head: &str) -> bool {
    let h = head.to_uppercase();
    h.contains("<ENVELOPE") || h.contains("TALLY")
}
/// One XML file.
pub(crate) fn open(path: &Path, text: &str) -> Result<Reader<Sqlite>> {
    let mut t = Tally::default();
    t.take(text)?;
    if t.is_empty() {
        return Err(Error::Open(
            "no Tally masters or vouchers in this file".into(),
        ));
    }
    let label = format!(
        "Tally export {}",
        path.file_name().unwrap_or_default().to_string_lossy()
    );
    sqlite::finish(lay_out(t.done())?, label)
}

// ---- the running program ----

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
/// The only two things ever asked: `Export Data` of a named report. Tally also takes `Import Data` on
/// the same port; nothing here can write that word.
fn request(report: &'static str, company: &str, extra: &str) -> String {
    let company = if company.is_empty() {
        String::new()
    } else {
        format!("<SVCURRENTCOMPANY>{}</SVCURRENTCOMPANY>", escape(company))
    };
    format!(
        "<ENVELOPE><HEADER><TALLYREQUEST>Export Data</TALLYREQUEST></HEADER><BODY><EXPORTDATA><REQUESTDESC>\
         <REPORTNAME>{report}</REPORTNAME><STATICVARIABLES><SVEXPORTFORMAT>XML (Data Interchange)</SVEXPORTFORMAT>\
         {company}{extra}</STATICVARIABLES></REQUESTDESC></EXPORTDATA></BODY></ENVELOPE>"
    )
}
/// `tally://localhost:9000/Company name?from=2026-04-01&to=2026-12-31`. Without dates: this and the last
/// financial year (April to March) as far as today.
pub(crate) fn open_port(a: &Address) -> Result<Reader<Sqlite>> {
    let port = a.port.unwrap_or(9000);
    let today = chrono::DateTime::from_timestamp(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64),
        0,
    )
    .unwrap_or_default()
    .date_naive();
    let date = |k: &str| -> Result<Option<NaiveDate>> {
        match a.option(k) {
            None => Ok(None),
            Some(s) => s
                .parse()
                .map(Some)
                .map_err(|_| Error::Open(format!("{k} must be yyyy-mm-dd"))),
        }
    };
    let to = date("to")?.unwrap_or(today);
    let year = to.year() - if to.month() < 4 { 2 } else { 1 };
    let from = date("from")?.unwrap_or(NaiveDate::from_ymd_opt(year, 4, 1).unwrap_or(to));
    let mut t = Tally::default();
    let all = "<ACCOUNTTYPE>All Masters</ACCOUNTTYPE>";
    t.take(&post(
        &a.host,
        port,
        &request("List of Accounts", &a.database, all),
    )?)?;
    if t.is_empty() {
        return Err(Error::Open(
            "Tally answered, but without any ledgers: is the company open in Tally?".into(),
        ));
    }
    // a month at a time, so that Tally never stands still for long
    let mut start = from;
    while start <= to {
        let next = start.with_day(1).unwrap_or(start) + Months::new(1);
        let end = next.pred_opt().unwrap_or(to).min(to);
        let span = format!(
            "<SVFROMDATE TYPE=\"Date\">{}</SVFROMDATE><SVTODATE TYPE=\"Date\">{}</SVTODATE><EXPLODEFLAG>Yes</EXPLODEFLAG>",
            start.format("%Y%m%d"),
            end.format("%Y%m%d")
        );
        t.take(&post(
            &a.host,
            port,
            &request("Voucher Register", &a.database, &span),
        )?)?;
        start = next;
    }
    let company = if a.database.is_empty() {
        "the open company"
    } else {
        &a.database
    };
    sqlite::finish(
        lay_out(t.done())?,
        format!("Tally on {}, {company}, {from} to {to}", a.host),
    )
}
const MOST: u64 = 1 << 30;
fn post(host: &str, port: u16, body: &str) -> Result<String> {
    let away = |e: std::io::Error| {
        match e.kind() {
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => Error::Timeout("Tally does not answer".into()),
        _ => Error::Open(format!(
            "Tally does not answer on {host}:{port} ({e}). In Tally: F1 > Settings > Connectivity, act as Both, port {port}"
        )),
    }
    };
    let to = (host, port)
        .to_socket_addrs()
        .map_err(away)?
        .collect::<Vec<_>>();
    // `localhost` is often two addresses, and Tally listens on one
    let mut con = Err(std::io::Error::from(std::io::ErrorKind::NotFound));
    for x in &to {
        con = TcpStream::connect_timeout(x, Duration::from_secs(5));
        if con.is_ok() {
            break;
        }
    }
    let mut con = con.map_err(away)?;
    con.set_read_timeout(Some(Duration::from_secs(120)))
        .map_err(away)?;
    write!(
        con,
        "POST / HTTP/1.1\r\nHost: {host}:{port}\r\nContent-Type: text/xml; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .map_err(away)?;
    // Tally may keep the line open after its answer, so its length is watched
    let end = Instant::now() + Duration::from_secs(600);
    let mut all = Vec::new();
    let mut buf = vec![0u8; 1 << 16];
    let mut want: Option<usize> = None;
    let mut head = None;
    loop {
        if want.is_some_and(|w| all.len() >= w) {
            break;
        }
        let n = con.read(&mut buf).map_err(away)?;
        if n == 0 {
            break;
        }
        all.extend_from_slice(&buf[..n]);
        if all.len() as u64 > MOST || Instant::now() > end {
            return Err(Error::Timeout(
                "the answer is too long: ask for fewer months".into(),
            ));
        }
        if head.is_none() {
            if let Some(i) = all.windows(4).position(|w| w == b"\r\n\r\n") {
                let text = String::from_utf8_lossy(&all[..i]).to_lowercase();
                let field = |k: &str| {
                    text.lines()
                        .find_map(|l| Some(l.strip_prefix(k)?.trim().to_string()))
                };
                want = field("content-length:")
                    .and_then(|v| v.parse::<usize>().ok())
                    .map(|n| n + i + 4);
                let chunked = field("transfer-encoding:").is_some_and(|v| v.contains("chunked"));
                if !text.lines().next().unwrap_or("").contains(" 200") {
                    return Err(Error::Database("Tally refused the question".into()));
                }
                head = Some((i + 4, chunked));
            }
        }
        if head.is_some_and(|h| h.1) && all.ends_with(b"0\r\n\r\n") {
            break;
        }
    }
    let Some((at, chunked)) = head else {
        return Err(Error::Open(format!(
            "what answers on {host}:{port} is not Tally"
        )));
    };
    let body = if chunked {
        unchunk(&all[at..])
    } else {
        all.split_off(at)
    };
    let text = crate::folder::decode(&body);
    if let Some(i) = text.find("<LINEERROR>") {
        let e = text[i + 11..].split('<').next().unwrap_or("");
        return Err(Error::Database(format!("Tally says: {}", spelled(e))));
    }
    Ok(text)
}
fn unchunk(mut b: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(i) = b.windows(2).position(|w| w == b"\r\n") {
        let size = String::from_utf8_lossy(&b[..i]);
        let n = usize::from_str_radix(size.split(';').next().unwrap_or("").trim(), 16).unwrap_or(0);
        if n == 0 || b.len() < i + 2 + n {
            break;
        }
        out.extend_from_slice(&b[i + 2..i + 2 + n]);
        b = b.get(i + 4 + n..).unwrap_or(&[]);
    }
    out
}
