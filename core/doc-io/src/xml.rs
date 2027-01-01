//! A minimal XML pull parser for OOXML and ODF.
//!
//! Plan reference: §12.6, §12.7, §14.1.
//!
//! Hand-written because `quick-xml` is unreachable (crates.io is blocked on
//! the development network). That turns out to be an acceptable trade: OOXML
//! uses a small, well-behaved subset of XML, and owning the parser lets us
//! enforce the §14.1 security posture directly rather than hoping a
//! dependency's defaults are right.
//!
//! ## Security posture — the important part
//!
//! §14.1 requires XML parsing with "entity expansion **disabled** and no
//! external DTD fetch". This parser cannot do either, by construction:
//!
//! - **No DTD processing at all.** `<!DOCTYPE ...>` is skipped, never
//!   interpreted. That makes XXE and billion-laughs structurally impossible
//!   rather than merely disabled — there is no code path that could expand a
//!   custom entity.
//! - **Only the five predefined entities** (`&lt; &gt; &amp; &quot; &apos;`)
//!   plus numeric character references are decoded. Anything else is left as
//!   literal text rather than resolved.
//! - **Bounded nesting**, so a deeply nested document cannot exhaust the
//!   stack. The parser is iterative, not recursive, but the depth cap also
//!   protects consumers that build trees.
//!
//! ## Not a general-purpose XML parser
//!
//! No namespace resolution (OOXML prefixes are fixed in practice, so we match
//! on the qualified name), no validation, no processing-instruction semantics.
//! It reads the documents we need to read.

/// One event from the parser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// `<w:p attr="v">` — name includes the prefix. `self_closing` is true for
    /// `<w:br/>`, in which case no matching [`Event::End`] follows.
    Start {
        name: String,
        attrs: Vec<(String, String)>,
        self_closing: bool,
    },
    End {
        name: String,
    },
    /// Character data, entities already decoded.
    Text(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XmlError {
    /// Nesting deeper than the cap.
    TooDeep { cap: u16 },
    /// A tag that never closes.
    UnterminatedTag,
    /// Mismatched end tag.
    Mismatched { expected: String, found: String },
}

impl std::fmt::Display for XmlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            XmlError::TooDeep { cap } => write!(f, "XML nested deeper than {cap} elements"),
            XmlError::UnterminatedTag => write!(f, "XML tag was never closed"),
            XmlError::Mismatched { expected, found } => {
                write!(f, "expected </{expected}> but found </{found}>")
            }
        }
    }
}

impl std::error::Error for XmlError {}

/// Decode the five predefined entities and numeric character references.
///
/// Deliberately does **not** consult any entity table: an unknown `&foo;` is
/// left verbatim. That is what makes entity-expansion attacks impossible here.
pub fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] != b'&' {
            // Copy the char, not the byte, to stay UTF-8 correct.
            let ch = s[i..].chars().next().unwrap_or('\u{FFFD}');
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }
        // Find the terminating ';' within a sane window; an unterminated '&'
        // is literal text, which is common in sloppy real-world files.
        let end = s[i..]
            .char_indices()
            .take(12)
            .find(|(_, c)| *c == ';')
            .map(|(off, _)| i + off);

        match end {
            Some(semi) => {
                let name = &s[i + 1..semi];
                let replacement = match name {
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "amp" => Some('&'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    _ if name.starts_with("#x") || name.starts_with("#X") => {
                        u32::from_str_radix(&name[2..], 16)
                            .ok()
                            .and_then(char::from_u32)
                    }
                    _ if name.starts_with('#') => {
                        name[1..].parse::<u32>().ok().and_then(char::from_u32)
                    }
                    // Any other entity is NOT resolved. See the module docs.
                    _ => None,
                };
                match replacement {
                    Some(c) => {
                        out.push(c);
                        i = semi + 1;
                    }
                    None => {
                        out.push('&');
                        i += 1;
                    }
                }
            }
            None => {
                out.push('&');
                i += 1;
            }
        }
    }
    out
}

/// Escape text for inclusion in XML content or an attribute value.
///
/// Used on the write path. `<`, `>` and `&` are mandatory; quotes are escaped
/// too so the same function is safe for attributes.
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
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
    out
}

/// Pull parser over an XML document.
pub struct XmlReader<'a> {
    input: &'a str,
    pos: usize,
    depth: u16,
    max_depth: u16,
    /// Open element names, so mismatched end tags are detectable.
    stack: Vec<String>,
}

impl<'a> XmlReader<'a> {
    pub fn new(input: &'a str) -> Self {
        Self {
            input,
            pos: 0,
            depth: 0,
            max_depth: 256,
            stack: Vec::new(),
        }
    }

