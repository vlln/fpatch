use crate::fuzzy::find_match;
use crate::{
    detect_line_ending, normalize_to_lf, restore_line_endings, strip_bom, AppliedEdit, ApplyResult,
    Edit, EditPlan, FailedEdit, MatchResult,
};
use std::fs;
use std::path::Path;

/// Apply edits to the file at `plan.path`. Reads the file, applies all edits, writes back.
/// If `output` is provided, writes the result there instead of modifying the original file.
/// `fuzz_level` controls how many matching passes to accept (0=exact only, 3=all).
/// Returns ApplyResult with diff.
pub fn apply_edits(
    plan: &EditPlan,
    check_only: bool,
    output: Option<&Path>,
    fuzz_level: u8,
    context_lines: usize,
) -> Result<ApplyResult, crate::FpatchError> {
    let path = plan
        .path
        .as_deref()
        .ok_or_else(|| crate::FpatchError::Apply("no file path specified".into()))?;

    if !Path::new(path).exists() {
        return Err(crate::FpatchError::Apply(format!(
            "file not found: {}",
            path.display()
        )));
    }

    let original = fs::read_to_string(path).map_err(crate::FpatchError::Io)?;
    let (new_content, result) = apply_edits_to_content(&original, &plan.edits, fuzz_level)?;

    if !check_only {
        let write_path = output.unwrap_or(path);
        if let Some(parent) = write_path.parent() {
            if !parent.as_os_str().is_empty() && !parent.exists() {
                fs::create_dir_all(parent).map_err(crate::FpatchError::Io)?;
            }
        }
        fs::write(write_path, &new_content).map_err(crate::FpatchError::Io)?;
    }

    let diff = crate::diff::generate_diff(path, &original, &new_content, context_lines);

    Ok(ApplyResult {
        success: result.failed.is_empty(),
        diff,
        applied: result.applied,
        failed: result.failed,
        warnings: result.warnings,
    })
}

/// Internal result during edit application.
#[derive(Debug)]
struct EditApplyResult {
    applied: Vec<AppliedEdit>,
    failed: Vec<FailedEdit>,
    warnings: Vec<String>,
}

/// Apply edits to content in memory. Returns new content and result metadata.
/// `fuzz_level` limits which strategies are accepted: 0=exact only, 3=all.
fn apply_edits_to_content(
    original: &str,
    edits: &[Edit],
    fuzz_level: u8,
) -> Result<(String, EditApplyResult), crate::FpatchError> {
    let original_ending = detect_line_ending(original);
    let content = strip_bom(&normalize_to_lf(original)).to_string();
    let mut warnings = Vec::new();

    #[derive(Debug)]
    struct MatchedEdit {
        index: usize,
        match_start: usize,
        match_len: usize,
        new_text: String,
        match_result: MatchResult,
    }

    let mut matched: Vec<MatchedEdit> = Vec::new();
    let mut failed: Vec<FailedEdit> = Vec::new();

    for (i, edit) in edits.iter().enumerate() {
        if edit.old_text == edit.new_text {
            warnings.push(format!(
                r#"{{"level":"warning","code":"no_change","edit_index":{},"message":"oldText and newText are identical"}}"#,
                i
            ));
            continue;
        }

        let match_result = find_match(&content, &edit.old_text);

        // Check against fuzz level
        let usable = match &match_result {
            MatchResult::Exact { .. } => true,
            MatchResult::Fuzzy { strategy, .. } => {
                let required: u8 = (*strategy).into();
                if required > fuzz_level {
                    failed.push(FailedEdit {
                        index: i,
                        old_text: edit.old_text.clone(),
                        code: "text_not_found".into(),
                        message: format!(
                            "match requires fuzz level {} but current fuzz level is {}",
                            required, fuzz_level
                        ),
                        candidates: None,
                    });
                    false
                } else {
                    warnings.push(format!(
                        r#"{{"level":"warning","code":"fuzzy_match","edit_index":{},"strategy":"{}","message":"edit applied using fuzzy matching"}}"#,
                        i,
                        serde_json::to_string(strategy).unwrap_or_else(|_| "unknown".into())
                    ));
                    true
                }
            }
            MatchResult::Ambiguous { ref matches } => {
                let candidates: Vec<String> = matches
                    .iter()
                    .take(5)
                    .map(|(idx, len)| {
                        let end = (*idx + len).min(content.len());
                        let snippet = &content[*idx..end];
                        snippet.lines().next().unwrap_or("").trim().to_string()
                    })
                    .collect();
                failed.push(FailedEdit {
                    index: i,
                    old_text: edit.old_text.clone(),
                    code: "ambiguous_match".into(),
                    message: format!(
                        "oldText matches {} locations in the file, must be unique",
                        matches.len()
                    ),
                    candidates: Some(candidates),
                });
                false
            }
            MatchResult::NotFound => {
                let candidates = find_similar_lines(&content, &edit.old_text);
                failed.push(FailedEdit {
                    index: i,
                    old_text: edit.old_text.clone(),
                    code: "text_not_found".into(),
                    message: "oldText not found in file".into(),
                    candidates: if candidates.is_empty() {
                        None
                    } else {
                        Some(candidates)
                    },
                });
                false
            }
        };

        if usable {
            if let MatchResult::Exact { index, len } | MatchResult::Fuzzy { index, len, .. } =
                match_result
            {
                matched.push(MatchedEdit {
                    index: i,
                    match_start: index,
                    match_len: len,
                    new_text: edit.new_text.clone(),
                    match_result,
                });
            }
        }
    }

    // Check for overlaps
    let mut sorted_by_pos: Vec<&MatchedEdit> = matched.iter().collect();
    sorted_by_pos.sort_by_key(|m| m.match_start);

    for window in sorted_by_pos.windows(2) {
        let a = window[0];
        let b = window[1];
        let a_end = a.match_start + a.match_len;
        if a_end > b.match_start {
            return Err(crate::FpatchError::Apply(format!(
                "overlapping edits: edit[{}] (bytes {}-{}) overlaps with edit[{}] (bytes {}-{})",
                a.index,
                a.match_start,
                a_end,
                b.index,
                b.match_start,
                b.match_start + b.match_len
            )));
        }
    }

    // Apply replacements in reverse order
    let mut result_content = content;
    let mut applied: Vec<AppliedEdit> = Vec::new();

    matched.sort_by_key(|m| std::cmp::Reverse(m.match_start));

    for m in &matched {
        let old_slice = result_content[m.match_start..m.match_start + m.match_len].to_string();
        result_content.replace_range(m.match_start..m.match_start + m.match_len, &m.new_text);

        applied.push(AppliedEdit {
            index: m.index,
            old_text: old_slice,
            new_text: m.new_text.clone(),
            match_result: Some(m.match_result.clone()),
        });
    }

    // Sort applied by original index for predictable output
    applied.sort_by_key(|a| a.index);

    // Restore line endings
    let result_content = restore_line_endings(&result_content, original_ending);

    Ok((
        result_content,
        EditApplyResult {
            applied,
            failed,
            warnings,
        },
    ))
}

