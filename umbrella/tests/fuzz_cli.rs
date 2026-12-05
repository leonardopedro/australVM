//! U24 step 6 — a fixed-seed fuzz corpus over the CLI grammar.
//!
//! `cli::parse` is the first thing every invocation reaches, and UR12's defect
//! was that it matched options by prefix and consumed the next token
//! unconditionally. The unit tests in `src/cli.rs` pin the rules one at a time;
//! this corpus walks the parser with generated argument vectors and asserts the
//! *grammar's* contract for every one, so a refactor cannot restore a prefix
//! match or an accidental value consumption while the table stays green.
//!
//! The contract: `parse` returns `Ok(Parsed)` or `Err(UsageError)` and never
//! panics on any argument vector, including invalid UTF-8 and empty tokens; a
//! usage error has a non-empty message; `--help`/`--version` are an action only
//! before `--`; an accepted `Run` has a non-empty entry and no empty module; and
//! a token after `--` is a module path even when it spells an option. The
//! corpus also restates the three defects UR12 named as controls of its own:
//! prefix matching, `--entry --expect 7`, and the `--expect -7` exception.
//!
//! Deterministic: seeded xorshift, no entropy, no external corpus. A failure
//! prints seed, iteration, shape and the argument vector.

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;

use umbrella::cli::{parse, Action, Parsed};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        assert!(n > 0, "below() needs a positive bound");
        (self.next() % n as u64) as usize
    }

    fn byte(&mut self) -> u8 {
        (self.next() >> 33) as u8
    }

    fn pick<'a>(&mut self, options: &[&'a str]) -> &'a str {
        options[self.below(options.len())]
    }
}

/// Every single-valued option the grammar knows. Repeating one is a usage
/// error, so the corpus can generate the duplicate case for each by name.
const SINGLE: &[&str] = &[
    "project",
    "manifest",
    "entry",
    "austral",
    "cratedir",
    "cargo-package",
    "target-dir",
    "profile",
    "deadline-ms",
    "worker-memory-mb",
    "emit-trust-record",
    "cache-dir",
    "descriptor-document",
    "emit-wrappers",
    "build-wrappers",
    "provider",
    "expect",
];

/// Boolean switches: no value, repeating one is still a duplicate.
const BOOLEAN: &[&str] = &[
    "json",
    "locked",
    "offline",
    "deny-build-overrides",
    "liquid-required",
    "supervised",
];

/// A value each single-valued option accepts, so a duplicate reaches the
/// duplicate rule instead of failing the value's own validation first.
fn valid_value(flag: &str) -> &'static str {
    match flag {
        "project" => "p.json",
        "manifest" => "m.toml",
        "entry" => "compute",
        "austral" => "austral",
        "cratedir" => "modules/rscrate",
        "cargo-package" => "pkg",
        "target-dir" => "target",
        "profile" => "dev",
        "deadline-ms" => "5",
        "worker-memory-mb" => "64",
        "emit-trust-record" => "trust.json",
        "cache-dir" => "cache",
        "descriptor-document" => "descriptors.txt",
        "emit-wrappers" => "wrappers",
        "build-wrappers" => "wrappers",
        "provider" => "libdemo.so",
        "expect" => "7",
        other => panic!("no valid value for `{other}`"),
    }
}

/// Tokens a hostile or careless caller might put in option position.
const INTERESTING: &[&str] = &[
    "--",
    "-",
    "-x",
    "-7",
    "--help",
    "--version",
    "--json=1",
    "--manifest-garbage",
    "--proj",
    "--entry=",
    "--entry",
    "--expect",
    "--expect=-7",
    "--profile=release",
    "--profile=middle",
    "--features=a,b",
    "--",
    "module.aum",
    "--module.aum",
    "",
    "--deadline-ms=0",
    "--worker-memory-mb=18446744073709551615",
    "--cache-dir=/tmp/x",
    "compute",
    "extra.aum",
    "--\u{00e9}",
];

struct Case {
    seed: u64,
    iteration: usize,
    shape: &'static str,
    args: Vec<OsString>,
}

impl Case {
    fn fail(&self, why: String) -> ! {
        panic!(
            "fuzz case violated the CLI grammar contract\n  seed: {}\n  iteration: {}\n  shape: {}\n  argv ({} token(s)): {}\n  {why}",
            self.seed,
            self.iteration,
            self.shape,
            self.args.len(),
            show(&self.args),
        )
    }
}

fn show(args: &[OsString]) -> String {
    let mut out = String::from("[");
    for (i, arg) in args.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        match arg.to_str() {
            Some(text) => out.push_str(&format!("{text:?}")),
            None => out.push_str(&format!("<non-utf8 {:02x?}>", arg.clone().into_vec())),
        }
    }
    out.push(']');
    out
}

fn tokens(args: &[&str]) -> Vec<OsString> {
    args.iter().map(OsString::from).collect()
}

/// The last token spelled `--` splits the vector; everything after it is a
/// module path, whatever it looks like.
fn after_double_dash(args: &[OsString]) -> Option<Vec<OsString>> {
    let at = args.iter().position(|a| a == "--")?;
    Some(args[at + 1..].to_vec())
}

