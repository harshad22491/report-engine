//! The workbook as a package of parts: everything not changed is copied as the bytes it was.
use crate::xml::{escape, Kind, Scan};
use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Write};

pub(crate) struct Pack<'a> {
    bytes: &'a [u8],
    pub zip: crate::xlsx::Zip<'a>,
    changed: HashMap<String, String>,
    added: Vec<String>,
    gone: HashSet<String>,
}
impl<'a> Pack<'a> {
    pub fn open(bytes: &'a [u8]) -> Result<Self, String> {
        let zip = zip::ZipArchive::new(Cursor::new(bytes))
            .map_err(|_| if bytes.starts_with(b"\xD0\xCF\x11\xE0") { "An old .xls workbook (or one with a password) can be read but not filled. Save it as .xlsx first." } else { "This is not an Excel workbook, or it is damaged." }.to_string())?;
        if zip.index_for_name("xl/workbook.bin").is_some() {
            return Err(
                "A .xlsb workbook can be read but not filled. Save it as .xlsx first.".into(),
            );
        }
        Ok(Pack {
            bytes,
            zip,
            changed: HashMap::new(),
            added: vec![],
            gone: HashSet::new(),
        })
    }
    pub fn names(&self) -> Vec<String> {
        let mut v: Vec<String> = (0..self.zip.len())
            .filter_map(|i| self.zip.name_for_index(i))
            .filter_map(|n| n.ok())
            .map(|n| n.to_string())
            .chain(self.added.iter().cloned())
            .collect();
        v.retain(|n| !self.gone.contains(n));
        v
    }
    pub fn get(&mut self, name: &str) -> Option<String> {
        if self.gone.contains(name) {
            return None;
        }
        if let Some(x) = self.changed.get(name) {
            return Some(x.clone());
        }
        crate::xlsx::part(&mut self.zip, name)
    }
    pub fn set(&mut self, name: &str, text: String) {
        let known = self.zip.index_for_name(name).is_some();
        if !known && !self.added.iter().any(|a| a == name) {
            self.added.push(name.to_string());
        }
        self.changed.insert(name.to_string(), prefixed(text));
    }
    pub fn remove(&mut self, name: &str) {
        self.gone.insert(name.to_string());
    }
    /// A part name nobody uses: `xl/worksheets/sheet7.xml`.
    pub fn free(&self, front: &str, back: &str) -> String {
        let have = self.names();
        (1..)
            .map(|i| format!("{front}{i}{back}"))
            .find(|n| !have.iter().any(|h| h.eq_ignore_ascii_case(n)))
            .unwrap_or_default()
    }
    pub fn rels(&mut self, of: &str) -> Vec<crate::xlsx::Rel> {
        let name = rels_name(of);
        match self.changed.get(&name) {
            Some(x) => crate::xlsx::read_rels(x, of),
            None => crate::xlsx::rels(&mut self.zip, of),
        }
    }
    pub fn add_content_type(&mut self, part: &str, kind: &str) {
        let Some(x) = self.get("[Content_Types].xml") else {
            return;
        };
        let name = format!("/{part}");
        if x.contains(&format!("\"{name}\"")) {
            return;
        }
        let Some(end) = Scan::new(&x)
            .filter(|t| t.name == "Types" && t.kind == Kind::Close)
            .last()
        else {
            return;
        };
        let new = format!(
            "<Override PartName=\"{}\" ContentType=\"{kind}\"/>",
            escape(&name)
        );
        self.set(
            "[Content_Types].xml",
            x[..end.start].to_string() + &new + &x[end.start..],
        );
    }
    pub fn content_type(&mut self, part: &str) -> Option<String> {
        let x = self.get("[Content_Types].xml")?;
        let name = format!("/{part}");
        let found = Scan::new(&x)
            .find(|t| t.name == "Override" && t.attr("PartName").as_deref() == Some(name.as_str()))
            .and_then(|t| t.attr("ContentType").map(|c| c.into_owned()));
        found
    }
    /// Takes a part out, with every mention of it.
    pub fn drop_part(&mut self, part: &str, owner: &str) {
        for (file, attr, value) in [
            (
                "[Content_Types].xml".to_string(),
                "PartName",
                format!("/{part}"),
            ),
            (rels_name(owner), "Target", part.to_string()),
        ] {
            let Some(x) = self.get(&file) else { continue };
            let dir = owner.rsplit_once('/').map_or("", |d| d.0);
            let hit = Scan::new(&x)
                .find(|t| {
                    t.attr(attr).is_some_and(|v| {
                        v == value || (attr == "Target" && crate::xlsx::resolve(dir, &v) == value)
                    })
                })
                .map(|t| (t.start, t.end));
            if let Some((a, b)) = hit {
                self.set(&file, x[..a].to_string() + &x[b..]);
            }
        }
        self.remove(part);
    }
    pub fn save(self) -> Result<Vec<u8>, String> {
        let bad = |e: &dyn std::fmt::Display| format!("The workbook could not be written: {e}");
        let mut from = zip::ZipArchive::new(Cursor::new(self.bytes)).map_err(|e| bad(&e))?;
        let mut out = zip::ZipWriter::new(Cursor::new(Vec::with_capacity(self.bytes.len() + 4096)));
        let how = || {
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated)
                .last_modified_time(zip::DateTime::default())
        };
        for i in 0..from.len() {
            let f = from.by_index_raw(i).map_err(|e| bad(&e))?;
            let name = f.name().map_err(|e| bad(&e))?.to_string();
            if self.gone.contains(&name) {
                continue;
            }
            match self.changed.get(&name) {
                Some(x) => {
                    drop(f);
                    out.start_file(name, how()).map_err(|e| bad(&e))?;
                    out.write_all(x.as_bytes()).map_err(|e| bad(&e))?;
                }
                None => out.raw_copy_file(f).map_err(|e| bad(&e))?,
            }
        }
        for name in &self.added {
            if self.gone.contains(name) {
                continue;
            }
            out.start_file(name.as_str(), how()).map_err(|e| bad(&e))?;
            out.write_all(self.changed[name].as_bytes())
                .map_err(|e| bad(&e))?;
        }
        Ok(out.finish().map_err(|e| bad(&e))?.into_inner())
    }
}
/// Some programs write every tag with a prefix, `x:row`; new tags need it too, or Excel does not know them.
fn prefixed(x: String) -> String {
    let mut s = crate::xml::Scan::new(&x);
    let Some(root) = s.by_ref().find(|t| t.kind != crate::xml::Kind::Close) else {
        return x;
    };
    let tag = &x[root.start + 1..root.end];
    let Some(p) = tag.find(root.name).map(|i| &tag[..i]) else {
        return x;
    };
    if p.is_empty() || x.contains(" xmlns=\"") {
        return x;
    }
    let mut out = String::with_capacity(x.len() + x.len() / 8);
    let mut last = root.end;
    out.push_str(&x[..last]);
    for t in s {
        let from = t.start + 1 + x[t.start + 1..].starts_with('/') as usize;
        if x[from..].starts_with(t.name) {
            out.push_str(&x[last..from]);
            out.push_str(p);
            last = from;
        }
    }
    out.push_str(&x[last..]);
    out
}
pub(crate) fn rels_name(of: &str) -> String {
    let (dir, file) = of.rsplit_once('/').unwrap_or(("", of));
    if dir.is_empty() {
        format!("_rels/{file}.rels")
    } else {
        format!("{dir}/_rels/{file}.rels")
    }
}
/// `a` rewritten relative to the folder of `owner` is not needed: absolute targets are valid everywhere.
pub(crate) fn relation(id: &str, kind: &str, part: &str) -> String {
    format!(
        "<Relationship Id=\"{id}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/{kind}\" Target=\"/{}\"/>",
        escape(part)
    )
}
/// Sets, replaces or (None) removes one attribute in the text of a tag.
pub(crate) fn with_attr(tag: &str, name: &str, value: Option<&str>) -> String {
    let mut at = None;
    let b = tag.as_bytes();
    let mut from = 0;
    while let Some(i) = tag[from..].find(name).map(|i| i + from) {
        let after = tag[i + name.len()..].trim_start();
        if i > 0 && b[i - 1].is_ascii_whitespace() && after.starts_with('=') {
            let eq = i + name.len() + tag[i + name.len()..].find('=').unwrap_or(0);
            let open = eq + 1 + tag[eq + 1..].find(['"', '\'']).unwrap_or(0);
            let q = b[open] as char;
            if let Some(n) = tag[open + 1..].find(q) {
                at = Some((i, open + 1 + n + 1));
            }
            break;
        }
        from = i + name.len();
    }
    match (at, value) {
        (Some((a, z)), Some(v)) => format!("{}{name}=\"{}\"{}", &tag[..a], escape(v), &tag[z..]),
        (Some((a, z)), None) => format!("{}{}", tag[..a].trim_end(), &tag[z..]),
        (None, Some(v)) => {
            let end = if tag.ends_with("/>") {
                tag.len() - 2
            } else {
                tag.len() - usize::from(tag.ends_with('>'))
            };
            format!(
                "{} {name}=\"{}\"{}",
                tag[..end].trim_end(),
                escape(v),
                &tag[end..]
            )
        }
        (None, None) => tag.to_string(),
    }
}
