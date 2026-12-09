//! `termux2avm <recipes-dir> --plan <plan.json> --scripts <dir>`
//!
//! Translates a `termux-packages` tree into an `avm-eval` plan and one stage
//! script per derivation. See `avm_termux` for what is read and emitted.

use std::path::PathBuf;
use std::process::ExitCode;

const VALUE_FLAGS: &[&str] = &["--plan", "--scripts", "--tiers", "--tier"];

fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter()
        .position(|arg| arg == name)
        .and_then(|index| args.get(index + 1))
        .map(String::as_str)
}

/// Every operand, with each flag's value skipped. A real checkout's recipes
/// live in `packages/` and `x11-packages/`, and a tier spans both.
fn positionals(args: &[String]) -> Vec<&str> {
    let mut out = Vec::new();
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        if VALUE_FLAGS.contains(&arg) {
            index += 2;
            continue;
        }
        if arg.starts_with('-') && arg.len() > 1 {
            index += 1;
            continue;
        }
        out.push(arg);
        index += 1;
    }
    out
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!(
            "usage: termux2avm <recipes-dir>... --plan <plan.json> --scripts <dir>\n\
             \x20      [--tiers <tiers.json> --tier <n>]\n\
             \n\
             Reads every <recipes-dir>/<package>/build.sh (and its\n\
             *.subpackage.sh files) from every root — a checkout's packages\n\
             and x11-packages resolve against each other — and writes a\n\
             *.subpackage.sh files) and writes a deterministic stdenv.build\n\
             plan plus one stage script per derivation. With --tiers/--tier,\n\
             only that tier's members and their transitive dependencies are\n\
             emitted; members with no recipe are reported, not dropped.\n\
             Literal TERMUX_PKG_SRCURL/SHA256 pairs go into the plan's\n\
             source_urls, which avm-pkg build-chain downloads and verifies."
        );
        return ExitCode::SUCCESS;
    }
    match run(&args) {
        Ok(report) => {
            println!("{report}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("termux2avm: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<serde_json::Value, String> {
    let recipes = positionals(args);
    if recipes.is_empty() {
        return Err("needs at least one recipes directory".to_string());
    }
    let plan = flag(args, "--plan")
        .ok_or_else(|| "--plan <plan.json> names the file to write".to_string())?;
    let scripts = flag(args, "--scripts")
        .ok_or_else(|| "--scripts <dir> names where stage scripts go".to_string())?;

    let roots: Vec<PathBuf> = recipes.iter().map(|root| PathBuf::from(*root)).collect();
    let translation =
        avm_termux::translate_all(&roots).map_err(|error| error.to_string())?;
    let (translation, tier) = match (flag(args, "--tier"), flag(args, "--tiers")) {
        (None, None) => (translation, None),
        (Some(number), Some(manifest)) => {
            let text = std::fs::read_to_string(manifest)
                .map_err(|error| format!("read {manifest}: {error}"))?;
            let manifest = avm_termux::TierManifest::parse(&text)
                .map_err(|error| error.to_string())?;
            let number: u32 = number
                .parse()
                .map_err(|error| format!("--tier `{number}`: {error}"))?;
            let selection = translation
                .select_tier(&manifest, number)
                .map_err(|error| error.to_string())?;
            (
                selection.translation,
                Some(serde_json::json!({
                    "manifest": manifest,
                    "tier": number,
                    "missing": selection.missing,
                })),
            )
        }
        (Some(_), None) => return Err("--tier needs --tiers <file>".to_string()),
        (None, Some(_)) => return Err("--tiers needs --tier <n>".to_string()),
    };
    translation
        .write(&PathBuf::from(plan), &PathBuf::from(scripts))
        .map_err(|error| error.to_string())?;
    let subpackages = translation
        .derivations
        .iter()
        .filter(|derived| {
            derived
                .recipe
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.ends_with(".subpackage.sh"))
        })
        .count();
    Ok(serde_json::json!({
        "recipes": recipes,
        "plan": plan,
        "scripts": scripts,
        "derivations": translation.derivations.len(),
        "subpackages": subpackages,
        "sources": translation
            .derivations
            .iter()
            .map(|derived| derived.sources.len())
            .sum::<usize>(),
        "unsourced_recipes": translation.unsourced_recipes.len(),
        "skipped_dependencies": translation.skipped_dependencies,
        "tier": tier,
    }))
}