/// Assert everything `parse` promises for any argument vector.
fn check(case: &Case) {
    let args = case.args.clone();
    let result = std::panic::catch_unwind(move || parse(args));
    let parsed: Result<Parsed, _> = match result {
        Ok(parsed) => parsed,
        Err(_) => case.fail("parse panicked on a hostile argument vector".to_string()),
    };
    match parsed {
        Ok(parsed) => check_accepted(case, &parsed),
        Err(error) => {
            if error.to_string().trim().is_empty() {
                case.fail("refused the arguments with an empty diagnostic".to_string());
            }
        }
    }
}

fn check_accepted(case: &Case, parsed: &Parsed) {
    // Help/version can only be the action when the option appears before `--`.
    let before_double_dash = {
        let at = case
            .args
            .iter()
            .position(|a| a == "--")
            .unwrap_or(case.args.len());
        &case.args[..at]
    };
    match parsed.action {
        Action::Help => {
            if !before_double_dash.iter().any(|a| a == "--help") {
                case.fail("action is Help but no `--help` precedes `--`".to_string());
            }
        }
        Action::Version => {
            if !before_double_dash.iter().any(|a| a == "--version") {
                case.fail("action is Version but no `--version` precedes `--`".to_string());
            }
        }
        Action::Doctor => {
            // `doctor` is a subcommand only as the last token with no module
            // named; anything else would mean the subcommand swallowed a path.
            if !parsed.cli.modules.is_empty() {
                case.fail("action is Doctor but a module was recorded".to_string());
            }
            if !case.args.last().map(|a| a == "doctor").unwrap_or(false) {
                case.fail("action is Doctor but `doctor` is not the last token".to_string());
            }
        }
        Action::Run => {
            // A `--help`/`--version` before `--` always wins, so a Run with one
            // in option position would mean the parser accepted and ignored it.
            if before_double_dash
                .iter()
                .any(|a| a == "--help" || a == "--version")
            {
                case.fail("action is Run although --help/--version precedes `--`".to_string());
            }
            if parsed.cli.entry.is_empty() {
                case.fail("accepted a Run with an empty entry name".to_string());
            }
            for (i, module) in parsed.cli.modules.iter().enumerate() {
                if module.as_os_str().is_empty() {
                    case.fail(format!("accepted module {i} as an empty path"));
                }
            }
            // Every token after `--` that is non-empty must be present, in
            // order, at the tail of `modules`: the terminator means "paths,
            // even if they spell an option".
            if let Some(tail) = after_double_dash(&case.args) {
                let expected: Vec<_> = tail.into_iter().filter(|a| !a.is_empty()).collect();
                let got: Vec<OsString> = parsed
                    .cli
                    .modules
                    .iter()
                    .map(|p| p.clone().into_os_string())
                    .collect();
                if got.len() < expected.len() {
                    case.fail(format!(
                        "{} module(s) after `--`, but only {} module(s) parsed",
                        expected.len(),
                        got.len()
                    ));
                }
                let start = got.len() - expected.len();
                if got[start..] != expected[..] {
                    case.fail(format!(
                        "modules after `--` were not preserved: expected {:?}, got {:?}",
                        show(&expected),
                        show(&got[start..])
                    ));
                }
            }
        }
    }
    // The profile is always the parsed one from a closed set.
    let profile = parsed.cli.profile.as_str();
    if !matches!(profile, "dev" | "release") {
        case.fail(format!("accepted profile {profile:?}"));
    }
}

