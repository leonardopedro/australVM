//! `modhost` — module host for the unfer kernel module system.
//!
//! Subcommands:
//!   authorize   <manifest.toml> <module> <uk_symbol> [--json]  — check authorization
//!   verify      <module-dir> [--json]  — check the D18 verification profile/evidence
//!   host        <module-dir> --call <ep> [--args ...] [--args-json <json>] [--repeat N] [--swap <dir>] [--peer <node>] [--ticks N --tick-hz N] [--json]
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
use austral_cranelift_bridge::tick::{TickDriver, DEFAULT_FRAME_BUDGET};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

const USAGE_AUTHORIZE: &str =
    "usage: modhost authorize <manifest.toml> <module> <uk_symbol> [--json]";
const USAGE_HOST: &str = "usage: modhost host <module-dir> --call <ep> [--args ...] \
                           [--args-json <json>] [--repeat N] [--swap <dir>] \
                           [--ticks N] [--tick-hz N] [--tick-budget-us N] \
                           [--peer <node>] [--allow-ring] [--ring-page] \
                           [--ui-style token=<u32>] [--ui-theme token] [--allow-gpu] \
                           [--gpu-bundle <bundle.json> --gpu-wgsl <shader.wgsl>] \
                           [--gpu-replayer <gpu_replayer>] [--gpu-device] \
                           [--gpu-trace <file>] [--batch-file <bytes>] [--json]";

/// L11 tier 2: `--tick-budget-us` defaults to the driver's own default, taken
/// from the library so the CLI and the contract cannot quote different numbers.
const DEFAULT_TICK_BUDGET_US: u64 = DEFAULT_FRAME_BUDGET.as_micros() as u64;

/// L9: the ring page a `--ring-page` run hands its entry: eight slots of the
/// example binding's width, the layout `examples/lfi-ring/RingDemo.aum` carries.
/// The module is told the layout as four words (`attachRing(base, slots,
/// slotBytes, generation)`), so it never has to trust the page to describe
/// itself.
const RING_PAGE_SLOTS: u32 = 8;
/// 512 bytes, not the example binding's 64: the module is *told* the layout at
/// `attachRing`, and a UI description frame does not fit a 64-byte slot — the
/// demo tree's panel + label frame is 112 bytes, measured by
/// `examples/lfi-ring/RingFrameDemo.aum`'s own length checks. A page whose
/// slots cannot carry a frame would make the mount unreachable, so the
/// deployment hands out one that can.
const RING_PAGE_SLOT_BYTES: u32 = 512;
/// L9: the run counter stamped on that page; `ipc::ring_pop` refuses a page read
/// with another run's counter (`LFI-7106`).
const RING_PAGE_GENERATION: u64 = 1;

