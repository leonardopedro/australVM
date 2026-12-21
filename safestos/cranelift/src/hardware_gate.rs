//! UL4b in the Austral compiler: the hardware build gate, behind a C ABI.
//!
//! `prob_kernel::buildgate::gate_build` is the pass; this module is the seam
//! that lets the OCaml front end (`lib/HardwareBoundsGate.ml`) call it. The
//! compiler walks its own monomorphic AST (it is the only thing that knows what
//! the lowering actually places) and hands the pass a `PlacementPlan`; the pass
//! runs the structural checks, derives the `E6002`/`E6003`/`E6009`/`E6010`/
//! `E6029`/`E6033` obligations from those placements, and consumes a
//! DIMACS/LRAT certificate for them. The SKU numbers stay in the *declared*
//! profiles: nothing here measures hardware or invents a capacity.
//!
//! The verdict is JSON ([`PlanReport`]). A refusal is not a warning: the compiler
//! has no certificate to link, so the module is not emitted. The pair is also
//! written next to the module (`<module>.cnf`/`<module>.lrat`) so the admission
//! is a build artifact an independent checker can re-verify — the same contract
//! `prob_kernel::buildgate::write_certificate` gives the Austral emitter.

use std::ffi::{CStr, CString};
use std::os::raw::c_char;
use std::path::{Path, PathBuf};

use logos::austral_codegen::hardware::Lane as WalkLane;
use prob_kernel::buildgate::{
    gate_build, lane_seams, write_certificate, BuildVerdict, PlacementPlan,
};
use prob_kernel::hwprofile::{
    HostProfile, MachineProfile, E_SCHEMA, H100_PROFILE_JSON, HOST_PROFILE_JSON,
};
use serde::Serialize;

/// One structured refusal in the report.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Refusal {
    pub code: String,
    pub what: String,
}

/// Where the certificate went, if it was admitted and written.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Certificate {
    pub sha256: String,
    pub dimacs: Option<String>,
    pub lrat: Option<String>,
}

/// The verdict the OCaml compiler acts on.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct PlanReport {
    pub module: String,
    /// The lowering lane the plan declared, echoed back so the evidence line
    /// names what the seam obligations were derived for.
    pub lane: String,
    pub admitted: bool,
    pub goals: usize,
    /// Every refusal, so one build reports every bound it misses.
    pub refusals: Vec<Refusal>,
    pub certificate: Option<Certificate>,
}

impl PlanReport {
    fn refused(module: &str, code: &str, what: String) -> PlanReport {
        PlanReport {
            module: module.to_string(),
            lane: "emit".to_string(),
            admitted: false,
            goals: 0,
            refusals: vec![Refusal {
                code: code.to_string(),
                what,
            }],
            certificate: None,
        }
    }
}

fn refusals_of(verdict: &BuildVerdict) -> Vec<Refusal> {
    verdict
        .refusals
        .iter()
        .map(|e| Refusal {
            code: e.code.to_string(),
            what: e.what.clone(),
        })
        .collect()
}

/// The lane a plan declares. `emit` is the Austral backend itself (it stages
/// nothing through a device and crosses no seam); `standalone` is the kernel's
/// name for the same no-lane case; `sirk`/`pcnl` are the lanes whose step loops
/// cross a declared path, and the hops come from `logos` rather than from the
/// plan so the compiler cannot restate them differently.
fn declared_lane(value: &serde_json::Value) -> Result<(String, Option<WalkLane>), String> {
    let name = value
        .get("lane")
        .and_then(|lane| lane.as_str())
        .unwrap_or("emit");
    match name {
        "emit" | "standalone" => Ok((name.to_string(), Some(WalkLane::Standalone))),
        other => match WalkLane::from_name(other) {
            Some(lane) => Ok((other.to_string(), Some(lane))),
            None => Err(format!(
                "`{other}` is not a lowering lane; a build declares `emit`, \
                 `standalone`, `sirk` or `pcnl`"
            )),
        },
    }
}

/// The step loops a plan declares: the lowering's own step numbers for the
/// loops whose iteration is a step across the lane's seam.
fn declared_step_loops(value: &serde_json::Value) -> Result<Vec<u64>, String> {
    let Some(loops) = value.get("step_loops") else {
        return Ok(Vec::new());
    };
    let Some(loops) = loops.as_array() else {
        return Err("`step_loops` must be an array of step numbers".to_string());
    };
    loops
        .iter()
        .map(|step| match step.as_u64() {
            Some(step) => Ok(step),
            None => Err(format!("`step_loops` holds a non-step: {step}")),
        })
        .collect()
}

