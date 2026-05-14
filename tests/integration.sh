#!/usr/bin/env bash
set -euo pipefail

FPATCH="${FPATCH_BIN:-fpatch}"
FIXTURES="$(dirname "$0")/fixtures"
WORK="$(dirname "$0")/work"

PASS=0; FAIL=0; TOTAL=0

RED='\033[0;31m'; GREEN='\033[0;32m'; YELLOW='\033[0;33m'; NC='\033[0m'

rm -rf "$WORK"; mkdir -p "$WORK"

pass() { echo -e "  ${GREEN}PASS${NC} $1"; PASS=$((PASS+1)); TOTAL=$((TOTAL+1)); }
fail() { echo -e "  ${RED}FAIL${NC} $1 — $2"; FAIL=$((FAIL+1)); TOTAL=$((TOTAL+1)); }
info() { echo -e "  ${YELLOW}INFO${NC} $1"; }

assert_eq() {
    if [[ "$2" == "$3" ]]; then pass "$1"; else fail "$1" "expected [$2] got [${3:0:80}]"; fi
}
assert_contains() {
    if echo "$3" | grep -qF -- "$2"; then pass "$1"; else fail "$1" "missing: $2"; fi
}
assert_exit() {
    if [[ "$2" == "$3" ]]; then pass "$1"; else fail "$1" "expected exit $2 got $3"; fi
}

# ── Core helper: run fpatch with JSON on stdin, capture all outputs ──
# Uses global vars: _STDOUT, _STDERR, _EXIT, _FILE (content of modified file)
run_json() {
    local fixture="$1" json="$2"; shift 2
    local tmp="$WORK/${fixture}.test"
    cp "$FIXTURES/$fixture" "$tmp"
    # Capture exit code properly: run in subshell, append exit code marker
    local raw
    raw=$(printf '%s' "$json" | "$FPATCH" "$tmp" -j "$@" 2>"$WORK/_stderr.tmp"; echo "EXIT:$?")
    _EXIT="${raw##*EXIT:}"
    _STDOUT="${raw%EXIT:*}"
    _STDERR=$(cat "$WORK/_stderr.tmp")
    _FILE=$(cat "$tmp")
    _TMP="$tmp"
}

run_patch() {
    local fixture="$1" patch="$2"; shift 2
    local tmp="$WORK/${fixture}.test"
    cp "$FIXTURES/$fixture" "$tmp"
    local raw
    raw=$(printf '%s' "$patch" | "$FPATCH" "$tmp" "$@" 2>"$WORK/_stderr.tmp"; echo "EXIT:$?")
    _EXIT="${raw##*EXIT:}"
    _STDOUT="${raw%EXIT:*}"
    _STDERR=$(cat "$WORK/_stderr.tmp")
    _FILE=$(cat "$tmp")
    _TMP="$tmp"
}

# ── Raw: run fpatch directly (for file-not-found etc) ──
run_raw() {
    local raw
    raw=$("$@" 2>"$WORK/_stderr.tmp"; echo "EXIT:$?")
    _EXIT="${raw##*EXIT:}"
    _STDOUT="${raw%EXIT:*}"
    _STDERR=$(cat "$WORK/_stderr.tmp")
}

echo "============================================"
echo " fpatch Test Suite"
echo " binary: $(which "$FPATCH")"
echo " version: $($FPATCH --version)"
echo "============================================"
echo ""

# ═══════════════════════════════════
echo "── Section 1: JSON Input Parsing ──"

run_json basic.txt '{"edits":[{"oldText":"foo bar","newText":"replaced"}]}'
assert_contains "basic edit stdout" "replaced" "$_STDOUT"
assert_contains "basic edit file" "replaced" "$_FILE"
assert_exit   "basic edit exit"  "0" "$_EXIT"

run_json basic.txt '{"edits":[{"oldText":"baz qux","newText":"changed"}]}'
assert_contains "no path in JSON" "changed" "$_FILE"

