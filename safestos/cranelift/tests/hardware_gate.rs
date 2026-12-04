//! UL4b: the hardware build gate as the compiler uses it.
//!
//! An Austral module is emitted only when the placement plan the front end
//! built from its own lowering certifies against the declared SKU. These tests
//! drive the same entry point the OCaml side calls (`gate_plan`), and check that
//! the certificate it writes re-checks from the two files alone.

use std::path::Path;

use austral_cranelift_bridge::hardware_gate::{gate_plan, refusal_message};
use prob_kernel::hwprofile::{H100_PROFILE_JSON, HOST_PROFILE_JSON};

/// A SIRK step: the state dictionary and a sharp-ceiling tile, with the staged
/// value crossing host → HBM → L2 → SMEM.
fn plan_json(module: &str, hbm_bytes: u64) -> String {
    format!(
        r#"{{"module":"{module}",
            "placements":[
              {{"name":"state dictionary","lane":"sirk","space":"hbm","scope":"device","bytes":{hbm_bytes},"first":0,"last":4}},
              {{"name":"sharp-ceiling tile","lane":"sirk","space":"smem","scope":"device","bytes":32776,"first":2,"last":3}}],
            "seams":[{{"name":"stage","hops":[
                {{"from":"cpu_dram","to":"hbm","sync":"dma_wait","arrives":"const"}},
                {{"from":"hbm","to":"l2","sync":"relaxed","arrives":"const"}},
                {{"from":"l2","to":"smem","sync":"release_acquire","arrives":"const"}}],
              "required":"const"}}],
            "registers":[],
            "arena_bytes":67108864}}"#
    )
}

#[test]
fn a_plan_inside_the_sku_is_admitted_with_a_certificate() {
    let report = gate_plan(
        &plan_json("Probe", 128 * 256 * 8),
        H100_PROFILE_JSON,
        HOST_PROFILE_JSON,
        None,
    );
    assert!(report.admitted, "{}", refusal_message(&report));
    let certificate = report.certificate.as_ref().expect("a certificate gates it");
    assert_eq!(certificate.sha256.len(), 64);
    assert!(report.goals >= 5, "{} goals", report.goals);
}

#[test]
fn a_plan_outside_the_sku_is_refused_without_a_certificate() {
    let report = gate_plan(
        &plan_json("Probe", 85_899_392_000),
        H100_PROFILE_JSON,
        HOST_PROFILE_JSON,
        None,
    );
    assert!(!report.admitted);
    assert!(report.certificate.is_none());
    assert!(
        report.refusals.iter().any(|r| r.code == "E6009"),
        "{:?}",
        report.refusals
    );
}

#[test]
fn an_unawaited_hop_refuses_the_build() {
    // `E6029`: the host-to-device hop is staged with a relaxed tag, so the copy
    // engine is never awaited. The plan is structurally refused, and no
    // certificate exists for it.
    let plan = plan_json("Probe", 128 * 256 * 8).replace(
        "{\"from\":\"cpu_dram\",\"to\":\"hbm\",\"sync\":\"dma_wait\"",
        "{\"from\":\"cpu_dram\",\"to\":\"hbm\",\"sync\":\"relaxed\"",
    );
    let report = gate_plan(&plan, H100_PROFILE_JSON, HOST_PROFILE_JSON, None);
    assert!(!report.admitted);
    assert!(report.certificate.is_none());
    assert!(
        report.refusals.iter().any(|r| r.code == "E6029"),
        "{:?}",
        report.refusals
    );
}

#[test]
fn an_unreadable_plan_is_refused_not_admitted() {
    let report = gate_plan("{not json", H100_PROFILE_JSON, HOST_PROFILE_JSON, None);
    assert!(!report.admitted);
    assert_eq!(report.refusals[0].code, "E6001");
}

#[test]
fn the_pair_lands_next_to_the_module_and_rechecks_from_the_files() {
    let dir = std::env::temp_dir().join(format!("avm-hw-gate-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let report = gate_plan(
        &plan_json("Probe", 128 * 256 * 8),
        H100_PROFILE_JSON,
        HOST_PROFILE_JSON,
        Some(&dir),
    );
    assert!(report.admitted, "{}", refusal_message(&report));
    let certificate = report.certificate.as_ref().expect("admitted");
    let dimacs = certificate.dimacs.as_ref().expect("the pair is written");
    let lrat = certificate.lrat.as_ref().expect("the pair is written");
    assert!(Path::new(dimacs).exists() && Path::new(lrat).exists());
    let checked = prob_kernel::lrat::verify_text(
        &std::fs::read_to_string(dimacs).unwrap(),
        &std::fs::read_to_string(lrat).unwrap(),
    )
    .expect("the written pair re-checks");
    assert!(checked.clauses > 0);

    // The file is what is checked: a truncated proof is refused.
    let proof = std::fs::read_to_string(lrat).unwrap();
    let mut lines: Vec<&str> = proof.lines().collect();
    lines.pop();
    assert!(prob_kernel::lrat::verify_text(
        &std::fs::read_to_string(dimacs).unwrap(),
        &lines.join("\n")
    )
    .is_err());
    std::fs::remove_dir_all(&dir).ok();
}
