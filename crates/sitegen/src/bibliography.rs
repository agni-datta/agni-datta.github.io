//! Parse publication metadata while retaining exact BibTeX source for copying.
use anyhow::{Context, Result, ensure};
use biblatex::{Bibliography, RawBibliography};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) struct Parsed<'s> {
    pub(crate) entries: Bibliography,
    pub(crate) source_entries: BTreeMap<&'s str, &'s str>,
}

pub(crate) fn parse(source: &str) -> Result<Parsed<'_>> {
    let raw = RawBibliography::parse(source).context("parsing BibTeX")?;
    ensure!(
        raw.abbreviations.is_empty() && raw.preamble.is_empty(),
        "use self-contained entries in references.bib; @string and @preamble are unsupported"
    );
    let mut source_entries = BTreeMap::new();
    for entry in &raw.entries {
        let key = entry.v.key.v;
        ensure!(
            !key.is_empty()
                && !key
                    .chars()
                    .any(|ch| ch.is_whitespace() || "{}(),=\"".contains(ch)),
            "invalid citation key {key:?}"
        );
        // The parser's span stops immediately before the outer closing brace.
        let original = source
            .get(entry.span.start..=entry.span.end)
            .context("invalid BibTeX source span")?;
        ensure!(
            source_entries.insert(key, original).is_none(),
            "duplicate citation key {key}"
        );
        let mut fields = BTreeSet::new();
        for field in &entry.v.fields {
            let name = field.key.v.to_ascii_lowercase();
            ensure!(
                fields.insert(name.clone()),
                "{key}: duplicate BibTeX field {name}"
            );
            ensure!(
                name != "crossref" && name != "xdata",
                "{key}: use self-contained entries rather than {name}"
            );
        }
    }
    let entries = Bibliography::from_raw(raw).context("reading BibTeX fields")?;
    Ok(Parsed {
        entries,
        source_entries,
    })
}

/// A piece of a BibTeX entry with its highlighting class.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Token {
    /// The class suffix, or empty for whitespace and unrecognised text.
    pub(crate) kind: &'static str,
    pub(crate) text: String,
}

/// Split one entry into tokens whose texts join to the entry unchanged.
pub(crate) fn highlight(entry: &str) -> Vec<Token> {
    let mut lexer = Lexer {
        src: entry,
        pos: 0,
        tokens: Vec::new(),
    };
    lexer.entry();
    lexer.tokens
}

struct Lexer<'s> {
    src: &'s str,
    pos: usize,
    tokens: Vec<Token>,
}

impl Lexer<'_> {
    fn peek(&self) -> Option<char> {
        self.src[self.pos..].chars().next()
    }

    fn emit(&mut self, kind: &'static str, end: usize) {
        if end <= self.pos {
            return;
        }
        let text = &self.src[self.pos..end];
        match self.tokens.last_mut() {
            Some(last) if last.kind == kind => last.text.push_str(text),
            _ => self.tokens.push(Token {
                kind,
                text: text.to_owned(),
            }),
        }
        self.pos = end;
    }

    fn take_while(&mut self, kind: &'static str, keep: impl Fn(char) -> bool) {
        let rest = &self.src[self.pos..];
        let len = rest.find(|ch: char| !keep(ch)).unwrap_or(rest.len());
        self.emit(kind, self.pos + len);
    }

    fn whitespace(&mut self) {
        self.take_while("", char::is_whitespace);
    }

    fn punct(&mut self, ch: char) -> bool {
        let found = self.peek() == Some(ch);
        if found {
            self.emit("punct", self.pos + ch.len_utf8());
        }
        found
    }

    fn entry(&mut self) {
        self.take_while("type", |ch| ch == '@' || ch.is_ascii_alphabetic());
        self.whitespace();
        self.punct('{');
        self.whitespace();
        self.take_while("key", |ch| !ch.is_whitespace() && ch != ',' && ch != '}');
        loop {
            self.whitespace();
            if self.punct(',') {
                continue;
            }
            if self.punct('}') {
                break;
            }
            let Some(next) = self.peek() else { break };
            let start = self.pos;
            self.take_while("field", is_name_char);
            self.whitespace();
            if self.punct('=') {
                self.value();
            } else if self.pos == start {
                // Text that no rule recognises stays plain, so the lexer always advances.
                self.emit("", start + next.len_utf8());
            }
        }
        self.emit("", self.src.len());
    }

    fn value(&mut self) {
        loop {
            self.whitespace();
            match self.peek() {
                Some('{') => self.braced(),
                Some('"') => self.quoted(),
                Some(ch) if ch.is_ascii_digit() => {
                    self.take_while("number", |ch| ch.is_ascii_digit())
                }
                Some(ch) if ch.is_alphabetic() => self.take_while("value", is_name_char),
                _ => return,
            }
            self.whitespace();
            if !self.punct('#') {
                return;
            }
        }
    }

    /// A braced value ends at its matching brace; a backslash escapes the next character.
    fn braced(&mut self) {
        self.punct('{');
        let mut depth = 0_usize;
        let mut chars = self.src[self.pos..].char_indices();
        let mut end = self.src.len();
        while let Some((index, ch)) = chars.next() {
            match ch {
                '\\' => {
                    chars.next();
                }
                '{' => depth += 1,
                '}' if depth == 0 => {
                    end = self.pos + index;
                    break;
                }
                '}' => depth -= 1,
                _ => {}
            }
        }
        self.emit("value", end);
        self.punct('}');
    }

    /// A quoted value ends at the next unescaped quote, as in the parser.
    fn quoted(&mut self) {
        self.punct('"');
        let mut chars = self.src[self.pos..].char_indices();
        let mut end = self.src.len();
        while let Some((index, ch)) = chars.next() {
            match ch {
                '\\' => {
                    chars.next();
                }
                '"' => {
                    end = self.pos + index;
                    break;
                }
                _ => {}
            }
        }
        self.emit("value", end);
        self.punct('"');
    }
}