run_json basic.txt '{"path":"ignored.txt","edits":[{"oldText":"hello world","newText":"hi"}]}'
assert_contains "path override" "hi" "$_FILE"

run_json basic.txt '{"edits":[{"oldText":"foo bar","newText":"first"},{"oldText":"baz qux","newText":"second"}]}'
assert_contains "multi-edit a" "first" "$_FILE"
assert_contains "multi-edit b" "second" "$_FILE"

run_json basic.txt '{"edits":[]}'
assert_exit   "empty edits exit" "2" "$_EXIT"
assert_contains "empty edits err" "parse_error" "$_STDERR"

run_json basic.txt 'not valid json'
assert_exit "invalid json exit" "2" "$_EXIT"

# ═══════════════════════════════════
echo ""
echo "── Section 2: Patch Text Input ──"

run_patch small.txt '
*** Update File: small.txt
-line2
+replaced
*** End of File
'
assert_contains "patch update" "replaced" "$_FILE"

run_patch small.txt '
*** Add File: small.txt
+new line here
'
assert_contains "patch add" "new line here" "$_FILE"

run_patch basic.txt '
*** Update File: basic.txt
@@ context
 hello world
-foo bar
+replaced line
 baz qux
*** End of File
'
assert_contains "patch context" "replaced line" "$_FILE"

run_patch small.txt '
*** Delete File: small.txt
'
assert_contains "patch delete" "no_change" "$_STDERR"

run_patch small.txt '
*** Update File: small.txt
-line1
+first

*** Update File: small.txt
-line3
+third
'
assert_contains "patch multi a" "first" "$_FILE"
assert_contains "patch multi b" "third" "$_FILE"

# ═══════════════════════════════════
echo ""
echo "── Section 3: Unified Diff Input ──"

run_patch small.txt '
--- a/small.txt
+++ b/small.txt
@@ -1,3 +1,3 @@
 line1
-line2
+replaced
 line3
'
assert_contains "unified diff" "replaced" "$_FILE"

run_patch small.txt '
--- a/small.txt
+++ b/small.txt
@@ -2 +2 @@
-line2
+changed
'
assert_contains "unified a/b" "changed" "$_FILE"

# Test with timestamp in header
run_patch basic.txt '--- a/basic.txt	2024-01-01 12:00:00 +0000
+++ b/basic.txt	2024-01-01 12:00:00 +0000
@@ -1,5 +1,5 @@
 hello world
-foo bar
+replaced
 baz qux
 line 4
 line 5
'
assert_contains "unified timestamp" "replaced" "$_FILE"

run_patch small.txt '
--- a/small.txt
+++ b/small.txt
@@ -1 +1 @@
-line1
+first
@@ -3 +3 @@
-line3
+third
'
assert_contains "unified multi a" "first" "$_FILE"
assert_contains "unified multi b" "third" "$_FILE"

run_patch small.txt '
@@ -1,3 +1,3 @@
 line1
-line2
+changed
 line3
'
assert_contains "bare hunks" "changed" "$_FILE"

run_patch basic.txt '
@@ -2 +2 @@
-foo bar
+replaced
'
assert_contains "bare hunks no path" "replaced" "$_FILE"

# ═══════════════════════════════════
echo ""
echo "── Section 4: Fuzzy Matching ──"

# 4.1 Fuzz 0: exact only
run_json basic.txt '{"edits":[{"oldText":"foo bar","newText":"exact"}]}' -F 0
assert_contains "fuzz-0 exact" "exact" "$_FILE"

# 4.2 Fuzz 2: full trim (content "  foo bar", pattern "foo bar")
run_json indented.txt '{"edits":[{"oldText":"foo bar","newText":"full_trim"}]}' -F 2
assert_contains "fuzz-2 full trim" "full_trim" "$_FILE"

# 4.3 Fuzz 3: unicode normalize (em-dash → hyphen)
run_json unicode.txt '{"edits":[{"oldText":"foo-bar","newText":"norm"}]}' -F 3
assert_contains "fuzz-3 unicode" "norm" "$_FILE"
assert_contains "fuzz-3 warning" "fuzzy_match" "$_STDERR"

