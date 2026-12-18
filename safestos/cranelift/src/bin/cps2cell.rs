//! `cps2cell` — the bridge half of the `.avm` pipeline (spec §3.4,
//! Sprint 3 Task 3.2): CPS binary IR in, `AVCE` cell container out.
//! `avm-exec`'s cell builder parses the container and serializes the
//! `.avm` layout (magic `AVMC`, derivation hash, capability table, page-
//! aligned text, relocation table, Ed25519 signature).
//!
//! Deliberately a *separate process*: `safestos/pkg` stays a pure-crate
//! workspace (it must resolve offline without the bridge's unfer/cedar
//! path-dep graph — spec §6.2's workspace separation), so `avm-exec`
//! spawns this helper instead of linking the bridge.
//!
//! Usage: `cps2cell [--allow-all] <input.cps> <output.avce> [target-triple]`
//! The optional triple captures for another architecture
//! (`aarch64-unknown-linux-gnu`); the default is the host. The AVCE header
//! carries whichever architecture the code was emitted for, which is what
//! `avm-exec`'s linker checks its relocations against. `--allow-all` installs
//! the bridge's AllowAll authorizer for the capture compile, because this
//! helper only emits code bytes and never executes a module; execution grants
//! stay with the host that later loads the cell.
//! Exit: 0 on success; 1 with a diagnostic on stderr otherwise.

use austral_cranelift_bridge::capture::CaptureModule;
use austral_cranelift_bridge::cps;
use std::path::PathBuf;

fn main() {
    if let Err(e) = run() {
        eprintln!("cps2cell: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let usage = "usage: cps2cell [--allow-all] <input.cps> <output.avce> [target-triple]";
    let mut allow_all = false;
    let mut positional = Vec::new();
    for arg in std::env::args_os().skip(1) {
        if arg == "--allow-all" {
            allow_all = true;
        } else {
            positional.push(arg);
        }
    }
    let mut args = positional.into_iter();
    let input = PathBuf::from(args.next().ok_or(usage)?);
    let output = PathBuf::from(args.next().ok_or(usage)?);
    let target = args
        .next()
        .map(|triple| triple.to_string_lossy().into_owned());
    if args.next().is_some() {
        return Err(usage.into());
    }
    if allow_all {
        austral_cranelift_bridge::auth::set_allow_all();
    }

    let ir = std::fs::read(&input).map_err(|e| format!("read {}: {e}", input.display()))?;
    let mut cap = match &target {
        Some(triple) => CaptureModule::for_target(triple)?,
        None => CaptureModule::new()?,
    };
    cps::compile_cps_to_clif(&mut cap, &ir).map_err(|e| format!("cps compile: {e}"))?;

    let defined = cap.defined();
    if defined.is_empty() {
        return Err("compilation produced no defined functions".into());
    }
    let avce = cap.encode_avce();
    std::fs::write(&output, &avce).map_err(|e| format!("write {}: {e}", output.display()))?;
    let relocs: usize = defined.iter().map(|(_, b)| b.relocs.len()).sum();
    eprintln!(
        "cps2cell: {} function(s), {} import(s), {relocs} relocation(s), {} bytes of text total, arch {}",
        defined.len(),
        cap.imports().len(),
        defined.iter().map(|(_, b)| b.bytes.len()).sum::<usize>(),
        cap.arch_name()
    );
    Ok(())
}
