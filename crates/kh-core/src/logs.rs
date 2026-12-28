//! Pod log lines ([logs spec](../../../intent/logs/spec.md) L7–L10): API timestamps,
//! JSON detection with level, message and time, and level words in plain lines.

use std::ops::Range;

use serde_json::{Map, Value};

use crate::yaml_syntax::YamlToken;

/// L10: the level chips. Trace counts as Debug; fatal, panic and critical as Error.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Level {
    Error,
    Warn,
    Info,
    Debug,
}

impl Level {
    pub const ALL: [Level; 4] = [Level::Error, Level::Warn, Level::Info, Level::Debug];

    pub fn label(self) -> &'static str {
        match self {
            Level::Error => "Error",
            Level::Warn => "Warn",
            Level::Info => "Info",
            Level::Debug => "Debug",
        }
    }

    /// The short badge text.
    pub fn short(self) -> &'static str {
        match self {
            Level::Error => "ERR",
            Level::Warn => "WRN",
            Level::Info => "INF",
            Level::Debug => "DBG",
        }
    }

    fn from_word(w: &str) -> Option<Level> {
        match w.to_ascii_lowercase().as_str() {
            "error" | "err" | "fatal" | "panic" | "critical" | "crit" | "emergency" | "emerg"
            | "alert" | "severe" => Some(Level::Error),
            "warn" | "warning" => Some(Level::Warn),
            "info" | "information" | "informational" | "notice" => Some(Level::Info),
            "debug" | "trace" | "verbose" | "fine" | "finer" | "finest" => Some(Level::Debug),
            _ => None,
        }
    }

    /// pino/bunyan numeric levels.
    fn from_number(n: f64) -> Option<Level> {
        match n as i64 {
            50.. => Some(Level::Error),
            40..50 => Some(Level::Warn),
            30..40 => Some(Level::Info),
            0..30 => Some(Level::Debug),
            _ => None,
        }
    }
}

/// One parsed line. `raw` is the line as the container wrote it, without the API timestamp.
#[derive(Clone, Debug, PartialEq)]
pub struct LogLine {
    /// L7, L8: Unix milliseconds, from the JSON's own time if it has one, else the API's.
    pub time: Option<i64>,
    pub level: Option<Level>,
    /// The message for JSON lines; the whole line for plain ones.
    pub message: String,
    /// L8: the other JSON fields, as `key` and compact value.
    pub fields: Vec<(String, String)>,
    pub json: bool,
    pub raw: String,
}

const MESSAGE_KEYS: [&str; 5] = ["msg", "message", "log", "@message", "event"];
const LEVEL_KEYS: [&str; 5] = ["level", "lvl", "severity", "levelname", "log.level"];
const TIME_KEYS: [&str; 5] = ["time", "ts", "timestamp", "@timestamp", "t"];

/// Parses a line fetched with `timestamps=true` (`<RFC 3339> <content>`).
pub fn parse_line(line: &str) -> LogLine {
    let line = line.strip_suffix('\r').unwrap_or(line);
    let (api_time, content) = match line.split_once(' ') {
        Some((ts, rest)) => match parse_rfc3339_millis(ts) {
            Some(ms) => (Some(ms), rest),
            None => (None, line),
        },
        None => match parse_rfc3339_millis(line) {
            Some(ms) => (Some(ms), ""),
            None => (None, line),
        },
    };
    let mut out = parse_content(content);
    if out.time.is_none() {
        out.time = api_time;
    }
    out
}

/// Parses the container's own text: JSON object (L8) or plain (L9).
pub fn parse_content(content: &str) -> LogLine {
    if let Some(map) = json_object(content) {
        return parse_json(map, content);
    }
    LogLine {
        time: None,
        level: plain_level(content),
        message: content.to_string(),
        fields: Vec::new(),
        json: false,
        raw: content.to_string(),
    }
}

