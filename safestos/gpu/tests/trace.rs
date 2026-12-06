//! L12 stage C.2: a trace of admitted batches replays through the worker.
//!
//! The host's recording half is `trace::TraceWriter` (what `modhost --gpu-trace`
//! calls); the replay half is `avm-gpu replay`, which reads frames and hands each
//! one to a `gpu_replayer` process. A frame naming an artifact this host did not
//! validate is refused with `LFI-7151` before anything is launched.

use std::path::{Path, PathBuf};
use std::process::Command;

use avm_gpu::batch::{admit, Artifacts, BatchBudget, GpuBatch, LFI_GPU_ARTIFACT};
use avm_gpu::run::LimitsView;
use avm_gpu::schema::*;
use avm_gpu::trace::{TraceReader, TraceWriter};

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
                "group": 0, "binding": i, "role": role,
                "element": "u32", "stride_bytes": 4,
            })
        })
        .collect();
    let mut bundle = KernelBundle {
        schema: SCHEMA.to_string(),
        backend: BACKEND.to_string(),
        numeric_profile: NUMERIC_PROFILE.to_string(),
        entry: "Add:k".to_string(),
        input_arity: 2,
        compiler: "l12-trace-test".to_string(),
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
        requirements: serde_json::json!({ "bindings": bindings }),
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

/// A bundle directory the CLI can load, plus a trace of two admitted batches.
struct Fixture {
    dir: PathBuf,
    trace: PathBuf,
}

impl Fixture {
    fn new(tag: &str) -> Fixture {
        let dir = std::env::temp_dir().join(format!("avm-gpu-trace-{}-{tag}", std::process::id()));
        let bundle_dir = dir.join("bundle");
        std::fs::create_dir_all(&bundle_dir).unwrap();
        std::fs::write(
            bundle_dir.join("kernel.json"),
            serde_json::to_vec(&add_bundle()).unwrap(),
        )
        .unwrap();
        std::fs::write(bundle_dir.join("kernel.wgsl"), ADD_WGSL).unwrap();

        let mut artifacts = Artifacts::new();
        let digest = artifacts.admit(add_bundle(), ADD_WGSL).unwrap();
        let trace = dir.join("trace.frames");
        let mut writer = TraceWriter::create(&trace).unwrap();
        for n in [4usize, 8] {
            let admitted = admit(
                &artifacts,
                &add_batch(&digest, n),
                &limits(),
                &BatchBudget::default(),
            )
            .unwrap();
            writer.append(&admitted).unwrap();
        }
        assert_eq!(writer.finish().unwrap(), 2);

        Fixture { dir, trace }
    }

    fn bundle_dir(&self) -> PathBuf {
        self.dir.join("bundle")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn replay(dir: &Path, trace: &Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_avm-gpu"))
        .arg("replay")
        .arg(dir)
        .arg("--trace")
        .arg(trace)
        .arg("--replayer")
        .arg(env!("CARGO_BIN_EXE_gpu_replayer"))
        .output()
        .unwrap()
}

#[test]
fn a_trace_replays_through_the_worker_and_the_words_come_back() {
    let fixture = Fixture::new("ok");
    let out = replay(&fixture.bundle_dir(), &fixture.trace);
    assert!(
        out.status.success(),
        "replay failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["operation"], "replay");
    assert_eq!(report["frames"], 2);
    // 4 + 8 elements came back from two frames.
    assert_eq!(report["elements"], 12);
    assert_eq!(report["served"], 2);
    assert_eq!(report["executor"], "reference");
}

#[test]
fn a_trace_frame_naming_another_artifact_is_refused_before_it_is_sent() {
    let fixture = Fixture::new("refused");
    // Rewrite the second frame to name a digest this host never validated. The
    // frame is still well formed, so the refusal has to come from the digest.
    let mut bytes = std::fs::read(&fixture.trace).unwrap();
    let first = avm_gpu::trace::TraceReader::open(&fixture.trace)
        .unwrap()
        .next_frame()
        .unwrap()
        .unwrap();
    let hex = first.ir_sha256.clone();
    let at = bytes
        .windows(hex.len())
        .position(|window| window == hex.as_bytes())
        .unwrap();
    // Only the *second* occurrence belongs to the second frame.
    let second = at + hex.len();
    let second_at = bytes[second..]
        .windows(hex.len())
        .position(|window| window == hex.as_bytes())
        .map(|i| second + i)
        .unwrap();
    bytes[second_at..second_at + hex.len()].copy_from_slice("c".repeat(64).as_bytes());
    std::fs::write(&fixture.trace, &bytes).unwrap();

    let out = replay(&fixture.bundle_dir(), &fixture.trace);
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains(LFI_GPU_ARTIFACT),
        "expected {LFI_GPU_ARTIFACT}, got: {stderr}"
    );
}

#[test]
fn the_trace_records_the_admitted_decision_not_the_modules_bytes() {
    let fixture = Fixture::new("decision");
    let mut reader = TraceReader::open(&fixture.trace).unwrap();
    let first = reader.next_frame().unwrap().unwrap();
    // The recorded body is the admitted shape: inputs and the workgroups the
    // artifact implies, with the digest the host validated.
    assert_eq!(first.inputs.len(), 2);
    assert_eq!(first.inputs[0].len(), 16);
    assert_eq!(first.workgroups, 1);
    assert!(reader.next_frame().unwrap().is_some());
    assert!(reader.next_frame().unwrap().is_none());
}
