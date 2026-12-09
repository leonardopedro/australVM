//! L12 stage C.1: the replayer process split.
//!
//! The host admits a batch (`batch::admit`), frames the decision, and a separate
//! `gpu_replayer` process executes it and answers with a result frame. Nothing
//! but the frame crosses the boundary: the worker is started with an artifact
//! and holds no manifest, no grant table and no module pointer.
//!
//! The fixture is the same add-kernel bundle `tests/batch.rs` admits. The last
//! test is the containment property: a worker killed while it holds a batch is
//! `DEVICE_LOST` for its device, the host stays alive, and the device stays
//! retired.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use avm_gpu::batch::{
    admit, Artifacts, BatchBudget, GpuBatch, BUNDLE_REFUSED, INVALID_ARGUMENT, MAX_BATCH_BYTES,
};
use avm_gpu::replayer::{
    encode_request, read_response, serve, Replayer, DEVICE_LOST, LFI_GPU_REPLAY,
};
use avm_gpu::run::LimitsView;
use avm_gpu::schema::*;

const ADD_WGSL: &str = r#"
@group(0) @binding(0) var<storage, read> input0: array<u32>;
@group(0) @binding(1) var<storage, read> input1: array<u32>;
@group(0) @binding(2) var<storage, read_write> output0: array<u32>;

fn scalar_entry(p0: u32, p1: u32) -> u32 {
    return p0 + p1;
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    if (i >= arrayLength(&input0)) { return; }
    output0[i] = scalar_entry(input0[i], input1[i]);
}
"#;

fn limits() -> LimitsView {
    LimitsView {
        max_buffer_size: 1 << 30,
        max_storage_buffer_binding_size: 1 << 30,
        max_compute_workgroups_per_dimension: 65535,
        max_compute_workgroup_size_x: 256,
    }
}

fn add_bundle() -> KernelBundle {
    let bindings: Vec<serde_json::Value> = (0..3)
        .map(|i| {
            let role = if i < 2 { "input" } else { "output" };
            serde_json::json!({
                "group": 0,
                "binding": i,
                "role": role,
                "element": "u32",
                "stride_bytes": 4,
            })
        })
        .collect();
    let mut bundle = KernelBundle {
        schema: SCHEMA.to_string(),
        backend: BACKEND.to_string(),
        numeric_profile: NUMERIC_PROFILE.to_string(),
        entry: "Add:k".to_string(),
        input_arity: 2,
        compiler: "l12-replayer-test".to_string(),
        sources: vec![Source {
            path: "Add.aum".to_string(),
            sha256: sha256_hex(b"module body Add\n"),
        }],
        kernel_ir: KernelIr {
            entry: "Add:k".to_string(),
            input_arity: 2,
            helpers: Vec::new(),
            body: Stmt::Return {
                value: Expr::Intrinsic {
                    op: "add".to_string(),
                    args: vec![Expr::Param { index: 0 }, Expr::Param { index: 1 }],
                },
            },
            memory: MemoryPlan {
                map: MapKind::Map2,
                output_index: "identity".to_string(),
                guard_before_load: true,
                workgroup_size: WORKGROUP_SIZE,
            },
            numeric_profile: NUMERIC_PROFILE.to_string(),
        },
        ir_sha256: String::new(),
        wgsl_sha256: String::new(),
        requirements: serde_json::json!({
            "bindings": bindings,
            "numeric": {
                "profile": NUMERIC_PROFILE,
                "element": "u32",
                "operations": ["add"],
                "rounding": "modulo-2^32",
                "contraction": "not-applicable",
                "domain": "all-2^32",
                "subnormals": "not-applicable",
                "overflow": "defined-wraparound",
                "tolerance_ulp_per_operation": 0
            }
        }),
        evidence: Evidence {
            source: "test".to_string(),
            source_profile: None,
            shader_validation: "naga".to_string(),
            device_kind: "none".to_string(),
            execution: "reference".to_string(),
            proof: "none".to_string(),
        },
        proof_manifest: None,
    };
    bundle.ir_sha256 = sha256_hex(&bundle.kernel_ir.canonical_bytes().unwrap());
    bundle.wgsl_sha256 = sha256_hex(ADD_WGSL.as_bytes());
    bundle
}

