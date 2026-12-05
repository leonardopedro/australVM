//! `umbrella doctor` (PLAN_umbrella_production U25, item 2).
//!
//! A deployment can fail before any target code runs because one of the
//! checkout-shaped pieces a run needs is absent or in the wrong place: the
//! `austral` front-end, the bridge shared library the front-end links, or the
//! `avm-adapter-rt` rlib the generated wrappers compile against. The errors
//! those produce otherwise arrive deep in a stage ("no avm-adapter-rt rlib
//! under …"), after cargo has been spawned or the front-end has been exec'd.
//!
//! `doctor` asks the same questions the stages ask, in the same order, and
//! stops: it stats paths and reads the ABI constants the binary was compiled
//! with. It does not spawn the front-end, cargo, or any target code — so it is
//! safe on a machine whose toolchain is exactly what is in doubt. Missing
//! pieces that a run *requires* (the front-end and its bridge) decide the exit
//! status; the adapter runtime is reported but is only needed for
//! `--build-wrappers`, so its absence is a warning, not a failure.
//!
//! Version identity compares two *crates*, not a file: the scalar ABI this
//! binary writes into descriptors must equal the one the adapter runtime it
//! links encodes with (`avm_adapter_rt::adapters::SCALAR_ABI_VERSION`, through
//! the bridge's re-export), so a binary linked against a different runtime
//! says so instead of writing wrappers the encoder cannot decode. The buffer
//! transport has no runtime counterpart — its version is this binary's — and
//! a check against *on-disk* artifacts (a stale `.so`) would need a versioned
//! symbol to read, which none of them carries; that seam stays a U25 gap
//! rather than being faked here.

use std::path::{Path, PathBuf};

use crate::interface::{ADAPTER_ABI_VERSION, BUFFER_ABI_VERSION};

/// The scalar ABI number the *linked* adapter runtime encodes with. Reading it
/// from the crate rather than retyping it is the point of the `abi` check.
const RUNTIME_SCALAR_ABI_VERSION: u32 =
    austral_cranelift_bridge::adapters::SCALAR_ABI_VERSION;

/// One line of the diagnosis. `required` separates a missing piece a run
/// cannot start without from one that only a particular stage needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub name: &'static str,
    pub required: bool,
    pub ok: bool,
    pub detail: String,
}

/// The whole report. `ok()` is the exit status: every required check passed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub checks: Vec<Check>,
}

