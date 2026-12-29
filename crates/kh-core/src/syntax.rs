//! Which syntax an edited value is in, for its colours (manage M8). Values can be
//! secrets, so nothing here copies the text.

use std::ops::Range;

use serde::de::IgnoredAny;

use crate::yaml_syntax::{YamlToken, yaml_tokens};

/// Manage M8: the most lines and characters a value can have and still be edited inline.
pub const INLINE_LINES: usize = 12;
const INLINE_CHARS: usize = 500;

/// Manage M8: too long to edit inline.
pub fn is_long(text: &str) -> bool {
    text.lines().nth(INLINE_LINES).is_some() || text.chars().nth(INLINE_CHARS).is_some()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Syntax {
    Json,
    Yaml,
}

impl Syntax {
    /// By the key's extension.
    pub fn from_key(key: &str) -> Option<Self> {
        let (_, ext) = key.rsplit_once('.')?;
        match ext.to_ascii_lowercase().as_str() {
            "json" => Some(Self::Json),
            "yaml" | "yml" => Some(Self::Yaml),
            _ => None,
        }
    }

    /// By the text: JSON must be a whole object or array.
    pub fn from_content(text: &str) -> Option<Self> {
        // `IgnoredAny` checks the JSON without keeping any of it.
        if text.trim_start().starts_with(['{', '['])
            && serde_json::from_str::<IgnoredAny>(text).is_ok()
        {
            return Some(Self::Json);
        }
        looks_like_yaml(text).then_some(Self::Yaml)
    }
}

/// Sorted, non-overlapping byte ranges.
pub fn tokens(syntax: Syntax, text: &str) -> Vec<(Range<usize>, YamlToken)> {
    match syntax {
        Syntax::Json => crate::logs::json_tokens(text),
        Syntax::Yaml => yaml_tokens(text),
    }
}

/// Manage M4, M8: a vertical line under a parent line's indent, down its nested lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IndentGuide {
    pub parent: usize,
    /// The parent's indent, in bytes.
    pub indent: usize,
    /// The last nested line.
    pub last: usize,
}

/// One guide for each line with more-indented lines under it, whatever the indent width.
/// Blank lines don't break a guide.
pub fn indent_guides(text: &str) -> Vec<IndentGuide> {
    let mut out = Vec::new();
    // Open parents, outermost first: (line, indent).
    let mut open: Vec<(usize, usize)> = Vec::new();
    let mut last = 0;
    let mut close = |open: &mut Vec<(usize, usize)>, down_to: usize, last: usize| {
        while let Some((parent, indent)) = open.pop_if(|(_, i)| *i >= down_to) {
            if last > parent {
                out.push(IndentGuide {
                    parent,
                    indent,
                    last,
                });
            }
        }
    };
    for (n, line) in text.split('\n').enumerate() {
        let body = line.trim_start_matches([' ', '\t']);
        if body.trim_end().is_empty() {
            continue;
        }
        let indent = line.len() - body.len();
        close(&mut open, indent, last);
        open.push((n, indent));
        last = n;
    }
    close(&mut open, 0, last);
    out
}

/// Every top-level line is a key, a list item or a comment, and there are at least two
/// keys or items in all, so prose, `.properties`, INI and scripts don't count.
fn looks_like_yaml(text: &str) -> bool {
    // Most other text fails on its first line, before anything is tokenized.
    let first = text
        .lines()
        .map(str::trim_end)
        .find(|l| !l.is_empty() && !l.starts_with('#') && *l != "---");
    if !first.is_some_and(|l| l.starts_with('-') || l.contains(':')) {
        return false;
    }
    let tokens = yaml_tokens(text);
    let mut tok = 0;
    let mut start = 0;
    for line in text.split_inclusive('\n') {
        let at = start;
        start += line.len();
        let body = line.trim_end();
        if body.is_empty() || body.starts_with(' ') || body == "---" || body == "..." {
            continue;
        }
        while tok < tokens.len() && tokens[tok].0.start < at {
            tok += 1;
        }
        let structural = tokens.get(tok).is_some_and(|(r, kind)| {
            r.start == at
                && match kind {
                    YamlToken::Key => is_plain_key(&text[r.clone()]),
                    YamlToken::Punct => body == "-" || body.starts_with("- "),
                    YamlToken::Comment => true,
                    _ => false,
                }
        });
        if !structural {
            return false;
        }
    }
    let entries = tokens
        .iter()
        .filter(|(r, k)| {
            *k == YamlToken::Key || (*k == YamlToken::Punct && &text[r.clone()] == "-")
        })
        .count();
    entries >= 2
}

