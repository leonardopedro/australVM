//! `termux2avm <recipes-dir> --plan <plan.json> --scripts <dir>`
//!
//! Translates a `termux-packages` tree into an `avm-eval` plan and one stage
//! script per derivation. See `avm_termux` for what is read and emitted.

use std::path::PathBuf;
use std::process::ExitCode;

fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter()
        .position(|arg| arg == name)
        .and_then(|index| args.get(index + 1))
        .map(String::as_str)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!(
            "usage: termux2avm <recipes-dir> --plan <plan.json> --scripts <dir>\n\
             \n\
             Reads every <recipes-dir>/<package>/build.sh (and its\n\
             *.subpackage.sh files) and writes a deterministic stdenv.build\n\
             plan plus one stage script per derivation."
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
    let positional = |name: &str| -> Option<&str> { flag(args, name) };
    let recipes = args
        .iter()
        .enumerate()
        .filter(|(index, arg)| {
            !arg.starts_with('-')
                && !matches!(
                    args.get(index.wrapping_sub(1)).map(String::as_str),
                    Some("--plan" | "--scripts")
                )
        })
        .map(|(_, arg)| arg.as_str())
        .next()
        .ok_or_else(|| "needs a recipes directory".to_string())?;
    let plan = positional("--plan")
        .ok_or_else(|| "--plan <plan.json> names the file to write".to_string())?;
    let scripts =
        positional("--scripts").ok_or_else(|| "--scripts <dir> names where stage scripts go".to_string())?;

    let translation =
        avm_termux::translate(&PathBuf::from(recipes)).map_err(|error| error.to_string())?;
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
        "skipped_dependencies": translation.skipped_dependencies,
    }))
}
