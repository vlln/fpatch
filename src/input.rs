use crate::{Edit, EditPlan};
use std::path::PathBuf;

/// Parse JSON input into an EditPlan.
///
/// Expected format:
/// ```json
/// {"path": "src/foo.ts", "edits": [{"oldText": "...", "newText": "..."}]}
/// ```
/// `path` is optional at the top level — can be provided via CLI positional arg.
pub fn parse_json(input: &str) -> Result<EditPlan, crate::FpatchError> {
    #[derive(serde::Deserialize)]
    struct JsonInput {
        path: Option<String>,
        edits: Vec<JsonEdit>,
    }

    #[derive(serde::Deserialize)]
    struct JsonEdit {
        #[serde(rename = "oldText")]
        old_text: String,
        #[serde(rename = "newText")]
        new_text: String,
    }

    let parsed: JsonInput = serde_json::from_str(input)
        .map_err(|e| crate::FpatchError::Parse(format!("invalid JSON: {}", e)))?;

    if parsed.edits.is_empty() {
        return Err(crate::FpatchError::Parse("edits array is empty".into()));
    }

    Ok(EditPlan {
        path: parsed.path.map(PathBuf::from),
        edits: parsed
            .edits
            .into_iter()
            .map(|e| Edit {
                old_text: e.old_text,
                new_text: e.new_text,
            })
            .collect(),
    })
}

/// Parse patch text input into an EditPlan.
///
/// Supported format (simplified from codex `apply_patch`):
/// ```text
/// *** Update File: src/foo.ts
/// @@ optional context
/// -old line
/// +new line
/// *** End of File
///
/// *** Add File: src/new.ts
/// +new content
///
/// *** Delete File: src/old.ts
/// ```
pub fn parse_patch(input: &str) -> Result<EditPlan, crate::FpatchError> {
    let trimmed = input.trim_start();

    if trimmed.starts_with("--- ") {
        return parse_unified_diff(input);
    }

    if trimmed.starts_with("@@") {
        return parse_unified_hunks(input);
    }

    // Otherwise use codex-style format
    parse_codex_patch(input)
}

/// Parse a standard unified diff (diff -u / git diff output).
fn parse_unified_diff(input: &str) -> Result<EditPlan, crate::FpatchError> {
    let mut path: Option<PathBuf> = None;

    for line in input.lines() {
        if let Some(rest) = line.strip_prefix("--- ") {
            let p = rest.split('\t').next().unwrap_or(rest); // strip timestamp
            let p = p.strip_prefix("a/").unwrap_or(p);
            let p = p.strip_prefix("b/").unwrap_or(p);
            if path.is_none() {
                path = Some(PathBuf::from(p));
            }
        } else if let Some(rest) = line.strip_prefix("+++ ") {
            let p = rest.split('\t').next().unwrap_or(rest);
            let p = p.strip_prefix("a/").unwrap_or(p);
            let p = p.strip_prefix("b/").unwrap_or(p);
            path = Some(PathBuf::from(p));
        } else if line.starts_with("@@") {
            // Parse hunks from this point onward
            return parse_hunks(input, line, path);
        }
    }

    Err(crate::FpatchError::Parse("no hunks found in diff".into()))
}

/// Parse bare unified diff hunks (no ---/+++ headers).
fn parse_unified_hunks(input: &str) -> Result<EditPlan, crate::FpatchError> {
    parse_hunks(input, input.trim_start(), None)
}

/// Parse @@ hunk blocks from input, starting from a known first line.
fn parse_hunks(
    full_input: &str,
    _first_hunk_line: &str,
    path: Option<PathBuf>,
) -> Result<EditPlan, crate::FpatchError> {
    let mut edits: Vec<Edit> = Vec::new();
    let mut old_lines: Vec<String> = Vec::new();
    let mut new_lines: Vec<String> = Vec::new();
    let mut in_hunk = false;

    // Find the first @@ line and start from there
    let hunk_lines: Vec<&str> = full_input
        .lines()
        .skip_while(|l| !l.starts_with("@@"))
        .collect();

    for line in hunk_lines {
        if line.starts_with("@@") {
            if in_hunk {
                flush_hunk(&mut edits, &mut old_lines, &mut new_lines)?;
            }
            in_hunk = true;
        } else if in_hunk {
            if let Some(body) = line.strip_prefix('-') {
                old_lines.push(body.to_string());
            } else if let Some(body) = line.strip_prefix('+') {
                new_lines.push(body.to_string());
            } else if let Some(body) = line.strip_prefix(' ') {
                old_lines.push(body.to_string());
                new_lines.push(body.to_string());
            }
        }
    }

    if in_hunk {
        flush_hunk(&mut edits, &mut old_lines, &mut new_lines)?;
    }

    if edits.is_empty() {
        return Err(crate::FpatchError::Parse("no hunks found in diff".into()));
    }

    Ok(EditPlan { path, edits })
}

