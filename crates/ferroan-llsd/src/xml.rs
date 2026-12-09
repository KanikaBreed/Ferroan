// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later
//
// Written fresh for Ferroan (Q405, the MIT relicense clean rewrite). The
// behaviour callers rely on was taken from the public API and from black-box
// runs of the previous reader over the repository's XML fixtures. Contains
// no Aurora Viewer code.

//! Minimal, allocation-light XML reader used for LLSD+XML and XML-RPC.
//!
//! Supports elements, attributes, text, CDATA, comments, processing
//! instructions, DOCTYPE skipping and the predefined/numeric entities.
//! It is intentionally strict about structure but tolerant about whitespace.
//!
//! The tree keeps what scene, OAR and XML-RPC readers need: element names as
//! written (with any prefix), attributes in order, and text. Text, CDATA
//! sections and the text around comments and processing instructions join
//! into one [`Node::Text`]; whitespace-only text is kept. An entity that is
//! not one of the five predefined ones or a valid character reference stays
//! as written. Bytes that are not UTF-8 become U+FFFD. Strict XML checks that
//! no caller needs (name characters, duplicate attributes, `<` in attribute
//! values, control characters) are not made; `from_xml` applies
//! OpenMetaverse's stricter rules itself.

use std::fmt;

use ferroan_diag::{Kind, LLSD_XML_DEPTH};

/// Deepest element nesting a parse follows (`llsd.xml-depth`).
const MAX_DEPTH: usize = 256;

/// Where and why a document could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XmlError {
    pub pos: usize,
    pub msg: &'static str,
}

impl fmt::Display for XmlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at byte {}", self.msg, self.pos)
    }
}

impl std::error::Error for XmlError {}

/// One element with its attributes and content.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Element {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
    /// Whether the source used `/>`, distinct from an empty start/end pair.
    pub self_closing: bool,
}

/// Element content: a child element or a run of text.
#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Element(Element),
    Text(String),
}

impl Element {
    /// The value of the first attribute called `name`.
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    /// Iterate child elements, skipping text nodes.
    pub fn elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|node| match node {
            Node::Element(el) => Some(el),
            Node::Text(_) => None,
        })
    }

    /// The first child element called `name`.
    pub fn child(&self, name: &str) -> Option<&Element> {
        self.elements().find(|el| el.name == name)
    }

    /// Concatenated text content of direct text children.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for node in &self.children {
            if let Node::Text(text) = node {
                out.push_str(text);
            }
        }
        out
    }
}

