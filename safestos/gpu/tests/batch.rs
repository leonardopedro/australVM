//! L12 stages A–B: a GPU batch is decided on the CPU host — the artifact
//! digest must be one this host validated, the buffers must match that
//! artifact, the dispatch must be the one the artifact's shape implies, and
//! the batch must fit the per-batch dispatch, sample and byte budgets. Every
//! budget refusal is the module-visible `LIMIT_REFUSED`. No device, no queue,
//! no timing.
//!
//! The bundle built here is the same add-kernel fixture `tests/service.rs`
//! opens: two inputs, one output, `ceil(n / 64)` workgroups.

use avm_gpu::batch::{
    admit, service_status, Artifacts, BatchBudget, GpuBatch, LFI_GPU_ARTIFACT, LFI_GPU_BUDGET,
    LFI_GPU_DISPATCH, LFI_GPU_INPUTS, LIMIT_REFUSED, MAX_BATCH_BUFFERS, MAX_BATCH_BYTES,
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

/// The budget every non-budget test uses: the deployment default byte ceiling
/// (the dispatch and sample caps are the defaults too, and no fixture here is
/// near them).
fn budget() -> BatchBudget {
    BatchBudget::default()
}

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
        compiler: "l12-batch-test".to_string(),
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

/// The bytes a module sends for `n` elements: `i` in input 0, `2*i` in input 1.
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

#[test]
fn an_admitted_artifact_and_a_well_formed_batch_are_admitted() {
    let (artifacts, digest) = artifacts();
    assert_eq!(artifacts.len(), 1);
    let batch = add_batch(&digest, 8);
    let admitted = admit(&artifacts, &batch, &limits(), &budget()).unwrap();
    assert_eq!(admitted.ir_sha256, digest);
    assert_eq!(admitted.wgsl_sha256, sha256_hex(ADD_WGSL.as_bytes()));
    assert_eq!(admitted.n, 8);
    assert_eq!(admitted.groups, 1);
    // inputs + output, four bytes each
    assert_eq!(admitted.bytes, 8 * 4 * 3);
    assert_eq!(admitted.inputs[0], (0..8).collect::<Vec<u32>>());
    assert_eq!(
        admitted.inputs[1],
        (0..8).map(|i| 2 * i as u32).collect::<Vec<u32>>()
    );

    // The same decision survives a trip through the wire body.
    let body = batch.encode().unwrap();
    let decoded = GpuBatch::decode(&body).unwrap();
    assert_eq!(
        admit(&artifacts, &decoded, &limits(), &budget()),
        Ok(admitted)
    );
}

#[test]
fn a_batch_naming_an_unvalidated_digest_is_refused() {
    let (artifacts, digest) = artifacts();
    let mut batch = add_batch(&digest, 8);
    batch.ir_sha256 = "c".repeat(64);
    let error = admit(&artifacts, &batch, &limits(), &budget()).unwrap_err();
    assert!(error.starts_with(LFI_GPU_ARTIFACT), "{error}");
    assert!(error.contains("has not validated"), "{error}");

    // A batch naming a schema the artifact does not have is refused too, even
    // when its digest is one the host holds.
    let mut batch = add_batch(&digest, 8);
    batch.schema = "austral.gpu.kernel.v2".to_string();
    let error = admit(&artifacts, &batch, &limits(), &budget()).unwrap_err();
    assert!(error.starts_with(LFI_GPU_ARTIFACT), "{error}");
}

#[test]
fn a_shader_that_does_not_validate_never_reaches_the_table() {
    let mut artifacts = Artifacts::new();
    let mut bundle = add_bundle();
    let unvalidated = ADD_WGSL.replace("fn scalar_entry", "fn scalar_entry_renamed");
    // The digest still reproduces from the bundle's own bytes; only the shader
    // disagrees with the wrapper shape Naga and the audit require.
    bundle.wgsl_sha256 = sha256_hex(unvalidated.as_bytes());
    let error = artifacts.admit(bundle, &unvalidated).unwrap_err();
    assert!(error.contains("did not validate"), "{error}");
    assert_eq!(
        artifacts.len(),
        0,
        "a refused shader must not be addressable"
    );

    // And the wrapper audit's own refusal (an unknown entry point) is reached
    // through the same door.
    let mut artifacts = Artifacts::new();
    let mut bundle = add_bundle();
    let renamed = ADD_WGSL.replace("fn main(", "fn not_main(");
    bundle.wgsl_sha256 = sha256_hex(renamed.as_bytes());
    assert!(artifacts.admit(bundle, &renamed).is_err());
    assert_eq!(artifacts.len(), 0);
}

#[test]
fn a_bundle_whose_digest_does_not_reproduce_is_refused() {
    let mut artifacts = Artifacts::new();
    let mut bundle = add_bundle();
    bundle.ir_sha256 = "d".repeat(64);
    let error = artifacts.admit(bundle.clone(), ADD_WGSL).unwrap_err();
    assert!(error.contains("canonical IR hashes to"), "{error}");

    let mut bundle = add_bundle();
    bundle.wgsl_sha256 = "e".repeat(64);
    let error = artifacts.admit(bundle, ADD_WGSL).unwrap_err();
    assert!(error.contains("the shader hashes to"), "{error}");

    // The schema is fixed at load; a bundle claiming another one is refused.
    let mut bundle = add_bundle();
    bundle.schema = "austral.gpu.kernel.v0".to_string();
    assert!(artifacts.admit(bundle, ADD_WGSL).is_err());

    assert_eq!(artifacts.len(), 0);
}

#[test]
fn buffers_that_do_not_match_the_artifact_are_refused() {
    let (artifacts, digest) = artifacts();

    let mut batch = add_batch(&digest, 8);
    batch.inputs.pop();
    let error = admit(&artifacts, &batch, &limits(), &budget()).unwrap_err();
    assert!(error.starts_with(LFI_GPU_INPUTS), "{error}");
    assert!(error.contains("takes 2 input(s)"), "{error}");

    let mut batch = add_batch(&digest, 8);
    batch.inputs[1] = vec![0; 4 * 4];
    let error = admit(&artifacts, &batch, &limits(), &budget()).unwrap_err();
    assert!(error.starts_with(LFI_GPU_INPUTS), "{error}");
    assert!(error.contains("unequal lengths"), "{error}");

    let mut batch = add_batch(&digest, 8);
    batch.inputs[0].push(0);
    let error = admit(&artifacts, &batch, &limits(), &budget()).unwrap_err();
    assert!(error.starts_with(LFI_GPU_INPUTS), "{error}");
    assert!(error.contains("whole 32-bit words"), "{error}");
}

#[test]
fn a_dispatch_shape_that_disagrees_with_the_artifact_is_refused() {
    let (artifacts, digest) = artifacts();

    let mut batch = add_batch(&digest, 8);
    batch.workgroups = 0;
    let error = admit(&artifacts, &batch, &limits(), &budget()).unwrap_err();
    assert!(error.starts_with(LFI_GPU_DISPATCH), "{error}");
    assert!(error.contains("implies 1 for N = 8"), "{error}");

    // 65 elements need two workgroups; a batch asking for one would leave the
    // last element unwritten, so the smaller shape is refused rather than
    // admitted as "less work".
    let mut batch = add_batch(&digest, 65);
    batch.workgroups = 1;
    let error = admit(&artifacts, &batch, &limits(), &budget()).unwrap_err();
    assert!(error.starts_with(LFI_GPU_DISPATCH), "{error}");

    let mut batch = add_batch(&digest, 65);
    batch.workgroups = 2;
    assert_eq!(
        admit(&artifacts, &batch, &limits(), &budget())
            .unwrap()
            .groups,
        2
    );
}

#[test]
fn a_batch_over_the_byte_ceiling_is_refused() {
    let (artifacts, digest) = artifacts();
    let batch = add_batch(&digest, 8);
    let ceiling = 8 * 4 * 3 - 1;
    let error = admit(
        &artifacts,
        &batch,
        &limits(),
        &BatchBudget {
            max_bytes: ceiling,
            ..budget()
        },
    )
    .unwrap_err();
    assert!(error.starts_with(LFI_GPU_BUDGET), "{error}");
    assert!(error.contains("the ceiling is 95"), "{error}");
    assert_eq!(service_status(&error), LIMIT_REFUSED, "{error}");
    // One byte more is enough: the decision is the reservation, not a guess.
    assert_eq!(
        admit(
            &artifacts,
            &batch,
            &limits(),
            &BatchBudget {
                max_bytes: ceiling + 1,
                ..budget()
            }
        )
        .unwrap()
        .bytes,
        96
    );
}

#[test]
fn a_batch_over_the_dispatch_budget_is_refused() {
    let (artifacts, digest) = artifacts();
    // 65 elements need two workgroups; a budget of one refuses the larger
    // dispatch even though the artifact's shape agrees with it.
    let batch = add_batch(&digest, 65);
    assert_eq!(batch.workgroups, 2);
    let tight = BatchBudget {
        max_workgroups: 1,
        ..budget()
    };
    let error = admit(&artifacts, &batch, &limits(), &tight).unwrap_err();
    assert!(error.starts_with(LFI_GPU_BUDGET), "{error}");
    assert!(error.contains("the dispatch budget is 1"), "{error}");
    assert_eq!(service_status(&error), LIMIT_REFUSED, "{error}");
    // The same batch fits a budget of two, so the cap is the decision.
    assert_eq!(
        admit(
            &artifacts,
            &batch,
            &limits(),
            &BatchBudget {
                max_workgroups: 2,
                ..budget()
            }
        )
        .unwrap()
        .groups,
        2
    );
}

#[test]
fn a_batch_over_the_sample_budget_is_refused() {
    let (artifacts, digest) = artifacts();
    // Two workgroups of 64 lanes are 128 samples, on any adapter.
    let batch = add_batch(&digest, 65);
    let tight = BatchBudget {
        max_samples: 127,
        ..budget()
    };
    let error = admit(&artifacts, &batch, &limits(), &tight).unwrap_err();
    assert!(error.starts_with(LFI_GPU_BUDGET), "{error}");
    assert!(error.contains("runs 128 sample(s)"), "{error}");
    assert!(error.contains("the sample budget is 127"), "{error}");
    assert_eq!(service_status(&error), LIMIT_REFUSED, "{error}");
    assert!(
        admit(
            &artifacts,
            &batch,
            &limits(),
            &BatchBudget {
                max_samples: 128,
                ..budget()
            }
        )
        .is_ok()
    );
}

#[test]
fn the_default_budget_admits_a_frame_sized_batch_and_refuses_past_it() {
    let (artifacts, digest) = artifacts();
    let default = BatchBudget::default();
    // 1,024 elements are 16 workgroups of 64 lanes: inside all three caps.
    let admitted = admit(&artifacts, &add_batch(&digest, 1_024), &limits(), &default).unwrap();
    assert_eq!(admitted.groups, 16);
    assert!(admitted.bytes <= default.max_bytes);

    // 4,097 elements need 65 workgroups, one past the default dispatch budget;
    // that body is still under one message field, so the batch could arrive.
    let batch = add_batch(&digest, 4_097);
    assert_eq!(batch.workgroups, 65);
    assert!(batch.encode().unwrap().len() <= MAX_BATCH_BYTES);
    let error = admit(&artifacts, &batch, &limits(), &default).unwrap_err();
    assert!(error.contains("the dispatch budget is 64"), "{error}");
    assert_eq!(service_status(&error), LIMIT_REFUSED, "{error}");
}

#[test]
fn a_body_outside_the_grammar_is_refused_before_it_is_interpreted() {
    let (_, digest) = artifacts();
    let body = add_batch(&digest, 4).encode().unwrap();

    // A buffer count past the cap is refused, not allocated.
    let mut hostile = body.clone();
    let offset = 1 + 4 + SCHEMA.len() + 4 + 64;
    hostile[offset..offset + 4].copy_from_slice(&(MAX_BATCH_BUFFERS as u32 + 1).to_le_bytes());
    let error = GpuBatch::decode(&hostile).unwrap_err();
    assert!(error.contains("exceeds the cap"), "{error}");

    // A declared buffer length longer than the body is refused without reading.
    let mut truncated = body.clone();
    let len_offset = offset + 4;
    truncated[len_offset..len_offset + 4].copy_from_slice(&8192u32.to_le_bytes());
    let error = GpuBatch::decode(&truncated).unwrap_err();
    assert!(error.contains("runs past the remaining"), "{error}");

    // A length past the release limit is refused as a size, before any bound
    // arithmetic on the remaining body.
    let mut oversized = body.clone();
    oversized[len_offset..len_offset + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    let error = GpuBatch::decode(&oversized).unwrap_err();
    assert!(error.contains("exceeds the release limit"), "{error}");

    // A body larger than one message field never reaches the grammar.
    let error = GpuBatch::decode(&vec![0u8; 70 * 1024]).unwrap_err();
    assert!(error.contains("exceeds the cap of 65536"), "{error}");
}

#[test]
fn the_named_budgets_are_the_default_and_the_frame_cap() {
    assert_eq!(BatchBudget::named("default"), Some(BatchBudget::default()));
    assert_eq!(BatchBudget::named("frame"), Some(BatchBudget::FRAME));
    assert_eq!(BatchBudget::named("unbounded"), None);
    // The raised cap cannot admit more than one message field can carry: 256
    // workgroups of 64 lanes is exactly the sample budget.
    assert_eq!(
        BatchBudget::FRAME.max_samples,
        u64::from(BatchBudget::FRAME.max_workgroups) * u64::from(WORKGROUP_SIZE)
    );
}

#[test]
fn the_admitted_words_are_the_module_bytes_in_little_endian_order() {
    let (artifacts, digest) = artifacts();
    let mut batch = add_batch(&digest, 3);
    batch.inputs[0] = vec![
        0x01, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x80,
    ];
    batch.inputs[1] = vec![0; 12];
    let admitted = admit(&artifacts, &batch, &limits(), &budget()).unwrap();
    assert_eq!(admitted.inputs[0], vec![1, 2, 0x8000_0000]);
    assert_eq!(admitted.groups, 1, "3 elements still need one workgroup");
}