fn flush_hunk(
    edits: &mut Vec<Edit>,
    old_lines: &mut Vec<String>,
    new_lines: &mut Vec<String>,
) -> Result<(), crate::FpatchError> {
    if !old_lines.is_empty() || !new_lines.is_empty() {
        let old_text = old_lines.join("\n");
        let new_text = new_lines.join("\n");
        if old_text != new_text {
            edits.push(Edit { old_text, new_text });
        }
    }
    old_lines.clear();
    new_lines.clear();
    Ok(())
}

/// Parse codex-style patch format.
fn parse_codex_patch(input: &str) -> Result<EditPlan, crate::FpatchError> {
    let mut edits: Vec<Edit> = Vec::new();
    let mut current_path: Option<PathBuf> = None;
    let mut current_op: Option<PatchOp> = None;
    let mut old_lines: Vec<String> = Vec::new();
    let mut new_lines: Vec<String> = Vec::new();

    for (line_num, line) in input.lines().enumerate() {
        let line_num = line_num + 1; // 1-indexed for error messages

        // Check for hunk headers
        if let Some(rest) = line.strip_prefix("*** Update File: ") {
            flush_current(&mut edits, &mut current_op, &mut old_lines, &mut new_lines)?;
            current_path = Some(PathBuf::from(rest.trim()));
            current_op = Some(PatchOp::Update);
        } else if let Some(rest) = line.strip_prefix("*** Add File: ") {
            flush_current(&mut edits, &mut current_op, &mut old_lines, &mut new_lines)?;
            current_path = Some(PathBuf::from(rest.trim()));
            current_op = Some(PatchOp::Add);
        } else if let Some(_rest) = line.strip_prefix("*** Delete File: ") {
            flush_current(&mut edits, &mut current_op, &mut old_lines, &mut new_lines)?;
            // Delete: no body needed, just record the operation
            edits.push(Edit {
                old_text: String::new(),
                new_text: String::new(),
            });
            current_op = None;
            current_path = None;
        } else if line.trim() == "*** End of File" || line.trim() == "*** End Patch" {
            flush_current(&mut edits, &mut current_op, &mut old_lines, &mut new_lines)?;
            current_op = None;
        } else if line.starts_with("@@") {
            // Context hint, ignore
        } else if let Some(body) = line.strip_prefix('-') {
            if current_op.is_none() {
                return Err(crate::FpatchError::Parse(format!(
                    "line {}: removal outside of hunk",
                    line_num
                )));
            }
            old_lines.push(body.to_string());
        } else if let Some(body) = line.strip_prefix('+') {
            if current_op.is_none() {
                return Err(crate::FpatchError::Parse(format!(
                    "line {}: addition outside of hunk",
                    line_num
                )));
            }
            new_lines.push(body.to_string());
        } else if let Some(body) = line.strip_prefix(' ') {
            // Context line
            if current_op.is_some() {
                old_lines.push(body.to_string());
                new_lines.push(body.to_string());
            }
        }
        // Skip blank lines between hunks
    }

    // Flush any remaining
    flush_current(&mut edits, &mut current_op, &mut old_lines, &mut new_lines)?;

    if edits.is_empty() {
        return Err(crate::FpatchError::Parse("no edits found in patch".into()));
    }

    Ok(EditPlan {
        path: current_path,
        edits,
    })
}

#[derive(Debug, PartialEq)]
enum PatchOp {
    Update,
    Add,
}