/// Not `def main()` or a sentence with a colon in it.
fn is_plain_key(key: &str) -> bool {
    key.starts_with(['"', '\'']) || !key.contains(|c: char| c.is_whitespace() || c == '(')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_by_lines_or_characters() {
        assert!(!is_long(""));
        assert!(!is_long(&"a\n".repeat(12)));
        assert!(is_long(&"a\n".repeat(13)));
        assert!(!is_long(&"é".repeat(500)));
        assert!(is_long(&"é".repeat(501)));
    }

    #[test]
    fn key_extension() {
        assert_eq!(Syntax::from_key("app.json"), Some(Syntax::Json));
        assert_eq!(Syntax::from_key("a.b.YAML"), Some(Syntax::Yaml));
        assert_eq!(Syntax::from_key("rules.yml"), Some(Syntax::Yaml));
        for k in ["", "json", "nginx.conf", "app.json.bak"] {
            assert_eq!(Syntax::from_key(k), None, "{k}");
        }
    }

    #[test]
    fn json_content() {
        for t in ["{}", " [1, 2]\n", "{\n  \"a\": {\"b\": null}\n}\n"] {
            assert_eq!(Syntax::from_content(t), Some(Syntax::Json), "{t}");
        }
        for t in [
            "{",
            "{{ .Values.x }}",
            "[section]\na=1",
            "\"text\"",
            "42",
            "true",
        ] {
            assert_eq!(Syntax::from_content(t), None, "{t}");
        }
    }

    #[test]
    fn yaml_content() {
        for t in [
            "a: 1\nb: 2\n",
            "# note\n---\nserver:\n  port: 80\n",
            "- a\n- b\n",
            "groups:\n- name: x\n  rules: []\n",
            "run: |\n  #!/bin/sh\n  echo hi\nnext: 1\n",
            "\"a b\": 1\nc: 2\r\n",
        ] {
            assert_eq!(Syntax::from_content(t), Some(Syntax::Yaml), "{t}");
        }
    }

    #[test]
    fn other_content() {
        for t in [
            "",
            "\n\n",
            "hello",
            "https://example.com",
            "host:8080",
            "Note: one line",
            "a.b=1\nc.d=x: y\n",
            "[main]\nkey: 1\nother: 2\n",
            "server {\n  listen 80;\n}\n",
            "#!/bin/sh\nset -e\necho a: b\n",
            "def main():\n  run()\nclass A:\n  x: int\n",
            "all: build\n\tcargo build\ntest: all\n",
            "To do: this\nAnd then: that\n",
            "-----BEGIN CERTIFICATE-----\nabc\n-----END CERTIFICATE-----\n",
        ] {
            assert_eq!(Syntax::from_content(t), None, "{t}");
        }
    }

    fn guides(text: &str) -> Vec<(usize, usize, usize)> {
        let mut g: Vec<_> = indent_guides(text)
            .iter()
            .map(|g| (g.parent, g.indent, g.last))
            .collect();
        g.sort();
        g
    }

    #[test]
    fn guides_follow_nesting() {
        // The blank line 3 stays inside; the one before `e` ends nothing early.
        let yaml = "a:\n  b:\n    c: 1\n\n    d: 2\n\ne: 3\n";
        assert_eq!(guides(yaml), [(0, 0, 4), (1, 2, 4)]);
        let list = "- a: 1\n  b: 2\n- c: 3\n";
        assert_eq!(guides(list), [(0, 0, 1)]);
    }

    #[test]
    fn guides_take_any_indent() {
        let json = "{\n    \"a\": {\n        \"b\": 1\n    }\n}";
        assert_eq!(guides(json), [(0, 0, 3), (1, 4, 2)]);
        assert_eq!(guides("{\n\t\"a\": 1\n}"), [(0, 0, 1)]);
        assert!(guides("").is_empty());
        assert!(guides("a: 1\nb: 2").is_empty());
    }

    #[test]
    fn json_tokens_while_typing() {
        // An unclosed string colours only its own line, and nothing panics on odd input.
        let t = "{\n  \"a\": \"x,\n  \"é\": 1\n}";
        let toks = tokens(Syntax::Json, t);
        assert!(
            toks.iter()
                .any(|(r, k)| &t[r.clone()] == "\"é\"" && *k == YamlToken::Key)
        );
        for t in ["\"", "\"\\", "\"\\\n1", "\"\\é", "é\"é\\\"é"] {
            for (r, _) in tokens(Syntax::Json, t) {
                assert!(t.get(r).is_some(), "{t:?}");
            }
        }
    }
}