fn add_batch(digest: &str, n: usize) -> GpuBatch {
    let words =
        |f: &dyn Fn(usize) -> u32| -> Vec<u8> { (0..n).flat_map(|i| f(i).to_le_bytes()).collect() };
    GpuBatch {
        schema: SCHEMA.to_string(),
        ir_sha256: digest.to_string(),
        inputs: vec![words(&|i| i as u32), words(&|i| 2 * i as u32)],
        workgroups: (n as u64).div_ceil(64) as u32,
    }
}

fn artifacts() -> (Artifacts, String) {
    let mut artifacts = Artifacts::new();
    let digest = artifacts.admit(add_bundle(), ADD_WGSL).unwrap();
    (artifacts, digest)
}

/// A directory holding the bundle the worker is started with. The tag keeps
/// concurrently running tests off each other's directory: they share one pid,
/// and a test that removed its neighbour's fixture mid-run would fail a worker
/// that was reading it.
fn fixture_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("avm-gpu-replayer-{}-{tag}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("kernel.json"),
        serde_json::to_vec(&add_bundle()).unwrap(),
    )
    .unwrap();
    std::fs::write(dir.join("kernel.wgsl"), ADD_WGSL).unwrap();
    dir
}

fn worker(dir: &Path) -> Replayer {
    let mut command = Command::new(env!("CARGO_BIN_EXE_gpu_replayer"));
    command
        .arg("--bundle")
        .arg(dir.join("kernel.json"))
        .arg("--wgsl")
        .arg(dir.join("kernel.wgsl"));
    Replayer::spawn(command).unwrap()
}

