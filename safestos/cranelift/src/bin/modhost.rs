//! `modhost` — module host for the unfer kernel module system.
//!
//! Subcommands:
//!   authorize   <manifest.toml> <module> <uk_symbol> [--json]  — check authorization
//!   verify      <module-dir> [--json]  — check the D18 verification profile/evidence
//!   host        <module-dir> --call <ep> [--args ...] [--args-json <json>] [--repeat N] [--swap <dir>] [--peer <node>] [--json]
//!
//!   `--peer <node>` treats the call as arriving from that authenticated peer:
//!   it dispatches through `ModuleHost::call_from_peer`, which requires the
//!   loaded instance to serve exactly that node (`[module] node`), to be live,
//!   and to be granted the entrypoint at this receiver (D08).
//!   host-legacy <austral-path> <module-src>... -- <entrypoint>...
//!
//! The `host` subcommand loads a pre-compiled module directory (module.cps +
//! module.toml), compiles it once via the Cranelift JIT, then calls entrypoints
//! without recompiling. Supports hot-swap via --swap.
//!
//! Exit codes: 0 = success, 1 = denied/error, 2 = usage error.
//!
//! CLI contracts (adapted from celld):
//!   * `--help` anywhere (before host-legacy's `--`) prints usage on stdout and
//!     exits 0; an unknown option or a malformed/missing option value is a
//!     usage error on stderr + exit 2 — never a silent default. In
//!     particular `--args` used to *drop* non-integer tokens, so the module
//!     ran with fewer arguments than the caller asked for.
//!   * `--json` (authorize, host) prints one structured JSON object per line
//!     on stdout: a `decision`, `loaded`, `attestation`, `swapped`, `call`,
//!     or `error` event. Human diagnostics stay on stderr in both modes, so
//!     stdout is machine-clean under `--json` and byte-identical to the
//!     historical transcript without it.

use austral_cranelift_bridge::auth::{self, ManifestAuthEngine};
use austral_cranelift_bridge::liquid_attest;
use austral_cranelift_bridge::module::{ModuleHost, ModuleManifest};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, Command, ExitCode, Stdio};

const USAGE_AUTHORIZE: &str =
    "usage: modhost authorize <manifest.toml> <module> <uk_symbol> [--json]";
const USAGE_HOST: &str = "usage: modhost host <module-dir> --call <ep> [--args ...] \
                           [--args-json <json>] [--repeat N] [--swap <dir>] \
                           [--peer <node>] [--allow-ring] [--allow-gpu] [--json]";
const USAGE_VERIFY: &str = "usage: modhost verify <module-dir> [--json]";
const USAGE_LEGACY: &str =
    "usage: modhost host-legacy <austral-path> <module-src>... -- <entrypoint>...";

/// A usage error: message + the relevant usage line on stderr, exit 2.
fn usage_error(msg: &str, usage: &str) -> ExitCode {
    eprintln!("modhost: {msg}");
    eprintln!("{usage}");
    ExitCode::from(2)
}

/// One structured event on stdout, only under `--json`.
fn emit(json: bool, event: serde_json::Value) {
    if json {
        println!("{event}");
    }
}

/// The value for `flag` sitting at `args[*i]`. A missing value, or one that
/// looks like another option, is a usage error instead of a silent fallback
/// to the default (`--call` at end-of-args used to keep the default
/// entrypoint; `--repeat` a malformed number used to keep 1).
fn opt_value(args: &[String], i: &mut usize, flag: &str, usage: &str) -> Result<String, ExitCode> {
    *i += 1;
    match args.get(*i) {
        None => Err(usage_error(&format!("{flag} requires a value"), usage)),
        Some(v) if v.starts_with("--") => Err(usage_error(
            &format!("{flag} requires a value, got {v:?}"),
            usage,
        )),
        Some(v) => Ok(v.clone()),
    }
}

