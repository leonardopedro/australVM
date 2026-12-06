//! L12 stage C.1: the GPU replayer worker.
//!
//! One admitted batch per request frame on stdin, one result frame per batch on
//! stdout (`avm_gpu::replayer`). The process holds:
//!
//! - the artifact it was started with, validated here through the same
//!   `Artifacts::admit` the host runs, and
//! - nothing else: no module manifest, no grant table, no module pointer or
//!   arena base, and no credential. Its only input is the frame.
//!
//! The executor behind the frame is the bounded reference evaluator on a CPU
//! host; wiring a `wgpu` dispatch into this process is stage C.3's work and is
//! reported as a gap, never as a pass. A worker that dies is `DEVICE_LOST` for
//! its device and the hosting process outlives it — that is the property this
//! binary exists to make checkable.
//!
//! Usage:
//!   gpu_replayer --bundle <kernel.json> --wgsl <kernel.wgsl>
//!
//! Exit codes: 0 when the peer closed the pipe, 2 for a usage or artifact
//! error, 1 when the frame stream itself failed.

use std::io::{BufReader, BufWriter, Write};
use std::process::ExitCode;

use avm_gpu::batch::Artifacts;
use avm_gpu::replayer::serve;
use avm_gpu::schema::KernelBundle;

const USAGE: &str = "usage: gpu_replayer --bundle <kernel.json> --wgsl <kernel.wgsl>";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut bundle_path: Option<String> = None;
    let mut wgsl_path: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        let take = |i: &mut usize, flag: &str| -> Result<String, String> {
            *i += 1;
            args.get(*i)
                .cloned()
                .ok_or_else(|| format!("{flag} needs a value\n{USAGE}"))
        };
        let parsed = match args[i].as_str() {
            "--bundle" => take(&mut i, "--bundle").map(|v| bundle_path = Some(v)),
            "--wgsl" => take(&mut i, "--wgsl").map(|v| wgsl_path = Some(v)),
            "-h" | "--help" => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            other => Err(format!("unexpected argument {other:?}\n{USAGE}")),
        };
        if let Err(e) = parsed {
            eprintln!("gpu_replayer: {e}");
            return ExitCode::from(2);
        }
        i += 1;
    }
    let (Some(bundle_path), Some(wgsl_path)) = (bundle_path, wgsl_path) else {
        eprintln!("gpu_replayer: {USAGE}");
        return ExitCode::from(2);
    };

    let json_text = match std::fs::read_to_string(&bundle_path) {
        Ok(text) => text,
        Err(e) => {
            eprintln!("gpu_replayer: cannot read {bundle_path}: {e}");
            return ExitCode::from(2);
        }
    };
    let bundle: KernelBundle = match serde_json::from_str(&json_text) {
        Ok(bundle) => bundle,
        Err(e) => {
            eprintln!("gpu_replayer: {bundle_path} is not a KernelBundle: {e}");
            return ExitCode::from(2);
        }
    };
    let wgsl = match std::fs::read_to_string(&wgsl_path) {
        Ok(text) => text,
        Err(e) => {
            eprintln!("gpu_replayer: cannot read {wgsl_path}: {e}");
            return ExitCode::from(2);
        }
    };
    let mut artifacts = Artifacts::new();
    let digest = match artifacts.admit(bundle, &wgsl) {
        Ok(digest) => digest,
        Err(e) => {
            eprintln!("gpu_replayer: artifact refused: {e}");
            return ExitCode::from(2);
        }
    };
    eprintln!("gpu_replayer: ready (artifact {digest})");

    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut input = BufReader::new(stdin.lock());
    let mut output = BufWriter::new(stdout.lock());
    match serve(&artifacts, &mut input, &mut output) {
        Ok(served) => {
            let _ = output.flush();
            eprintln!("gpu_replayer: served {served} batch(es)");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("gpu_replayer: {e}");
            ExitCode::from(1)
        }
    }
}