/// Validate edits against a file (check mode). Does not modify the file.
pub fn check_edits(plan: &EditPlan, fuzz_level: u8) -> Result<ApplyResult, crate::FpatchError> {
    let path = plan
        .path
        .as_deref()
        .ok_or_else(|| crate::FpatchError::Apply("no file path specified".into()))?;

    if !Path::new(path).exists() {
        return Err(crate::FpatchError::Apply(format!(
            "file not found: {}",
            path.display()
        )));
    }

    apply_edits(plan, true, None, fuzz_level, 3)
}

/// Compute Levenshtein distance between two strings.
fn levenshtein(a: &str, b: &str) -> usize {
    let a_chars: Vec<char> = a.chars().collect();
    let b_chars: Vec<char> = b.chars().collect();
    let n = a_chars.len();
    let m = b_chars.len();

    if n == 0 {
        return m;
    }
    if m == 0 {
        return n;
    }

    let mut prev: Vec<usize> = (0..=m).collect();
    let mut curr = vec![0usize; m + 1];

    for i in 1..=n {
        curr[0] = i;
        for j in 1..=m {
            let cost = if a_chars[i - 1] == b_chars[j - 1] {
                0
            } else {
                1
            };
            curr[j] = (prev[j] + 1).min(curr[j - 1] + 1).min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }

    prev[m]
}

/// Find lines in content that are similar to the first non-empty line of old_text.
/// Returns up to 5 candidate lines sorted by Levenshtein distance.
fn find_similar_lines(content: &str, old_text: &str) -> Vec<String> {
    let probe = old_text
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("");

    if probe.is_empty() {
        return vec![];
    }

    let mut scored: Vec<(usize, &str)> = content
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|line| {
            // Use shorter of probe or first N chars of line for comparison
            let sample = if line.len() > probe.len() + 20 {
                &line[..probe.len() + 20]
            } else {
                line
            };
            (levenshtein(probe, sample), line.trim())
        })
        .collect();

    scored.sort_by_key(|(d, _)| *d);
    scored.dedup_by_key(|(_, line)| *line);
    scored.truncate(5);

    scored.iter().map(|(_, line)| line.to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_single_edit() {
        let original = "hello world\nfoo bar\nbaz\n";
        let edits = vec![Edit {
            old_text: "foo bar".into(),
            new_text: "replaced".into(),
        }];
        let (new_content, result) = apply_edits_to_content(original, &edits, 3).unwrap();
        assert_eq!(new_content, "hello world\nreplaced\nbaz\n");
        assert_eq!(result.applied.len(), 1);
        assert!(result.failed.is_empty());
    }

    #[test]
    fn test_multiple_edits() {
        let original = "line1\nline2\nline3\nline4\n";
        let edits = vec![
            Edit {
                old_text: "line2".into(),
                new_text: "second".into(),
            },
            Edit {
                old_text: "line4".into(),
                new_text: "fourth".into(),
            },
        ];
        let (new_content, result) = apply_edits_to_content(original, &edits, 3).unwrap();
        assert_eq!(new_content, "line1\nsecond\nline3\nfourth\n");
        assert_eq!(result.applied.len(), 2);
    }

    #[test]
    fn test_overlap_detection() {
        let original = "abcdef";
        let edits = vec![
            Edit {
                old_text: "abc".into(),
                new_text: "123".into(),
            },
            Edit {
                old_text: "bcd".into(),
                new_text: "456".into(),
            },
        ];
        let result = apply_edits_to_content(original, &edits, 3);
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("overlap"));
    }

    #[test]
    fn test_text_not_found() {
        let original = "hello world";
        let edits = vec![Edit {
            old_text: "nonexistent".into(),
            new_text: "replaced".into(),
        }];
        let (_, result) = apply_edits_to_content(original, &edits, 3).unwrap();
        assert_eq!(result.failed.len(), 1);
        assert_eq!(result.failed[0].code, "text_not_found");
    }

    #[test]
    fn test_fuzz_level_blocks_unicode_match() {
        let original = "foo\u{2014}bar"; // em dash
        let edits = vec![Edit {
            old_text: "foo-bar".into(),
            new_text: "fixed".into(),
        }];
        // Fuzz level 2 (FullTrim) should reject UnicodeNormalized matches
        let (_, result) = apply_edits_to_content(original, &edits, 2).unwrap();
        assert_eq!(result.failed.len(), 1);
        assert_eq!(result.failed[0].code, "text_not_found");
        assert!(result.failed[0].message.contains("fuzz level"));
        // Fuzz level 3 should accept
        let (_new, result) = apply_edits_to_content(original, &edits, 3).unwrap();
        assert_eq!(result.failed.len(), 0);
    }

    #[test]
    fn test_bom_stripping() {
        let original = "\u{FEFF}hello world\n";
        let edits = vec![Edit {
            old_text: "hello world".into(),
            new_text: "hi there".into(),
        }];
        let (new_content, _) = apply_edits_to_content(original, &edits, 3).unwrap();
        assert!(!new_content.starts_with('\u{FEFF}'));
        assert!(new_content.starts_with("hi there"));
    }

    #[test]
    fn test_crlf_preservation() {
        let original = "line1\r\nline2\r\n";
        let edits = vec![Edit {
            old_text: "line2".into(),
            new_text: "replaced".into(),
        }];
        let (new_content, _) = apply_edits_to_content(original, &edits, 3).unwrap();
        assert_eq!(new_content, "line1\r\nreplaced\r\n");
    }

    #[test]
    fn test_empty_old_text_insertion() {
        let original = "hello\nworld\n";
        let edits = vec![Edit {
            old_text: "".into(),
            new_text: "inserted\n".into(),
        }];
        let (new_content, _) = apply_edits_to_content(original, &edits, 3).unwrap();
        assert_eq!(new_content, "hello\nworld\ninserted\n");
    }

    #[test]
    fn test_no_change_skip() {
        let original = "hello world";
        let edits = vec![Edit {
            old_text: "hello".into(),
            new_text: "hello".into(),
        }];
        let (new_content, result) = apply_edits_to_content(original, &edits, 3).unwrap();
        assert_eq!(new_content, original);
        assert!(result.applied.is_empty());
        assert!(!result.warnings.is_empty());
    }

    #[test]
    fn test_levenshtein_distance() {
        assert_eq!(levenshtein("hello", "hello"), 0);
        assert_eq!(levenshtein("helo", "hello"), 1);
        assert_eq!(levenshtein("", "abc"), 3);
        assert_eq!(levenshtein("abc", ""), 3);
        assert_eq!(levenshtein("kitten", "sitting"), 3);
    }

    #[test]
    fn test_find_similar_lines_basic() {
        let content = "hello world\nfoo bar\nbaz qux\n";
        let candidates = find_similar_lines(content, "helo world");
        assert_eq!(candidates.len(), 3);
        // "hello world" should be first (distance 1)
        assert_eq!(candidates[0], "hello world");
    }

    #[test]
    fn test_find_similar_lines_truncation() {
        let content = "a\nb\nc\nd\ne\nf\ng\nh\n";
        let candidates = find_similar_lines(content, "z");
        assert_eq!(candidates.len(), 5);
    }

    #[test]
    fn test_find_similar_lines_empty_probe() {
        let content = "hello\nworld\n";
        let candidates = find_similar_lines(content, "\n\n");
        assert!(candidates.is_empty());
    }
}