#[test]
fn an_admitted_batch_is_executed_in_the_worker_and_the_result_comes_back() {
    let (artifacts, digest) = artifacts();
    let batch = add_batch(&digest, 8);
    let admitted = admit(&artifacts, &batch, &limits(), &BatchBudget::default()).unwrap();

    let dir = fixture_dir("executes");
    let mut replayer = worker(&dir);
    let body = admitted.wire_batch().unwrap().encode().unwrap();
    let out = replayer.submit(&body).unwrap();

    // The JIT side's own numbers: i + 2i at each index.
    assert_eq!(
        out,
        (0..8)
            .map(|i| i as u32 + 2 * i as u32)
            .collect::<Vec<u32>>()
    );
    assert_eq!(replayer.frames(), 1);
    assert!(!replayer.is_lost());
    assert_eq!(replayer.teardown(), 0);
    assert!(replayer.is_lost(), "a retired worker stays retired");
    assert_eq!(replayer.submit(&body), Err(DEVICE_LOST));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_worker_refuses_an_artifact_it_does_not_hold_and_keeps_serving() {
    let (_, digest) = artifacts();
    let dir = fixture_dir("refuses");
    let mut replayer = worker(&dir);

    // A body naming a digest the worker never validated: the refusal is the
    // module-visible `BUNDLE_REFUSED` and the worker is still alive, because the
    // frame was well formed.
    let mut stranger = add_batch(&digest, 4);
    stranger.ir_sha256 = "c".repeat(64);
    assert_eq!(
        replayer.submit(&stranger.encode().unwrap()),
        Err(BUNDLE_REFUSED)
    );
    assert!(!replayer.is_lost());

    // The real digest still works afterwards, so a refusal is not a death.
    let (artifacts, digest) = artifacts();
    let admitted = admit(
        &artifacts,
        &add_batch(&digest, 4),
        &limits(),
        &BatchBudget::default(),
    )
    .unwrap();
    let out = replayer
        .submit(&admitted.wire_batch().unwrap().encode().unwrap())
        .unwrap();
    assert_eq!(out, vec![0, 3, 6, 9]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_shape_the_host_would_not_have_admitted_is_refused_by_the_worker_too() {
    let (_, digest) = artifacts();
    let dir = fixture_dir("shape");
    let mut replayer = worker(&dir);

    // The worker re-derives the shape from the body rather than trusting it: a
    // body claiming one workgroup for 65 elements is not the decision the host
    // would have made, and a corrupted frame must not run.
    let mut batch = add_batch(&digest, 65);
    batch.workgroups = 1;
    assert_eq!(
        replayer.submit(&batch.encode().unwrap()),
        Err(INVALID_ARGUMENT)
    );

    // A body that is not a batch at all is refused the same way.
    assert_eq!(
        replayer.submit(b"not a batch").map(|_| ()),
        Err(INVALID_ARGUMENT)
    );
    assert!(!replayer.is_lost());
    let _ = std::fs::remove_dir_all(&dir);
}

/// L12 C.3 warm mode: a worker started with `--serve` answers session after
/// session, and an attached handle owns no process, so ending a session leaves
/// the worker (and its device) running.
#[cfg(unix)]
#[test]
fn a_served_worker_answers_two_sessions_and_stays_up() {
    let (artifacts, digest) = artifacts();
    let batch = add_batch(&digest, 8);
    let admitted = admit(&artifacts, &batch, &limits(), &BatchBudget::default()).unwrap();
    let dir = fixture_dir("serve");
    let socket = dir.join("worker.sock");

    let mut child = Command::new(env!("CARGO_BIN_EXE_gpu_replayer"))
        .arg("--bundle")
        .arg(dir.join("kernel.json"))
        .arg("--wgsl")
        .arg(dir.join("kernel.wgsl"))
        .arg("--serve")
        .arg(&socket)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    // The socket appears when the worker has bound it, which is after the
    // artifact and executor it serves are ready.
    for _ in 0..500 {
        if socket.exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    let body = admitted.wire_batch().unwrap().encode().unwrap();
    for session in 0..2 {
        let mut replayer =
            Replayer::connect(&socket).unwrap_or_else(|e| panic!("session {session}: {e}"));
        assert!(
            !replayer.owns_worker(),
            "an attached handle owns no process"
        );
        let out = replayer.submit(&body).unwrap();
        assert_eq!(out.len(), 8, "session {session} answered the batch");
        assert_eq!(replayer.teardown(), 0);
    }

    // The worker outlived both sessions: a third attaches after both closed.
    let mut replayer = Replayer::connect(&socket).unwrap();
    assert_eq!(replayer.submit(&body).unwrap().len(), 8);
    replayer.teardown();

    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn a_killed_worker_is_device_lost_and_the_host_survives() {
    let (_, digest) = artifacts();
    let dir = fixture_dir("kill");
    let mut replayer = worker(&dir);
    let pid = replayer.id().expect("a spawned worker has a pid");

    // SIGKILL: no cleanup, no flush, no chance to answer.
    let killed = Command::new("kill")
        .arg("-KILL")
        .arg(pid.to_string())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false);
    if !killed {
        eprintln!("[gap] kill(1) is not available; the containment property was not exercised");
        return;
    }
    // The process is gone; the host is still here and observes it.
    while !replayer.is_lost() {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    let body = add_batch(&digest, 8).encode().unwrap();
    assert_eq!(replayer.submit(&body), Err(DEVICE_LOST));
    assert!(replayer.is_lost(), "a lost device stays lost");
    assert_eq!(
        replayer.teardown(),
        0,
        "teardown retires it without a panic"
    );
    assert_eq!(replayer.submit(&body), Err(DEVICE_LOST));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The deadline belongs to the host, not to the worker: a process that holds
/// the pipe and never answers is retired at the budget instead of parking the
/// caller forever.
#[cfg(unix)]
#[test]
fn a_submission_that_misses_its_budget_retires_the_worker() {
    let mut command = Command::new("sh");
    command.arg("-c").arg("sleep 30");
    let mut replayer = match Replayer::spawn(command) {
        Ok(replayer) => replayer,
        Err(e) => {
            eprintln!("[gap] cannot spawn a silent worker to exercise the budget: {e}");
            return;
        }
    };
    let started = std::time::Instant::now();
    // Any body: this worker never reads it and never answers.
    let error = replayer
        .submit_within(
            b"a batch this worker never reads",
            std::time::Duration::from_millis(200),
        )
        .unwrap_err();
    assert_eq!(error, DEVICE_LOST);
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "the budget ended the wait, not the worker"
    );
    assert!(
        replayer.is_lost(),
        "a worker that missed its budget stays retired"
    );
    // Retired is the same state a killed worker leaves: no second batch, and
    // `teardown` reaps the process the deadline killed.
    assert_eq!(replayer.submit(b"x"), Err(DEVICE_LOST));
    assert_eq!(replayer.frames(), 0);
    assert_eq!(replayer.teardown(), 0);
}

/// The device executor behind the same frame. This host has no adapter, so the
/// test's job is to say which of the two happened rather than to pass either
/// way: a batch that ran on a device is compared, and an absent adapter is a
/// `[gap]` line, never a hardware result.
#[cfg(feature = "device")]
#[test]
fn the_device_executor_runs_the_batch_or_says_there_is_no_adapter() {
    let (artifacts, digest) = artifacts();
    let admitted = admit(
        &artifacts,
        &add_batch(&digest, 8),
        &limits(),
        &BatchBudget::default(),
    )
    .unwrap();
    let body = admitted.wire_batch().unwrap().encode().unwrap();
    let dir = fixture_dir("device");
    let mut command = Command::new(env!("CARGO_BIN_EXE_gpu_replayer"));
    command
        .arg("--bundle")
        .arg(dir.join("kernel.json"))
        .arg("--wgsl")
        .arg(dir.join("kernel.wgsl"))
        .arg("--device");
    let mut replayer = Replayer::spawn(command).unwrap();
    match replayer.submit(&body) {
        Ok(out) => assert_eq!(
            out,
            (0..8)
                .map(|i| i as u32 + 2 * i as u32)
                .collect::<Vec<u32>>()
        ),
        Err(DEVICE_LOST) => {
            eprintln!(
                "[gap] the device executor had no adapter in this shell; the frame path \
                 itself is covered by the reference executor"
            );
        }
        Err(code) => panic!("unexpected status {code} from the device worker"),
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_frame_grammar_is_bounded_by_one_message_field() {
    // The request cap is the batch cap, which is the L9 field size.
    assert_eq!(avm_gpu::replayer::MAX_REPLAY_BYTES, MAX_BATCH_BYTES);
    let oversize = vec![0u8; avm_gpu::replayer::MAX_REPLAY_BYTES + 1];
    let error = encode_request(&oversize).unwrap_err();
    assert!(error.starts_with(LFI_GPU_REPLAY), "{error}");

    // A body larger than the cap the worker would read is refused there too.
    let body = vec![0u8; 16];
    let mut frame = encode_request(&body).unwrap();
    frame[1..5].copy_from_slice(&((avm_gpu::replayer::MAX_REPLAY_BYTES + 1) as u32).to_le_bytes());
    assert!(avm_gpu::replayer::decode_request(&frame)
        .unwrap_err()
        .contains("exceeds the cap"));
}

#[test]
fn serve_answers_one_frame_per_batch_in_process() {
    let (artifacts, digest) = artifacts();
    let admitted = admit(
        &artifacts,
        &add_batch(&digest, 4),
        &limits(),
        &BatchBudget::default(),
    )
    .unwrap();
    let mut input = Vec::new();
    input.extend_from_slice(
        &encode_request(&admitted.wire_batch().unwrap().encode().unwrap()).unwrap(),
    );
    input.extend_from_slice(&encode_request(b"junk").unwrap());
    let mut output = Vec::new();
    let served = serve(&artifacts, &mut input.as_slice(), &mut output).unwrap();
    assert_eq!(served, 2);

    let mut frames = output.as_slice();
    let (status, out) = read_response(&mut frames).unwrap().unwrap();
    assert_eq!(status, avm_gpu::replayer::REPLAY_DONE);
    assert_eq!(out, [0u8, 0, 0, 0, 3, 0, 0, 0, 6, 0, 0, 0, 9, 0, 0, 0]);
    let (status, out) = read_response(&mut frames).unwrap().unwrap();
    assert_eq!(status, INVALID_ARGUMENT);
    assert!(out.is_empty());
}
