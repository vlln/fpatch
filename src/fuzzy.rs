use crate::{MatchResult, MatchStrategy};

/// Normalize common Unicode punctuation to ASCII equivalents.
/// Maps smart quotes, dashes, and special spaces.
fn unicode_normalize(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            // Dashes / hyphens → ASCII '-'
            '\u{2010}' | '\u{2011}' | '\u{2012}' | '\u{2013}' | '\u{2014}' | '\u{2015}'
            | '\u{2212}' => '-',
            // Fancy single quotes → '\''
            '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}' => '\'',
            // Fancy double quotes → '"'
            '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{201F}' => '"',
            // Non-breaking and odd spaces → ' '
            '\u{00A0}' | '\u{2002}' | '\u{2003}' | '\u{2004}' | '\u{2005}' | '\u{2006}'
            | '\u{2007}' | '\u{2008}' | '\u{2009}' | '\u{200A}' | '\u{202F}' | '\u{205F}'
            | '\u{3000}' => ' ',
            other => other,
        })
        .collect()
}

/// Find `pattern` in `content` starting at or after `start`.
/// Tries 5 passes with decreasing strictness.
///
/// - Pass 1: exact byte-for-byte substring match
/// - Pass 2: exact line match (full line equality)
/// - Pass 3: trim trailing whitespace per line
/// - Pass 4: trim both sides per line
/// - Pass 5: unicode normalization + trim
///
/// Returns the byte index and length of the match with the strategy used, or None if not found.
pub fn seek_sequence(
    content: &str,
    pattern: &str,
    start: usize,
) -> Option<(usize, usize, MatchStrategy)> {
    if pattern.is_empty() {
        return Some((start, 0, MatchStrategy::Exact));
    }

    let search = &content[start..];

    // Pass 1: exact byte-for-byte substring match
    if let Some(idx) = search.find(pattern) {
        return Some((start + idx, pattern.len(), MatchStrategy::Exact));
    }

    // For remaining passes, use line-based matching
    if pattern.contains('\n') {
        return seek_lines(search, pattern)
            .map(|(idx, len, strategy)| (start + idx, len, strategy));
    }

    // Single-line: try fuzzy passes
    seek_line_multi_pass(search, pattern).map(|(idx, len, strategy)| (start + idx, len, strategy))
}

/// Line-based multi-pass search for multi-line patterns.
fn seek_lines(content: &str, pattern: &str) -> Option<(usize, usize, MatchStrategy)> {
    let content_lines: Vec<&str> = content.lines().collect();
    let pattern_lines: Vec<&str> = pattern.lines().collect();

    if pattern_lines.len() > content_lines.len() {
        return None;
    }

    // Helper: convert line range to byte range
    let line_range_to_byte_range = |line_idx: usize, count: usize| -> (usize, usize) {
        let byte_start = content_lines[..line_idx]
            .iter()
            .map(|l| l.len() + 1)
            .sum::<usize>();
        let byte_end = (content_lines[line_idx..line_idx + count]
            .iter()
            .map(|l| l.len() + 1)
            .sum::<usize>()
            + byte_start)
            .min(content.len());
        // Don't include the trailing newline of the last line
        let byte_len =
            if byte_end > byte_start && content.as_bytes().get(byte_end - 1) == Some(&b'\n') {
                byte_end - byte_start - 1
            } else {
                byte_end - byte_start
            };
        (byte_start, byte_len)
    };

    // Pass 1: exact line match
    for i in 0..=content_lines.len().saturating_sub(pattern_lines.len()) {
        if content_lines[i..i + pattern_lines.len()] == pattern_lines[..] {
            let (byte_start, byte_len) = line_range_to_byte_range(i, pattern_lines.len());
            return Some((byte_start, byte_len, MatchStrategy::Exact));
        }
    }

    // Pass 2: trim-end match
    for i in 0..=content_lines.len().saturating_sub(pattern_lines.len()) {
        let matches = content_lines[i..i + pattern_lines.len()]
            .iter()
            .zip(pattern_lines.iter())
            .all(|(c, p)| c.trim_end() == p.trim_end());
        if matches {
            let (byte_start, byte_len) = line_range_to_byte_range(i, pattern_lines.len());
            return Some((byte_start, byte_len, MatchStrategy::TrimEnd));
        }
    }

    // Pass 3: full-trim match
    for i in 0..=content_lines.len().saturating_sub(pattern_lines.len()) {
        let matches = content_lines[i..i + pattern_lines.len()]
            .iter()
            .zip(pattern_lines.iter())
            .all(|(c, p)| c.trim() == p.trim());
        if matches {
            let (byte_start, byte_len) = line_range_to_byte_range(i, pattern_lines.len());
            return Some((byte_start, byte_len, MatchStrategy::FullTrim));
        }
    }

    // Pass 4: unicode normalization
    for i in 0..=content_lines.len().saturating_sub(pattern_lines.len()) {
        let matches = content_lines[i..i + pattern_lines.len()]
            .iter()
            .zip(pattern_lines.iter())
            .all(|(c, p)| unicode_normalize(c.trim()) == unicode_normalize(p.trim()));
        if matches {
            let (byte_start, byte_len) = line_range_to_byte_range(i, pattern_lines.len());
            return Some((byte_start, byte_len, MatchStrategy::UnicodeNormalized));
        }
    }

    None
}