fn is_name_char(ch: char) -> bool {
    ch.is_alphanumeric() || "_-:.+/".contains(ch)
}

#[cfg(test)]
mod tests {
    use super::{highlight, parse};

    fn joined(entry: &str) -> String {
        highlight(entry)
            .into_iter()
            .map(|token| token.text)
            .collect()
    }

    fn kinds(entry: &str) -> Vec<(&'static str, String)> {
        highlight(entry)
            .into_iter()
            .filter(|token| !token.kind.is_empty())
            .map(|token| (token.kind, token.text))
            .collect()
    }

    #[test]
    fn highlighting_keeps_every_entry_unchanged() {
        let site = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../static/assets/bib/references.bib");
        let site = std::fs::read_to_string(site).unwrap();
        let parsed = parse(&site).unwrap();
        assert!(!parsed.source_entries.is_empty());
        for entry in parsed.source_entries.values() {
            assert_eq!(&joined(entry), entry);
        }
        for entry in [
            r#"@Misc{EPRINT:CamDat24,
  title = {{Fiat}-{Shamir} Goes Rational},
  note = "Quoted {nested \"text\"} and an @ sign",
  url = {https://example.test/a@b}
}"#,
            r"@Article {key, title = {Escaped \{braces\} and café}, month = jan # {~12}}",
            "@misc{bare, year=2024,}",
            "@misc{odd, ? = {x}, title}",
            "@misc{unfinished, title = {open",
            "",
        ] {
            assert_eq!(joined(entry), entry);
        }
    }

    #[test]
    fn highlighting_classifies_the_parts_of_an_entry() {
        let entry = "@inproceedings{CONF:Example27,\n  title = {A {CONF} paper},\n  note = \"To appear\",\n  year = 2027,\n}";
        let parts = kinds(entry);
        let expected: Vec<(&str, &str)> = vec![
            ("type", "@inproceedings"),
            ("punct", "{"),
            ("key", "CONF:Example27"),
            ("punct", ","),
            ("field", "title"),
            ("punct", "="),
            ("punct", "{"),
            ("value", "A {CONF} paper"),
            ("punct", "},"),
            ("field", "note"),
            ("punct", "="),
            ("punct", "\""),
            ("value", "To appear"),
            ("punct", "\","),
            ("field", "year"),
            ("punct", "="),
            ("number", "2027"),
            ("punct", ","),
            ("punct", "}"),
        ];
        let parts: Vec<(&str, &str)> = parts
            .iter()
            .map(|(kind, text)| (*kind, text.as_str()))
            .collect();
        assert_eq!(parts, expected);
    }

    #[test]
    fn selects_exact_entries_and_preserves_nested_fields() {
        let first = r#"@Misc{EPRINT:CamDat24,
  title = {{Fiat}-{Shamir} Goes Rational},
  note = "Quoted {nested \"text\"} and an @ sign",
  url = {https://example.test/a@b}
}"#;
        let second = r#"@Article {EPRINT:CamDat240,
  title = {A different paper with café and escaped \{braces\}}
}"#;
        let source = format!("% Source notes with @ignored{{\n{first}\n\n{second}\n");
        let result = parse(&source).unwrap().source_entries;
        assert_eq!(result.len(), 2);
        assert_eq!(result["EPRINT:CamDat24"], first);
        assert_eq!(result["EPRINT:CamDat240"], second);
        assert!(!result.contains_key("EPRINT:CamDat2"));
    }

    #[test]
    fn rejects_ambiguous_or_incomplete_entries() {
        for source in [
            "@Misc{same, title={First}}\n@Misc{same, title={Second}}",
            "@Misc{broken, title={Incomplete}",
            "@Misc{broken, title=\"Incomplete}",
            "@Misc{, title={Missing key}}",
            "@Misc{bad key, title={Invalid key}}",
            "@Misc(key, title={Parentheses})",
            "@String{venue={An external macro}}",
            "@Preamble{\"External setup\"}",
            "@Misc{duplicate, title={First}, TITLE={Second}}",
            "@Misc{child, crossref={parent}}",
            "@Misc{child, xdata={parent}}",
        ] {
            assert!(parse(source).is_err(), "accepted {source:?}");
        }
    }

    #[test]
    fn ignores_comments_and_accepts_an_empty_bibliography() {
        assert!(
            parse("% No publications yet\n")
                .unwrap()
                .source_entries
                .is_empty()
        );
        let result = parse("@Comment{Source {notes}}\n@Misc{key, year={2024}}")
            .unwrap()
            .source_entries;
        assert_eq!(result.len(), 1);
        assert!(result.contains_key("key"));
    }
}
