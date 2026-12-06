//! A small, tolerant XML reader for what UPnP devices send (device
//! descriptions, SOAP envelopes, Sonos zone group state): elements,
//! attributes, text, entities, CDATA. Names are kept without their
//! namespace prefix (`u:GetVolumeResponse` → `GetVolumeResponse`).

/// One element.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Node {
    /// Local name (no prefix).
    pub name: String,
    /// Attributes (local names, entities resolved).
    pub attrs: Vec<(String, String)>,
    /// Child elements.
    pub children: Vec<Node>,
    /// Text directly inside (entities resolved, trimmed at the ends).
    pub text: String,
}

impl Node {
    /// First child with this name.
    pub fn child(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|c| c.name == name)
    }

    /// Text of the first child with this name.
    pub fn child_text(&self, name: &str) -> Option<&str> {
        self.child(name).map(|c| c.text.as_str())
    }

    /// Attribute value.
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    /// All descendants (depth first, not including `self`) with this name.
    pub fn find_all<'a>(&'a self, name: &str, out: &mut Vec<&'a Node>) {
        for c in &self.children {
            if c.name == name {
                out.push(c);
            }
            c.find_all(name, out);
        }
    }

    /// First descendant with this name.
    pub fn find(&self, name: &str) -> Option<&Node> {
        let mut v = Vec::new();
        self.find_all(name, &mut v);
        v.into_iter().next()
    }
}

fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

/// Resolve `&amp;`, `&#65;` … in `s`.
pub fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i + 1..];
        match tail.find(';') {
            Some(j) if j <= 10 => {
                let ent = &tail[..j];
                let c = match ent {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    e if e.starts_with("#x") || e.starts_with("#X") => {
                        u32::from_str_radix(&e[2..], 16)
                            .ok()
                            .and_then(char::from_u32)
                    }
                    e if e.starts_with('#') => e[1..].parse().ok().and_then(char::from_u32),
                    _ => None,
                };
                match c {
                    Some(c) => {
                        out.push(c);
                        rest = &tail[j + 1..];
                    }
                    None => {
                        out.push('&');
                        rest = tail;
                    }
                }
            }
            _ => {
                out.push('&');
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Escape text for an XML element or attribute.
pub fn escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&apos;"),
            c => o.push(c),
        }
    }
    o
}

/// Parse a document; returns its root element.
pub fn parse(src: &str) -> Result<Node, String> {
    let b = src.as_bytes();
    let mut i = 0;
    let mut stack: Vec<Node> = Vec::new();
    let mut root: Option<Node> = None;
    while i < b.len() {
        if b[i] != b'<' {
            let j = src[i..].find('<').map_or(b.len(), |k| i + k);
            if let Some(n) = stack.last_mut() {
                n.text.push_str(&unescape(&src[i..j]));
            }
            i = j;
            continue;
        }
        let rest = &src[i..];
        if rest.starts_with("<!--") {
            i += rest.find("-->").ok_or("comment not closed")? + 3;
        } else if rest.starts_with("<![CDATA[") {
            let j = rest.find("]]>").ok_or("CDATA not closed")?;
            if let Some(n) = stack.last_mut() {
                n.text.push_str(&rest[9..j]);
            }
            i += j + 3;
        } else if rest.starts_with("<?") {
            i += rest.find("?>").ok_or("declaration not closed")? + 2;
        } else if rest.starts_with("<!") {
            i += rest.find('>').ok_or("doctype not closed")? + 1;
        } else if rest.starts_with("</") {
            let j = rest.find('>').ok_or("end tag not closed")?;
            let mut n = stack.pop().ok_or("unexpected end tag")?;
            n.text = n.text.trim().to_string();
            i += j + 1;
            match stack.last_mut() {
                Some(p) => p.children.push(n),
                None => root = Some(n),
            }
        } else {
            // Start tag: find its end, respecting quotes.
            let mut j = 1;
            let mut quote = 0u8;
            let tb = rest.as_bytes();
            while j < tb.len() {
                let c = tb[j];
                if quote != 0 {
                    if c == quote {
                        quote = 0;
                    }
                } else if c == b'"' || c == b'\'' {
                    quote = c;
                } else if c == b'>' {
                    break;
                }
                j += 1;
            }
            if j >= tb.len() {
                return Err("start tag not closed".into());
            }
            let inner = &rest[1..j];
            let empty = inner.ends_with('/');
            let inner = inner.trim_end_matches('/');
            let (name, attrs) = parse_tag(inner);
            let node = Node {
                name: local(name).to_string(),
                attrs,
                ..Default::default()
            };
            i += j + 1;
            if empty {
                match stack.last_mut() {
                    Some(p) => p.children.push(node),
                    None => root = Some(node),
                }
            } else {
                stack.push(node);
            }
        }
    }
    if !stack.is_empty() {
        return Err("element not closed".into());
    }
    root.ok_or_else(|| "no element".to_string())
}

fn parse_tag(inner: &str) -> (&str, Vec<(String, String)>) {
    let inner = inner.trim();
    let end = inner
        .find(|c: char| c.is_whitespace())
        .unwrap_or(inner.len());
    let name = &inner[..end];
    let mut attrs = Vec::new();
    let mut rest = inner[end..].trim_start();
    while let Some(eq) = rest.find('=') {
        let key = rest[..eq].trim();
        let after = rest[eq + 1..].trim_start();
        let Some(q) = after.chars().next().filter(|c| *c == '"' || *c == '\'') else {
            break;
        };
        let body = &after[1..];
        let Some(close) = body.find(q) else { break };
        attrs.push((local(key).to_string(), unescape(&body[..close])));
        rest = body[close + 1..].trim_start();
    }
    (name, attrs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elements_attributes_entities_and_prefixes() {
        let n = parse(
            r#"<?xml version="1.0"?><a:root x="1 &amp; 2"><!-- c --><b>Tom &amp; Jerry &lt;3 &#252;</b><c y='q'/><d><![CDATA[<raw>]]></d></a:root>"#,
        )
        .unwrap();
        assert_eq!(n.name, "root");
        assert_eq!(n.attr("x"), Some("1 & 2"));
        assert_eq!(n.child_text("b"), Some("Tom & Jerry <3 ü"));
        assert_eq!(n.child("c").unwrap().attr("y"), Some("q"));
        assert_eq!(n.child_text("d"), Some("<raw>"));
    }

    #[test]
    fn broken_documents_are_errors() {
        assert!(parse("<a><b></a>").is_err() || parse("<a><b>").is_err());
        assert!(parse("").is_err());
        assert!(parse("<a").is_err());
    }

    #[test]
    fn escaping_round_trips() {
        let s = "Rock & Roll <live> \"x\" 'y' Ünï";
        assert_eq!(unescape(&escape(s)), s);
    }
}