# 4.4 Fuzz 3: smart quotes
run_json unicode.txt "{\"edits\":[{\"oldText\":\"it's working\",\"newText\":\"sq_ok\"}]}" -F 3
assert_contains "fuzz-3 smartquotes" "sq_ok" "$_FILE"

# 4.5 Fuzz 2 blocks unicode (em-dash needs fuzz 3)
run_json unicode.txt '{"edits":[{"oldText":"foo-bar","newText":"blocked"}]}' -F 2
assert_contains "fuzz-2 blocks unicode" "fuzz level" "$_STDERR"

# 4.6 Fuzz 0: substring match still works (byte-for-byte)
run_json indented.txt '{"edits":[{"oldText":"foo bar","newText":"sub_ok"}]}' -F 0
assert_contains "fuzz-0 substring" "sub_ok" "$_FILE"

# ═══════════════════════════════════
echo ""
echo "── Section 5: Edit Application Logic ──"

# 5.1 No-change = warning
run_json basic.txt '{"edits":[{"oldText":"foo bar","newText":"foo bar"}]}'
assert_contains "no-change warning" "no_change" "$_STDERR"

# 5.2 Empty oldText = insert at end
run_json small.txt '{"edits":[{"oldText":"","newText":"inserted"}]}'
assert_contains "empty insert" "inserted" "$_FILE"

# 5.3 Overlap detection: "hello world" + "world" overlap
run_json basic.txt '{"edits":[{"oldText":"hello world","newText":"X"},{"oldText":"world","newText":"Y"}]}'
assert_exit   "overlap exit" "2" "$_EXIT"
assert_contains "overlap msg" "overlap" "$_STDERR"

# 5.4 Multi edits in different positions
run_json many_lines.txt '{"edits":[{"oldText":"line3","newText":"THREE"},{"oldText":"line7","newText":"SEVEN"},{"oldText":"line2","newText":"TWO"}]}'
assert_contains "multi-edit a" "TWO" "$_FILE"
assert_contains "multi-edit b" "THREE" "$_FILE"
assert_contains "multi-edit c" "SEVEN" "$_FILE"

# 5.5 Partial success
run_json basic.txt '{"edits":[{"oldText":"foo bar","newText":"success"},{"oldText":"nonexistent_xyz","newText":"fail"}]}'
assert_exit "partial exit" "1" "$_EXIT"

# 5.6 Insert at end with non-empty file
run_json small.txt '{"edits":[{"oldText":"","newText":"appended"}]}'
assert_contains "append at end" "appended" "$_FILE"

# ═══════════════════════════════════
echo ""
echo "── Section 6: CLI Options ──"

# --check
run_json basic.txt '{"edits":[{"oldText":"foo bar","newText":"changed"}]}' --check
assert_exit   "check exit" "0" "$_EXIT"
assert_contains "check unchanged" "foo bar" "$_FILE"

# --reverse
run_json basic.txt '{"edits":[{"oldText":"hello world","newText":"foo bar"}]}' -R
# swapped: searches for "foo bar", replaces with "hello world"
assert_contains "reverse diff" "-foo bar" "$_STDOUT"
assert_exit   "reverse exit" "0" "$_EXIT"

# --backup
run_json basic.txt '{"edits":[{"oldText":"foo bar","newText":"backup_test"}]}' -b
[[ -f "${_TMP}.orig" ]] && pass "backup created" || fail "backup created" "not found"

# --output
tmp="$WORK/basic.txt.output"
cp "$FIXTURES/basic.txt" "$tmp"
run_raw "$FPATCH" "$tmp" -j -o "$WORK/output_test.txt" < <(printf '%s' '{"edits":[{"oldText":"foo bar","newText":"output_ok"}]}')
assert_exit "output exit" "0" "$_EXIT"
[[ -f "$WORK/output_test.txt" ]] && grep -qF "output_ok" "$WORK/output_test.txt" \
    && pass "output content" || fail "output content" "wrong"