/// Gate a placement plan the compiler built from its own lowering. `outdir`
/// (when given) receives the DIMACS/LRAT pair on admission.
pub fn gate_plan(
    plan_json: &str,
    machine_json: &str,
    host_json: &str,
    outdir: Option<&Path>,
) -> PlanReport {
    let value: serde_json::Value = match serde_json::from_str(plan_json) {
        Ok(value) => value,
        Err(e) => {
            return PlanReport::refused(
                "Module",
                E_SCHEMA,
                format!("the placement plan could not be read: {e}"),
            );
        }
    };
    let (lane_name, lane) = match declared_lane(&value) {
        Ok(lane) => lane,
        Err(what) => return PlanReport::refused("Module", E_SCHEMA, what),
    };
    let steps = match declared_step_loops(&value) {
        Ok(steps) => steps,
        Err(what) => return PlanReport::refused("Module", E_SCHEMA, what),
    };
    let mut plan: PlacementPlan = match serde_json::from_value(value) {
        Ok(plan) => plan,
        Err(e) => {
            return PlanReport::refused(
                "Module",
                E_SCHEMA,
                format!("the placement plan could not be read: {e}"),
            );
        }
    };
    // A lane's step loops are the seams it crosses; the walk reports which loops
    // are steps, `logos` owns what the path is.
    if let Some(lane) = lane {
        plan.seams.extend(lane_seams(lane, &steps));
    }
    let machine = match MachineProfile::from_json(machine_json) {
        Ok(machine) => machine,
        Err(e) => return PlanReport::refused(&plan.module, E_SCHEMA, e.what.clone()),
    };
    let host = match HostProfile::from_json(host_json) {
        Ok(host) => host,
        Err(e) => return PlanReport::refused(&plan.module, E_SCHEMA, e.what.clone()),
    };

    let verdict = gate_build(&plan, &machine, &host);
    if !verdict.admitted {
        return PlanReport {
            module: plan.module.clone(),
            lane: lane_name,
            admitted: false,
            goals: verdict.goals,
            refusals: refusals_of(&verdict),
            certificate: None,
        };
    }

    // A module that places nothing makes no claim and has no certificate; it is
    // admitted (the pass's doctrine), and the report says so rather than
    // pretending a proof exists.
    let Some(sha256) = verdict.certificate.as_ref().map(|c| c.sha256.clone()) else {
        return PlanReport {
            module: plan.module,
            lane: lane_name,
            admitted: true,
            goals: 0,
            refusals: Vec::new(),
            certificate: None,
        };
    };
    let mut certificate = Certificate {
        sha256,
        dimacs: None,
        lrat: None,
    };
    if let Some(dir) = outdir {
        match write_certificate(dir, &plan.module, &verdict) {
            Ok(files) => {
                certificate.dimacs = files.dimacs.map(path_string);
                certificate.lrat = files.lrat.map(path_string);
            }
            Err(e) => {
                // A certificate that could not be put on disk is not one the
                // caller can link: the build is refused rather than reported as
                // a success with a missing artifact.
                return PlanReport {
                    module: plan.module,
                    lane: lane_name,
                    admitted: false,
                    goals: verdict.goals,
                    refusals: vec![Refusal {
                        code: E_SCHEMA.to_string(),
                        what: format!(
                            "the certificate could not be written to {}: {e}",
                            dir.display()
                        ),
                    }],
                    certificate: None,
                };
            }
        }
    }
    PlanReport {
        module: plan.module,
        lane: lane_name,
        admitted: true,
        goals: verdict.goals,
        refusals: Vec::new(),
        certificate: Some(certificate),
    }
}

fn path_string(path: PathBuf) -> String {
    path.display().to_string()
}

/// The JSON body the OCaml side parses.
pub fn report_json(report: &PlanReport) -> String {
    serde_json::to_string(report).unwrap_or_else(|e| {
        format!(
            "{{\"module\":\"Module\",\"lane\":\"emit\",\"admitted\":false,\"goals\":0,\"refusals\":[{{\"code\":\"{E_SCHEMA}\",\"what\":\"the gate report could not be serialised: {e}\"}}],\"certificate\":null}}"
        )
    })
}

/// The refusal message a report implies, for a compiler that has to say why.
pub fn refusal_message(report: &PlanReport) -> String {
    let mut out = String::from("the hardware build gate refused this module:");
    for refusal in &report.refusals {
        out.push_str(&format!("\n  {} {}", refusal.code, refusal.what));
    }
    out
}

