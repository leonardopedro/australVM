//! Coverage-guided fuzzing of the CLI grammar.
//!
//! The fixed-seed corpus in `umbrella/tests/fuzz_cli.rs` is the deterministic
//! evidence; this target lets libFuzzer's coverage feedback reach argument
//! vectors the generator does not name. The input is a NUL-separated argv, so
//! every byte string is a valid vector and libFuzzer composes tokens itself.
//! `parse` must never panic, a usage error must be non-empty, `--help`/
//! `--version` win only before `--`, and a token after `--` stays a module path.
//! A crash is a finding and libFuzzer writes it under `fuzz/corpus/cli/`.
#![no_main]

use std::ffi::OsString;
use std::path::PathBuf;

use libfuzzer_sys::fuzz_target;
use umbrella::cli::{parse, Action, Parsed};

#[cfg(unix)]
fn token(bytes: &[u8]) -> OsString {
    use std::os::unix::ffi::OsStringExt;
    OsString::from_vec(bytes.to_vec())
}

#[cfg(not(unix))]
fn token(bytes: &[u8]) -> OsString {
    OsString::from(String::from_utf8_lossy(bytes).into_owned())
}

/// NUL splits the vector; everything else, invalid UTF-8 included, is passed
/// through verbatim because paths are `OsString`, not `String`.
fn argv(data: &[u8]) -> Vec<OsString> {
    if data.is_empty() {
        return Vec::new();
    }
    data.split(|b| *b == 0).map(token).collect()
}

fn check_accepted(args: &[OsString], parsed: &Parsed) {
    let before_double_dash = {
        let at = args.iter().position(|a| a == "--").unwrap_or(args.len());
        &args[..at]
    };
    match parsed.action {
        Action::Help => assert!(
            before_double_dash.iter().any(|a| a == "--help"),
            "action is Help but no `--help` precedes `--`"
        ),
        Action::Version => assert!(
            before_double_dash.iter().any(|a| a == "--version"),
            "action is Version but no `--version` precedes `--`"
        ),
        Action::Doctor => {
            // `doctor` is a subcommand only as the last token, and only when
            // no module has been named; a Doctor with a module recorded would
            // mean the subcommand swallowed a path.
            assert!(
                parsed.cli.modules.is_empty(),
                "action is Doctor but a module was recorded"
            );
            assert!(
                args.last().map(|a| a == "doctor").unwrap_or(false),
                "action is Doctor but `doctor` is not the last token"
            );
        }
        Action::Run => {
            // A `--help`/`--version` before `--` always wins, so a Run with one
            // in option position would mean the parser accepted and ignored it.
            assert!(
                !before_double_dash
                    .iter()
                    .any(|a| a == "--help" || a == "--version"),
                "action is Run although --help/--version precedes `--`"
            );
            assert!(
                !parsed.cli.entry.is_empty(),
                "accepted a Run with an empty entry name"
            );
            for (i, module) in parsed.cli.modules.iter().enumerate() {
                assert!(
                    !module.as_os_str().is_empty(),
                    "accepted module {i} as an empty path"
                );
            }
            // Every non-empty token after `--` is a module path, in order, at
            // the tail of `modules`: the terminator means "paths, even if they
            // spell an option".
            if let Some(at) = args.iter().position(|a| a == "--") {
                let expected: Vec<OsString> = args[at + 1..]
                    .iter()
                    .filter(|a| !a.is_empty())
                    .cloned()
                    .collect();
                let got: Vec<PathBuf> = parsed.cli.modules.clone();
                assert!(
                    got.len() >= expected.len(),
                    "{} module(s) after `--`, but only {} module(s) parsed",
                    expected.len(),
                    got.len()
                );
                let start = got.len() - expected.len();
                assert_eq!(
                    &got[start..],
                    &expected[..],
                    "modules after `--` were not preserved"
                );
            }
        }
    }
    assert!(
        matches!(parsed.cli.profile.as_str(), "dev" | "release"),
        "accepted profile {:?}",
        parsed.cli.profile.as_str()
    );
}

fn check(data: &[u8]) {
    let args = argv(data);
    let first = parse(args.clone());
    match &first {
        Ok(parsed) => check_accepted(&args, parsed),
        Err(error) => assert!(
            !error.to_string().trim().is_empty(),
            "refused the arguments with an empty diagnostic"
        ),
    }
    // The same vector must always produce the same answer.
    match (first, parse(args.clone())) {
        (Ok(a), Ok(b)) => assert_eq!(a, b, "the same argv parsed to different CLIs"),
        (Err(a), Err(b)) => assert_eq!(
            a.to_string(),
            b.to_string(),
            "the same argv produced a different diagnostic"
        ),
        (first, second) => panic!(
            "the same argv was answered twice differently: {} then {}",
            first.is_ok(),
            second.is_ok()
        ),
    }
    // An empty vector is the one vector a caller can always write.
    let empty = argv(b"");
    match parse(empty) {
        Ok(parsed) => assert_eq!(parsed.action, Action::Run, "empty argv is not a run"),
        Err(error) => assert!(!error.to_string().trim().is_empty(), "empty argv: {error}"),
    }
}

fuzz_target!(|data: &[u8]| {
    check(data);
});
