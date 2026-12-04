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

/// The plan the OCaml walk builds: its own placements, no seam of its own, and
/// the lane plus the step numbers of the loops it declared as steps. The
/// hops are `logos`' derivation, not this plan's claim.
fn walked_plan(module: &str, lane: &str, step_loops: &str) -> String {
    format!(
        r#"{{"module":"{module}","lane":"{lane}","step_loops":[{step_loops}],
            "placements":[
              {{"name":"local x","lane":"emit","space":"cpu_dram","scope":"host","bytes":8,"first":1,"last":2}}],
            "seams":[],
            "registers":[],
            "arena_bytes":1024}}"#
    )
}

#[test]
fn a_sirk_step_loop_is_gated_on_the_seam_the_lane_crosses() {
    // The walk declares one step loop; the plan carries no seam of its own, so
    // the `E6029` obligations come from the lane derivation. Two seams (the
    // seed in, the accumulator out) over the H100's declared path.
    let report = gate_plan(
        &walked_plan("Walked", "sirk", "2"),
        H100_PROFILE_JSON,
        HOST_PROFILE_JSON,
        None,
    );
    assert!(report.admitted, "{}", refusal_message(&report));
    assert_eq!(report.lane, "sirk");
    assert!(report.certificate.is_some());
    // 4 for the one placement (a capacity is two goals, a visibility one, and
    // the space's peak one), plus 7 per seam (three hop edges, the seam demand
    // and one goal per hop) — the walk declares the loop in and out.
    assert_eq!(report.goals, 4 + 7 * 2, "{} goals", report.goals);

    // Two step loops cross twice: the goal count is a function of the walk, not
    // a constant.
    let two = gate_plan(
        &walked_plan("Walked", "sirk", "2,7"),
        H100_PROFILE_JSON,
        HOST_PROFILE_JSON,
        None,
    );
    assert!(two.admitted, "{}", refusal_message(&two));
    assert_eq!(two.goals, 4 + 7 * 4, "{} goals", two.goals);
}

#[test]
fn a_pcnl_step_loop_is_refused_by_the_h100_with_e6029() {
    // The H100 declares no `npu_sram`, so the PCNL checkpoint path has no space
    // to end in: the walk's declaration is refused before anything is emitted.
    let report = gate_plan(
        &walked_plan("Walked", "pcnl", "2"),
        H100_PROFILE_JSON,
        HOST_PROFILE_JSON,
        None,
    );
    assert!(!report.admitted);
    assert!(report.certificate.is_none());
    assert!(
        report
            .refusals
            .iter()
            .any(|r| r.code == "E6029" && r.what.contains("npu_sram")),
        "{:?}",
        report.refusals
    );
}

#[test]
fn a_lane_without_a_step_loop_claims_no_seam() {
    let report = gate_plan(
        &walked_plan("Walked", "sirk", ""),
        H100_PROFILE_JSON,
        HOST_PROFILE_JSON,
        None,
    );
    assert!(report.admitted, "{}", refusal_message(&report));
    // The placement's four goals and no seam: a lane is a claim only where a
    // step loop exists.
    assert_eq!(report.goals, 4, "{} goals", report.goals);
}

#[test]
fn an_unknown_lane_is_refused_rather_than_silently_dropping_its_seam() {
    let report = gate_plan(
        &walked_plan("Walked", "gpu", "2"),
        H100_PROFILE_JSON,
        HOST_PROFILE_JSON,
        None,
    );
    assert!(!report.admitted);
    assert!(report.certificate.is_none());
    assert!(
        report.refusals.iter().any(|r| r.code == "E6001"),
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