/// Read a profile: a path to a JSON file, or the JSON text itself. Unset means
/// the shipped SKU the kernel's own tests use — a declaration, never a guess.
fn profile_from_env(var: &str, default_json: &str) -> Result<String, String> {
    match std::env::var(var) {
        Err(_) => Ok(default_json.to_string()),
        Ok(value) if value.trim().is_empty() => Ok(default_json.to_string()),
        Ok(value) => {
            if value.trim_start().starts_with('{') {
                return Ok(value);
            }
            let path = PathBuf::from(value);
            std::fs::read_to_string(&path)
                .map_err(|e| format!("{var}={} could not be read: {e}", path.display()))
        }
    }
}

/// C ABI: gate a placement plan.
///
/// * `plan_json` — the `PlacementPlan` the compiler built (`NULL` is a failure,
///   not an empty plan).
/// * `outdir` — where to leave `<module>.cnf`/`<module>.lrat` (`NULL`/empty: in
///   memory only). The files are written by the same code the emitter uses.
///
/// Returns a NUL-terminated JSON [`PlanReport`] (free with
/// `cranelift_free_string`), or `NULL` when the call itself failed — a null
/// return is never a passing verdict, and the reason is on the last-error
/// channel.
#[no_mangle]
#[allow(clippy::not_unsafe_ptr_arg_deref)] // C ABI: the pointers are OCaml-supplied and sound by contract
pub extern "C" fn hardware_bounds_gate(
    plan_json: *const c_char,
    outdir: *const c_char,
) -> *mut c_char {
    crate::cranelift_clear_error();

    let read = |ptr: *const c_char, what: &str| -> Result<Option<String>, String> {
        if ptr.is_null() {
            return Ok(None);
        }
        match unsafe { CStr::from_ptr(ptr) }.to_str() {
            Ok("") => Ok(None),
            Ok(s) => Ok(Some(s.to_string())),
            Err(e) => Err(format!("{what} is not valid UTF-8: {e}")),
        }
    };

    let plan = match read(plan_json, "the placement plan") {
        Ok(Some(plan)) => plan,
        Ok(None) => {
            crate::set_last_error("hardware_bounds_gate: null placement plan");
            return std::ptr::null_mut();
        }
        Err(e) => {
            crate::set_last_error(&format!("hardware_bounds_gate: {e}"));
            return std::ptr::null_mut();
        }
    };
    let outdir = match read(outdir, "the artifact directory") {
        Ok(dir) => dir,
        Err(e) => {
            crate::set_last_error(&format!("hardware_bounds_gate: {e}"));
            return std::ptr::null_mut();
        }
    };
    let machine = match profile_from_env("AUSTRAL_HW_MACHINE", H100_PROFILE_JSON) {
        Ok(json) => json,
        Err(e) => {
            crate::set_last_error(&format!("hardware_bounds_gate: {e}"));
            return std::ptr::null_mut();
        }
    };
    let host = match profile_from_env("AUSTRAL_HW_HOST", HOST_PROFILE_JSON) {
        Ok(json) => json,
        Err(e) => {
            crate::set_last_error(&format!("hardware_bounds_gate: {e}"));
            return std::ptr::null_mut();
        }
    };

    let report = gate_plan(&plan, &machine, &host, outdir.as_deref().map(Path::new));
    match CString::new(report_json(&report)) {
        Ok(json) => json.into_raw(),
        Err(_) => {
            crate::set_last_error("hardware_bounds_gate: the report contains NUL");
            std::ptr::null_mut()
        }
    }
}

/// C ABI: the default machine and host profiles compiled into this bridge
/// (`H100_PROFILE_JSON`/`HOST_PROFILE_JSON`), each as its own JSON text. The
/// OCaml gate names the profiles a build was checked against when no module
/// SKU or environment value overrides them, so a defaulted build still records
/// their digests in its ledger. Returns a malloc'd string
/// (`cranelift_free_string`) or NULL.
fn default_profile_json(text: &str, what: &str) -> *mut c_char {
    match CString::new(text) {
        Ok(s) => s.into_raw(),
        Err(_) => {
            crate::set_last_error(&format!("{what}: the profile contains NUL"));
            std::ptr::null_mut()
        }
    }
}

#[no_mangle]
pub extern "C" fn hardware_default_machine_profile() -> *mut c_char {
    default_profile_json(H100_PROFILE_JSON, "hardware_default_machine_profile")
}

#[no_mangle]
pub extern "C" fn hardware_default_host_profile() -> *mut c_char {
    default_profile_json(HOST_PROFILE_JSON, "hardware_default_host_profile")
}