    pub fn with_max_depth(mut self, max_depth: u16) -> Self {
        self.max_depth = max_depth;
        self
    }

    /// Report an error and consume the rest of the input.
    ///
    /// Without this, a caller looping on `next_event` spins forever: an error
    /// return that leaves `pos` unchanged means the next call re-reads the
    /// same bytes and fails identically. An unparseable document has no
    /// sensible recovery point, so stopping is the honest answer.
    fn fail(&mut self, e: XmlError) -> std::result::Result<Event, XmlError> {
        self.pos = self.input.len();
        Err(e)
    }

    /// Current nesting depth.
    pub fn depth(&self) -> u16 {
        self.depth
    }

    /// Next event, or `None` at end of input.
    pub fn next_event(&mut self) -> Option<std::result::Result<Event, XmlError>> {
        loop {
            if self.pos >= self.input.len() {
                return None;
            }
            let rest = &self.input[self.pos..];

            if let Some(stripped) = rest.strip_prefix('<') {
                // --- comments, CDATA, declarations, DTD ---
                if stripped.starts_with("!--") {
                    match rest.find("-->") {
                        Some(end) => {
                            self.pos += end + 3;
                            continue;
                        }
                        None => return Some(self.fail(XmlError::UnterminatedTag)),
                    }
                }
                if stripped.starts_with("![CDATA[") {
                    let body_start = self.pos + 9;
                    match self.input[body_start..].find("]]>") {
                        Some(end) => {
                            let text = &self.input[body_start..body_start + end];
                            self.pos = body_start + end + 3;
                            // CDATA is literal: no entity decoding.
                            return Some(Ok(Event::Text(text.to_string())));
                        }
                        None => return Some(self.fail(XmlError::UnterminatedTag)),
                    }
                }
                if stripped.starts_with('?') {
                    // `<?xml ... ?>` — skipped, we do not need the declaration.
                    match rest.find("?>") {
                        Some(end) => {
                            self.pos += end + 2;
                            continue;
                        }
                        None => return Some(self.fail(XmlError::UnterminatedTag)),
                    }
                }
                if stripped.starts_with('!') {
                    // A DOCTYPE. Skipped wholesale, INCLUDING any internal
                    // subset, so no entity declaration is ever read. This is
                    // the XXE / billion-laughs defence (§14.1).
                    return Some(self.skip_doctype());
                }

                // --- end tag ---
                if let Some(after) = stripped.strip_prefix('/') {
                    let close = after.find('>').map(|o| o + self.pos + 2);
                    match close {
                        Some(end) => {
                            let name = self.input[self.pos + 2..end].trim().to_string();
                            self.pos = end + 1;
                            self.depth = self.depth.saturating_sub(1);
                            match self.stack.pop() {
                                Some(open) if open != name => {
                                    return Some(self.fail(XmlError::Mismatched {
                                        expected: open,
                                        found: name,
                                    }));
                                }
                                _ => {}
                            }
                            return Some(Ok(Event::End { name }));
                        }
                        None => return Some(self.fail(XmlError::UnterminatedTag)),
                    }
                }

                // --- start tag ---
                let close = match rest.find('>') {
                    Some(o) => self.pos + o,
                    None => return Some(self.fail(XmlError::UnterminatedTag)),
                };
                let inner = &self.input[self.pos + 1..close];
                let self_closing = inner.ends_with('/');
                let inner = inner.strip_suffix('/').unwrap_or(inner);

                let mut parts = inner.splitn(2, |c: char| c.is_ascii_whitespace());
                let name = parts.next().unwrap_or("").to_string();
                let attrs = parts.next().map(parse_attrs).unwrap_or_default();

                self.pos = close + 1;
                if !self_closing {
                    self.depth += 1;
                    if self.depth > self.max_depth {
                        return Some(self.fail(XmlError::TooDeep {
                            cap: self.max_depth,
                        }));
                    }
                    self.stack.push(name.clone());
                }
                return Some(Ok(Event::Start {
                    name,
                    attrs,
                    self_closing,
                }));
            }

            // --- text ---
            let end = rest
                .find('<')
                .map(|o| self.pos + o)
                .unwrap_or(self.input.len());
            let raw = &self.input[self.pos..end];
            self.pos = end;
            // Whitespace-only runs between elements are structural noise in
            // OOXML; skipping them keeps consumers simple.
            if raw.trim().is_empty() {
                continue;
            }
            return Some(Ok(Event::Text(decode_entities(raw))));
        }
    }