fn parse_json(mut map: Map<String, Value>, raw: &str) -> LogLine {
    let message = take_first(&mut map, &MESSAGE_KEYS, |v| v.as_str().map(str::to_string));
    let level = take_first(&mut map, &LEVEL_KEYS, |v| match v {
        Value::String(s) => Level::from_word(s.trim()),
        Value::Number(n) => n.as_f64().and_then(Level::from_number),
        _ => None,
    })
    .or_else(|| {
        // ECS: {"log": {"level": "info"}}.
        let lvl = map
            .get("log")?
            .get("level")?
            .as_str()
            .and_then(Level::from_word)?;
        if let Some(Value::Object(log)) = map.get_mut("log") {
            log.remove("level");
            if log.is_empty() {
                map.remove("log");
            }
        }
        Some(lvl)
    });
    let time = take_first(&mut map, &TIME_KEYS, json_time);
    let fields = map
        .into_iter()
        .map(|(k, v)| {
            let v = match v {
                Value::String(s) => s,
                other => other.to_string(),
            };
            (k, v)
        })
        .collect();
    LogLine {
        time,
        level,
        message: message.unwrap_or_default(),
        fields,
        json: true,
        raw: raw.to_string(),
    }
}

/// The first key in `keys` whose value `f` accepts; that key is removed from `map`.
fn take_first<T>(
    map: &mut Map<String, Value>,
    keys: &[&str],
    f: impl Fn(&Value) -> Option<T>,
) -> Option<T> {
    for k in keys {
        if let Some(t) = map.get(*k).and_then(&f) {
            map.remove(*k);
            return Some(t);
        }
    }
    None
}

/// A JSON time: an RFC 3339 string, or epoch seconds, milliseconds or nanoseconds.
fn json_time(v: &Value) -> Option<i64> {
    match v {
        Value::String(s) => parse_rfc3339_millis(s),
        Value::Number(n) => {
            let f = n.as_f64()?;
            let ms = if f > 1e17 {
                f / 1e6
            } else if f > 1e12 {
                f
            } else if f > 1e8 {
                f * 1e3
            } else {
                return None;
            };
            Some(ms as i64)
        }
        _ => None,
    }
}

/// L9: a level word among the first few words (`ERROR`, `[warn]`, `level=info`), or a
/// klog prefix (`E1210 14:10:53.123456 …`).
fn plain_level(s: &str) -> Option<Level> {
    let s = s.trim_start();
    let b = s.as_bytes();
    if b.len() > 5
        && matches!(b[0], b'E' | b'W' | b'I' | b'F')
        && b[1..5].iter().all(u8::is_ascii_digit)
    {
        return Some(match b[0] {
            b'E' | b'F' => Level::Error,
            b'W' => Level::Warn,
            _ => Level::Info,
        });
    }
    s.split(|c: char| {
        c.is_whitespace() || matches!(c, '[' | ']' | '(' | ')' | '|' | ',' | ':' | '=')
    })
    .filter(|w| !w.is_empty())
    .take(6)
    .find_map(|w| {
        // Only shouted or exact lower-case words count, so "Information about…" doesn't.
        let w = w.trim_matches(|c: char| !c.is_ascii_alphabetic());
        let upper = w.chars().all(|c| c.is_ascii_uppercase());
        let lower = w.chars().all(|c| c.is_ascii_lowercase());
        (upper || lower).then(|| Level::from_word(w)).flatten()
    })
}

/// RFC 3339 with optional fraction and offset (`Z`, `+07:00`, `+0700`) to Unix milliseconds.
/// A missing offset is read as UTC.
pub fn parse_rfc3339_millis(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b'T' | b' ') {
        return None;
    }
    let secs = crate::browse::parse_time(&format!("{}T{}Z", &s[..10], &s[11..19]))?;
    let mut rest = &s[19..];
    let mut millis = 0;
    if let Some(frac) = rest.strip_prefix('.') {
        let digits = frac.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            return None;
        }
        let ms: String = frac[..digits]
            .chars()
            .chain("000".chars())
            .take(3)
            .collect();
        millis = ms.parse::<i64>().ok()?;
        rest = &frac[digits..];
    }
    let offset = match rest {
        "" | "Z" | "z" => 0,
        o if o.len() >= 5 && matches!(&o[..1], "+" | "-") => {
            let digits: String = o[1..].chars().filter(char::is_ascii_digit).collect();
            if digits.len() != 4 {
                return None;
            }
            let h: i64 = digits[..2].parse().ok()?;
            let m: i64 = digits[2..].parse().ok()?;
            let sign = if o.starts_with('-') { -1 } else { 1 };
            sign * (h * 3600 + m * 60)
        }
        _ => return None,
    };
    Some((secs - offset) * 1000 + millis)
}

/// L8: a JSON line as pretty JSON, for the inspector.
pub fn pretty_json(raw: &str) -> Option<String> {
    serde_json::to_string_pretty(&json_object(raw)?).ok()
}