/// Host runtime primitives for JIT-compiled Austral modules.
///
/// The Rust library (`austral_cranelift_bridge`) now provides `au_*`
/// itself (self-contained `.so`, see `src/lib.rs`), so modhost inherits
/// them from the rlib it links; the OCaml FFI provides identical copies
/// in `lib/rust_bridge.c` (ELF interposition: the executable's copies win).
fn cmd_authorize(manifest_path: &str, principal: &str, symbol: &str, json: bool) -> ExitCode {
    let toml = match std::fs::read_to_string(manifest_path) {
        Ok(s) => s,
        Err(e) => {
            emit(
                json,
                serde_json::json!({
                    "event": "error", "kind": "manifest_unreadable",
                    "detail": format!("cannot read manifest {manifest_path}: {e}"),
                }),
            );
            eprintln!("modhost: cannot read manifest {manifest_path}: {e}");
            return ExitCode::from(2);
        }
    };
    let engine = match ManifestAuthEngine::from_toml_str(&toml) {
        Ok(e) => e,
        Err(e) => {
            emit(
                json,
                serde_json::json!({
                    "event": "error", "kind": "manifest_invalid",
                    "detail": format!("invalid manifest: {e}"),
                }),
            );
            eprintln!("modhost: invalid manifest: {e}");
            return ExitCode::from(2);
        }
    };
    auth::set_auth_engine(Box::new(engine));

    match auth::check(principal, "Call", symbol) {
        Ok(()) => {
            emit(
                json,
                serde_json::json!({
                    "event": "decision", "allowed": true,
                    "principal": principal, "symbol": symbol,
                }),
            );
            if !json {
                println!("ALLOW: module '{principal}' may Call '{symbol}'");
            }
            ExitCode::SUCCESS
        }
        Err(reason) => {
            emit(
                json,
                serde_json::json!({
                    "event": "decision", "allowed": false,
                    "principal": principal, "symbol": symbol,
                    "reason": &reason,
                }),
            );
            eprintln!("UK-4001 CallDenied: {reason}");
            ExitCode::from(1)
        }
    }
}

/// Read a module's `[verify]` posture and run the D18 profile/evidence gate.
///
/// Returns `Ok(note)` to proceed, `Err(reason)` to refuse. A missing or
/// unparseable `module.toml` is not an attestation failure: the module simply
/// declares nothing about verification. The legacy `liquid.ok` gate stays
/// active alongside the versioned `verification.ok` gate.
fn verification_posture(module_dir: &Path) -> Result<String, String> {
    let manifest_path = module_dir.join("module.toml");
    let toml = match std::fs::read_to_string(&manifest_path) {
        Ok(t) => t,
        Err(_) => return liquid_attest::verify_module(module_dir, auth::LiquidMode::Off),
    };
    let manifest = ModuleManifest::from_toml_str(&toml).map_err(|e| {
        format!(
            "VerificationManifestInvalid: {}: {}",
            manifest_path.display(),
            e
        )
    })?;
    let engine = ManifestAuthEngine::from_toml_str(&toml).map_err(|e| {
        format!(
            "VerificationManifestInvalid: {}: {}",
            manifest_path.display(),
            e
        )
    })?;
    let mode = engine.liquid_mode();
    let quals = engine.liquid_qualifiers();
    // A versioned profile is attested by `verification.ok`, which records the
    // liquid verdict alongside the other requirements. Running the legacy
    // `liquid.ok` gate as well would demand a second, redundant artifact.
    let legacy_mode = if manifest.verification.requires_evidence() {
        auth::LiquidMode::Off
    } else {
        mode
    };
    let liquid_note = liquid_attest::verify_module(module_dir, legacy_mode)?;
    let profile_note = manifest
        .verification
        .check_evidence(module_dir, manifest.strict)?;
    let mut notes = vec![liquid_note, profile_note];
    notes.retain(|n| !n.is_empty() && n != "verification profile is legacy/off");
    if !quals.is_empty() {
        notes.push(format!("qualifiers: {}", quals.join(", ")));
    }
    Ok(notes.join("; "))
}

fn cmd_verify(args: &[String]) -> ExitCode {
    let json = args.iter().skip(2).any(|t| t == "--json");
    let positional: Vec<&str> = args
        .iter()
        .skip(2)
        .filter(|t| t.as_str() != "--json")
        .map(String::as_str)
        .collect();
    if positional.len() != 1 {
        return usage_error("verify takes exactly one module directory", USAGE_VERIFY);
    }
    let module_dir = Path::new(positional[0]);
    match verification_posture(module_dir) {
        Ok(note) => {
            emit(
                json,
                serde_json::json!({"event": "verification", "accepted": true, "note": note}),
            );
            if !json {
                println!("modhost: verification accepted: {note}");
            }
            ExitCode::SUCCESS
        }
        Err(reason) => {
            emit(
                json,
                serde_json::json!({"event": "error", "kind": "verification_refused", "detail": reason}),
            );
            eprintln!("modhost: refusing verification: {reason}");
            ExitCode::from(1)
        }
    }
}