    /// Skip `<!DOCTYPE ...>`, including a bracketed internal subset.
    fn skip_doctype(&mut self) -> std::result::Result<Event, XmlError> {
        let rest = &self.input[self.pos..];
        // If there is an internal subset, it must be skipped as a unit or the
        // closing '>' of an entity declaration would end the DOCTYPE early.
        if let Some(open) = rest.find('[') {
            if let Some(close_rel) = rest[open..].find(']') {
                let after = open + close_rel;
                match rest[after..].find('>') {
                    Some(gt) => {
                        self.pos += after + gt + 1;
                        // Report as text so callers see *something* happened,
                        // but with no content: nothing was interpreted.
                        return Ok(Event::Text(String::new()));
                    }
                    None => return self.fail(XmlError::UnterminatedTag),
                }
            }
        }
        match rest.find('>') {
            Some(gt) => {
                self.pos += gt + 1;
                Ok(Event::Text(String::new()))
            }
            None => self.fail(XmlError::UnterminatedTag),
        }
    }
}

fn parse_attrs(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let bytes = s.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let name_start = i;
        while i < bytes.len() && bytes[i] != b'=' && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let name = s[name_start..i].to_string();

        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            // A valueless attribute. Not legal XML, but present in the wild;
            // record it rather than discarding the element.
            if !name.is_empty() {
                out.push((name, String::new()));
            }
            continue;
        }
        i += 1; // '='
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }

        let quote = bytes[i];
        if quote == b'"' || quote == b'\'' {
            i += 1;
            let val_start = i;
            while i < bytes.len() && bytes[i] != quote {
                i += 1;
            }
            let value = decode_entities(&s[val_start..i.min(s.len())]);
            i = (i + 1).min(bytes.len());
            out.push((name, value));
        } else {
            // Unquoted value; read to whitespace.
            let val_start = i;
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            out.push((name, decode_entities(&s[val_start..i])));
        }
    }
    out
}

