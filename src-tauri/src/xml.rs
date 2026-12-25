//! Minimal, lossless XML tree for Traktor NML files.
//!
//! Everything we do not explicitly modify is written back byte-for-byte:
//! attribute values are stored in their raw (escaped) form, and text,
//! whitespace, comments and declarations are kept verbatim.

use std::fmt;

#[derive(Debug, Clone)]
pub enum Node {
    Element(Element),
    /// Text, whitespace, comments, processing instructions, CDATA — verbatim.
    Raw(String),
}

#[derive(Debug, Clone)]
pub struct Attr {
    pub name: String,
    /// Escaped value exactly as it appears in the file (without quotes).
    pub raw: String,
    pub quote: char,
}

#[derive(Debug, Clone)]
pub struct Element {
    pub name: String,
    pub attrs: Vec<Attr>,
    pub children: Vec<Node>,
    /// Written as `<NAME/>` rather than `<NAME></NAME>`.
    pub self_closing: bool,
}

#[derive(Debug, Clone)]
pub struct Document {
    pub nodes: Vec<Node>,
}

#[derive(Debug)]
pub struct ParseError {
    pub offset: usize,
    pub message: String,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "XML error at byte {}: {}", self.offset, self.message)
    }
}

impl std::error::Error for ParseError {}

fn err<T>(offset: usize, message: impl Into<String>) -> Result<T, ParseError> {
    Err(ParseError { offset, message: message.into() })
}

fn is_name_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':') || b >= 0x80
}

