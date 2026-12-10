//! Token ranges for YAML syntax colouring (browse B6). Block-style YAML only,
//! as produced by [`crate::browse::to_yaml`]; anything unexpected stays plain.

use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum YamlToken {
    Key,
    String,
    Number,
    /// `true`, `false`, `null`, `~`.
    Literal,
    /// `-`, `:`, `|`, `>`, `{}`, `[]`.
    Punct,
    Comment,
}

/// Sorted, non-overlapping byte ranges.
pub fn yaml_tokens(text: &str) -> Vec<(Range<usize>, YamlToken)> {
    let mut out = Vec::new();
    // Indent of the line that opened a block scalar (`key: |`).
    let mut block: Option<usize> = None;
    // Quote char of a quoted scalar that continues on the next line.
    let mut quote: Option<char> = None;
    let mut off = 0;
    for line in text.split_inclusive('\n') {
        let start = off;
        off += line.len();
        let body = line.trim_end_matches(['\n', '\r']);
        let indent = body.len() - body.trim_start_matches(' ').len();
        let blank = body.trim().is_empty();

        if let Some(q) = quote {
            let end = match closing_quote(&body[indent..], q, 0) {
                Some(e) => {
                    quote = None;
                    indent + e
                }
                None => body.len(),
            };
            if end > indent {
                out.push((start + indent..start + end, YamlToken::String));
            }
            continue;
        }
        if let Some(b) = block {
            if blank || indent > b {
                if !blank {
                    out.push((start + indent..start + body.len(), YamlToken::String));
                }
                continue;
            }
            block = None;
        }

        let mut i = indent;
        while body[i..].starts_with("- ") || &body[i..] == "-" {
            out.push((start + i..start + i + 1, YamlToken::Punct));
            i = (i + 2).min(body.len());
        }
        let rest = &body[i..];
        if rest.starts_with('#') {
            out.push((start + i..start + body.len(), YamlToken::Comment));
            continue;
        }
        let mut v = i;
        if let Some(k) = key_len(rest) {
            out.push((start + i..start + i + k, YamlToken::Key));
            out.push((start + i + k..start + i + k + 1, YamlToken::Punct));
            v = i + k + 1;
        }
        let val = body[v..].trim();
        if val.is_empty() {
            continue;
        }
        let vs = v + (body[v..].len() - body[v..].trim_start().len());
        let range = start + vs..start + vs + val.len();
        let first = val.chars().next().unwrap_or(' ');
        if first == '"' || first == '\'' {
            if closing_quote(val, first, 1).is_none() {
                quote = Some(first);
            }
            out.push((range, YamlToken::String));
        } else if is_block_indicator(val) {
            out.push((range, YamlToken::Punct));
            block = Some(indent);
        } else {
            out.push((range, scalar(val)));
        }
    }
    out
}

/// Length of a mapping key at the start of `s`, if the line is `key: …` or `key:`.
fn key_len(s: &str) -> Option<usize> {
    let first = s.chars().next()?;
    let end = if first == '"' || first == '\'' {
        closing_quote(s, first, 1)?
    } else {
        let colon = s
            .find(": ")
            .or_else(|| s.ends_with(':').then(|| s.len() - 1))?;
        if s[..colon].contains(['{', '[']) {
            return None;
        }
        colon
    };
    let after = &s[end..];
    (after.starts_with(": ") || after == ":").then_some(end)
}

/// Byte index just past the quote that closes a scalar starting before `from`.
fn closing_quote(s: &str, q: char, from: usize) -> Option<usize> {
    let b = s.as_bytes();
    let mut i = from;
    while i < b.len() {
        match b[i] {
            b'\\' if q == '"' => i += 2,
            c if c == q as u8 => {
                if q == '\'' && b.get(i + 1) == Some(&b'\'') {
                    i += 2;
                } else {
                    return Some(i + 1);
                }
            }
            _ => i += 1,
        }
    }
    None
}

fn is_block_indicator(v: &str) -> bool {
    let mut c = v.chars();
    matches!(c.next(), Some('|' | '>')) && c.all(|x| matches!(x, '-' | '+' | '0'..='9'))
}

fn scalar(v: &str) -> YamlToken {
    match v {
        "true" | "false" | "True" | "False" | "null" | "Null" | "~" => YamlToken::Literal,
        "{}" | "[]" => YamlToken::Punct,
        _ if is_number(v) => YamlToken::Number,
        _ => YamlToken::String,
    }
}

fn is_number(v: &str) -> bool {
    let digits = v.strip_prefix(['-', '+']).unwrap_or(v);
    digits.starts_with(|c: char| c.is_ascii_digit())
        && (digits.parse::<f64>().is_ok() || digits.parse::<i128>().is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use YamlToken::*;

    fn tokens(text: &str) -> Vec<(&str, YamlToken)> {
        yaml_tokens(text)
            .into_iter()
            .map(|(r, k)| (&text[r], k))
            .collect()
    }

    #[test]
    fn keys_scalars_and_lists() {
        let y = "apiVersion: v1\nmetadata:\n  name: api\n  replicas: 3\n  ok: true\n  \"a: b\": x\n  ports:\n  - containerPort: 8080\n  - http://x\n  labels: {}\n";
        assert_eq!(
            tokens(y),
            vec![
                ("apiVersion", Key),
                (":", Punct),
                ("v1", String),
                ("metadata", Key),
                (":", Punct),
                ("name", Key),
                (":", Punct),
                ("api", String),
                ("replicas", Key),
                (":", Punct),
                ("3", Number),
                ("ok", Key),
                (":", Punct),
                ("true", Literal),
                ("\"a: b\"", Key),
                (":", Punct),
                ("x", String),
                ("ports", Key),
                (":", Punct),
                ("-", Punct),
                ("containerPort", Key),
                (":", Punct),
                ("8080", Number),
                ("-", Punct),
                ("http://x", String),
                ("labels", Key),
                (":", Punct),
                ("{}", Punct),
            ]
        );
    }

    #[test]
    fn block_scalars_are_strings() {
        let y = "data:\n  conf: |-\n    a: 1\n\n    b: 2\n  next: 1\n";
        assert_eq!(
            tokens(y),
            vec![
                ("data", Key),
                (":", Punct),
                ("conf", Key),
                (":", Punct),
                ("|-", Punct),
                ("a: 1", String),
                ("b: 2", String),
                ("next", Key),
                (":", Punct),
                ("1", Number),
            ]
        );
    }

    #[test]
    fn multiline_quoted_strings() {
        let y = "k: \"one\n  two: x\"\nz: 1\n";
        assert_eq!(
            tokens(y),
            vec![
                ("k", Key),
                (":", Punct),
                ("\"one", String),
                ("two: x\"", String),
                ("z", Key),
                (":", Punct),
                ("1", Number),
            ]
        );
    }

    #[test]
    fn ranges_are_sorted_and_disjoint() {
        let y = "a: 1\nb:\n- c: 'it''s'\n- 1.5e3\n# note\n";
        let t = yaml_tokens(y);
        assert!(t.windows(2).all(|w| w[0].0.end <= w[1].0.start));
        assert!(
            t.iter()
                .any(|(r, k)| &y[r.clone()] == "'it''s'" && *k == String)
        );
        assert!(
            t.iter()
                .any(|(r, k)| &y[r.clone()] == "1.5e3" && *k == Number)
        );
        assert!(
            t.iter()
                .any(|(r, k)| &y[r.clone()] == "# note" && *k == Comment)
        );
    }
}
