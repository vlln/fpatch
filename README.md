# fpatch

Fuzzy patch — apply approximate text edits to files. Designed as a standalone CLI tool for coding agents (LLM-driven code editing), aligning with GNU `patch(1)` conventions.

Unlike traditional `patch`, fpatch tolerates minor mismatches — trailing whitespace, indentation drift, Unicode normalization (smart quotes, em dashes, etc.) — so that LLM-generated edits still apply correctly even when the model has imperfect recall of the file's exact whitespace.

## Installation

```bash
cargo install --path .
```

## Usage

```
fpatch [OPTIONS] [ORIGFILE] [PATCHFILE]
```

When `PATCHFILE` is omitted or `-`, edits are read from stdin.

### Options

| Flag | Description |
|---|---|
| `-j, --json` | Read JSON input |
| `-c, --check` | Dry-run: validate matches only, don't modify files |
| `-U, --unified <N>` | Context lines in diff output (default: 3) |
| `-q, --quiet` | Suppress diff output on success |
| `-b, --backup` | Create backup as `ORIGFILE.orig` before patching |
| `-R, --reverse` | Swap oldText and newText |
| `-o, --output <FILE>` | Write result to FILE instead of modifying in-place |
| `-p, --strip <N>` | Strip N leading path components from patch file paths |
| `-F, --fuzz <N>` | Fuzz level: 0=exact, 1=+trim-end, 2=+full-trim, 3=+unicode (default: 3) |
| `-l, --ignore-whitespace` | Equivalent to `-F 2` |

## Input Formats

### JSON (`--json`)

```json
{"path": "src/foo.ts", "edits": [{"oldText": "old", "newText": "new"}]}
```

`path` is optional at the top level — can be supplied via the positional `ORIGFILE` argument.

### Patch text (auto-detected)

```
*** Update File: src/foo.ts
@@ optional context
-old line
+new line
*** End of File
```

### Unified diff (auto-detected)

```diff
--- a/src/foo.ts
+++ b/src/foo.ts
@@ -1,3 +1,3 @@
-old
+new
```

Bare `@@` hunks (without `---`/`+++` headers) are also supported.

## Output

- **stdout**: Unified diff of applied changes
- **stderr**: JSON Lines — one object per warning or error

```json
{"level":"warning","code":"fuzzy_match","edit_index":0,"strategy":"full_trim","message":"edit applied using fuzzy matching"}
{"level":"error","code":"text_not_found","edit_index":1,"message":"oldText not found in file","candidates":["similar line","another line"]}
```

## Exit Codes

| Code | Meaning |
|---|---|
| 0 | All edits applied successfully |
| 1 | Partial failure (some edits applied, some failed) |
| 2 | Complete failure (no edits applied, or parse/IO error) |

## Fuzzy Matching

Edits are matched against file content in 5 descending passes:

| Level | Strategy | Behavior |
|---|---|---|
| 0 | Exact | Byte-for-byte substring match |
| 1 | TrimEnd | Trailing whitespace tolerance per line |
| 2 | FullTrim | Leading + trailing whitespace tolerance per line |
| 3 | UnicodeNormalized | Map smart quotes, dashes, special spaces to ASCII |

If a match is found at level 2 but fuzz is set to 1, the edit fails with `text_not_found` — the agent can then retry with higher fuzz or corrected text.

On `text_not_found`, the error includes up to 5 `candidates` — similar lines from the file ranked by Levenshtein distance — to help the model retry with corrected `oldText`.

## Line Endings & BOM

CRLF line endings are detected and preserved. UTF-8 BOM is stripped before matching and restored in output.