impl Document {
    pub fn parse(src: &str) -> Result<Document, ParseError> {
        let s = src.strip_prefix('\u{feff}').unwrap_or(src);
        let bom = src.len() - s.len();
        let b = s.as_bytes();
        let mut i = 0usize;
        let mut root: Vec<Node> = Vec::new();
        let mut stack: Vec<Element> = Vec::new();

        macro_rules! push {
            ($node:expr) => {
                match stack.last_mut() {
                    Some(parent) => parent.children.push($node),
                    None => root.push($node),
                }
            };
        }

        let find = |from: usize, pat: &str| s[from..].find(pat).map(|p| from + p);

        while i < b.len() {
            if b[i] != b'<' {
                let end = find(i, "<").unwrap_or(b.len());
                push!(Node::Raw(s[i..end].to_string()));
                i = end;
                continue;
            }
            let rest = &s[i..];
            let raw_until = |pat: &str| -> Result<usize, ParseError> {
                match find(i, pat) {
                    Some(p) => Ok(p + pat.len()),
                    None => err(i + bom, format!("unterminated markup, expected `{pat}`")),
                }
            };
            if rest.starts_with("<?") {
                let end = raw_until("?>")?;
                push!(Node::Raw(s[i..end].to_string()));
                i = end;
            } else if rest.starts_with("<!--") {
                let end = raw_until("-->")?;
                push!(Node::Raw(s[i..end].to_string()));
                i = end;
            } else if rest.starts_with("<![CDATA[") {
                let end = raw_until("]]>")?;
                push!(Node::Raw(s[i..end].to_string()));
                i = end;
            } else if rest.starts_with("<!") {
                let end = raw_until(">")?;
                push!(Node::Raw(s[i..end].to_string()));
                i = end;
            } else if rest.starts_with("</") {
                let start = i + 2;
                let mut j = start;
                while j < b.len() && is_name_char(b[j]) {
                    j += 1;
                }
                let name = &s[start..j];
                while j < b.len() && b[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j >= b.len() || b[j] != b'>' {
                    return err(j + bom, "malformed end tag");
                }
                let el = match stack.pop() {
                    Some(el) => el,
                    None => return err(i + bom, format!("unexpected end tag </{name}>")),
                };
                if el.name != name {
                    return err(i + bom, format!("expected </{}>, found </{name}>", el.name));
                }
                push!(Node::Element(el));
                i = j + 1;
            } else {
                // Start tag
                let start = i + 1;
                let mut j = start;
                while j < b.len() && is_name_char(b[j]) {
                    j += 1;
                }
                if j == start {
                    return err(i + bom, "invalid tag name");
                }
                let mut el = Element {
                    name: s[start..j].to_string(),
                    attrs: Vec::new(),
                    children: Vec::new(),
                    self_closing: false,
                };
                loop {
                    while j < b.len() && b[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    if j >= b.len() {
                        return err(i + bom, "unterminated start tag");
                    }
                    if b[j] == b'>' {
                        j += 1;
                        stack.push(el);
                        break;
                    }
                    if b[j] == b'/' {
                        if j + 1 < b.len() && b[j + 1] == b'>' {
                            el.self_closing = true;
                            j += 2;
                            push!(Node::Element(el));
                            break;
                        }
                        return err(j + bom, "expected `/>`");
                    }
                    let an = j;
                    while j < b.len() && is_name_char(b[j]) {
                        j += 1;
                    }
                    if an == j {
                        return err(j + bom, "invalid attribute name");
                    }
                    let name = s[an..j].to_string();
                    while j < b.len() && b[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    if j >= b.len() || b[j] != b'=' {
                        return err(j + bom, format!("expected `=` after attribute {name}"));
                    }
                    j += 1;
                    while j < b.len() && b[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    if j >= b.len() || (b[j] != b'"' && b[j] != b'\'') {
                        return err(j + bom, "expected quoted attribute value");
                    }
                    let q = b[j];
                    let vs = j + 1;
                    let ve = match s[vs..].find(q as char) {
                        Some(p) => vs + p,
                        None => return err(j + bom, "unterminated attribute value"),
                    };
                    el.attrs.push(Attr { name, raw: s[vs..ve].to_string(), quote: q as char });
                    j = ve + 1;
                }
                i = j;
            }
        }
        if let Some(el) = stack.last() {
            return err(src.len(), format!("unclosed element <{}>", el.name));
        }
        Ok(Document { nodes: root })
    }

    pub fn write(&self, capacity: usize) -> String {
        let mut out = String::with_capacity(capacity);
        for n in &self.nodes {
            write_node(n, &mut out);
        }
        out
    }

    pub fn root_mut(&mut self, name: &str) -> Option<&mut Element> {
        self.nodes.iter_mut().find_map(|n| match n {
            Node::Element(e) if e.name == name => Some(e),
            _ => None,
        })
    }

    pub fn root(&self, name: &str) -> Option<&Element> {
        self.nodes.iter().find_map(|n| match n {
            Node::Element(e) if e.name == name => Some(e),
            _ => None,
        })
    }
}

fn write_node(n: &Node, out: &mut String) {
    match n {
        Node::Raw(s) => out.push_str(s),
        Node::Element(e) => {
            out.push('<');
            out.push_str(&e.name);
            for a in &e.attrs {
                out.push(' ');
                out.push_str(&a.name);
                out.push('=');
                out.push(a.quote);
                out.push_str(&a.raw);
                out.push(a.quote);
            }
            if e.self_closing && e.children.is_empty() {
                out.push_str("/>");
            } else {
                out.push('>');
                for c in &e.children {
                    write_node(c, out);
                }
                out.push_str("</");
                out.push_str(&e.name);
                out.push('>');
            }
        }
    }
}

impl Element {
    pub fn new(name: &str) -> Element {
        Element { name: name.to_string(), attrs: Vec::new(), children: Vec::new(), self_closing: false }
    }

    /// Unescaped attribute value.
    pub fn attr(&self, name: &str) -> Option<String> {
        self.attrs.iter().find(|a| a.name == name).map(|a| unescape(&a.raw))
    }

    pub fn attr_or_empty(&self, name: &str) -> String {
        self.attr(name).unwrap_or_default()
    }

    /// Sets an attribute (escaping it). An empty value removes the attribute.
    pub fn set_attr(&mut self, name: &str, value: &str) {
        if value.is_empty() {
            self.attrs.retain(|a| a.name != name);
            return;
        }
        let raw = escape(value);
        match self.attrs.iter_mut().find(|a| a.name == name) {
            Some(a) => {
                if unescape(&a.raw) != value {
                    a.raw = raw;
                    a.quote = '"';
                }
            }
            None => self.attrs.push(Attr { name: name.to_string(), raw, quote: '"' }),
        }
    }

    pub fn child(&self, name: &str) -> Option<&Element> {
        self.children.iter().find_map(|n| match n {
            Node::Element(e) if e.name == name => Some(e),
            _ => None,
        })
    }

    pub fn child_mut(&mut self, name: &str) -> Option<&mut Element> {
        self.children.iter_mut().find_map(|n| match n {
            Node::Element(e) if e.name == name => Some(e),
            _ => None,
        })
    }

    pub fn child_index(&self, name: &str) -> Option<usize> {
        self.children.iter().position(|n| matches!(n, Node::Element(e) if e.name == name))
    }

    pub fn elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|n| match n {
            Node::Element(e) => Some(e),
            _ => None,
        })
    }
}

pub fn unescape(raw: &str) -> String {
    if !raw.contains('&') {
        return raw.to_string();
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(p) = rest.find('&') {
        out.push_str(&rest[..p]);
        rest = &rest[p..];
        let window = &rest.as_bytes()[..rest.len().min(12)];
        let Some(semi) = window.iter().position(|&c| c == b';') else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let ent = &rest[1..semi];
        let decoded = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ if ent.starts_with("#x") || ent.starts_with("#X") => {
                u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32)
            }
            _ if ent.starts_with('#') => ent[1..].parse::<u32>().ok().and_then(char::from_u32),
            _ => None,
        };
        match decoded {
            Some(c) => {
                out.push(c);
                rest = &rest[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Escapes a value the way Traktor writes attribute values.
pub fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 8);
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            '\t' => out.push_str("&#9;"),
            c if (c as u32) < 0x20 => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_is_byte_identical() {
        let src = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"no\" ?>\n<NML VERSION=\"19\"><HEAD COMPANY=\"www.native-instruments.com\" PROGRAM=\"Traktor\"></HEAD>\n<!-- c -->\n<A x='1' y=\"Don&apos;t &amp; &#x41;\"/><B>text</B></NML>\n";
        let doc = Document::parse(src).unwrap();
        assert_eq!(doc.write(0), src);
    }

    #[test]
    fn unescape_escape() {
        assert_eq!(unescape("Don&apos;t &amp; &lt;x&gt; &quot;q&quot; &#65;&#x42;"), "Don't & <x> \"q\" AB");
        assert_eq!(unescape("a & b"), "a & b");
        assert_eq!(unescape("x &‐‐‐‐ y &amp;‐"), "x &‐‐‐‐ y &‐");
        assert_eq!(escape("Don't & <x> \"q\""), "Don&apos;t &amp; &lt;x&gt; &quot;q&quot;");
    }

    #[test]
    fn set_attr_keeps_raw_when_unchanged() {
        let mut doc = Document::parse("<E T=\"a&#39;b\"></E>").unwrap();
        let e = doc.root_mut("E").unwrap();
        e.set_attr("T", "a'b");
        assert_eq!(doc.write(0), "<E T=\"a&#39;b\"></E>");
        let e = doc.root_mut("E").unwrap();
        e.set_attr("T", "c");
        e.set_attr("N", "1");
        assert_eq!(doc.write(0), "<E T=\"c\" N=\"1\"></E>");
        let e = doc.root_mut("E").unwrap();
        e.set_attr("T", "");
        assert_eq!(doc.write(0), "<E N=\"1\"></E>");
    }

    #[test]
    fn rejects_mismatched() {
        assert!(Document::parse("<A><B></A>").is_err());
        assert!(Document::parse("<A>").is_err());
    }
}