/// L12: the ring page a GPU module's submissions land in. Four slots of the
/// message cap is one frame's worth of batches in flight; a host that wants
/// more raises this, and a module that fills the ring gets
/// `SUBMIT_TRANSPORT_REFUSED` (back-pressure), not a silent drop.
#[cfg(feature = "gpu-batch")]
const GPU_RING_SLOTS: u32 = 4;
/// L12: the port queue a GPU module's submissions land in, when its manifest
/// asks for `[limits] ipc = "port"`.
#[cfg(feature = "gpu-batch")]
const GPU_PORT_CAPACITY: usize = 4;
/// L12: the run counter the host stamps on the ring page it hands out.
#[cfg(feature = "gpu-batch")]
const GPU_RING_GENERATION: u64 = 1;
/// L12: the adapter facts admission decides against. `modhost` opens no device
/// — it admits and reports, and submission is the coordinator's job — so these
/// are the host's declared preflight limits, not a queried adapter's.
#[cfg(feature = "gpu-batch")]
const GPU_HOST_LIMITS: avm_gpu::run::LimitsView = avm_gpu::run::LimitsView {
    max_buffer_size: 1 << 30,
    max_storage_buffer_binding_size: 1 << 28,
    max_compute_workgroups_per_dimension: 65_535,
    max_compute_workgroup_size_x: 256,
};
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
    let mut engine = match ManifestAuthEngine::from_toml_str(&toml) {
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
    // PLAN_lfi.md L6: `authorize` answers one symbol from a manifest *path*, so
    // it applies the same `[limits] allowlist` the loader would. A manifest
    // whose file cannot be read is refused rather than answered: the decision
    // would otherwise describe a policy the host cannot enforce.
    let allowlist = match austral_cranelift_bridge::module::allowlist_from_toml_str(&toml) {
        Ok(a) => a,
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
    let manifest_dir = Path::new(manifest_path)
        .parent()
        .unwrap_or_else(|| Path::new("."));
    if let Err(e) = austral_cranelift_bridge::module::restrict_kernel_grants(
        &mut engine,
        manifest_dir,
        allowlist.as_deref(),
    ) {
        emit(
            json,
            serde_json::json!({
                "event": "error", "kind": "allowlist_refused",
                "detail": &e,
            }),
        );
        eprintln!("UK-4001 CallDenied: {e}");
        return ExitCode::from(1);
    }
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
    // L11 tier 2: how many frames the host drives, at which named rate, and
    // with what per-frame budget. Zero `--ticks` leaves the driver unbuilt, so
    // a port-only deployment pays nothing for the tier it did not ask for.
    let mut ticks: u64 = 0;
    let mut tick_hz: u32 = 60;
    let mut tick_budget_us: u64 = DEFAULT_TICK_BUDGET_US;
    let mut tick_hz_given = false;
    let mut tick_budget_given = false;
    let mut swap_dir: Option<String> = None;
    let mut peer: Option<String> = None;
    let mut allow_ring = false;
    // L9: hand the module a ring control page and pass it to the entry.
    let mut ring_page = false;
    // L10: the style vocabulary this deployment accepts. The host names what
    // it will style — `--ui-style token=value` pins a token, `--ui-theme token`
    // lets the tree set it — and a token with no rule refuses the whole mount,
    // so an empty vocabulary is a host that draws nothing.
    let mut ui_policy = austral_cranelift_bridge::ui::Policy::new();
    let mut allow_gpu = false;
    // L12: the artifact the host has validated (bundle + shader), the batch
    // bytes staged into the module's arena, and the tier's report mode.
    let mut gpu_bundle: Option<String> = None;
    let mut gpu_wgsl: Option<String> = None;
    let mut gpu_replayer: Option<String> = None;
    let mut gpu_device = false;
    let mut gpu_trace: Option<String> = None;
    let mut batch_file: Option<String> = None;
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
            "--ticks" => match opt_value(args, &mut i, "--ticks", USAGE_HOST) {
                Ok(v) => match v.parse::<u64>() {
                    Ok(n) => ticks = n,
                    Err(_) => {
                        return usage_error(
                            &format!("--ticks expects a whole number, got {v:?}"),
                            USAGE_HOST,
                        )
                    }
                },
                Err(code) => return code,
            },
            "--tick-hz" => match opt_value(args, &mut i, "--tick-hz", USAGE_HOST) {
                Ok(v) => match v.parse::<u32>() {
                    Ok(n) => {
                        tick_hz = n;
                        tick_hz_given = true;
                    }
                    Err(_) => {
                        return usage_error(
                            &format!("--tick-hz expects a whole number, got {v:?}"),
                            USAGE_HOST,
                        )
                    }
                },
                Err(code) => return code,
            },
            "--tick-budget-us" => match opt_value(args, &mut i, "--tick-budget-us", USAGE_HOST) {
                Ok(v) => match v.parse::<u64>() {
                    Ok(n) => {
                        tick_budget_us = n;
                        tick_budget_given = true;
                    }
                    Err(_) => {
                        return usage_error(
                            &format!("--tick-budget-us expects a whole number, got {v:?}"),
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
            // L9: the deployment side of `hand_ring_page`. The page is
            // allocated inside the module's own arena and its four describing
            // words are appended to the call's arguments, in `attachRing`'s
            // order. The tier is still the host's grant: without `--allow-ring`
            // the load of a ring manifest is refused (`LFI-7102`), and this
            // flag does not grant what `--allow-ring` withholds.
            "--ring-page" => ring_page = true,
            "--ui-style" => match opt_value(args, &mut i, "--ui-style", USAGE_HOST) {
                Ok(v) => match v.split_once('=') {
                    Some((token, value)) => match value.parse::<u32>() {
                        Ok(value) => ui_policy = ui_policy.pinned(token, value),
                        Err(_) => {
                            return usage_error(
                                &format!("--ui-style expects token=<u32>, got {v:?}"),
                                USAGE_HOST,
                            )
                        }
                    },
                    None => {
                        return usage_error(
                            &format!("--ui-style expects token=<u32>, got {v:?}"),
                            USAGE_HOST,
                        )
                    }
                },
                Err(code) => return code,
            },
            "--ui-theme" => match opt_value(args, &mut i, "--ui-theme", USAGE_HOST) {
                Ok(v) => ui_policy = ui_policy.themed(&v),
                Err(code) => return code,
            },
            // L12: grant the GPU batch tier to a module whose manifest asks for
            // it (`[limits] gpu = "batch"`). Off by default.
            "--allow-gpu" => allow_gpu = true,
            // L12: the artifact the host validated (a `KernelBundle` JSON and
            // its WGSL). Without one, a submitted batch is refused as naming an
            // artifact this host has not validated — the same answer a host
            // that validated nothing would give, not a skipped check.
            "--gpu-bundle" => match opt_value(args, &mut i, "--gpu-bundle", USAGE_HOST) {
                Ok(v) => gpu_bundle = Some(v),
                Err(code) => return code,
            },
            "--gpu-wgsl" => match opt_value(args, &mut i, "--gpu-wgsl", USAGE_HOST) {
                Ok(v) => gpu_wgsl = Some(v),
                Err(code) => return code,
            },
            // L12 stage C.1: execute admitted batches in a worker process. The
            // worker is started with the artifact alone; what it receives is one
            // admitted batch body per frame and what it returns is a result
            // frame, with no shared address space.
            "--gpu-replayer" => match opt_value(args, &mut i, "--gpu-replayer", USAGE_HOST) {
                Ok(v) => gpu_replayer = Some(v),
                Err(code) => return code,
            },
            // L12 stage C.3: execute the worker's dispatch on a device instead
            // of the reference evaluator. A build without the `device` feature
            // answers the worker's own refusal, which the run reports.
            "--gpu-device" => gpu_device = true,
            // L12 stage C.2: record every admitted batch as a replayable trace.
            // The trace holds the host's decision, so a replay cannot re-admit.
            "--gpu-trace" => match opt_value(args, &mut i, "--gpu-trace", USAGE_HOST) {
                Ok(v) => gpu_trace = Some(v),
                Err(code) => return code,
            },
            // L12: the bytes the module submits, staged into its own arena and
            // handed to the call as `(address, length)`. The module decides to
            // submit; the host only gives it the data to submit.
            "--batch-file" => match opt_value(args, &mut i, "--batch-file", USAGE_HOST) {
                Ok(v) => batch_file = Some(v),
                Err(code) => return code,
            },
            "--json" => json = true,
            other => return usage_error(&format!("unknown option '{other}'"), USAGE_HOST),
        }
        i += 1;
    }

    // L11 tier 2: `--ticks` is the loop and `--repeat` is it, so asking for both
    // loops is a usage error rather than one silently winning. The rate and the
    // budget configure the tier-2 loop, so naming one without `--ticks` would be
    // a flag that changes nothing — refused for the same reason.
    if ticks > 0 && repeat != 1 {
        return usage_error(
            "--ticks and --repeat are different loops; pass one",
            USAGE_HOST,
        );
    }
    if ticks == 0 && (tick_hz_given || tick_budget_given) {
        return usage_error(
            "--tick-hz and --tick-budget-us only apply with --ticks",
            USAGE_HOST,
        );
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

    // L12 stage B: the tier's host loop. The sink the module's `au_gpu_submit`
    // writes is installed here — the ring page this host hands out, or a port
    // queue — and every call is followed by a drain that admits whatever the
    // module submitted, through the same `admit_from_ring`/`admit_from_port`
    // path a message from anywhere else takes.
    #[cfg(not(feature = "gpu-batch"))]
    if gpu_bundle.is_some()
        || gpu_wgsl.is_some()
        || gpu_replayer.is_some()
        || gpu_device
        || gpu_trace.is_some()
        || batch_file.is_some()
    {
        return usage_error(
            "--gpu-bundle/--gpu-wgsl/--gpu-replayer/--gpu-device/--gpu-trace/--batch-file require \
             a build with the 'gpu-batch' feature",
            USAGE_HOST,
        );
    }
    #[cfg(feature = "gpu-batch")]
    let mut gpu_tier = match install_gpu_tier(
        &host,
        &module_name,
        gpu_bundle.as_deref(),
        gpu_wgsl.as_deref(),
        gpu_replayer.as_deref(),
        gpu_device,
        gpu_trace.as_deref(),
        batch_file.as_deref(),
        &mut call_args,
        json,
    ) {
        Ok(tier) => tier,
        Err(e) => {
            emit(
                json,
                serde_json::json!({
                    "event": "error", "kind": "gpu_tier_failed",
                    "detail": format!("gpu tier failed: {e}"),
                }),
            );
            eprintln!("modhost: gpu tier failed: {e}");
            return ExitCode::from(1);
        }
    };

    // L9: hand the module its ring control page. `hand_ring_page` is the tier
    // decision *and* the allocation: it refuses a manifest that did not ask for
    // `ipc = "ring"` (`LFI-7102`), and otherwise returns a page inside the
    // module's installed arena, initialised with the layout and stamped with
    // the run's generation. What a module gets is the four words its
    // `attachRing` takes, appended to the call's arguments in that order — the
    // page's address and the layout the host just installed.
    // L10 stage B: the page the host hands out is kept here too, because the
    // sink pump applies what the module leaves in it after every call. A page
    // it did not hand out is `None`, and then the pump reads nothing.
    let mut ui_page: Option<(u64, austral_cranelift_bridge::ipc::RingLayout, u64)> = None;
    if ring_page {
        let manifest = match host.get(&module_name) {
            Some(handle) => handle.manifest.clone(),
            None => {
                eprintln!("modhost: module '{module_name}' is not loaded");
                return ExitCode::from(1);
            }
        };
        let layout =
            austral_cranelift_bridge::ipc::RingLayout::new(RING_PAGE_SLOTS, RING_PAGE_SLOT_BYTES);
        match host.hand_ring_page(&manifest, layout, RING_PAGE_GENERATION) {
            Ok(page) => {
                call_args.push(page.base as i64);
                call_args.push(page.layout.slots as i64);
                call_args.push(page.layout.slot_bytes as i64);
                call_args.push(page.generation as i64);
                ui_page = Some((page.base, page.layout, page.generation));
                emit(
                    json,
                    serde_json::json!({
                        "event": "ring_page", "base": page.base,
                        "slots": page.layout.slots,
                        "slot_bytes": page.layout.slot_bytes,
                        "generation": page.generation,
                    }),
                );
                if !json {
                    println!(
                        "modhost: the module's ring page is at {:#x} ({}x{} bytes, generation {})",
                        page.base, page.layout.slots, page.layout.slot_bytes, page.generation
                    );
                }
            }
            Err(e) => {
                emit(
                    json,
                    serde_json::json!({
                        "event": "error", "kind": "ring_page_failed",
                        "detail": format!("ring page failed: {e}"),
                    }),
                );
                eprintln!("modhost: ring page failed: {e}");
                return ExitCode::from(1);
            }
        }
    }

    // L11 tier 2: the host loop that owns the fixed-step driver. It is built
    // only when the deployment asks for ticks, and `new` is where the named
    // rate and the frame budget are refused (`LFI-7204`) — before any frame
    // runs, so a bad rate cannot be discovered halfway through a run.
    let mut tick_driver = if ticks > 0 {
        match TickDriver::new(
            tick_hz,
            Duration::from_micros(tick_budget_us),
            Instant::now(),
        ) {
            Ok(driver) => {
                emit(
                    json,
                    serde_json::json!({
                        "event": "tick_driver", "hz": tick_hz,
                        "step_ns": driver.step().as_nanos() as u64,
                        "frame_budget_us": driver.frame_budget().as_micros() as u64,
                    }),
                );
                if !json {
                    println!(
                        "modhost: tick driver at {} Hz ({} ns step, {} µs frame budget)",
                        tick_hz,
                        driver.step().as_nanos(),
                        driver.frame_budget().as_micros()
                    );
                }
                Some(driver)
            }
            Err(e) => {
                emit(
                    json,
                    serde_json::json!({
                        "event": "error", "kind": "tick_rate_refused", "detail": &e,
                    }),
                );
                eprintln!("modhost: {e}");
                return ExitCode::from(1);
            }
        }
    } else {
        None
    };
    let frames = if ticks > 0 { ticks } else { repeat };
    // L10 stage B: the tree the module last mounted in this run. It lives
    // across calls, so a patch in a later call still names ids this host
    // issued and never an id from another run.
    let mut ui_mount: Option<austral_cranelift_bridge::ui::Mount> = None;

    for call_idx in 0..frames {
        // One frame: wait for the tick's due instant, begin it, run the entry,
        // end it with this frame's clock reading. The wait is what makes this a
        // 60/120 Hz loop instead of a burst of calls: a device measurement of
        // wakeups and idle CPU needs the loop to actually be idle between
        // frames. A begin that falls a whole frame behind is the driver's to
        // count, not this loop's to correct.
        if let Some(driver) = tick_driver.as_ref() {
            let due = driver.due();
            let now = Instant::now();
            if now < due {
                std::thread::sleep(due - now);
            }
        }
        let tick = match tick_driver.as_mut() {
            Some(driver) => match driver.begin(Instant::now()) {
                Ok(tick) => Some(tick),
                Err(e) => {
                    emit(
                        json,
                        serde_json::json!({
                            "event": "error", "kind": "tick_refused", "detail": &e,
                            "iteration": call_idx + 1, "ticks": frames,
                        }),
                    );
                    eprintln!("modhost: {e}");
                    return ExitCode::from(1);
                }
            },
            None => None,
        };
        if frames > 1 && !json {
            if tick.is_some() {
                println!("--- tick {}/{} ---", call_idx + 1, frames);
            } else {
                println!("--- call {}/{} ---", call_idx + 1, frames);
            }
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
        // L12: the module may have submitted batches during that call. They
        // are admitted now, from the sink the host installed, with the host's
        // budget — a refusal fails the run rather than being swallowed.
        #[cfg(feature = "gpu-batch")]
        if let Err(e) = drain_gpu_batches(&mut gpu_tier, json, call_idx + 1, repeat) {
            emit(
                json,
                serde_json::json!({
                    "event": "error", "kind": "batch_refused",
                    "detail": &e, "iteration": call_idx + 1, "repeat": repeat,
                }),
            );
            eprintln!("modhost: batch refused: {e}");
            return ExitCode::from(1);
        }
        // L10 stage B: the module may have pushed a tree or a patch during
        // that call. The sink is the page the host handed out, and what it
        // holds is applied in send order — a description mounts, a patch must
        // name a node this run mounted. A refused frame fails the run, the way
        // a refused batch does, rather than being dropped silently.
        if let Err(e) = drain_ui_frames(
            &mut ui_mount,
            ui_page,
            &ui_policy,
            json,
            call_idx + 1,
            repeat,
        ) {
            emit(
                json,
                serde_json::json!({
                    "event": "error", "kind": "ui_refused",
                    "detail": &e, "iteration": call_idx + 1, "repeat": repeat,
                }),
            );
            eprintln!("modhost: UI frame refused: {e}");
            return ExitCode::from(1);
        }
        // L11 tier 2: close the frame after everything it caused has been
        // admitted, so the budget charges the module's work *and* the host's
        // handling of it. The UI frames a ring-tier module queued are applied
        // above; the tick's own command list is empty because this host has no
        // renderer, so the mount is the report.
        if let (Some(driver), Some(tick)) = (tick_driver.as_mut(), tick) {
            match driver.end(tick, Vec::new(), Instant::now()) {
                Ok(_) => {
                    emit(
                        json,
                        serde_json::json!({
                            "event": "tick", "id": tick.id, "ticks": frames,
                            "hz": driver.hz(), "late": driver.late(),
                            "overruns": driver.overruns(),
                        }),
                    );
                }
                Err(e) => {
                    // `LFI-7202`: the frame overran, its commands are dropped
                    // and the instance is retired. The host keeps running.
                    emit(
                        json,
                        serde_json::json!({
                            "event": "error", "kind": "tick_retired", "detail": &e,
                            "iteration": call_idx + 1, "ticks": frames,
                        }),
                    );
                    eprintln!("modhost: {e}");
                    return ExitCode::from(1);
                }
            }
        }
    }

    // L11 tier 2: one line for the run, so a device measurement reads its own
    // wakeups and late ticks out of the transcript instead of counting them.
    if let Some(driver) = tick_driver.as_ref() {
        emit(
            json,
            serde_json::json!({
                "event": "tick_summary", "hz": driver.hz(), "ticks": driver.ticks(),
                "late": driver.late(), "overruns": driver.overruns(),
                "retired": driver.is_retired(),
            }),
        );
        if !json {
            println!(
                "modhost: {} ticks at {} Hz ({} late, {} overrun(s))",
                driver.ticks(),
                driver.hz(),
                driver.late(),
                driver.overruns()
            );
        }
    }

    #[cfg(feature = "gpu-batch")]
    {
        austral_cranelift_bridge::gpu_batch::remove_inbox();
        // Stage C.2: close the trace so a replay sees every admitted frame.
        if let Some(trace) = gpu_tier.trace.take() {
            let frames = match trace.finish() {
                Ok(frames) => frames,
                Err(e) => {
                    eprintln!("modhost: trace flush failed: {e}");
                    return ExitCode::from(1);
                }
            };
            emit(
                json,
                serde_json::json!({"event": "trace", "frames": frames}),
            );
            if !json {
                println!("modhost: recorded {frames} admitted batch(es)");
            }
        }
        // Stage C.1: the worker is retired here, after the sink is gone, so no
        // batch can be submitted to a process that is being torn down.
        if let Some(replayer) = gpu_tier.replayer.as_mut() {
            let lost = replayer.is_lost();
            replayer.teardown();
            emit(
                json,
                serde_json::json!({
                    "event": "replayer", "frames": replayer.frames(), "lost": lost,
                }),
            );
            if !json {
                println!(
                    "modhost: replayer served {} batch(es){}",
                    replayer.frames(),
                    if lost {
                        " (device loss was reported)"
                    } else {
                        ""
                    }
                );
            }
        }
    }

    ExitCode::SUCCESS
}

/// L12 stage B: what the host loop needs to admit a batch.
#[cfg(feature = "gpu-batch")]
struct GpuTier {
    artifacts: avm_gpu::batch::Artifacts,
    limits: avm_gpu::run::LimitsView,
    budget: avm_gpu::batch::BatchBudget,
    /// L12 stage C.1: the worker admitted batches are executed in, when the
    /// operator named one. `None` keeps the in-process decision only, which is
    /// what stage B did.
    replayer: Option<avm_gpu::replayer::Replayer>,
    /// L12 stage C.2: the trace admitted batches are recorded in, when the
    /// operator named one.
    trace: Option<avm_gpu::trace::TraceWriter>,
}

/// L12 stage B: validate the artifact the host is told about, stage the batch
/// bytes into the module's arena, and install the submission sink the module's
/// `au_gpu_submit` writes to.
///
/// The sink is the module's own tier: a ring manifest gets the page this host
/// hands out (the same `hand_ring_page` the L9 ABI defines), and a port
/// manifest gets a bounded queue. A module whose manifest did not ask for the
/// tier gets no sink at all, so a call to `au_gpu_submit` answers
/// `SUBMIT_NO_INBOX` instead of a host that quietly accepts one.
#[cfg(feature = "gpu-batch")]
fn install_gpu_tier(
    host: &ModuleHost,
    module_name: &str,
    gpu_bundle: Option<&str>,
    gpu_wgsl: Option<&str>,
    gpu_replayer: Option<&str>,
    gpu_device: bool,
    gpu_trace: Option<&str>,
    batch_file: Option<&str>,
    call_args: &mut Vec<i64>,
    json: bool,
) -> Result<GpuTier, String> {
    use austral_cranelift_bridge::gpu_batch;

    if gpu_bundle.is_some() != gpu_wgsl.is_some() {
        return Err("--gpu-bundle and --gpu-wgsl name one artifact and are given together".into());
    }
    if gpu_device && gpu_replayer.is_none() {
        return Err("--gpu-device needs --gpu-replayer: the device is opened in the worker".into());
    }
    if gpu_replayer.is_some() && gpu_bundle.is_none() {
        return Err(
            "--gpu-replayer needs --gpu-bundle/--gpu-wgsl: the worker executes the artifact \
             it is started with"
                .into(),
        );
    }
    let mut artifacts = avm_gpu::batch::Artifacts::new();
    if let (Some(bundle_path), Some(wgsl_path)) = (gpu_bundle, gpu_wgsl) {
        let json_text = std::fs::read_to_string(bundle_path)
            .map_err(|e| format!("cannot read {bundle_path}: {e}"))?;
        let bundle: avm_gpu::schema::KernelBundle = serde_json::from_str(&json_text)
            .map_err(|e| format!("{bundle_path} is not a KernelBundle: {e}"))?;
        let wgsl = std::fs::read_to_string(wgsl_path)
            .map_err(|e| format!("cannot read {wgsl_path}: {e}"))?;
        let digest = artifacts
            .admit(bundle, &wgsl)
            .map_err(|e| format!("artifact refused: {e}"))?;
        emit(
            json,
            serde_json::json!({"event": "artifact", "ir_sha256": &digest}),
        );
        if !json {
            println!("modhost: validated GPU artifact {digest}");
        }
    }

    let manifest = host
        .get(module_name)
        .map(|handle| handle.manifest.clone())
        .ok_or_else(|| format!("module '{module_name}' is not loaded"))?;

    if let Some(path) = batch_file {
        let bytes = std::fs::read(path).map_err(|e| format!("cannot read {path}: {e}"))?;
        let base = host
            .get(module_name)
            .and_then(|handle| handle.runtime.arena_base())
            .ok_or_else(|| {
                format!("module '{module_name}' has no installed arena to stage {path} in")
            })?;
        let staged = match austral_cranelift_bridge::cps::arena_alloc(bytes.len()) {
            austral_cranelift_bridge::cps::ArenaAlloc::Ok(ptr) => ptr,
            austral_cranelift_bridge::cps::ArenaAlloc::NotInstalled => {
                return Err("no arena is installed, so there is nowhere to stage the batch".into())
            }
            austral_cranelift_bridge::cps::ArenaAlloc::Exhausted => {
                return Err(format!(
                    "the module's arena has no room for the {}-byte batch",
                    bytes.len()
                ))
            }
        };
        if !austral_cranelift_bridge::cps::arena_contains(base, staged as u64) {
            return Err(format!(
                "the allocation for {path} did not land in module '{module_name}'s arena, so the \
                 module could not read it"
            ));
        }
        // SAFETY: `arena_alloc` handed out `bytes.len()` bytes at `staged`
        // inside the module's own arena and the host holds the only reference
        // to that range until the call returns.
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), staged, bytes.len());
        }
        call_args.push(staged as i64);
        call_args.push(bytes.len() as i64);
        if !json {
            println!(
                "modhost: staged {} batch byte(s) at {staged:p} for the module to submit",
                bytes.len()
            );
        }
    }

    if manifest.gpu_batch {
        if manifest.ipc_ring {
            let layout = austral_cranelift_bridge::ipc::RingLayout::new(
                GPU_RING_SLOTS,
                austral_cranelift_bridge::ipc::MAX_MESSAGE_BYTES as u32,
            );
            let page = host.hand_ring_page(&manifest, layout, GPU_RING_GENERATION)?;
            gpu_batch::install_ring_inbox(page.base, layout.span(), layout, page.generation)?;
            if !json {
                println!(
                    "modhost: the module's batch inbox is its ring page at {:#x} ({}x{} bytes)",
                    page.base, layout.slots, layout.slot_bytes
                );
            }
        } else {
            gpu_batch::install_port_inbox(1, GPU_PORT_CAPACITY)?;
            if !json {
                println!(
                    "modhost: the module's batch inbox is a port queue (capacity {GPU_PORT_CAPACITY})"
                );
            }
        }
    }

    // L12 stage C.1: start the worker with the artifact and nothing else. It
    // gets no manifest, no grants and no module pointer — the same two paths the
    // host validated, handed to a process that will only see framed batches.
    let replayer = match (gpu_replayer, gpu_bundle, gpu_wgsl) {
        (Some(exe), Some(bundle), Some(wgsl)) => {
            let mut command = Command::new(exe);
            command.arg("--bundle").arg(bundle).arg("--wgsl").arg(wgsl);
            if gpu_device {
                command.arg("--device");
            }
            let replayer = avm_gpu::replayer::Replayer::spawn(command)
                .map_err(|e| format!("the GPU replayer could not be started: {e}"))?;
            if !json {
                println!(
                    "modhost: GPU replayer {exe} started (pid {}, executor {})",
                    replayer
                        .id()
                        .map(|pid| pid.to_string())
                        .unwrap_or_else(|| "unknown".into()),
                    if gpu_device { "device" } else { "reference" }
                );
            }
            Some(replayer)
        }
        _ => None,
    };

    let trace = match gpu_trace {
        Some(path) => {
            let writer = avm_gpu::trace::TraceWriter::create(std::path::Path::new(path))?;
            if !json {
                println!("modhost: recording admitted batches in {path}");
            }
            Some(writer)
        }
        None => None,
    };

    Ok(GpuTier {
        artifacts,
        limits: GPU_HOST_LIMITS,
        budget: avm_gpu::batch::BatchBudget::default(),
        replayer,
        trace,
    })
}

/// L10 stage B: apply every description and patch the module left in the page
/// `--ring-page` gave it, in send order. This is the pump `mount_ui` and
/// `patch_ui` never had: the sinks existed but nothing in this host called
/// them, so a module could describe a tree and the host never mounted it. The
/// mount stays in `mount` across calls, so a patch names ids this run issued;
/// an empty page is not a failure, and a frame the boundary refuses fails the
/// run the way a refused batch does.
fn drain_ui_frames(
    mount: &mut Option<austral_cranelift_bridge::ui::Mount>,
    page: Option<(u64, austral_cranelift_bridge::ipc::RingLayout, u64)>,
    policy: &austral_cranelift_bridge::ui::Policy,
    json: bool,
    iteration: u64,
    repeat: u64,
) -> Result<(), String> {
    use austral_cranelift_bridge::ui::{self, Applied};

    let Some((base, layout, generation)) = page else {
        return Ok(());
    };
    // SAFETY: `hand_ring_page` allocated exactly `layout.span()` bytes at
    // `base` inside the module's installed arena and returned them only as the
    // page this host kept; no other reference to that range exists here.
    let arena = unsafe { std::slice::from_raw_parts_mut(base as *mut u8, layout.span()) };
    for applied in ui::drain_from_ring(arena, layout, generation, mount, policy)? {
        match applied {
            Applied::Describe(tree) => {
                let nodes = tree.nodes().len();
                emit(
                    json,
                    serde_json::json!({
                        "event": "ui_mount", "nodes": nodes,
                        "iteration": iteration, "repeat": repeat,
                    }),
                );
                if !json {
                    println!("modhost: the module's tree mounted ({nodes} node(s))");
                }
            }
            Applied::Patch(node) => {
                emit(
                    json,
                    serde_json::json!({
                        "event": "ui_patch", "id": node.id,
                        "iteration": iteration, "repeat": repeat,
                    }),
                );
                if !json {
                    println!("modhost: the module patched node {}", node.id);
                }
            }
        }
    }
    Ok(())
}

/// L12 stage B: admit every batch the module submitted during one call.
#[cfg(feature = "gpu-batch")]
fn drain_gpu_batches(
    tier: &mut GpuTier,
    json: bool,
    iteration: u64,
    repeat: u64,
) -> Result<(), String> {
    let batches = austral_cranelift_bridge::gpu_batch::drain_inbox(
        &tier.artifacts,
        &tier.limits,
        &tier.budget,
    )?;
    for batch in batches {
        emit(
            json,
            serde_json::json!({
                "event": "batch", "iteration": iteration, "repeat": repeat,
                "ir_sha256": &batch.ir_sha256, "wgsl_sha256": &batch.wgsl_sha256,
                "elements": batch.n, "workgroups": batch.groups, "bytes": batch.bytes,
            }),
        );
        if !json {
            println!(
                "batch: admitted {} element(s) in {} workgroup(s), {} byte(s) (artifact {})",
                batch.n,
                batch.groups,
                batch.bytes,
                &batch.ir_sha256[..batch.ir_sha256.len().min(12)],
            );
        }
        // L12 stage C.1: the decision travels to the worker as one framed body
        // and comes back as a result frame. `DEVICE_LOST` (-9) fails the run: a
        // dead worker is not a device that ran the batch, and reporting one as
        // the other would be the exact lie the split exists to prevent.
        // The trace records the decision the host just made, framed the way the
        // worker would receive it, so `avm-gpu replay` replays exactly this.
        if let Some(trace) = tier.trace.as_mut() {
            trace
                .append(&batch)
                .map_err(|e| format!("the admitted batch could not be traced: {e}"))?;
        }
        if let Some(replayer) = tier.replayer.as_mut() {
            let body = batch
                .wire_batch()
                .and_then(|wire| wire.encode())
                .map_err(|e| format!("the admitted batch could not be framed: {e}"))?;
            match replayer.submit(&body) {
                Ok(out) => {
                    emit(
                        json,
                        serde_json::json!({
                            "event": "replay", "iteration": iteration, "repeat": repeat,
                            "status": 0, "elements": out.len(), "frames": replayer.frames(),
                        }),
                    );
                    if !json {
                        println!(
                            "replay: status 0, {} element(s) returned in frame {}",
                            out.len(),
                            replayer.frames()
                        );
                    }
                }
                Err(code) => {
                    emit(
                        json,
                        serde_json::json!({
                            "event": "replay", "iteration": iteration, "repeat": repeat,
                            "status": code, "lost": replayer.is_lost(),
                        }),
                    );
                    return Err(if code == avm_gpu::replayer::DEVICE_LOST {
                        format!(
                            "the GPU replayer is gone (device lost, status {code}); the batch was \
                             admitted but never executed"
                        )
                    } else {
                        format!("the GPU replayer refused the batch with status {code}")
                    });
                }
            }
        }
    }
    Ok(())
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
