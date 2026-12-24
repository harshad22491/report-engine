//! A small XML scanner that keeps byte positions, so the writer can change a part and leave the rest as it was.
use std::borrow::Cow;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Open,
    Close,
    /// `<a/>`
    Empty,
}
/// One tag. `start..end` are the bytes of the tag itself.
#[derive(Clone, Copy, Debug)]
pub struct Tag<'a> {
    pub kind: Kind,
    /// Without a namespace prefix.
    pub name: &'a str,
    pub attrs: &'a str,
    pub start: usize,
    pub end: usize,
}
impl<'a> Tag<'a> {
    pub fn attr(&self, name: &str) -> Option<Cow<'a, str>> {
        attrs(self.attrs)
            .find(|(n, _)| *n == name)
            .map(|(_, v)| unescape(v))
    }
    pub fn num(&self, name: &str) -> Option<u32> {
        self.attr(name)?.trim().parse().ok()
    }
    pub fn flag(&self, name: &str) -> bool {
        matches!(self.attr(name).as_deref(), Some("1") | Some("true"))
    }
}
pub fn attrs(s: &str) -> impl Iterator<Item = (&str, &str)> {
    let mut rest = s;
    std::iter::from_fn(move || {
        let t = rest.trim_start();
        let eq = t.find('=')?;
        let name = t[..eq].trim();
        let after = t[eq + 1..].trim_start();
        let q = after.chars().next().filter(|c| *c == '"' || *c == '\'')?;
        let close = after[1..].find(q)? + 1;
        rest = &after[close + 1..];
        Some((name, &after[1..close]))
    })
}

pub struct Scan<'a> {
    s: &'a str,
    pub at: usize,
}
impl<'a> Scan<'a> {
    pub fn new(s: &'a str) -> Self {
        Scan { s, at: 0 }
    }
    /// Text from here to the next tag, then the reader stands on that tag.
    pub fn text(&mut self) -> Cow<'a, str> {
        let rest = &self.s[self.at..];
        if let Some(body) = rest.strip_prefix("<![CDATA[") {
            let n = body.find("]]>").unwrap_or(body.len());
            self.at += (9 + n + 3).min(rest.len());
            return Cow::Borrowed(&body[..n]);
        }
        let n = rest.find('<').unwrap_or(rest.len());
        self.at += n;
        if rest[n..].starts_with("<![CDATA[") {
            let more = self.text();
            return Cow::Owned(unescape(&rest[..n]).into_owned() + &more);
        }
        unescape(&rest[..n])
    }
}
impl<'a> Iterator for Scan<'a> {
    type Item = Tag<'a>;
    fn next(&mut self) -> Option<Tag<'a>> {
        loop {
            let b = self.s.as_bytes();
            let start = self.at + self.s[self.at..].find('<')?;
            let rest = &self.s[start..];
            let skip = |end: &str| rest.find(end).map(|n| start + n + end.len());
            if rest.starts_with("<!--") {
                self.at = skip("-->")?;
                continue;
            }
            if rest.starts_with("<![CDATA[") {
                self.at = skip("]]>")?;
                continue;
            }
            if rest.starts_with("<?") || rest.starts_with("<!") {
                self.at = skip(">")?;
                continue;
            }
            let mut i = start + 1;
            let mut quote = 0u8;
            while i < b.len() {
                match b[i] {
                    c if quote != 0 => {
                        if c == quote {
                            quote = 0
                        }
                    }
                    b'"' | b'\'' => quote = b[i],
                    b'>' => break,
                    _ => {}
                }
                i += 1;
            }
            if i >= b.len() {
                return None;
            }
            self.at = i + 1;
            let mut inner = &self.s[start + 1..i];
            let kind = if let Some(x) = inner.strip_prefix('/') {
                inner = x;
                Kind::Close
            } else if let Some(x) = inner.strip_suffix('/') {
                inner = x;
                Kind::Empty
            } else {
                Kind::Open
            };
            let n = inner
                .find(|c: char| c.is_ascii_whitespace())
                .unwrap_or(inner.len());
            let (full, at) = inner.split_at(n);
            let name = full.rsplit(':').next().unwrap_or(full);
            return Some(Tag {
                kind,
                name,
                attrs: at,
                start,
                end: i + 1,
            });
        }
    }
}

pub fn unescape(s: &str) -> Cow<'_, str> {
    if !s.contains('&') && !s.contains("_x") {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(end) = rest.find(';').filter(|e| *e < 12) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let e = &rest[1..end];
        let c = match e {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => e
                .strip_prefix("#x")
                .or(e.strip_prefix("#X"))
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| e.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        };
        match c {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    // Excel writes control characters as _x000D_
    if out.contains("_x000") {
        out = out
            .replace("_x000D_", "\r")
            .replace("_x000A_", "\n")
            .replace("_x0009_", "\t");
    }
    Cow::Owned(out)
}
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c if (c as u32) < 32 && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
    out
}
