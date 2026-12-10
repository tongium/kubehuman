//! Text helpers: case-insensitive find, snippets, ages.

use std::ops::Range;

/// Finds `needle` in `haystack`, ignoring case. Returns the byte range in `haystack`.
pub fn find_ci(haystack: &str, needle: &str) -> Option<Range<usize>> {
    let needle: Vec<char> = needle.chars().flat_map(char::to_lowercase).collect();
    if needle.is_empty() {
        return None;
    }
    for (start, _) in haystack.char_indices() {
        let mut want = needle.iter();
        let mut next = want.next();
        let mut end = start;
        for (i, c) in haystack[start..].char_indices() {
            if next.is_none() {
                break;
            }
            let mut ok = true;
            for lc in c.to_lowercase() {
                match next {
                    Some(w) if *w == lc => next = want.next(),
                    _ => {
                        ok = false;
                        break;
                    }
                }
            }
            if !ok {
                break;
            }
            end = start + i + c.len_utf8();
        }
        if next.is_none() {
            return Some(start..end);
        }
    }
    None
}

/// A short piece of text around a match.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snippet {
    pub before: String,
    pub matched: String,
    pub after: String,
}

/// Builds a one-line snippet with up to `context` characters on each side.
pub fn snippet(text: &str, range: Range<usize>, context: usize) -> Snippet {
    let one_line = |s: &str| s.replace(['\n', '\r', '\t'], " ");
    let before = &text[..range.start];
    let after = &text[range.end..];
    let before_chars = before.chars().count();
    let mut b: String = before
        .chars()
        .skip(before_chars.saturating_sub(context))
        .collect();
    if before_chars > context {
        b.insert(0, '…');
    }
    let mut a: String = after.chars().take(context).collect();
    if after.chars().count() > context {
        a.push('…');
    }
    Snippet {
        before: one_line(&b),
        matched: one_line(&text[range]),
        after: one_line(&a),
    }
}

/// Short age like `kubectl`: `45s`, `12m`, `5h`, `3d`, `2y`.
pub fn age(from_unix: i64, now_unix: i64) -> String {
    let s = (now_unix - from_unix).max(0);
    match s {
        0..60 => format!("{s}s"),
        60..3600 => format!("{}m", s / 60),
        3600..86_400 => format!("{}h", s / 3600),
        86_400..31_536_000 => format!("{}d", s / 86_400),
        _ => format!("{}y", s / 31_536_000),
    }
}

/// A duration with two units, for Jobs (B10): `45s`, `2m 10s`, `1h 5m`, `3d 4h`.
pub fn duration(secs: i64) -> String {
    let s = secs.max(0);
    let two = |big: i64, unit: &str, small: i64, small_unit: &str| {
        if small == 0 {
            format!("{big}{unit}")
        } else {
            format!("{big}{unit} {small}{small_unit}")
        }
    };
    match s {
        0..60 => format!("{s}s"),
        60..3600 => two(s / 60, "m", s % 60, "s"),
        3600..86_400 => two(s / 3600, "h", s % 3600 / 60, "m"),
        _ => two(s / 86_400, "d", s % 86_400 / 3600, "h"),
    }
}

pub fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_ignores_case() {
        assert_eq!(find_ci("Hello World", "WORLD"), Some(6..11));
        assert_eq!(find_ci("abc", "d"), None);
        assert_eq!(find_ci("abc", ""), None);
        assert_eq!(find_ci("ÄBC", "äb"), Some(0..3));
        assert_eq!(find_ci("xx", "xxx"), None);
    }

    #[test]
    fn snippet_trims_context() {
        let text = "0123456789abcdefghij";
        let r = find_ci(text, "abc").unwrap();
        let s = snippet(text, r, 3);
        assert_eq!(s.before, "…789");
        assert_eq!(s.matched, "abc");
        assert_eq!(s.after, "def…");
    }

    #[test]
    fn ages() {
        assert_eq!(age(0, 59), "59s");
        assert_eq!(age(0, 120), "2m");
        assert_eq!(age(0, 7200), "2h");
        assert_eq!(age(0, 86_400 * 3), "3d");
        assert_eq!(age(10, 0), "0s");
    }

    #[test]
    fn durations() {
        assert_eq!(duration(7), "7s");
        assert_eq!(duration(130), "2m 10s");
        assert_eq!(duration(120), "2m");
        assert_eq!(duration(3900), "1h 5m");
        assert_eq!(duration(86_400 * 3 + 4 * 3600 + 59), "3d 4h");
        assert_eq!(duration(-5), "0s");
    }
}