fn cmd_host(args: &[String]) -> ExitCode {
    let module_dir = Path::new(&args[2]);

    let mut entrypoint = String::from("run");
    let mut call_args: Vec<i64> = Vec::new();
    let mut args_json: Option<String> = None;
    let mut repeat: u64 = 1;
    let mut swap_dir: Option<String> = None;
    let mut peer: Option<String> = None;
    let mut allow_ring = false;
    let mut allow_gpu = false;
    let mut json = false;

    let mut i = 3;
    while i < args.len() {
        match args[i].as_str() {
            "--call" => match opt_value(args, &mut i, "--call", USAGE_HOST) {
                Ok(v) => entrypoint = v,
                Err(code) => return code,
            },
            "--args-json" => match opt_value(args, &mut i, "--args-json", USAGE_HOST) {
                Ok(v) => args_json = Some(v),
                Err(code) => return code,
            },
            "--args" => {
                i += 1;
                while i < args.len() && !args[i].starts_with("--") {
                    // Strict: a non-integer token used to be dropped
                    // silently, shifting every later positional argument.
                    match args[i].parse::<i64>() {
                        Ok(v) => call_args.push(v),
                        Err(_) => {
                            return usage_error(
                                &format!("--args expects integers, got {:?}", args[i]),
                                USAGE_HOST,
                            )
                        }
                    }
                    i += 1;
                }
                continue;
            }
            "--repeat" => match opt_value(args, &mut i, "--repeat", USAGE_HOST) {
                Ok(v) => match v.parse::<u64>() {
                    Ok(n) => repeat = n,
                    Err(_) => {
                        return usage_error(
                            &format!("--repeat expects a whole number, got {v:?}"),
                            USAGE_HOST,
                        )
                    }
                },
                Err(code) => return code,
            },
            "--swap" => match opt_value(args, &mut i, "--swap", USAGE_HOST) {
                Ok(v) => swap_dir = Some(v),
                Err(code) => return code,
            },
            // D08: the peer identity the *transport* authenticated. Until the
            // distributed transport lands (D11/D17), this front door takes it
            // from the operator: what it decides is that a call is dispatched
            // only when the loaded instance serves exactly this node, holds a
            // grant here, and is still live — and that a local module, or a
            // different node, is refused.
            "--peer" => match opt_value(args, &mut i, "--peer", USAGE_HOST) {
                Ok(v) => peer = Some(v),
                Err(code) => return code,
            },
            // L9: grant the zero-copy ring tier to a module whose manifest asks
            // for it (`[limits] ipc = "ring"`). Off by default.
            "--allow-ring" => allow_ring = true,
            // L12: grant the GPU batch tier to a module whose manifest asks for
            // it (`[limits] gpu = "batch"`). Off by default.
            "--allow-gpu" => allow_gpu = true,
            "--json" => json = true,
            other => return usage_error(&format!("unknown option '{other}'"), USAGE_HOST),
        }
        i += 1;
    }

    let mut host = ModuleHost::new();
    // L9: the ring tier is the host's to grant. `modhost` grants it only when the
    // caller says so on the command line, so a manifest that asks for
    // `ipc = "ring"` is refused (LFI-7102) under the default policy.
    host.set_ring_allowed(allow_ring);
    // L12: the GPU batch tier is the host's to grant too. A manifest that asks
    // for `gpu = "batch"` is refused (LFI-7155) under the default policy.
    host.set_gpu_allowed(allow_gpu);

    match host.load(module_dir) {
        Ok(handle) => {
            emit(
                json,
                serde_json::json!({
                    "event": "loaded", "module": handle.manifest.name,
                    "version": handle.manifest.version,
                    "functions": handle.function_count(),
                    "entry": handle.manifest.entry,
                }),
            );
            if !json {
                println!(
                    "modhost: loaded '{}' v{} ({} functions, entry='{}')",
                    handle.manifest.name,
                    handle.manifest.version,
                    handle.function_count(),
                    handle.manifest.entry,
                );
            }
        }
        Err(e) => {
            emit(
                json,
                serde_json::json!({
                    "event": "error", "kind": "load_failed",
                    "detail": format!("load failed: {e}"),
                }),
            );
            eprintln!("modhost: load failed: {e}");
            return ExitCode::from(1);
        }
    }

    // PLAN_liquid_types.md L8: the load-time attestation gate, in the same
    // posture as UK-4001 — the compiler's liquid verdict is only load-bearing
    // if the host refuses a module whose sidecar does not describe the bytes.
    //
    // The posture is read with `ManifestAuthEngine::from_toml_str`, the parser
    // `authorize` already uses, rather than a second TOML reader: the `[verify]`
    // section was added to that struct additively, so one parse answers both
    // "what may this module call" and "what has this module proved".
    match verification_posture(module_dir) {
        Err(e) => {
            emit(
                json,
                serde_json::json!({
                    "event": "error", "kind": "attestation_refused",
                    "detail": &e, "phase": "load",
                }),
            );
            eprintln!("modhost: refusing to host: {e}");
            return ExitCode::from(1);
        }
        Ok(note) => {
            if !note.is_empty() {
                emit(
                    json,
                    serde_json::json!({
                        "event": "attestation", "note": &note, "phase": "load",
                    }),
                );
                if !json {
                    println!("modhost: {note}");
                }
            }
        }
    }

    if let Some(ref sd) = swap_dir {
        let module_name = {
            let h = host.loaded_modules();
            h[0].to_string()
        };
        // Re-verify the *incoming* module before it replaces the running one.
        // A hot swap is the easiest way to get unverified bytes into a live
        // process, so the attestation gate has to run again here and not only
        // at cold load.
        match verification_posture(Path::new(sd)) {
            Err(e) => {
                emit(
                    json,
                    serde_json::json!({
                        "event": "error", "kind": "attestation_refused",
                        "detail": &e, "phase": "swap",
                    }),
                );
                eprintln!("modhost: refusing to hot-swap: {e}");
                return ExitCode::from(1);
            }
            Ok(note) => {
                emit(
                    json,
                    serde_json::json!({
                        "event": "attestation", "note": &note, "phase": "swap",
                    }),
                );
                if !json {
                    println!("modhost: swap attestation: {note}");
                }
            }
        }
        match host.swap(&module_name, Path::new(sd)) {
            Ok(()) => {
                emit(
                    json,
                    serde_json::json!({
                        "event": "swapped", "module": &module_name, "from": sd,
                    }),
                );
                if !json {
                    println!("modhost: hot-swapped '{module_name}' from {sd}");
                }
            }
            Err(e) => {
                emit(
                    json,
                    serde_json::json!({
                        "event": "error", "kind": "swap_failed",
                        "detail": format!("swap failed: {e}"),
                    }),
                );
                eprintln!("modhost: swap failed: {e}");
                return ExitCode::from(1);
            }
        }
    }

    let module_name = {
        let h = host.loaded_modules();
        h[0].to_string()
    };

    for call_idx in 0..repeat {
        if repeat > 1 && !json {
            println!("--- call {}/{} ---", call_idx + 1, repeat);
        }
        let result: Result<String, String> = if let Some(peer) = peer.as_deref() {
            // A remote-bound call goes through the receiver, never the local
            // path: `--args-json` is an ECMAScript transport detail with no
            // remote equivalent here yet, so mixing the two is a usage error.
            if args_json.is_some() {
                eprintln!("modhost: --peer cannot be combined with --args-json");
                return ExitCode::from(2);
            }
            host.call_from_peer(peer, &module_name, &entrypoint, &call_args)
                .map(|v| v.to_string())
        } else if let Some(json) = &args_json {
            #[cfg(feature = "ecmascript")]
            {
                host.call_json(&module_name, &entrypoint, json)
            }
            #[cfg(not(feature = "ecmascript"))]
            {
                let _ = json;
                Err("--args-json requires the 'ecmascript' feature".to_string())
            }
        } else {
            host.call(&module_name, &entrypoint, &call_args)
                .map(|v| v.to_string())
        };
        match result {
            Ok(result) => {
                emit(
                    json,
                    serde_json::json!({
                        "event": "call", "entrypoint": &entrypoint,
                        "result": &result,
                        "iteration": call_idx + 1, "repeat": repeat,
                    }),
                );
                if !json {
                    println!("{entrypoint}: {result}");
                }
            }
            Err(e) => {
                emit(
                    json,
                    serde_json::json!({
                        "event": "error", "kind": "call_failed",
                        "detail": format!("call failed: {e}"),
                        "entrypoint": &entrypoint,
                        "iteration": call_idx + 1, "repeat": repeat,
                    }),
                );
                eprintln!("modhost: call failed: {e}");
                return ExitCode::from(1);
            }
        }
    }

    ExitCode::SUCCESS
}