impl Report {
    pub fn ok(&self) -> bool {
        self.checks
            .iter()
            .filter(|check| check.required)
            .all(|check| check.ok)
    }
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.is_file()
        && std::fs::metadata(path)
            .map(|m| m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

/// The bridge shared library the front-end links, resolved the way
/// `frontend::compile` resolves it: beside the front-end binary, under
/// `safestos/cranelift/target/release`. That is the layout `make bridge`
/// leaves in a checkout and `make install` produces in a prefix.
fn bridge_path(austral: &Path) -> PathBuf {
    austral
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("safestos/cranelift/target/release/libaustral_cranelift_bridge.so")
}

/// Diagnose a layout. `adapter_rt` is `adapters::adapter_rt_rlib()`'s result:
/// taking it as a value rather than resolving it here keeps the report
/// testable without mutating process-wide environment variables.
pub fn diagnose(austral: &Path, adapter_rt: Result<PathBuf, String>) -> Report {
    let mut checks = Vec::new();

    let front_end = if is_executable(austral) {
        Check {
            name: "front-end",
            required: true,
            ok: true,
            detail: austral.display().to_string(),
        }
    } else {
        Check {
            name: "front-end",
            required: true,
            ok: false,
            detail: format!(
                "{} is not an executable file (set --austral or AUSTRAL_BIN, or build it: make all)",
                austral.display()
            ),
        }
    };
    checks.push(front_end);

    let bridge = bridge_path(austral);
    let bridge_present = bridge.is_file();
    checks.push(Check {
        name: "bridge",
        required: true,
        ok: bridge_present,
        detail: if bridge_present {
            bridge.display().to_string()
        } else {
            format!(
                "{} is missing (the front-end links it; rebuild: make bridge)",
                bridge.display()
            )
        },
    });

    checks.push(match adapter_rt {
        Ok(path) => Check {
            name: "adapter-runtime",
            required: false,
            ok: true,
            detail: path.display().to_string(),
        },
        Err(reason) => Check {
            name: "adapter-runtime",
            required: false,
            ok: false,
            detail: format!("{reason} (only needed for --build-wrappers)"),
        },
    });

    let abi_agrees = ADAPTER_ABI_VERSION == RUNTIME_SCALAR_ABI_VERSION;
    checks.push(Check {
        name: "abi",
        // A descriptor written with one encoding and encoded with another is a
        // wrong answer, not a degraded one, so a mismatch decides the status.
        required: true,
        ok: abi_agrees,
        detail: if abi_agrees {
            format!(
                "scalar adapter ABI {ADAPTER_ABI_VERSION} (the linked adapter runtime agrees), \
                 buffer ABI {BUFFER_ABI_VERSION}"
            )
        } else {
            format!(
                "descriptors name scalar ABI {ADAPTER_ABI_VERSION} but the linked adapter runtime \
                 encodes {RUNTIME_SCALAR_ABI_VERSION}; wrappers generated here would not match \
                 the encoder (bump both to the same version)"
            )
        },
    });

    Report { checks }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    /// A scratch checkout with the three pieces under their documented paths.
    struct Scratch {
        dir: PathBuf,
    }

    impl Scratch {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!(
                "umbrella-doctor-{}-{}",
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
                b"not really an ELF, but a file at the path the front-end links",
            )
            .unwrap();
            std::fs::write(dir.join("libavm_adapter_rt.rlib"), b"rlib").unwrap();
            Scratch { dir }
        }

        fn austral(&self) -> PathBuf {
            self.dir.join("austral")
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn a_complete_layout_is_ok_and_reports_every_piece() {
        let scratch = Scratch::new();
        let rlib = scratch.dir.join("libavm_adapter_rt.rlib");
        let report = diagnose(&scratch.austral(), Ok(rlib.clone()));
        assert!(report.ok(), "{report:?}");
        let names: Vec<_> = report.checks.iter().map(|c| c.name).collect();
        assert_eq!(names, vec!["front-end", "bridge", "adapter-runtime", "abi"]);
        assert!(report
            .checks
            .iter()
            .any(|c| c.name == "adapter-runtime" && c.detail.contains("libavm_adapter_rt.rlib")));
    }

    #[test]
    fn a_missing_front_end_fails_the_report_and_names_the_path() {
        let scratch = Scratch::new();
        let missing = scratch.dir.join("nope/austral");
        let report = diagnose(&missing, Ok(scratch.dir.join("libavm_adapter_rt.rlib")));
        assert!(!report.ok());
        let check = report.checks.iter().find(|c| c.name == "front-end").unwrap();
        assert!(!check.ok);
        assert!(check.detail.contains("nope/austral"), "{}", check.detail);
    }

    #[test]
    fn a_missing_bridge_fails_a_present_front_end() {
        let scratch = Scratch::new();
        std::fs::remove_file(
            scratch
                .dir
                .join("safestos/cranelift/target/release/libaustral_cranelift_bridge.so"),
        )
        .unwrap();
        let report = diagnose(&scratch.austral(), Ok(scratch.dir.join("libavm_adapter_rt.rlib")));
        assert!(!report.ok());
        let check = report.checks.iter().find(|c| c.name == "bridge").unwrap();
        assert!(!check.ok);
        assert!(check.detail.contains("make bridge"), "{}", check.detail);
    }

    #[test]
    fn a_missing_adapter_runtime_is_reported_but_not_required() {
        let scratch = Scratch::new();
        let report = diagnose(
            &scratch.austral(),
            Err("no avm-adapter-rt rlib under /nowhere".to_string()),
        );
        assert!(report.ok(), "only --build-wrappers needs it");
        let check = report
            .checks
            .iter()
            .find(|c| c.name == "adapter-runtime")
            .unwrap();
        assert!(!check.ok);
        assert!(check.detail.contains("--build-wrappers"));
    }

    #[test]
    fn the_abi_check_compares_the_descriptor_with_the_linked_encoder() {
        let scratch = Scratch::new();
        let report = diagnose(&scratch.austral(), Ok(scratch.dir.join("libavm_adapter_rt.rlib")));
        let check = report.checks.iter().find(|c| c.name == "abi").unwrap();
        assert!(check.required, "a wrong encoding decides the status");
        assert!(check.ok);
        assert_eq!(ADAPTER_ABI_VERSION, RUNTIME_SCALAR_ABI_VERSION);
        assert!(
            check
                .detail
                .contains(&format!("scalar adapter ABI {ADAPTER_ABI_VERSION}")),
            "{}",
            check.detail
        );
        assert!(check.detail.contains("linked adapter runtime agrees"));
        assert!(
            check
                .detail
                .contains(&format!("buffer ABI {BUFFER_ABI_VERSION}")),
            "{}",
            check.detail
        );
    }
}