# --quiet
run_json basic.txt '{"edits":[{"oldText":"foo bar","newText":"quiet_test"}]}' -q
assert_eq   "quiet stdout" "" "$_STDOUT"
assert_contains "quiet file" "quiet_test" "$_FILE"

# --strip (-p)
mkdir -p "$WORK/nested"
cp "$FIXTURES/small.txt" "$WORK/nested/small.txt"
run_raw "$FPATCH" "$WORK/nested/small.txt" -j -p 1 < <(printf '{"path":"a/nested/small.txt","edits":[{"oldText":"line2","newText":"stripped"}]}')
assert_exit "strip exit" "0" "$_EXIT"
grep -qF "stripped" "$WORK/nested/small.txt" && pass "strip content" || fail "strip content" "missing"

# --fuzz
run_json basic.txt '{"edits":[{"oldText":"foo bar","newText":"f0"}]}' -F 0
assert_contains "fuzz-flag-0" "f0" "$_FILE"
run_json basic.txt '{"edits":[{"oldText":"foo bar","newText":"f3"}]}' -F 3
assert_contains "fuzz-flag-3" "f3" "$_FILE"

# --ignore-whitespace caps fuzz
run_json unicode.txt '{"edits":[{"oldText":"foo-bar","newText":"capped"}]}' -F 3 -l
assert_contains "ignore-ws caps" "fuzz level" "$_STDERR"

# -U context
run_json basic.txt '{"edits":[{"oldText":"foo bar","newText":"ctx_test"}]}' -U 10
assert_contains "context lines" "baz qux" "$_STDOUT"

# ═══════════════════════════════════
echo ""
echo "── Section 7: Error Handling & Edge Cases ──"

# File not found
run_raw "$FPATCH" "$WORK/nonexistent.txt" -j < <(printf '{"edits":[{"oldText":"x","newText":"y"}]}')
assert_exit   "file not found exit" "2" "$_EXIT"
assert_contains "file not found msg" "file not found" "$_STDERR"

# Text not found with candidates
run_json basic.txt '{"edits":[{"oldText":"helo world","newText":"fixed"}]}'
assert_contains "candidates present" "candidates" "$_STDERR"
assert_contains "similar line" "hello world" "$_STDERR"

# Ambiguous match
run_json duplicates.txt '{"edits":[{"oldText":"line1","newText":"ambiguous"}]}'
assert_contains "ambiguous code" "ambiguous_match" "$_STDERR"

# BOM handling
printf '\xEF\xBB\xBFhello world\nfoo\n' > "$WORK/bom.test"
run_raw "$FPATCH" "$WORK/bom.test" -j < <(printf '{"edits":[{"oldText":"hello world","newText":"bom_ok"}]}')
assert_exit "bom exit" "0" "$_EXIT"
grep -qF "bom_ok" "$WORK/bom.test" && pass "bom content" || fail "bom content" "missing"

# CRLF
printf 'line1\r\nline2\r\nline3\r\n' > "$WORK/crlf.test"
run_raw "$FPATCH" "$WORK/crlf.test" -j < <(printf '{"edits":[{"oldText":"line2","newText":"crlf_ok"}]}')
xxd "$WORK/crlf.test" | grep -q "0d 0a" && pass "crlf preserved" || fail "crlf preserved" "no CRLF"
grep -qF "crlf_ok" "$WORK/crlf.test" && pass "crlf content" || fail "crlf content" "missing"

# Empty file
run_json empty.txt '{"edits":[{"oldText":"","newText":"not empty anymore"}]}'
assert_contains "empty file" "not empty anymore" "$_FILE"

# All edits fail → exit 2
run_json basic.txt '{"edits":[{"oldText":"nonexistent_a","newText":"x"},{"oldText":"nonexistent_b","newText":"y"}]}'
assert_exit "all fail exit" "2" "$_EXIT"

# Parse error from non-JSON, non-patch input (when -j is explicit)
run_raw "$FPATCH" "$FIXTURES/small.txt" -j < <(printf 'totally invalid{{{')
assert_exit "malformed json exit" "2" "$_EXIT"

