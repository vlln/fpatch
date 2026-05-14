use similar::{ChangeTag, TextDiff};

/// Generate a unified diff between original and new content.
/// Returns the diff string in standard `diff -u` format.
pub fn generate_diff(
    path: &std::path::Path,
    original: &str,
    new: &str,
    context_radius: usize,
) -> String {
    let diff = TextDiff::from_lines(original, new);
    let mut unified = diff.unified_diff();
    unified.context_radius(context_radius);

    let path_display = path.display();
    let mut output = String::new();
    output.push_str(&format!("--- a/{}\n", path_display));
    output.push_str(&format!("+++ b/{}\n", path_display));

    for hunk in unified.iter_hunks() {
        output.push_str(&hunk.header().to_string());
        output.push('\n');
        for change in hunk.iter_changes() {
            let prefix = match change.tag() {
                ChangeTag::Delete => "-",
                ChangeTag::Insert => "+",
                ChangeTag::Equal => " ",
            };
            output.push_str(prefix);
            output.push_str(change.value());
            if !change.value().ends_with('\n') {
                output.push('\n');
            }
        }
    }

    output
}
