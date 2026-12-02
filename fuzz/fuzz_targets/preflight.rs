//! Coverage-guided fuzzing of the policy preflight boundary.
//!
//! `preflight` is the decision every stage is gated on, and it is the one
//! boundary `project_json` does not reach: `parse` validates the document, but
//! the stage decisions are made here, before cargo or `dlopen` runs. The
//! contract is structural: a reserved profile and a document that authorizes
//! neither stage are refused with a diagnostic; an accepted document decides
//! `build`/`load` exactly as the document states and `call` exactly as its
//! grant list does, and the report names the decisions a reader acts on. A
//! crash is a finding and libFuzzer writes the input under
//! `fuzz/corpus/preflight/`.
#![no_main]

use libfuzzer_sys::fuzz_target;
use umbrella::policy::{self, Preflight};
use umbrella::project::{Profile, Project};

fn check(p: &Project) {
    match policy::preflight(p) {
        Ok(pf) => {
            assert_ne!(
                pf.profile,
                Profile::UntrustedNative,
                "an unimplemented profile was allowed to run"
            );
            assert!(
                p.build.allowed || p.load.allowed,
                "a document that authorizes neither stage passed preflight"
            );
            assert_eq!(
                pf.build.allowed(),
                p.build.allowed,
                "the build decision does not match the document"
            );
            assert_eq!(
                pf.load.allowed(),
                p.load.allowed,
                "the load decision does not match the document"
            );
            assert_eq!(
                pf.call.allowed(),
                !p.grants.is_empty(),
                "the call decision does not match the document's grants"
            );
            check_report(p, &pf);
            let again = policy::preflight(p).expect("the same document must decide the same way");
            assert_eq!(
                again.report(),
                pf.report(),
                "the same document produced a different policy report"
            );
        }
        Err(error) => {
            assert!(
                !error.trim().is_empty(),
                "refused a project with an empty diagnostic"
            );
            assert!(
                p.profile == Profile::UntrustedNative
                    || (!p.build.allowed && !p.load.allowed),
                "refused a document it does not name a reason for: {error}"
            );
        }
    }
}

/// The report is what a reader sees, so it must carry the decisions and the
/// scope sentence the plan requires rather than a summary that hides one.
fn check_report(p: &Project, pf: &Preflight) {
    let report = pf.report();
    assert!(
        report.contains("policy: profile="),
        "the report does not start with the profile: {report}"
    );
    assert!(
        report.contains(&format!("profile={}", p.profile.as_str())),
        "the report does not name the document's profile: {report}"
    );
    for decision in [&pf.build, &pf.load, &pf.call] {
        assert!(
            report.contains(decision.reason()),
            "the report hides a decision reason `{}`: {report}",
            decision.reason()
        );
        assert!(
            report.contains(&format!("{} ({})", decision.state(), decision.reason()))
                || report.contains(decision.state()),
            "the report hides the `{}` state: {report}",
            decision.state()
        );
    }
    // U02's sentence: a denied call never excuses the earlier stages, and an
    // allowed call never authorizes them.
    let earlier = pf.build.allowed() || pf.load.allowed();
    if earlier && !pf.call.allowed() {
        assert!(
            report.contains("the call grant is separate"),
            "the report does not scope a denied call against a build/load grant: {report}"
        );
    }
    if !earlier && !pf.call.allowed() {
        assert!(
            report.contains("no stage ran"),
            "the report does not say that nothing was authorized: {report}"
        );
    }
    if pf.call.allowed() {
        assert!(
            report.contains("do not authorize"),
            "the report does not scope a call grant against build/load: {report}"
        );
    }
}

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data);
    match serde_json::from_str::<Project>(&text) {
        Ok(p) => check(&p),
        Err(error) => assert!(
            !error.to_string().trim().is_empty(),
            "refused a project with an empty diagnostic"
        ),
    }
});
