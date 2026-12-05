//! L12 stage B: the transport glue, measured. A GPU batch is one L9 message
//! field; the host pops it from a ring slot (Mode A) or a port inbox (Mode B),
//! decodes it, and admits it through `avm_gpu::batch::admit` — including its
//! dispatch, sample and byte budgets. A message that is not exactly one batch
//! field is refused rather than read for whatever it does carry.
//!
//! The bundle is the same add-kernel fixture `safestos/gpu/tests/batch.rs`
//! uses: two inputs, one output, `ceil(n / 64)` workgroups.

use austral_cranelift_bridge::gpu_batch::{
    admit_from_port, admit_from_ring, admit_message, batch_message,
};
use austral_cranelift_bridge::ipc::{self, Message, PortTable, RingLayout, Wire};
use avm_gpu::batch::{
    service_status, Artifacts, BatchBudget, GpuBatch, INVALID_ARGUMENT, LFI_GPU_FRAME,
    LIMIT_REFUSED,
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
        compiler: "l12-transport-test".to_string(),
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
                "operations": ["add", "subtract", "multiply", "bitwiseAnd", "bitwiseOr",
                               "bitwiseXor", "bitwiseNot"],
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

fn ring() -> (Vec<u8>, RingLayout, u64) {
    // One slot per message; the largest batch below is ~33 KiB, still under
    // both the 64 KiB message cap and this slot.
    let layout = RingLayout::new(4, 48 * 1024);
    let mut arena = vec![0u8; layout.span()];
    ipc::ring_init(&mut arena, layout, 9).expect("the host installs the ring");
    (arena, layout, 9)
}

/// Mode A: the batch travels as one ring slot and is admitted with the words,
/// dispatch and digests the artifact implies.
#[test]
fn a_batch_pushed_to_the_ring_is_admitted() {
    let (artifacts, digest) = artifacts();
    let batch = add_batch(&digest, 8);
    let (mut arena, layout, generation) = ring();
    ipc::ring_push(&mut arena, layout, &batch_message(&batch).unwrap()).unwrap();

    let admitted = admit_from_ring(
        &mut arena,
        layout,
        generation,
        &artifacts,
        &limits(),
        &BatchBudget::default(),
    )
    .unwrap();
    assert_eq!(admitted.ir_sha256, digest);
    assert_eq!(admitted.n, 8);
    assert_eq!(admitted.groups, 1);
    assert_eq!(admitted.inputs[0], (0..8).collect::<Vec<u32>>());
    // The ring is empty again: one slot, one admission.
    assert!(ipc::ring_pop(&mut arena, layout, generation).unwrap().is_none());
}

/// Mode B: the same frame over the copy-on-send port is the same decision.
#[test]
fn the_same_frame_arriving_on_a_port_is_admitted_identically() {
    let (artifacts, digest) = artifacts();
    let batch = add_batch(&digest, 65);
    let mut table = PortTable::new();
    let handle = table.open(3, 4).unwrap();
    table
        .send(handle, 3, &batch_message(&batch).unwrap())
        .unwrap();
    let through_port = admit_from_port(
        &mut table,
        handle,
        3,
        &artifacts,
        &limits(),
        &BatchBudget::default(),
    )
    .unwrap();

    let (mut arena, layout, generation) = ring();
    ipc::ring_push(&mut arena, layout, &batch_message(&batch).unwrap()).unwrap();
    let through_ring = admit_from_ring(
        &mut arena,
        layout,
        generation,
        &artifacts,
        &limits(),
        &BatchBudget::default(),
    )
    .unwrap();
    assert_eq!(through_port, through_ring);
    assert_eq!(through_port.groups, 2);
}

/// The message is the frame: a second field, or a field that does not hold
/// bytes, is refused rather than read for the batch beside it.
#[test]
fn a_message_that_is_not_exactly_one_batch_field_is_refused() {
    let (artifacts, digest) = artifacts();
    let batch = add_batch(&digest, 8);
    let body = batch.encode().unwrap();

    let extra = Message::new(vec![
        (GPU_TAG_BATCH_FIELD, Wire::Bytes(body.clone())),
        (0x0001, Wire::Int(7)),
    ]);
    let error = admit_message(&extra, &artifacts, &limits(), &BatchBudget::default()).unwrap_err();
    assert!(error.starts_with(LFI_GPU_FRAME), "{error}");
    assert!(error.contains("got 2 field(s)"), "{error}");
    assert_eq!(service_status(&error), INVALID_ARGUMENT, "{error}");

    let not_bytes = Message::new(vec![(GPU_TAG_BATCH_FIELD, Wire::Text("batch".to_string()))]);
    let error =
        admit_message(&not_bytes, &artifacts, &limits(), &BatchBudget::default()).unwrap_err();
    assert!(error.contains("must hold bytes, got text"), "{error}");

    // The right tag holding the right bytes is the only accepted frame.
    let good = Message::new(vec![(GPU_TAG_BATCH_FIELD, Wire::Bytes(body))]);
    assert!(admit_message(&good, &artifacts, &limits(), &BatchBudget::default()).is_ok());
}

/// An empty ring is a refusal, not an empty admission: the module asked to
/// submit and sent nothing.
#[test]
fn an_empty_ring_is_refused_rather_than_admitted_as_nothing() {
    let (artifacts, _) = artifacts();
    let (mut arena, layout, generation) = ring();
    let error = admit_from_ring(
        &mut arena,
        layout,
        generation,
        &artifacts,
        &limits(),
        &BatchBudget::default(),
    )
    .unwrap_err();
    assert!(error.starts_with(LFI_GPU_FRAME), "{error}");
    assert!(error.contains("holds no GPU batch"), "{error}");
}

/// The budget is the host's, and it applies on the transport path: a batch the
/// deployment's budget refuses never reaches an artifact lookup or a device,
/// and the module sees `LIMIT_REFUSED`.
#[test]
fn a_transported_batch_over_the_hosts_budget_is_limit_refused() {
    let (artifacts, digest) = artifacts();
    // 4,097 elements need 65 workgroups; the default budget is 64.
    let batch = add_batch(&digest, 4_097);
    let (mut arena, layout, generation) = ring();
    ipc::ring_push(&mut arena, layout, &batch_message(&batch).unwrap()).unwrap();
    let error = admit_from_ring(
        &mut arena,
        layout,
        generation,
        &artifacts,
        &limits(),
        &BatchBudget::default(),
    )
    .unwrap_err();
    assert!(error.contains("the dispatch budget is 64"), "{error}");
    assert_eq!(service_status(&error), LIMIT_REFUSED, "{error}");

    // The same bytes fit a budget the deployment raised, so the refusal was the
    // budget and not the frame.
    ipc::ring_push(&mut arena, layout, &batch_message(&batch).unwrap()).unwrap();
    let raised = BatchBudget {
        max_workgroups: 65,
        max_samples: 4_160,
        ..BatchBudget::default()
    };
    assert_eq!(
        admit_from_ring(&mut arena, layout, generation, &artifacts, &limits(), &raised)
            .unwrap()
            .groups,
        65
    );
}

/// The tag the glue accepts, spelled here so a drift in the constant is a
/// compile error in this file too rather than a silently different frame.
const GPU_TAG_BATCH_FIELD: u16 = 0x7601;