/// L8: a line that's a JSON object, also when it escapes bytes as `\xHH` like nginx and
/// Kong do, which strict JSON doesn't allow.
fn json_object(line: &str) -> Option<Map<String, Value>> {
    let trimmed = line.trim();
    if !trimmed.starts_with('{') {
        return None;
    }
    let parse = |s: &str| match serde_json::from_str::<Value>(s) {
        Ok(Value::Object(map)) => Some(map),
        _ => None,
    };
    parse(trimmed).or_else(|| {
        trimmed
            .contains("\\x")
            .then(|| hex_escapes_to_unicode(trimmed))
            .and_then(|s| parse(&s))
    })
}

/// `\xHH` → `\u00HH`, leaving escaped backslashes (`\\x`) alone.
fn hex_escapes_to_unicode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 16);
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.peek() {
            Some('x') => {
                let mut ahead = chars.clone();
                ahead.next();
                let hex: String = ahead.by_ref().take(2).collect();
                if hex.len() == 2 && hex.chars().all(|h| h.is_ascii_hexdigit()) {
                    out.push_str("\\u00");
                    out.push_str(&hex);
                    chars = ahead;
                } else {
                    out.push(c);
                }
            }
            Some(_) => {
                // Any other escape, including `\\`, passes through whole.
                out.push(c);
                out.extend(chars.next());
            }
            None => out.push(c),
        }
    }
    out
}

