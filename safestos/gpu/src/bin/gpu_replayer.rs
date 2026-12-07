//! L12 stage C.1/C.3: the GPU replayer worker.
//!
//! One admitted batch per request frame on stdin, one result frame per batch on
//! stdout (`avm_gpu::replayer`). The process holds:
//!
//! - the artifact it was started with, validated here through the same
//!   `Artifacts::admit` the host runs, and
//! - nothing else: no module manifest, no grant table, no module pointer or
//!   arena base, and no credential. Its only input is the frame.
//!
//! The executor is chosen at startup. The default is the bounded reference
//! evaluator, so a CPU host can run a trace or a batch without a device; with
//! `--device` (and a build carrying the `device` feature) the worker dispatches
//! through `wgpu` in this process instead, which is the point of the split: the
//! vendor driver loads next to the worker, not next to the credentials. The
//! adapter the worker selected is printed once on stderr, so which device a
//! result came from is evidence rather than an assumption.
//!
//! A worker that dies is `DEVICE_LOST` for its device and the hosting process
//! outlives it — that is the property this binary exists to make checkable.
//!
//! Usage:
//!   gpu_replayer --bundle <kernel.json> --wgsl <kernel.wgsl>
//!                [--device [--adapter-name <substr>] [--adapter-index <n>]
//!                          [--require-hardware]]
//!
//! Exit codes: 0 when the peer closed the pipe, 2 for a usage, artifact or
//! adapter error, 1 when the frame stream itself failed.

use std::io::{BufReader, BufWriter, Write};
use std::process::ExitCode;

use avm_gpu::batch::Artifacts;
use avm_gpu::schema::KernelBundle;

const USAGE: &str = "usage: gpu_replayer --bundle <kernel.json> --wgsl <kernel.wgsl> \
                     [--device [--adapter-name <substr>] [--adapter-index <n>] \
                     [--require-hardware] [--inject-device-loss-after <n>]]\n       \
                     gpu_replayer --bundle <kernel.json> --wgsl <kernel.wgsl> \
                     [--device ...] --serve <socket path>";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut bundle_path: Option<String> = None;
    let mut wgsl_path: Option<String> = None;
    let mut device = false;
    let mut require_hardware = false;
    let mut adapter_name: Option<String> = None;
    let mut adapter_index: Option<usize> = None;
    let mut inject_loss_after: Option<u64> = None;
    let mut serve: Option<String> = None;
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
            "--adapter-name" => take(&mut i, "--adapter-name").map(|v| adapter_name = Some(v)),
            "--adapter-index" => take(&mut i, "--adapter-index").and_then(|v| {
                v.parse::<usize>()
                    .map(|n| adapter_index = Some(n))
                    .map_err(|_| format!("--adapter-index expects a number, got {v:?}"))
            }),
            "--device" => {
                device = true;
                Ok(())
            }
            "--serve" => take(&mut i, "--serve").map(|v| serve = Some(v)),
            "--require-hardware" => {
                require_hardware = true;
                Ok(())
            }
            "--inject-device-loss-after" => take(&mut i, "--inject-device-loss-after")
                .and_then(|v| {
                    v.parse::<u64>()
                        .ok()
                        .filter(|n| *n >= 1)
                        .map(|n| inject_loss_after = Some(n))
                        .ok_or_else(|| {
                            format!("--inject-device-loss-after expects a positive frame count, got {v:?}")
                        })
                }),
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
    if adapter_name.is_some()
        || adapter_index.is_some()
        || require_hardware
        || inject_loss_after.is_some()
    {
        if !device {
            eprintln!(
                "gpu_replayer: --adapter-name/--adapter-index/--require-hardware/\
                 --inject-device-loss-after need --device"
            );
            return ExitCode::from(2);
        }
        if !cfg!(feature = "device") {
            eprintln!("gpu_replayer: --device needs a build with the 'device' feature");
            return ExitCode::from(2);
        }
    }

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

    let mut worker = if device {
        #[cfg(feature = "device")]
        {
            let mut executor = avm_gpu::replayer::DeviceExecutor::new(
                avm_gpu::device::Selection {
                    name: adapter_name,
                    index: adapter_index,
                },
                require_hardware,
            );
            if let Some(after) = inject_loss_after {
                executor.trip_loss_after(after);
            }
            match avm_gpu::replayer::Worker::device(artifacts, wgsl, executor) {
                Ok(worker) => worker,
                Err(e) => {
                    eprintln!("gpu_replayer: {e}");
                    return ExitCode::from(2);
                }
            }
        }
        #[cfg(not(feature = "device"))]
        {
            eprintln!("gpu_replayer: --device needs a build with the 'device' feature");
            return ExitCode::from(2);
        }
    } else {
        avm_gpu::replayer::Worker::reference(artifacts, wgsl)
    };

    #[cfg(feature = "device")]
    let adapter = worker
        .adapter()
        .map(|adapter| {
            format!(
                ", adapter {:?} ({}, {}, {})",
                adapter.name, adapter.backend, adapter.device_type, adapter.vendor
            )
        })
        .unwrap_or_default();
    #[cfg(not(feature = "device"))]
    let adapter = "";
    eprintln!(
        "gpu_replayer: ready (artifact {digest}, executor {}{adapter})",
        worker.executor_name()
    );

    if let Some(path) = serve {
        return serve_socket(worker, &path);
    }

    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut input = BufReader::new(stdin.lock());
    let mut output = BufWriter::new(stdout.lock());
    match worker.serve(&mut input, &mut output) {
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

/// Warm-worker mode: accept one session at a time on `path`, serving each over
/// the same frame grammar and keeping the device between them.
///
/// The process start, adapter request, device and pipeline are paid once, when
/// this worker starts; a session that attaches later pays only its frames. That
/// is what makes "cold" (a spawned worker's first frame) and "warm" (a
/// session's first frame) separable measurements instead of one number.
#[cfg(unix)]
fn serve_socket(mut worker: avm_gpu::replayer::Worker, path: &str) -> ExitCode {
    use std::os::unix::net::UnixListener;

    let _ = std::fs::remove_file(path);
    let listener = match UnixListener::bind(path) {
        Ok(listener) => listener,
        Err(e) => {
            eprintln!("gpu_replayer: cannot serve on {path}: {e}");
            return ExitCode::from(2);
        }
    };
    eprintln!("gpu_replayer: serving on {path}");
    let mut sessions = 0u64;
    loop {
        let (stream, _) = match listener.accept() {
            Ok(pair) => pair,
            Err(e) => {
                eprintln!("gpu_replayer: accept on {path} failed: {e}");
                return ExitCode::from(1);
            }
        };
        let reader = match stream.try_clone() {
            Ok(reader) => reader,
            Err(e) => {
                eprintln!("gpu_replayer: the session socket cannot be cloned: {e}");
                return ExitCode::from(1);
            }
        };
        let mut input = BufReader::new(stream);
        let mut output = BufWriter::new(reader);
        match worker.serve(&mut input, &mut output) {
            Ok(served) => {
                let _ = output.flush();
                sessions += 1;
                eprintln!("gpu_replayer: session {sessions} served {served} batch(es)");
            }
            Err(e) => {
                eprintln!("gpu_replayer: {e}");
                return ExitCode::from(1);
            }
        }
    }
}

#[cfg(not(unix))]
fn serve_socket(_worker: avm_gpu::replayer::Worker, path: &str) -> ExitCode {
    eprintln!("gpu_replayer: --serve {path} needs unix sockets");
    ExitCode::from(2)
}
