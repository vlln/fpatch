use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use thiserror::Error;

/// A single find-and-replace edit.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Edit {
    #[serde(rename = "oldText")]
    pub old_text: String,
    #[serde(rename = "newText")]
    pub new_text: String,
}

/// A complete edit plan targeting one file.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EditPlan {
    pub path: Option<PathBuf>,
    pub edits: Vec<Edit>,
}

/// The result of attempting to match one edit's oldText against file content.
#[derive(Debug, Clone, PartialEq)]
pub enum MatchResult {
    /// Exact byte-for-byte match.
    Exact { index: usize, len: usize },
    /// Fuzzy match with the strategy that succeeded.
    Fuzzy {
        index: usize,
        len: usize,
        strategy: MatchStrategy,
    },
    /// No match found after all passes.
    NotFound,
    /// Multiple matches found — ambiguous.
    Ambiguous { matches: Vec<(usize, usize)> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchStrategy {
    /// Exact byte-for-byte match (fuzz level 0)
    Exact = 0,
    /// Trailing whitespace tolerance (fuzz level 1)
    TrimEnd = 1,
    /// Leading + trailing whitespace tolerance (fuzz level 2)
    FullTrim = 2,
    /// Unicode normalization tolerance (fuzz level 3)
    UnicodeNormalized = 3,
}

impl From<MatchStrategy> for u8 {
    fn from(s: MatchStrategy) -> u8 {
        s as u8
    }
}

/// The result of applying a single edit.
#[derive(Debug, Clone, Serialize)]
pub struct AppliedEdit {
    pub index: usize,
    pub old_text: String,
    pub new_text: String,
    #[serde(skip)]
    pub match_result: Option<MatchResult>,
}

/// The result of applying all edits.
#[derive(Debug, Clone, Serialize)]
pub struct ApplyResult {
    pub success: bool,
    pub diff: String,
    pub applied: Vec<AppliedEdit>,
    pub failed: Vec<FailedEdit>,
    #[serde(skip)]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FailedEdit {
    pub index: usize,
    pub old_text: String,
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub candidates: Option<Vec<String>>,
}

#[derive(Debug, Error)]
pub enum FpatchError {
    #[error("parse error: {0}")]
    Parse(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("{0}")]
    Apply(String),
}

/// Detect line ending: CRLF or LF.
pub fn detect_line_ending(content: &str) -> &'static str {
    let crlf_pos = content.find("\r\n");
    let lf_pos = content.find('\n');
    match (crlf_pos, lf_pos) {
        (Some(c), Some(l)) if c < l => "\r\n",
        _ => "\n",
    }
}

/// Normalize content to LF line endings.
pub fn normalize_to_lf(content: &str) -> String {
    content.replace("\r\n", "\n").replace('\r', "\n")
}

/// Restore original line endings.
pub fn restore_line_endings(content: &str, ending: &str) -> String {
    if ending == "\r\n" {
        content.replace('\n', "\r\n")
    } else {
        content.to_string()
    }
}

/// Strip UTF-8 BOM if present.
pub fn strip_bom(content: &str) -> &str {
    content.strip_prefix('\u{FEFF}').unwrap_or(content)
}

pub mod diff;
pub mod edit;
pub mod fuzzy;
pub mod input;