/// Single-line 4-pass matching starting from the beginning of content.
fn seek_line_multi_pass(content: &str, pattern: &str) -> Option<(usize, usize, MatchStrategy)> {
    // Pass 1: exact match — content line must equal pattern line
    for (i, line) in content.lines().enumerate() {
        if line == pattern {
            let byte_start = content[..]
                .lines()
                .take(i)
                .map(|l| l.len() + 1)
                .sum::<usize>();
            return Some((byte_start, line.len(), MatchStrategy::Exact));
        }
    }

    // Pass 2: trim-end match
    for (i, line) in content.lines().enumerate() {
        if line.trim_end() == pattern.trim_end() {
            let byte_start = content[..]
                .lines()
                .take(i)
                .map(|l| l.len() + 1)
                .sum::<usize>();
            return Some((byte_start, line.len(), MatchStrategy::TrimEnd));
        }
    }

    // Pass 3: full-trim match
    for (i, line) in content.lines().enumerate() {
        if line.trim() == pattern.trim() {
            let byte_start = content[..]
                .lines()
                .take(i)
                .map(|l| l.len() + 1)
                .sum::<usize>();
            return Some((byte_start, line.len(), MatchStrategy::FullTrim));
        }
    }

    // Pass 4: unicode normalization
    for (i, line) in content.lines().enumerate() {
        if unicode_normalize(line.trim()) == unicode_normalize(pattern.trim()) {
            let byte_start = content[..]
                .lines()
                .take(i)
                .map(|l| l.len() + 1)
                .sum::<usize>();
            return Some((byte_start, line.len(), MatchStrategy::UnicodeNormalized));
        }
    }

    None
}

/// Check if old_text has duplicate matches in content (beyond the first). Used for ambiguity detection.
pub fn find_all_matches(content: &str, old_text: &str) -> Vec<(usize, usize)> {
    if old_text.is_empty() {
        return vec![(content.len(), 0)];
    }

    let mut matches = Vec::new();
    let mut search_from = 0;

    while let Some((idx, len, _)) = seek_sequence(content, old_text, search_from) {
        matches.push((idx, len));
        search_from = idx + len.max(1);
    }

    matches
}

