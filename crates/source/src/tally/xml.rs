//! Tally's XML, which is not quite XML: characters it forbids, a bare `&`, and a mark (character 4) in front
//! of Tally's own words such as `Primary` and `Not Applicable`.
use crate::{Error, Result};
use quick_xml::events::Event;
use serde::{Deserialize, Serialize};

/// One element with what is in it.
#[derive(Clone, Default, Debug, Serialize, Deserialize)]
pub struct Node {
    #[serde(rename = "t")]
    pub tag: String,
    /// The NAME attribute.
    #[serde(rename = "n", default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// What Tally itself calls it, when a company renamed something that Tally brought along.
    #[serde(rename = "r", default, skip_serializing_if = "String::is_empty")]
    pub reserved: String,
    /// REMOTEID, which stands in for a missing GUID.
    #[serde(rename = "k", default, skip_serializing_if = "String::is_empty")]
    pub remote: String,
    #[serde(rename = "x", default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(rename = "i", default, skip_serializing_if = "Vec::is_empty")]
    pub inside: Vec<Node>,
}
impl Node {
    /// The text of a field, without Tally's mark. Empty for `Not Applicable`.
    pub fn get(&self, tag: &str) -> &str {
        self.inside
            .iter()
            .find(|n| n.tag == tag)
            .map_or("", |n| said(&n.text))
    }
    pub fn lists<'a>(&'a self, tags: &'a [&str]) -> impl Iterator<Item = &'a Node> {
        self.inside
            .iter()
            .filter(move |n| tags.contains(&n.tag.as_str()) && !n.inside.is_empty())
    }
    /// Two entries of one ledger as one: the amounts together, and what stands below both.
    pub fn join(&mut self, other: &Node) {
        let sum = |n: &Node| super::amount(n.get("AMOUNT")).as_f64().unwrap_or(0.0);
        let both = format!("{:.2}", sum(self) + sum(other));
        if let Some(a) = self.inside.iter_mut().find(|n| n.tag == "AMOUNT") {
            a.text = both;
        }
        let below = other.inside.iter().filter(|n| !n.inside.is_empty());
        self.inside.extend(below.cloned());
    }
    /// Without the many fields that hold nothing.
    fn bare(&mut self) -> bool {
        self.inside.retain_mut(|n| !n.bare());
        self.text.trim().is_empty() && self.inside.is_empty() && self.name.is_empty()
    }
}
const MARK: char = '\u{4}';
/// What a text says: Tally's own `Not Applicable` says nothing.
pub fn said(s: &str) -> &str {
    let s = s.trim();
    match s.strip_prefix(MARK).map(str::trim) {
        Some("Not Applicable" | "Not Found" | "Unknown") => "",
        Some(own) => own,
        None => s,
    }
}

/// Goes through one file or answer and hands over every object whose element `wanted` names. An object that
/// breaks off is an error, never half an object. Gives the company the file says it is of.
pub fn objects(
    xml: &str,
    wanted: impl Fn(&str) -> bool,
    each: &mut dyn FnMut(Node) -> Result<()>,
) -> Result<Option<String>> {
    let clean = clean(xml);
    let mut r = quick_xml::Reader::from_str(&clean);
    r.config_mut().check_end_names = false;
    r.config_mut().allow_unmatched_ends = true;
    let broke = || Error::Open("it breaks off in the middle".into());
    let bad = |e: quick_xml::Error| match e {
        quick_xml::Error::Syntax(_) => broke(),
        e => Error::Open(format!("this is not a Tally export: {e}")),
    };
    // open elements inside an object; empty while outside of one
    let mut open: Vec<Node> = Vec::new();
    // `<VOUCHER>12</VOUCHER>` inside CMPINFO is a count
    let mut counts = false;
    let mut company = None;
    let mut name_next = false;
    loop {
        let e = r.read_event().map_err(bad)?;
        let text = match &e {
            Event::Text(t) => Some(t.to_string()),
            Event::CData(t) => Some(t.to_string()),
            Event::GeneralRef(t) => Some(entity(t)),
            _ => None,
        };
        if let Some(t) = text {
            if let Some(n) = open.last_mut() {
                n.text.push_str(&t);
            } else if name_next {
                company.get_or_insert_with(String::new).push_str(&t);
            }
            continue;
        }
        match e {
            Event::Start(e) if open.is_empty() => {
                let n = node(&e);
                counts |= n.tag == "CMPINFO";
                name_next = n.tag == "SVCURRENTCOMPANY" && company.is_none();
                if !counts && wanted(&n.tag) {
                    open.push(n);
                }
            }
            Event::Start(e) => open.push(node(&e)),
            Event::Empty(e) => {
                if let Some(up) = open.last_mut() {
                    up.inside.push(node(&e));
                }
            }
            Event::End(e) => {
                name_next = false;
                match open.pop() {
                    None => counts &= !e.name().as_ref().eq_ignore_ascii_case("CMPINFO"),
                    Some(mut n) => match open.last_mut() {
                        Some(up) => up.inside.push(n),
                        None => {
                            n.bare();
                            each(n)?;
                        }
                    },
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    match open.is_empty() {
        true => Ok(company
            .map(|c| c.trim().to_string())
            .filter(|c| !c.is_empty())),
        false => Err(broke()),
    }
}
fn node(e: &quick_xml::events::BytesStart) -> Node {
    let mut n = Node {
        tag: e.name().as_ref().to_uppercase(),
        ..Node::default()
    };
    for a in e.attributes().with_checks(false).flatten() {
        let v = || said(&spelled(&a.value)).to_string();
        match a.key.as_ref() {
            "NAME" => n.name = v(),
            "RESERVEDNAME" => n.reserved = v(),
            "REMOTEID" => n.remote = v(),
            _ => {}
        }
    }
    n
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
    let c = code.and_then(char::from_u32);
    c.filter(|c| *c == MARK || matches!(c, '\n' | '\t') || !c.is_control())
        .map_or(String::new(), |c| c.to_string())
}
pub fn spelled(s: &str) -> String {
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
        } else if !c.is_control() || matches!(c, '\n' | '\r' | '\t' | MARK) {
            out.push(c);
        }
    }
    out
}
/// For a text that goes into a question.
pub fn escape(s: &str) -> String {
    let s: String = s.chars().filter(|c| !c.is_control()).collect();
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