fn flush_current(
    edits: &mut Vec<Edit>,
    op: &mut Option<PatchOp>,
    old_lines: &mut Vec<String>,
    new_lines: &mut Vec<String>,
) -> Result<(), crate::FpatchError> {
    match op {
        Some(PatchOp::Update) if !old_lines.is_empty() || !new_lines.is_empty() => {
            let old_text = old_lines.join("\n");
            let new_text = new_lines.join("\n");
            if old_text != new_text {
                edits.push(Edit { old_text, new_text });
            }
        }
        Some(PatchOp::Update) => {}
        Some(PatchOp::Add) if !new_lines.is_empty() => {
            edits.push(Edit {
                old_text: String::new(),
                new_text: new_lines.join("\n") + "\n",
            });
        }
        Some(PatchOp::Add) => {}
        None => {}
    }
    old_lines.clear();
    new_lines.clear();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_json_basic() {
        let input = r#"{"path": "test.txt", "edits": [{"oldText": "foo", "newText": "bar"}]}"#;
        let plan = parse_json(input).unwrap();
        assert_eq!(plan.path.unwrap(), PathBuf::from("test.txt"));
        assert_eq!(plan.edits.len(), 1);
        assert_eq!(plan.edits[0].old_text, "foo");
        assert_eq!(plan.edits[0].new_text, "bar");
    }

    #[test]
    fn test_parse_json_no_path() {
        let input = r#"{"edits": [{"oldText": "foo", "newText": "bar"}]}"#;
        let plan = parse_json(input).unwrap();
        assert!(plan.path.is_none());
        assert_eq!(plan.edits.len(), 1);
    }

    #[test]
    fn test_parse_json_empty_edits() {
        let input = r#"{"path": "test.txt", "edits": []}"#;
        let result = parse_json(input);
        assert!(result.is_err());
    }

    #[test]
    fn test_parse_patch_update() {
        let input = "\
*** Update File: src/foo.ts
-old line
+new line
*** End of File
";
        let plan = parse_patch(input).unwrap();
        assert_eq!(plan.edits.len(), 1);
        assert_eq!(plan.edits[0].old_text, "old line");
        assert_eq!(plan.edits[0].new_text, "new line");
    }

    #[test]
    fn test_parse_patch_add() {
        let input = "\
*** Add File: src/new.ts
+line 1
+line 2
";
        let plan = parse_patch(input).unwrap();
        assert_eq!(plan.edits.len(), 1);
        assert_eq!(plan.edits[0].old_text, "");
        assert_eq!(plan.edits[0].new_text, "line 1\nline 2\n");
    }

    #[test]
    fn test_parse_patch_multi_hunk() {
        let input = "\
*** Update File: src/foo.ts
-first
+one

*** Update File: src/bar.ts
-second
+two
*** End of File
";
        let plan = parse_patch(input).unwrap();
        assert_eq!(plan.edits.len(), 2);
        assert_eq!(plan.edits[0].old_text, "first");
        assert_eq!(plan.edits[0].new_text, "one");
        assert_eq!(plan.edits[1].old_text, "second");
        assert_eq!(plan.edits[1].new_text, "two");
    }

    #[test]
    fn test_parse_patch_with_context() {
        let input = "\
*** Update File: src/foo.ts
@@ class Foo
 context
-old
+new
 context2
*** End of File
";
        let plan = parse_patch(input).unwrap();
        assert_eq!(plan.edits[0].old_text, "context\nold\ncontext2");
        assert_eq!(plan.edits[0].new_text, "context\nnew\ncontext2");
    }

    #[test]
    fn test_parse_unified_diff_basic() {
        let input = "\
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 fn main() {
-    println!(\"hello\");
+    println!(\"hi\");
 }
";
        let plan = parse_patch(input).unwrap();
        assert_eq!(plan.path.unwrap(), PathBuf::from("src/lib.rs"));
        assert_eq!(plan.edits.len(), 1);
        assert_eq!(
            plan.edits[0].old_text,
            "fn main() {\n    println!(\"hello\");\n}"
        );
        assert_eq!(
            plan.edits[0].new_text,
            "fn main() {\n    println!(\"hi\");\n}"
        );
    }

    #[test]
    fn test_parse_unified_diff_multi_hunk() {
        let input = "\
--- a/file.txt
+++ b/file.txt
@@ -1,2 +1,2 @@
-line1
+one
@@ -4,2 +4,2 @@
-line4
+four
";
        let plan = parse_patch(input).unwrap();
        assert_eq!(plan.edits.len(), 2);
        assert_eq!(plan.edits[0].old_text, "line1");
        assert_eq!(plan.edits[0].new_text, "one");
        assert_eq!(plan.edits[1].old_text, "line4");
        assert_eq!(plan.edits[1].new_text, "four");
    }

    #[test]
    fn test_parse_unified_diff_no_prefix() {
        let input = "\
--- file.txt
+++ file.txt
@@ -1 +1 @@
-hello
+world
";
        let plan = parse_patch(input).unwrap();
        assert_eq!(plan.path.unwrap(), PathBuf::from("file.txt"));
    }

    #[test]
    fn test_parse_unified_diff_empty() {
        let input = "--- a/file.txt\n+++ b/file.txt\n";
        let result = parse_patch(input);
        assert!(result.is_err());
    }

    #[test]
    fn test_parse_bare_hunks() {
        let input = "\
@@ -1,2 +1,2 @@
-hello
+world
";
        let plan = parse_patch(input).unwrap();
        assert!(plan.path.is_none());
        assert_eq!(plan.edits.len(), 1);
        assert_eq!(plan.edits[0].old_text, "hello");
        assert_eq!(plan.edits[0].new_text, "world");
    }

    #[test]
    fn test_parse_bare_hunks_multi() {
        let input = "\
@@ -1 +1 @@
-old1
+new1
@@ -5 +5 @@
-old5
+new5
";
        let plan = parse_patch(input).unwrap();
        assert_eq!(plan.edits.len(), 2);
    }

    #[test]
    fn test_parse_diff_with_timestamp() {
        let input = "\
--- a/file.txt	2024-01-01 12:00:00.000000000 +0000
+++ b/file.txt	2024-01-01 12:00:00.000000000 +0000
@@ -1 +1 @@
-old
+new
";
        let plan = parse_patch(input).unwrap();
        assert_eq!(plan.path.unwrap(), PathBuf::from("file.txt"));
        assert_eq!(plan.edits.len(), 1);
    }
}