/// A random vector of interesting tokens, sometimes with a valid prefix.
fn gen_args(rng: &mut Rng, shape: usize) -> Vec<OsString> {
    match shape {
        // Pure noise over the interesting tokens.
        0 => {
            let len = rng.below(8);
            (0..len)
                .map(|_| OsString::from(rng.pick(INTERESTING)))
                .collect()
        }
        // A valid prefix followed by noise.
        1 => {
            let mut args = tokens(&["--project", "p.json", "--entry", "compute"]);
            let len = rng.below(6);
            for _ in 0..len {
                args.push(OsString::from(rng.pick(INTERESTING)));
            }
            args
        }
        // A single-valued option repeated, in inline or separate form.
        2 => {
            let flag = rng.pick(SINGLE);
            let inline = rng.below(2) == 0;
            let first = if inline {
                format!("--{flag}={}", valid_value(flag))
            } else {
                format!("--{flag}")
            };
            let mut args = vec![OsString::from(first)];
            if !inline {
                args.push(OsString::from(valid_value(flag)));
            }
            args.push(OsString::from(format!(
                "--{flag}={}",
                valid_value(flag)
            )));
            args
        }
        // A boolean switch repeated.
        3 => {
            let flag = rng.pick(BOOLEAN);
            tokens(&[&format!("--{flag}"), &format!("--{flag}")])
        }
        // A known option truncated or extended: a prefix match would accept it.
        4 => {
            let flag = rng.pick(SINGLE);
            let cut = 1 + rng.below(flag.len());
            tokens(&[&format!("--{}", &flag[..cut])])
        }
        // An option in value position.
        5 => {
            let flag = rng.pick(SINGLE);
            tokens(&[&format!("--{flag}"), "--json"])
        }
        // Invalid UTF-8 in a path (must parse) or as an entry name (must be
        // refused by the UTF-8 rule, not by panicking).
        6 => {
            let mut bad = vec![0xff, 0xfe, 0x80];
            if rng.below(2) == 0 {
                let mut args = tokens(&["--manifest"]);
                args.push(OsString::from_vec(std::mem::take(&mut bad)));
                args
            } else {
                let mut args = tokens(&["--entry"]);
                args.push(OsString::from_vec(std::mem::take(&mut bad)));
                args
            }
        }
        // `--expect` with an i64 at its edges, negative and malformed.
        7 => {
            let value = rng.pick(&[
                "-7",
                "-9223372036854775808",
                "9223372036854775807",
                "9223372036854775808",
                "-x",
                "notanint",
                "--",
                "",
            ]);
            if rng.below(2) == 0 {
                tokens(&["--expect", value])
            } else {
                tokens(&[&format!("--expect={value}")])
            }
        }
        // A `--` terminator with options after it.
        _ => {
            let mut args = tokens(&["--entry", "compute", "--"]);
            let len = rng.below(4);
            for _ in 0..len {
                args.push(OsString::from(rng.pick(INTERESTING)));
            }
            args
        }
    }
}

fn shape_name(shape: usize) -> &'static str {
    const NAMES: [&str; 9] = [
        "noise",
        "valid-prefix-plus-noise",
        "duplicate-single",
        "duplicate-boolean",
        "option-prefix",
        "option-in-value-position",
        "invalid-utf8",
        "expect-edge",
        "double-dash-tail",
    ];
    NAMES[shape]
}

#[test]
fn the_cli_grammar_holds_its_contract() {
    let mut accepted = 0usize;
    let mut refused = 0usize;
    for seed in [0xc11_0001u64, 0xc11_0002, 0xc11_0003, 0xc11_0004] {
        let mut rng = Rng(seed);
        for iteration in 0..400 {
            let shape = rng.below(9);
            let args = gen_args(&mut rng, shape);
            let case = Case {
                seed,
                iteration,
                shape: shape_name(shape),
                args,
            };
            check(&case);
            let again = case.args.clone();
            match std::panic::catch_unwind(move || parse(again)) {
                Ok(Ok(_)) => accepted += 1,
                Ok(Err(_)) => refused += 1,
                Err(_) => case.fail("parse panicked on the second call".to_string()),
            }
        }
    }
    assert!(
        accepted >= 20,
        "only {accepted} of 1600 generated argument vectors were accepted"
    );
    assert!(
        refused >= 400,
        "only {refused} of 1600 generated argument vectors were refused"
    );
}

/// UR12's three defects, restated as controls of the corpus itself.
#[test]
fn the_three_ur12_defects_stay_fixed() {
    // A prefix is not an option.
    let error = parse(tokens(&["--manifest-garbage", "m.toml"]))
        .expect_err("a prefix must not be read as `--manifest`");
    assert!(
        error.to_string().contains("unknown option `--manifest-garbage`"),
        "{error}"
    );
    // An option is never consumed as another option's value.
    let error = parse(tokens(&["--entry", "--expect", "7"]))
        .expect_err("`--entry` must not take `--expect` as its value");
    assert!(error.to_string().contains("needs a value"), "{error}");
    // A negative integer is the one value that is not an option.
    let parsed = parse(tokens(&["--expect", "-7", "module.aum"]))
        .expect("`--expect -7` is unambiguous");
    assert_eq!(parsed.cli.expect, Some(-7));
    let parsed = parse(tokens(&["--entry", "compute", "--", "--help"]))
        .expect("`--` makes `--help` a module path");
    assert_eq!(parsed.action, Action::Run);
    assert_eq!(
        parsed.cli.modules,
        vec![std::path::PathBuf::from("--help")],
        "a path after `--` is taken verbatim"
    );
}

/// Every single-valued option refuses a repeat, and the diagnostic names it.
#[test]
fn every_single_valued_option_refuses_a_repeat() {
    for flag in SINGLE {
        let value = valid_value(flag);
        let error = parse(tokens(&[
            &format!("--{flag}={value}"),
            &format!("--{flag}={value}"),
            "module.aum",
        ]))
        .expect_err("a repeated single-valued option must be refused");
        assert!(
            error.to_string().contains(&format!("duplicate option `--{flag}`")),
            "{flag}: {error}"
        );
    }
    for flag in BOOLEAN {
        let error = parse(tokens(&[&format!("--{flag}"), &format!("--{flag}")]))
            .expect_err("a repeated switch must be refused");
        assert!(
            error.to_string().contains(&format!("duplicate option `--{flag}`")),
            "{flag}: {error}"
        );
    }
}
