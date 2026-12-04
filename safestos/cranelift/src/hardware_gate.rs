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

use prob_kernel::buildgate::{gate_build, write_certificate, BuildVerdict, PlacementPlan};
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

/// Gate a placement plan the compiler built from its own lowering. `outdir`
/// (when given) receives the DIMACS/LRAT pair on admission.
pub fn gate_plan(
    plan_json: &str,
    machine_json: &str,
    host_json: &str,
    outdir: Option<&Path>,
) -> PlanReport {
    let plan: PlacementPlan = match serde_json::from_str(plan_json) {
        Ok(plan) => plan,
        Err(e) => {
            return PlanReport::refused(
                "Module",
                E_SCHEMA,
                format!("the placement plan could not be read: {e}"),
            );
        }
    };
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
            "{{\"module\":\"Module\",\"admitted\":false,\"goals\":0,\"refusals\":[{{\"code\":\"{E_SCHEMA}\",\"what\":\"the gate report could not be serialised: {e}\"}}],\"certificate\":null}}"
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
            Ok(s) if s.is_empty() => Ok(None),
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