/// Decode XML entities in raw text.
///
/// `&lt;`, `&gt;`, `&amp;`, `&quot;`, `&apos;` and decimal or hex character
/// references (including `&#0;`) are replaced. Anything else after `&`,
/// including a lone `&`, is kept as written. Invalid UTF-8 becomes U+FFFD.
pub fn unescape(raw: &[u8]) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp) = rest.iter().position(|&b| b == b'&') {
        out.push_str(&String::from_utf8_lossy(&rest[..amp]));
        rest = &rest[amp..];
        match entity(rest) {
            Some((c, used)) => {
                out.push(c);
                rest = &rest[used..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(&String::from_utf8_lossy(rest));
    out
}

/// The character an entity at the start of `raw` stands for, and its length.
fn entity(raw: &[u8]) -> Option<(char, usize)> {
    let semi = raw.iter().take(12).position(|&b| b == b';')?;
    let name = &raw[1..semi];
    let c = match name {
        b"lt" => '<',
        b"gt" => '>',
        b"amp" => '&',
        b"quot" => '"',
        b"apos" => '\'',
        [b'#', b'x' | b'X', hex @ ..] => char_ref(hex, 16)?,
        [b'#', dec @ ..] => char_ref(dec, 10)?,
        _ => return None,
    };
    Some((c, semi + 1))
}

fn char_ref(digits: &[u8], radix: u32) -> Option<char> {
    if digits.is_empty() || !digits.iter().all(|b| char::from(*b).is_digit(radix)) {
        return None;
    }
    let text = std::str::from_utf8(digits).ok()?;
    char::from_u32(u32::from_str_radix(text, radix).ok()?)
}

/// Escape text for inclusion in XML content or attribute values.
///
/// All five predefined entities are written: `&lt;`, `&gt;`, `&amp;`,
/// `&quot;` and `&apos;`.
pub fn escape(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
}

/// Parse a complete XML document and return its root element.
///
/// Whatever follows the root element is not read. Only the depth is
/// bounded (`llsd.xml-depth`); the tree is not charged to
/// `llsd.parsed-bytes`. It grows linearly with `src` (up to about 45 bytes
/// per input byte), so callers bound `src` itself.
pub fn parse(src: &[u8]) -> Result<Element, XmlError> {
    let mut p = Parser::new(src);
    p.prolog()?;
    p.element(0)
}

/// Parse one document, rejecting trailing data or a second root.
///
/// After the root only whitespace, comments and processing instructions may
/// follow.
pub fn parse_document(src: &[u8]) -> Result<Element, XmlError> {
    let mut p = Parser::new(src);
    p.prolog()?;
    let root = p.element(0)?;
    p.misc()?;
    if p.pos < p.src.len() {
        return Err(p.fail("content after the root element"));
    }
    Ok(root)
}

struct Parser<'a> {
    src: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(src: &'a [u8]) -> Self {
        let pos = if src.starts_with(b"\xef\xbb\xbf") {
            3
        } else {
            0
        };
        Parser { src, pos }
    }

    fn fail(&self, msg: &'static str) -> XmlError {
        XmlError { pos: self.pos, msg }
    }

    fn rest(&self) -> &'a [u8] {
        &self.src[self.pos.min(self.src.len())..]
    }

    fn starts(&self, text: &[u8]) -> bool {
        self.rest().starts_with(text)
    }

    fn skip_white(&mut self) {
        while self.src.get(self.pos).is_some_and(u8::is_ascii_whitespace) {
            self.pos += 1;
        }
    }

    /// Move past the next `end`, or fail with `msg` if there is none.
    fn skip_past(&mut self, end: &[u8], msg: &'static str) -> Result<&'a [u8], XmlError> {
        let rest = self.rest();
        let at = find(rest, end).ok_or_else(|| self.fail(msg))?;
        self.pos += at + end.len();
        Ok(&rest[..at])
    }

    /// Whitespace, comments and processing instructions (and an XML
    /// declaration anywhere among them).
    fn misc(&mut self) -> Result<(), XmlError> {
        loop {
            self.skip_white();
            if self.starts(b"<!--") {
                self.pos += 4;
                self.skip_past(b"-->", "unterminated comment")?;
            } else if self.starts(b"<?") {
                self.skip_past(b"?>", "unterminated processing instruction")?;
            } else {
                return Ok(());
            }
        }
    }

    /// Everything before the root element, including a DOCTYPE.
    fn prolog(&mut self) -> Result<(), XmlError> {
        loop {
            self.misc()?;
            if !self.starts(b"<!DOCTYPE") {
                break;
            }
            self.doctype()?;
        }
        if !self.starts(b"<") {
            return Err(self.fail(if self.pos >= self.src.len() {
                "no root element"
            } else {
                "text before the root element"
            }));
        }
        Ok(())
    }

    /// `<!DOCTYPE …>`, with any `[…]` internal subset, skipped unread: it
    /// ends at the first `>` outside brackets. Quotes are not tracked.
    fn doctype(&mut self) -> Result<(), XmlError> {
        let mut depth = 0usize;
        while let Some(&b) = self.src.get(self.pos) {
            self.pos += 1;
            match b {
                b'[' => depth += 1,
                b']' => depth = depth.saturating_sub(1),
                b'>' if depth == 0 => return Ok(()),
                _ => {}
            }
        }
        Err(self.fail("unterminated DOCTYPE"))
    }

    /// A name: everything up to whitespace, `/`, `>` or `=`.
    fn name(&mut self) -> Result<String, XmlError> {
        let start = self.pos;
        while let Some(&b) = self.src.get(self.pos) {
            if b.is_ascii_whitespace() || matches!(b, b'/' | b'>' | b'=') {
                break;
            }
            self.pos += 1;
        }
        if self.pos == start {
            return Err(self.fail("expected a name"));
        }
        Ok(String::from_utf8_lossy(&self.src[start..self.pos]).into_owned())
    }

    /// One element, starting at its `<`.
    fn element(&mut self, depth: usize) -> Result<Element, XmlError> {
        if depth >= MAX_DEPTH {
            ferroan_diag::refuse(
                LLSD_XML_DEPTH,
                Kind::Hard,
                MAX_DEPTH as u64,
                depth as u64 + 1,
                "llsd.xml",
            );
            return Err(self.fail("elements nested too deeply"));
        }
        self.pos += 1;
        let mut el = Element {
            name: self.name()?,
            ..Element::default()
        };
        loop {
            self.skip_white();
            match self.src.get(self.pos) {
                Some(b'>') => {
                    self.pos += 1;
                    break;
                }
                Some(b'/') => {
                    if self.src.get(self.pos + 1) != Some(&b'>') {
                        return Err(self.fail("expected '>' after '/'"));
                    }
                    self.pos += 2;
                    el.self_closing = true;
                    return Ok(el);
                }
                Some(_) => {
                    let attr = self.attribute()?;
                    el.attrs.push(attr);
                }
                None => return Err(self.fail("unterminated start tag")),
            }
        }
        self.content(&mut el, depth)?;
        Ok(el)
    }

    /// `name = "value"` or `name = 'value'`.
    fn attribute(&mut self) -> Result<(String, String), XmlError> {
        let name = self.name()?;
        self.skip_white();
        if self.src.get(self.pos) != Some(&b'=') {
            return Err(self.fail("expected '=' after an attribute name"));
        }
        self.pos += 1;
        self.skip_white();
        let quote = match self.src.get(self.pos) {
            Some(&q @ (b'"' | b'\'')) => q,
            _ => return Err(self.fail("attribute value without quotes")),
        };
        self.pos += 1;
        let raw = self.skip_past(&[quote], "unterminated attribute value")?;
        Ok((name, unescape(raw)))
    }

    /// Children and text up to this element's end tag.
    fn content(&mut self, el: &mut Element, depth: usize) -> Result<(), XmlError> {
        let mut text = String::new();
        loop {
            let rest = self.rest();
            let lt = rest.iter().position(|&b| b == b'<').ok_or(XmlError {
                pos: self.src.len(),
                msg: "unclosed element",
            })?;
            text.push_str(&unescape(&rest[..lt]));
            self.pos += lt;
            if self.starts(b"</") {
                self.pos += 2;
                let name = self.name()?;
                self.skip_white();
                if self.src.get(self.pos) != Some(&b'>') {
                    return Err(self.fail("expected '>' to close an end tag"));
                }
                self.pos += 1;
                if name != el.name {
                    return Err(self.fail("end tag does not match its start tag"));
                }
                flush(&mut text, el);
                return Ok(());
            } else if self.starts(b"<!--") {
                self.pos += 4;
                self.skip_past(b"-->", "unterminated comment")?;
            } else if self.starts(b"<![CDATA[") {
                self.pos += 9;
                let raw = self.skip_past(b"]]>", "unterminated CDATA section")?;
                text.push_str(&String::from_utf8_lossy(raw));
            } else if self.starts(b"<?") {
                self.skip_past(b"?>", "unterminated processing instruction")?;
            } else {
                flush(&mut text, el);
                let child = self.element(depth + 1)?;
                el.children.push(Node::Element(child));
            }
        }
    }
}

/// End the current run of text, keeping it unless it is empty.
fn flush(text: &mut String, el: &mut Element) {
    if !text.is_empty() {
        el.children.push(Node::Text(std::mem::take(text)));
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_cdata_and_comments_join_into_one_run() {
        let root = parse(b"<a x=\"1\" y='2'>t<b/>u<![CDATA[<c>]]>v<!--c-->w<?pi?>z</a>").unwrap();
        assert_eq!(root.attr("x"), Some("1"));
        assert_eq!(root.attr("y"), Some("2"));
        assert_eq!(root.children.len(), 3);
        assert_eq!(root.children[0], Node::Text("t".into()));
        assert!(root.child("b").unwrap().self_closing);
        assert_eq!(root.children[2], Node::Text("u<c>vwz".into()));
        assert_eq!(root.text(), "tu<c>vwz");
    }

    #[test]
    fn whitespace_is_kept_and_empty_runs_are_not() {
        let root = parse(b"<a> <b></b> <c><![CDATA[]]></c></a>").unwrap();
        assert_eq!(root.children.len(), 4);
        assert!(root.child("b").unwrap().children.is_empty());
        assert!(!root.child("b").unwrap().self_closing);
        assert!(root.child("c").unwrap().children.is_empty());
    }

    #[test]
    fn entities() {
        assert_eq!(
            unescape(b"&lt;&gt;&amp;&quot;&apos;&#65;&#x42;&#0;"),
            "<>&\"'AB\0"
        );
        assert_eq!(
            unescape(b"&bogus; & &#xZZ; &#xD800;"),
            "&bogus; & &#xZZ; &#xD800;"
        );
        assert_eq!(unescape(b"\xff"), "\u{fffd}");
        let mut out = String::new();
        escape("a<b>&\"'", &mut out);
        assert_eq!(out, "a&lt;b&gt;&amp;&quot;&apos;");
    }

    #[test]
    fn prolog_and_trailing_content() {
        let doc =
            b"\xef\xbb\xbf <?xml version=\"1.0\"?><!-- c --><!DOCTYPE a [<!ENTITY e \">\">]><a/>";
        assert_eq!(parse(doc).unwrap().name, "a");
        assert!(parse(b"<a/>tail").is_ok());
        assert!(parse_document(b"<a/>tail").is_err());
        assert!(parse_document(b"<a/><b/>").is_err());
        assert!(parse_document(b"<a/> <!-- c --> <?p?> ").is_ok());
        assert!(parse(b"text<a/>").is_err());
        assert!(parse(b"").is_err());
    }

    #[test]
    fn structural_errors() {
        for bad in [
            &b"<a><b></a>"[..],
            b"<a></b>",
            b"<a b=1/>",
            b"<a/ >",
            b"< a/>",
            b"<a></ a>",
            b"<a>",
            b"<a b=\"x",
            b"<a><!-- x</a>",
        ] {
            assert!(parse(bad).is_err(), "{:?}", String::from_utf8_lossy(bad));
        }
        assert!(parse(b"<a></a >").is_ok());
    }

    #[test]
    fn depth_is_bounded() {
        let deep = "<a>".repeat(MAX_DEPTH + 1) + &"</a>".repeat(MAX_DEPTH + 1);
        assert!(parse(deep.as_bytes()).is_err());
        let fine = "<a>".repeat(MAX_DEPTH) + &"</a>".repeat(MAX_DEPTH);
        assert!(parse(fine.as_bytes()).is_ok());
    }
}