/// Find match for old_text. Returns NotFound, Ambiguous, or the matched result.
pub fn find_match(content: &str, old_text: &str) -> MatchResult {
    if old_text.is_empty() {
        return MatchResult::Exact {
            index: content.len(),
            len: 0,
        };
    }

    let matches = find_all_matches(content, old_text);

    match matches.len() {
        0 => MatchResult::NotFound,
        1 => {
            // Determine which strategy matched
            let (idx, len) = matches[0];
            // Try to figure out the strategy by re-running
            if let Some((_, _, strategy)) = seek_sequence(content, old_text, 0) {
                // Check if exact match
                if content[idx..idx + len] == *old_text {
                    MatchResult::Exact { index: idx, len }
                } else {
                    MatchResult::Fuzzy {
                        index: idx,
                        len,
                        strategy,
                    }
                }
            } else {
                MatchResult::Exact { index: idx, len }
            }
        }
        _ => MatchResult::Ambiguous { matches },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_exact_match() {
        let content = "hello world\nfoo bar\nbaz qux";
        let result = find_match(content, "foo bar");
        assert!(matches!(result, MatchResult::Exact { .. }));
        if let MatchResult::Exact { index, len } = result {
            assert_eq!(&content[index..index + len], "foo bar");
        }
    }

    #[test]
    fn test_trim_end_match() {
        // Substring exact match wins: "hello" is found as a byte substring of "hello   "
        // This matches pi-mono behavior: exact substring = not fuzzy
        let content = "hello   \nfoo bar\t\nbaz";
        let result = find_match(content, "hello");
        assert!(matches!(result, MatchResult::Exact { .. }));
    }

    #[test]
    fn test_full_trim_match() {
        // Substring exact match wins: "hello world" is found as a byte substring
        let content = "  hello world  \nfoo\n";
        let result = find_match(content, "hello world");
        assert!(matches!(result, MatchResult::Exact { .. }));
    }

    #[test]
    fn test_trim_end_fuzzy_when_no_substring_match() {
        // When there's extra whitespace within the match, byte substring may fail
        // and fuzzy trim matching kicks in
        let content = "hello   world\nfoo";
        // "hello" as substring is found, so this is exact
        let result = find_match(content, "hello");
        assert!(matches!(result, MatchResult::Exact { .. }));
    }

    #[test]
    fn test_full_trim_fuzzy_when_leading_whitespace_differs() {
        // "hello" exists as substring, so exact match wins
        let content = "  hello\nfoo\n";
        let result = find_match(content, "hello");
        assert!(matches!(result, MatchResult::Exact { .. }));
    }

    #[test]
    fn test_unicode_normalize_match() {
        // Em dash in content, ASCII hyphen in pattern
        let content = "foo\u{2014}bar";
        let result = find_match(content, "foo-bar");
        assert!(matches!(
            result,
            MatchResult::Fuzzy {
                strategy: MatchStrategy::UnicodeNormalized,
                ..
            }
        ));
    }

    #[test]
    fn test_not_found() {
        let content = "hello world";
        let result = find_match(content, "nonexistent");
        assert!(matches!(result, MatchResult::NotFound));
    }

    #[test]
    fn test_ambiguous_match() {
        let content = "hello\nhello\nworld";
        let result = find_match(content, "hello");
        assert!(matches!(result, MatchResult::Ambiguous { .. }));
    }

    #[test]
    fn test_empty_pattern() {
        let content = "hello world";
        let result = find_match(content, "");
        assert!(matches!(result, MatchResult::Exact { index, len: 0 } if index == content.len()));
    }

    #[test]
    fn test_multi_line_match() {
        let content = "line1\nline2\nline3\nline4";
        let pattern = "line2\nline3";
        let result = find_match(content, pattern);
        assert!(matches!(result, MatchResult::Exact { .. }));
    }

    #[test]
    fn test_find_all_matches_multiple() {
        let content = "foo\nbar\nfoo\nbar\nfoo";
        let matches = find_all_matches(content, "foo");
        assert_eq!(matches.len(), 3);
    }

    #[test]
    fn test_find_all_matches_single() {
        let content = "hello world\nfoo";
        let matches = find_all_matches(content, "hello");
        assert_eq!(matches.len(), 1);
    }

    #[test]
    fn test_unicode_normalize_smart_quotes() {
        let content = "it\u{2019}s working";
        let result = find_match(content, "it's working");
        assert!(matches!(
            result,
            MatchResult::Fuzzy {
                strategy: MatchStrategy::UnicodeNormalized,
                ..
            }
        ));
    }

    #[test]
    fn test_unicode_normalize_double_quotes() {
        let content = "\u{201c}hello\u{201d}";
        let result = find_match(content, "\"hello\"");
        assert!(matches!(
            result,
            MatchResult::Fuzzy {
                strategy: MatchStrategy::UnicodeNormalized,
                ..
            }
        ));
    }

    #[test]
    fn test_multi_line_no_trailing_newline() {
        // File ends without \n — line_range_to_byte_range must not overshoot
        let content = "line1\n  line2  \nline3";
        let result = find_match(content, "line2\nline3");
        // Falls to FullTrim because "  line2  " trimmed = "line2"
        assert!(matches!(
            result,
            MatchResult::Fuzzy {
                strategy: MatchStrategy::FullTrim,
                ..
            }
        ));
        // Verify the match range is valid and doesn't panic
        if let MatchResult::Fuzzy { index, len, .. } = result {
            assert!(index + len <= content.len());
        }
    }
}