/// Syntax tokens for JSON, reusing the YAML colours (keys, strings, numbers,
/// literals, punctuation).
pub fn json_tokens(text: &str) -> Vec<(Range<usize>, YamlToken)> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'"' => {
                let start = i;
                i += 1;
                // A string can't span lines, so an unclosed one (while editing) ends there.
                while i < b.len() && !matches!(b[i], b'"' | b'\n') {
                    i += if b[i] == b'\\' && b.get(i + 1) != Some(&b'\n') {
                        2
                    } else {
                        1
                    };
                }
                i = i.min(b.len());
                if b.get(i) == Some(&b'"') {
                    i += 1;
                }
                let next = text[i..].trim_start_matches([' ', '\t']);
                let kind = if next.starts_with(':') {
                    YamlToken::Key
                } else {
                    YamlToken::String
                };
                out.push((start..i, kind));
            }
            b'-' | b'0'..=b'9' => {
                let start = i;
                while i < b.len() && matches!(b[i], b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9')
                {
                    i += 1;
                }
                out.push((start..i, YamlToken::Number));
            }
            b't' | b'f' | b'n' => {
                let word = ["true", "false", "null"]
                    .into_iter()
                    .find(|w| text[i..].starts_with(w));
                match word {
                    Some(w) => {
                        out.push((i..i + w.len(), YamlToken::Literal));
                        i += w.len();
                    }
                    None => i += 1,
                }
            }
            b'{' | b'}' | b'[' | b']' | b':' | b',' => {
                out.push((i..i + 1, YamlToken::Punct));
                i += 1;
            }
            _ => i += 1,
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: &str = "2026-12-10T14:10:53.123456789Z";
    const T_MS: i64 = 1_796_911_853_123;

    #[test]
    fn api_timestamp_is_split_off() {
        let l = parse_line(&format!("{T} hello world"));
        assert_eq!(l.time, Some(T_MS));
        assert_eq!(l.raw, "hello world");
        assert_eq!(l.message, "hello world");
        assert!(!l.json);
    }

    #[test]
    fn line_without_timestamp_is_kept_whole() {
        let l = parse_line("not-a-time hello");
        assert_eq!(l.time, None);
        assert_eq!(l.raw, "not-a-time hello");
    }

    #[test]
    fn json_line_gets_level_message_fields() {
        let l = parse_line(&format!(
            r#"{T} {{"level":"error","msg":"db down","ts":"2026-12-10T21:10:50.5+07:00","retry":3,"user":{{"id":7}}}}"#
        ));
        assert!(l.json);
        assert_eq!(l.level, Some(Level::Error));
        assert_eq!(l.message, "db down");
        // The JSON's own time wins over the API's.
        assert_eq!(l.time, Some(1_796_911_850_500));
        assert_eq!(
            l.fields,
            vec![
                ("retry".to_string(), "3".to_string()),
                ("user".to_string(), r#"{"id":7}"#.to_string()),
            ]
        );
    }

    #[test]
    fn nginx_hex_escapes_still_read_as_json() {
        let kong = r#"{"severity":"info","status":400,"uri":"/kong_error_handler","request":"\x00\xA4\xFFSMBr\x00","path":"C:\\x41"}"#;
        let l = parse_content(kong);
        assert!(l.json, "should be JSON");
        assert_eq!(l.level, Some(Level::Info));
        let req = l
            .fields
            .iter()
            .find(|(k, _)| k == "request")
            .map(|(_, v)| v);
        assert_eq!(req.map(String::as_str), Some("\u{0}¤ÿSMBr\u{0}"));
        // An escaped backslash before x isn't a hex escape.
        let path = l.fields.iter().find(|(k, _)| k == "path").map(|(_, v)| v);
        assert_eq!(path.map(String::as_str), Some("C:\\x41"));
        assert!(pretty_json(kong).is_some());
        assert!(!parse_content(r#"{"a":"\xZZ"}"#).json);
    }

    #[test]
    fn json_key_variants() {
        let gcp = parse_content(r#"{"severity":"WARNING","message":"slow"}"#);
        assert_eq!(
            (gcp.level, gcp.message.as_str()),
            (Some(Level::Warn), "slow")
        );
        let pino = parse_content(r#"{"level":30,"time":1796911853123,"msg":"up"}"#);
        assert_eq!(pino.level, Some(Level::Info));
        assert_eq!(pino.time, Some(T_MS));
        let zap = parse_content(r#"{"level":"debug","ts":1796911853.123,"msg":"x"}"#);
        assert_eq!(zap.time, Some(T_MS));
        let ecs = parse_content(r#"{"log":{"level":"error","logger":"a"},"message":"boom"}"#);
        assert_eq!(ecs.level, Some(Level::Error));
        assert_eq!(ecs.message, "boom");
        assert_eq!(
            ecs.fields,
            vec![("log".to_string(), r#"{"logger":"a"}"#.to_string())]
        );
        // A JSON array or broken JSON stays plain.
        assert!(!parse_content("[1,2]").json);
        assert!(!parse_content("{oops").json);
    }

    #[test]
    fn plain_levels() {
        let lvl = |s: &str| parse_content(s).level;
        assert_eq!(lvl("ERROR could not connect"), Some(Level::Error));
        assert_eq!(
            lvl("2026/12/10 14:10:53 [warn] 1#1: retrying"),
            Some(Level::Warn)
        );
        assert_eq!(lvl("time=x level=info msg=started"), Some(Level::Info));
        assert_eq!(
            lvl("E1210 14:10:53.123456 1 main.go:10] failed"),
            Some(Level::Error)
        );
        assert_eq!(
            lvl("I1210 14:10:53.123456 1 main.go:10] ok"),
            Some(Level::Info)
        );
        assert_eq!(lvl("Information about the request"), None);
        assert_eq!(lvl("GET /health 200"), None);
    }

    #[test]
    fn rfc3339_variants() {
        assert_eq!(
            parse_rfc3339_millis("2026-12-10T14:10:53Z"),
            Some(T_MS - 123)
        );
        assert_eq!(parse_rfc3339_millis("2026-12-10 14:10:53.123"), Some(T_MS));
        assert_eq!(
            parse_rfc3339_millis("2026-12-10T21:10:53.123+0700"),
            Some(T_MS)
        );
        assert_eq!(
            parse_rfc3339_millis("2026-12-10T09:10:53.123-05:00"),
            Some(T_MS)
        );
        assert_eq!(parse_rfc3339_millis("yesterday"), None);
    }

    #[test]
    fn json_tokens_mark_keys_and_values() {
        let text = pretty_json(r#"{"a":"x","n":-1.5,"ok":true}"#).unwrap();
        let toks = json_tokens(&text);
        let of = |kind| {
            toks.iter()
                .filter(|(_, k)| *k == kind)
                .map(|(r, _)| &text[r.clone()])
                .collect::<Vec<_>>()
        };
        assert_eq!(of(YamlToken::Key), vec![r#""a""#, r#""n""#, r#""ok""#]);
        assert_eq!(of(YamlToken::String), vec![r#""x""#]);
        assert_eq!(of(YamlToken::Number), vec!["-1.5"]);
        assert_eq!(of(YamlToken::Literal), vec!["true"]);
    }
}