/// Convenience: concatenate the text of every element whose qualified name
/// matches `tag`. This is exactly what DOCX text extraction needs (`w:t`) and
/// what XLSX shared strings need (`t`).
pub fn collect_text_of(xml: &str, tag: &str) -> String {
    let mut reader = XmlReader::new(xml);
    let mut out = String::new();
    let mut inside = false;

    while let Some(ev) = reader.next_event() {
        match ev {
            Ok(Event::Start {
                name, self_closing, ..
            }) => {
                if name == tag && !self_closing {
                    inside = true;
                }
            }
            Ok(Event::End { name }) => {
                if name == tag {
                    inside = false;
                }
            }
            Ok(Event::Text(t)) if inside => out.push_str(&t),
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn events(xml: &str) -> Vec<Event> {
        let mut r = XmlReader::new(xml);
        let mut out = Vec::new();
        while let Some(ev) = r.next_event() {
            if let Ok(e) = ev {
                out.push(e);
            }
        }
        out
    }

    #[test]
    fn parses_a_simple_element_with_text() {
        let evs = events("<a>hello</a>");
        assert_eq!(
            evs,
            vec![
                Event::Start {
                    name: "a".into(),
                    attrs: vec![],
                    self_closing: false
                },
                Event::Text("hello".into()),
                Event::End { name: "a".into() },
            ]
        );
    }

    #[test]
    fn parses_attributes_with_both_quote_styles() {
        let evs = events(r#"<w:t xml:space="preserve" x='1'>hi</w:t>"#);
        match &evs[0] {
            Event::Start { name, attrs, .. } => {
                assert_eq!(name, "w:t");
                assert_eq!(attrs[0], ("xml:space".into(), "preserve".into()));
                assert_eq!(attrs[1], ("x".into(), "1".into()));
            }
            other => panic!("expected Start, got {other:?}"),
        }
    }

    #[test]
    fn self_closing_elements_emit_no_end() {
        let evs = events("<w:br/><w:t>x</w:t>");
        assert_eq!(
            evs[0],
            Event::Start {
                name: "w:br".into(),
                attrs: vec![],
                self_closing: true
            }
        );
        assert!(matches!(&evs[1], Event::Start { name, .. } if name == "w:t"));
    }

    #[test]
    fn skips_the_xml_declaration_and_comments() {
        let evs = events("<?xml version=\"1.0\"?><!-- note --><a>x</a>");
        assert_eq!(evs.len(), 3, "declaration and comment produce no events");
        assert!(matches!(&evs[0], Event::Start { name, .. } if name == "a"));
    }

    #[test]
    fn cdata_is_literal() {
        let evs = events("<a><![CDATA[<not-a-tag> & raw]]></a>");
        assert_eq!(evs[1], Event::Text("<not-a-tag> & raw".into()));
    }

    #[test]
    fn decodes_the_five_predefined_entities() {
        assert_eq!(
            decode_entities("a&lt;b&gt;c&amp;d&quot;e&apos;f"),
            "a<b>c&d\"e'f"
        );
    }

    #[test]
    fn decodes_numeric_character_references() {
        assert_eq!(decode_entities("&#65;&#x42;&#x20AC;"), "AB\u{20AC}");
    }

    #[test]
    fn leaves_unknown_entities_literal_rather_than_expanding() {
        // This is the XXE / billion-laughs defence: a custom entity is never
        // resolved, so it cannot expand into anything.
        assert_eq!(decode_entities("&xxe;"), "&xxe;");
        assert_eq!(decode_entities("&lol1;&lol2;"), "&lol1;&lol2;");
    }

    #[test]
    fn unterminated_ampersand_is_literal() {
        assert_eq!(decode_entities("a & b"), "a & b");
        assert_eq!(decode_entities("100% &"), "100% &");
    }

    #[test]
    fn doctype_with_an_internal_subset_is_skipped_entirely() {
        // A billion-laughs payload. The entity declarations must never be
        // read, and the document body must still parse.
        let xml = concat!(
            r#"<?xml version="1.0"?>"#,
            r#"<!DOCTYPE lolz [ <!ENTITY lol "lol">"#,
            r#" <!ENTITY lol2 "&lol;&lol;&lol;&lol;"> ]>"#,
            r#"<a>&lol2;</a>"#
        );
        let evs = events(xml);
        // The body parses, and the entity is NOT expanded.
        let text: String = evs
            .iter()
            .filter_map(|e| match e {
                Event::Text(t) => Some(t.clone()),
                _ => None,
            })
            .collect();
        assert!(
            text.contains("&lol2;"),
            "entity must stay literal, got {text:?}"
        );
        assert!(!text.contains("lollollol"), "entity must not expand");
    }

    #[test]
    fn external_entity_declaration_is_not_fetched_or_expanded() {
        let xml = concat!(
            r#"<!DOCTYPE foo [ <!ENTITY xxe SYSTEM "file:///etc/passwd"> ]>"#,
            r#"<a>&xxe;</a>"#
        );
        let evs = events(xml);
        let text: String = evs
            .iter()
            .filter_map(|e| match e {
                Event::Text(t) => Some(t.clone()),
                _ => None,
            })
            .collect();
        assert!(text.contains("&xxe;"), "must remain literal, got {text:?}");
    }

    #[test]
    fn depth_cap_is_enforced() {
        let deep: String = (0..300).map(|_| "<a>").collect();
        let mut r = XmlReader::new(&deep).with_max_depth(64);
        let mut hit = false;
        while let Some(ev) = r.next_event() {
            if matches!(ev, Err(XmlError::TooDeep { .. })) {
                hit = true;
                break;
            }
        }
        assert!(hit, "deep nesting must be reported");
    }

    #[test]
    fn mismatched_end_tag_is_reported() {
        let mut r = XmlReader::new("<a><b></a>");
        let mut saw = false;
        while let Some(ev) = r.next_event() {
            if matches!(ev, Err(XmlError::Mismatched { .. })) {
                saw = true;
            }
        }
        assert!(saw);
    }

    #[test]
    fn whitespace_between_elements_is_not_reported_as_text() {
        let evs = events("<a>\n  <b>x</b>\n</a>");
        let texts: Vec<_> = evs.iter().filter(|e| matches!(e, Event::Text(_))).collect();
        assert_eq!(texts.len(), 1, "only the real text should appear");
    }

    #[test]
    fn collects_text_of_a_tag_across_a_document() {
        let xml = "<w:body><w:p><w:r><w:t>Hello </w:t></w:r>\
                   <w:r><w:t>world</w:t></w:r></w:p></w:body>";
        assert_eq!(collect_text_of(xml, "w:t"), "Hello world");
    }

    #[test]
    fn escape_round_trips_through_decode() {
        for s in ["a<b>c", "quote\"and'apos", "amp & amp", "plain text", ""] {
            assert_eq!(decode_entities(&escape(s)), s, "failed for {s:?}");
        }
    }

    #[test]
    fn malformed_input_never_panics() {
        let cases = [
            "<",
            "<a",
            "<a>",
            "</a>",
            "<!--",
            "<![CDATA[",
            "<?xml",
            "<!DOCTYPE",
            "<a b=>",
            "<a b='unclosed>",
            "&#xZZZZ;",
            "&#99999999999;",
            "<a></b></c>",
        ];
        for c in cases {
            let mut r = XmlReader::new(c);
            let mut guard = 0;
            while let Some(_ev) = r.next_event() {
                guard += 1;
                assert!(guard < 10_000, "parser failed to terminate on {c:?}");
            }
            let _ = decode_entities(c);
        }
    }

    #[test]
    fn utf8_text_survives() {
        let evs = events("<a>नमस्ते こんにちは café</a>");
        assert_eq!(evs[1], Event::Text("नमस्ते こんにちは café".into()));
    }
}
