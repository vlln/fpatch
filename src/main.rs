use clap::Parser;
use std::io::Read;
use std::path::PathBuf;

/// Fuzzy patch — apply approximate text edits to files.
///
/// Reads edits from stdin (JSON or patch text) and applies them to ORIGFILE.
/// Outputs a unified diff to stdout. Errors go to stderr as JSON Lines.
///
/// Usage aligns with GNU patch: fpatch [OPTIONS] ORIGFILE [PATCHFILE]
/// With PATCHFILE omitted or "-", input is read from stdin.
#[derive(Parser, Debug)]
#[command(name = "fpatch", version, about)]
struct Cli {
    /// File to patch (same semantics as patch's ORIGFILE)
    origfile: Option<PathBuf>,

    /// Patch input file (same semantics as patch's PATCHFILE); omit or use "-" for stdin
    patchfile: Option<PathBuf>,

    /// Read JSON input instead of patch text
    #[arg(short = 'j', long)]
    json: bool,

    /// Dry-run: validate matches only, don't modify files
    #[arg(short = 'c', long)]
    check: bool,

    /// Number of context lines in diff output
    #[arg(short = 'U', long, default_value = "3")]
    unified: usize,

    /// Suppress diff output on success
    #[arg(short = 'q', long)]
    quiet: bool,

    /// Create a backup of ORIGFILE as ORIGFILE.orig before patching
    #[arg(short = 'b', long)]
    backup: bool,

    /// Reverse the edit: swap oldText and newText
    #[arg(short = 'R', long)]
    reverse: bool,

    /// Output the result to FILE instead of modifying ORIGFILE in-place
    #[arg(short = 'o', long)]
    output: Option<PathBuf>,

    /// Strip NUM leading path components from file paths in patch text
    #[arg(short = 'p', long, default_value = "0")]
    strip: usize,

    /// Fuzz level: 0=exact only, 1=+trim-end, 2=+full-trim, 3=+unicode normalize (default)
    #[arg(short = 'F', long, default_value = "3")]
    fuzz: u8,

    /// Ignore whitespace differences (equivalent to -F 2)
    #[arg(short = 'l', long)]
    ignore_whitespace: bool,
}

fn main() {
    let cli = Cli::parse();

    // Read patch input from PATCHFILE or stdin
    let input = match &cli.patchfile {
        Some(path) if path != &PathBuf::from("-") => {
            std::fs::read_to_string(path).unwrap_or_else(|e| {
                eprintln!(
                    r#"{{"level":"error","code":"io_error","message":"failed to read patchfile '{}': {}"}}"#,
                    path.display(),
                    e
                );
                std::process::exit(2);
            })
        }
        _ => {
            let mut buf = String::new();
            if let Err(e) = std::io::stdin().read_to_string(&mut buf) {
                eprintln!(
                    r#"{{"level":"error","code":"io_error","message":"failed to read stdin: {}"}}"#,
                    e
                );
                std::process::exit(2);
            }
            buf
        }
    };

    // Determine input format: explicit flag > auto-detect
    let is_json = cli.json || input.trim_start().starts_with('{');

    // Parse input
    let mut plan = if is_json {
        match fpatch::input::parse_json(&input) {
            Ok(plan) => plan,
            Err(e) => {
                eprintln!(
                    r#"{{"level":"error","code":"parse_error","message":"{}"}}"#,
                    e
                );
                std::process::exit(2);
            }
        }
    } else {
        match fpatch::input::parse_patch(&input) {
            Ok(plan) => plan,
            Err(e) => {
                eprintln!(
                    r#"{{"level":"error","code":"parse_error","message":"{}"}}"#,
                    e
                );
                std::process::exit(2);
            }
        }
    };

    // Apply --strip to path if provided in plan
    if cli.strip > 0 {
        if let Some(ref path) = plan.path {
            let stripped: PathBuf = path.components().skip(cli.strip).collect();
            plan.path = Some(stripped);
        }
    }

    // Override path from positional ORIGFILE
    if let Some(origfile) = cli.origfile {
        plan.path = Some(origfile);
    }

    // Ensure we have a path
    let path = plan.path.as_deref().unwrap_or_else(|| {
        eprintln!(
            r#"{{"level":"error","code":"parse_error","message":"no file path specified in input or as argument"}}"#
        );
        std::process::exit(2);
    });

    // Apply --reverse: swap oldText and newText
    if cli.reverse {
        for edit in &mut plan.edits {
            std::mem::swap(&mut edit.old_text, &mut edit.new_text);
        }
    }

    // Apply effective fuzz level (--ignore-whitespace caps at full-trim)
    let fuzz_level = if cli.ignore_whitespace {
        cli.fuzz.min(2)
    } else {
        cli.fuzz
    };

    // Create backup if requested
    if cli.backup && !cli.check {
        let backup_path = format!("{}.orig", path.display());
        if let Err(e) = std::fs::copy(path, &backup_path) {
            eprintln!(
                r#"{{"level":"error","code":"io_error","message":"failed to create backup '{}': {}"}}"#,
                backup_path, e
            );
            std::process::exit(2);
        }
    }

    // Execute
    let result = if cli.check {
        fpatch::edit::check_edits(&plan, fuzz_level)
    } else {
        fpatch::edit::apply_edits(&plan, false, cli.output.as_deref(), fuzz_level, cli.unified)
    };

    match result {
        Ok(apply_result) => {
            // Print diff to stdout (unless quiet)
            if !cli.quiet && !apply_result.diff.is_empty() {
                println!("{}", apply_result.diff);
            }

            // Print warnings (no_change, fuzzy_match) to stderr
            for warning in &apply_result.warnings {
                eprintln!("{}", warning);
            }

            // Print failures to stderr
            for failed in &apply_result.failed {
                let candidates = failed
                    .candidates
                    .as_ref()
                    .map(|c| {
                        let arr: Vec<&str> = c.iter().map(|s| s.as_str()).collect();
                        serde_json::to_string(&arr).unwrap_or_else(|_| "[]".into())
                    })
                    .unwrap_or_else(|| "null".into());

                eprintln!(
                    r#"{{"level":"error","code":"{}","edit_index":{},"message":"{}","candidates":{}}}"#,
                    failed.code, failed.index, failed.message, candidates
                );
            }

            // Exit code
            if apply_result.failed.is_empty() {
                std::process::exit(0);
            } else if apply_result.applied.is_empty() {
                std::process::exit(2);
            } else {
                std::process::exit(1);
            }
        }
        Err(e) => {
            eprintln!(
                r#"{{"level":"error","code":"apply_error","message":"{}"}}"#,
                e
            );
            std::process::exit(2);
        }
    }
}