fn spawn_jit_server(austral_path: &str, module_args: &[String], call_args: &[String]) -> ExitCode {
    let mut cmd = Command::new(austral_path);
    cmd.arg("compile");
    for m in module_args {
        cmd.arg(m);
    }
    cmd.arg("--jit-server");
    cmd.arg("--allow-all");
    cmd.arg("--target-type=tc");

    cmd.stdin(Stdio::piped());
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::inherit());

    let mut child: Child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("modhost: failed to spawn austral: {e}");
            return ExitCode::from(1);
        }
    };

    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let mut reader = BufReader::new(stdout);

    let mut ready_line = String::new();
    match reader.read_line(&mut ready_line) {
        Ok(n) if n > 0 && ready_line.starts_with("READY") => {}
        Ok(_) => {
            eprintln!("modhost: unexpected output from austral: {ready_line}");
            let _ = child.kill();
            return ExitCode::from(1);
        }
        Err(e) => {
            eprintln!("modhost: failed to read from austral: {e}");
            let _ = child.kill();
            return ExitCode::from(1);
        }
    }

    for target in call_args {
        writeln!(stdin, "call {target}").unwrap();
        let mut result_line = String::new();
        match reader.read_line(&mut result_line) {
            Ok(n) if n > 0 => {
                let result = result_line.trim();
                if let Some(val) = result.strip_prefix("RESULT ") {
                    println!("{target}: {val}");
                } else if result.starts_with("ERROR ") {
                    eprintln!("modhost: {result}");
                    let _ = child.kill();
                    return ExitCode::from(1);
                } else {
                    eprintln!("modhost: unexpected output: {result}");
                }
            }
            Ok(_) => break,
            Err(e) => {
                eprintln!("modhost: read error: {e}");
                break;
            }
        }
    }

    let _ = writeln!(stdin, "exit");
    let _ = child.wait();

    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();

    // celld rule: `--help` anywhere — before host-legacy's `--` separator —
    // prints usage on stdout and exits 0.
    let pre_end = args.iter().position(|a| a == "--").unwrap_or(args.len());
    if args[1..pre_end].iter().any(|a| a == "--help" || a == "-h") {
        println!("{USAGE_AUTHORIZE}");
        println!("{USAGE_VERIFY}");
        println!("{USAGE_HOST}");
        println!("{USAGE_LEGACY}");
        return ExitCode::SUCCESS;
    }

    match args.get(1).map(|s| s.as_str()) {
        Some("authorize") => {
            let json = args[2..].iter().any(|t| t.as_str() == "--json");
            let positional: Vec<&str> = args[2..]
                .iter()
                .filter(|t| t.as_str() != "--json")
                .map(String::as_str)
                .collect();
            if positional.len() != 3 {
                eprintln!("{USAGE_AUTHORIZE}");
                return ExitCode::from(2);
            }
            cmd_authorize(positional[0], positional[1], positional[2], json)
        }
        Some("verify") => cmd_verify(&args),
        Some("host") => {
            if args.len() < 3 {
                eprintln!("{USAGE_HOST}");
                return ExitCode::from(2);
            }
            cmd_host(&args)
        }
        Some("host-legacy") => {
            if args.len() < 4 {
                eprintln!("{USAGE_LEGACY}");
                return ExitCode::from(2);
            }
            let austral_path = &args[2];
            let mut i = 3;
            let mut module_args: Vec<String> = Vec::new();
            let mut call_args: Vec<String> = Vec::new();
            let mut seen_double_dash = false;

            while i < args.len() {
                if args[i] == "--" {
                    seen_double_dash = true;
                    i += 1;
                    continue;
                }
                if seen_double_dash {
                    call_args.push(args[i].clone());
                } else {
                    module_args.push(args[i].clone());
                }
                i += 1;
            }

            if module_args.is_empty() {
                eprintln!("modhost: no module sources provided");
                return ExitCode::from(2);
            }

            spawn_jit_server(austral_path, &module_args, &call_args)
        }
        _ => {
            eprintln!("{USAGE_AUTHORIZE}");
            eprintln!("{USAGE_VERIFY}");
            eprintln!("{USAGE_HOST}");
            eprintln!("{USAGE_LEGACY}");
            ExitCode::from(2)
        }
    }
}