# Garbage without -j flag (goes through patch parser)
run_raw "$FPATCH" "$FIXTURES/small.txt" < <(printf 'random garbage text')
assert_exit "garbage patch exit" "2" "$_EXIT"

# ═══════════════════════════════════
echo ""
echo "── Section 8: Stderr JSON Lines ──"

run_json basic.txt '{"edits":[{"oldText":"foo bar","newText":"foo bar"}]}'
assert_contains "warn level" '"level":"warning"' "$_STDERR"
assert_contains "warn code"  '"code":"no_change"' "$_STDERR"

run_json basic.txt '{"edits":[{"oldText":"nope","newText":"y"}]}'
assert_contains "err level" '"level":"error"' "$_STDERR"
assert_contains "err code"  '"code":"text_not_found"' "$_STDERR"

run_json unicode.txt '{"edits":[{"oldText":"foo-bar","newText":"z"}]}'
assert_contains "fuzzy warn" '"code":"fuzzy_match"' "$_STDERR"

# ═══════════════════════════════════
echo ""
echo "── Section 9: Diff Output Format ──"

run_json basic.txt '{"edits":[{"oldText":"foo bar","newText":"replaced"}]}'
assert_contains "diff ---" "--- a/" "$_STDOUT"
assert_contains "diff +++" "+++ b/" "$_STDOUT"
assert_contains "diff @@"  "@@" "$_STDOUT"
assert_contains "diff -" "-foo bar" "$_STDOUT"
assert_contains "diff +" "+replaced" "$_STDOUT"

# ═══════════════════════════════════
echo ""
echo "── Section 10: Real-world Agent Scenarios ──"

# Agent adding multiple things
run_json typescript.txt '{"edits":[
  {"oldText":"/// <reference path=\"lodash.d.ts\" />","newText":"/// <reference path=\"lodash.d.ts\" />\n/// <reference path=\"moment.d.ts\" />"},
  {"oldText":"import { baz } from \"./baz\";","newText":"import { baz } from \"./baz\";\nimport { qux } from \"./qux\";"}
]}'
assert_contains "agent ref" "moment.d.ts" "$_FILE"
assert_contains "agent import" "./qux" "$_FILE"

# Agent with whitespace mismatch (indented vs not)
printf 'function foo() {\n  return 42;\n}\n' > "$WORK/ws_mismatch.test"
run_raw "$FPATCH" "$WORK/ws_mismatch.test" -j < <(printf '%s' '{"edits":[{"oldText":"function foo() {\nreturn 42;\n}","newText":"function foo() {\n  return 43;\n}"}]}')
assert_exit "ws mismatch exit" "0" "$_EXIT"
grep -qF "43" "$WORK/ws_mismatch.test" && pass "ws mismatch content" || fail "ws mismatch content" "missing 43"

# Agent with smart quotes in file content
printf 'const msg = \xe2\x80\x9chello world\xe2\x80\x9d;\n' > "$WORK/smart_real.test"
run_raw "$FPATCH" "$WORK/smart_real.test" -j < <(printf '%s' '{"edits":[{"oldText":"const msg = \"hello world\";","newText":"const msg = `hello world`;"}]}')
assert_exit "smart quotes exit" "0" "$_EXIT"
grep -qF '`hello world`' "$WORK/smart_real.test" && pass "smart quotes content" || fail "smart quotes content" "missing"

# Agent inserting before first line (oldText="" matches at position 0 is... actually appends to end)
# Let's verify empty pattern behavior
run_json small.txt '{"edits":[{"oldText":"","newText":"prefix"}]}'
assert_contains "empty-pattern append" "prefix" "$_FILE"

echo ""
echo "============================================"
printf " RESULTS: ${GREEN}%d passed${NC}, ${RED}%d failed${NC}, %d total\n" "$PASS" "$FAIL" "$TOTAL"
echo "============================================"

[[ "$FAIL" -gt 0 ]] && exit 1
exit 0