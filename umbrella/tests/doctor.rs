//! `umbrella doctor` end to end (PLAN_umbrella_production U25).
//!
//! The unit tests in `src/doctor.rs` cover what `diagnose` decides; this file
//! covers the shipped command: the grammar (`doctor` as the last token),
//! the exit status, and the `doctor` JSON event. It runs the built binary on a
//! scratch layout instead of the checkout, so the verdict does not depend on
//! whether `make all` has produced `../austral` on this machine.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Scratch {
    dir: PathBuf,
}

impl Scratch {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "umbrella-doctor-e2e-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(dir.join("safestos/cranelift/target/release")).unwrap();
        std::fs::write(dir.join("austral"), "#!/bin/sh\nexit 0\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(dir.join("austral")).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(dir.join("austral"), perms).unwrap();
        }
        std::fs::write(
            dir.join("safestos/cranelift/target/release/libaustral_cranelift_bridge.so"),
            b"a file at the path the front-end links",
        )
        .unwrap();
        Scratch { dir }
    }

    fn austral(&self) -> PathBuf {
        self.dir.join("austral")
    }

    /// A file to name through `UMBRELLA_ADAPTER_RT_RLIB`. The test pins the
    /// optional check through the env var rather than trusting cargo to have
    /// staged an rlib under `target/debug/deps` — the installed layout the
    /// variable exists for, and the only way the expectation is the same on a
    /// developer tree and a fresh runner.
    fn adapter_rt(&self) -> PathBuf {
        let path = self.dir.join("libavm_adapter_rt.rlib");
        std::fs::write(&path, b"an rlib at the named path").unwrap();
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn doctor(args: &[&str]) -> (i32, String, String) {
    doctor_with_env(args, &[])
}

fn doctor_with_env(args: &[&str], envs: &[(&str, &str)]) -> (i32, String, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_umbrella"));
    command.args(args);
    for (key, value) in envs {
        command.env(key, value);
    }
    let out = command.output().expect("spawn umbrella");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn checks(event: &serde_json::Value) -> Vec<(String, bool, bool)> {
    event["checks"]
        .as_array()
        .expect("checks array")
        .iter()
        .map(|check| {
            (
                check["name"].as_str().expect("name").to_string(),
                check["ok"].as_bool().expect("ok"),
                check["required"].as_bool().expect("required"),
            )
        })
        .collect()
}

#[test]
fn a_complete_layout_exits_zero_and_reports_every_check() {
    let scratch = Scratch::new();
    let austral = scratch.austral().to_string_lossy().into_owned();
    let adapter_rt = scratch.adapter_rt().to_string_lossy().into_owned();
    let (code, stdout, stderr) = doctor_with_env(
        &["--json", "--austral", &austral, "doctor"],
        &[("UMBRELLA_ADAPTER_RT_RLIB", &adapter_rt)],
    );
    assert_eq!(code, 0, "stderr: {stderr}");
    let event: serde_json::Value = serde_json::from_str(stdout.trim()).expect("one JSON event");
    assert_eq!(event["event"], "doctor");
    assert_eq!(event["ok"], true);
    assert_eq!(
        checks(&event),
        vec![
            ("front-end".to_string(), true, true),
            ("bridge".to_string(), true, true),
            // No checkout sources beside the scratch artifacts, so freshness is
            // an explained gap in the report, not a claim.
            ("bridge-freshness".to_string(), true, false),
            ("adapter-runtime".to_string(), true, false),
            ("adapter-freshness".to_string(), true, false),
            // Neither helper is in the scratch layout, and neither is run to
            // find out: absence is reported and does not decide the status.
            ("cps-worker".to_string(), false, false),
            ("cps2cell".to_string(), false, false),
            // No staged `.avm` cells under this scratch layout.
            ("cells".to_string(), false, true),
            ("abi".to_string(), true, true),
            // The scratch bridge/rlib are not ELF images or archives, so the
            // on-disk ABI comparison is an explained gap in the report.
            ("abi-on-disk".to_string(), true, false),
        ]
    );
    assert_eq!(event["checks"][3]["detail"], adapter_rt.as_str());
}

#[test]
fn a_missing_front_end_exits_one_and_names_the_path() {
    let scratch = Scratch::new();
    let missing = scratch.dir.join("nope/austral");
    let missing = missing.to_string_lossy().into_owned();
    let (code, stdout, stderr) = doctor(&["--json", "--austral", &missing, "doctor"]);
    assert_eq!(code, 1, "stderr: {stderr}");
    let event: serde_json::Value = serde_json::from_str(stdout.trim()).expect("one JSON event");
    assert_eq!(event["ok"], false);
    let front = checks(&event)
        .into_iter()
        .find(|(name, _, _)| name == "front-end")
        .expect("front-end check");
    assert_eq!(front, ("front-end".to_string(), false, true));
    assert!(
        event["checks"][0]["detail"]
            .as_str()
            .unwrap()
            .contains("nope/austral"),
        "{}",
        event["checks"][0]["detail"]
    );
}

#[test]
fn the_human_report_is_on_stderr_and_uses_missing_for_required_pieces() {
    let scratch = Scratch::new();
    let missing = scratch.dir.join("gone/austral");
    let missing = missing.to_string_lossy().into_owned();
    let (code, stdout, stderr) = doctor(&["--austral", &missing, "doctor"]);
    assert_eq!(code, 1);
    assert!(stdout.is_empty(), "no JSON without --json: {stdout}");
    assert!(
        stderr.contains("MISSING front-end"),
        "stderr did not name the missing front-end: {stderr}"
    );
    assert!(
        stderr.contains("MISSING bridge"),
        "the bridge beside the missing front-end is missing too: {stderr}"
    );
}

#[test]
fn doctor_is_only_a_subcommand_as_the_last_token() {
    // `doctor.aum` is a module path: the run fails to find the module, but it
    // must not print the doctor report.
    let (code, stdout, _stderr) = doctor(&["doctor.aum"]);
    assert_ne!(code, 0);
    assert!(!stdout.contains("\"event\":\"doctor\""), "{stdout}");
}
