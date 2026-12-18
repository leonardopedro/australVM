//! A packaged umbrella prefix is relocatable (PLAN_umbrella_production U25,
//! item 2).
//!
//! `scripts/install-umbrella` stages `bin/umbrella`, `bin/austral`,
//! `lib/libaustral_cranelift_bridge.so`, `lib/libavm_adapter_rt.rlib`, the
//! optional cell helpers `bin/cps_worker` and `bin/cps2cell`, the default
//! provider crate `share/umbrella/rscrate`, and any `--cell` `.avm` cells when
//! they are available. The driver used to default its front-end to the compile-time
//! checkout (`CARGO_MANIFEST_DIR/../austral`), so a copied prefix still pointed
//! at the build machine. These tests package a prefix, *move* it, and run the
//! moved driver with no `AUSTRAL_BIN`/`UMBRELLA_ADAPTER_RT_RLIB` in the
//! environment: `doctor` must find every piece under the new location and exit
//! 0.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Scratch {
    dir: PathBuf,
}

impl Scratch {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "umbrella-prefix-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Scratch { dir }
    }

    /// The pieces the installer copies, in a directory that is not the prefix.
    fn sources(&self) -> (PathBuf, PathBuf, PathBuf) {
        let src = self.dir.join("sources");
        std::fs::create_dir_all(&src).unwrap();
        let austral = src.join("austral");
        std::fs::write(&austral, "#!/bin/sh\nexit 0\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(&austral).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&austral, perms).unwrap();
        }
        let bridge = src.join("libaustral_cranelift_bridge.so");
        std::fs::write(&bridge, b"a staged bridge image").unwrap();
        let rlib = src.join("libavm_adapter_rt.rlib");
        std::fs::write(&rlib, b"a staged adapter runtime").unwrap();
        (austral, bridge, rlib)
    }

    /// The optional cell helpers, staged in a separate directory.
    fn helpers(&self) -> (PathBuf, PathBuf) {
        let src = self.dir.join("helpers");
        std::fs::create_dir_all(&src).unwrap();
        let worker = src.join("cps_worker");
        std::fs::write(&worker, "#!/bin/sh\nexit 0\n").unwrap();
        let cps2cell = src.join("cps2cell");
        std::fs::write(&cps2cell, "#!/bin/sh\nexit 0\n").unwrap();
        (worker, cps2cell)
    }

    /// A minimal `.avm` cell fixture (only its `AVMC` header is read by doctor
    /// and the installer) to stage under `share/umbrella/cells`.
    fn cell(&self) -> PathBuf {
        let src = self.dir.join("cells");
        std::fs::create_dir_all(&src).unwrap();
        let cell = src.join("constant.avm");
        std::fs::write(&cell, b"AVMC\x03\x00fixture").unwrap();
        cell
    }

    /// A provider crate to stage under `share/umbrella/rscrate`, with a build
    /// directory that must not be copied.
    fn rscrate(&self) -> PathBuf {
        let src = self.dir.join("rscrate");
        std::fs::create_dir_all(src.join("src")).unwrap();
        std::fs::create_dir_all(src.join("target/debug")).unwrap();
        std::fs::write(src.join("Cargo.toml"), "[package]\nname = \"rscrate\"\n").unwrap();
        std::fs::write(src.join("src/lib.rs"), "").unwrap();
        std::fs::write(src.join("target/debug/junk"), b"junk").unwrap();
        src
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn installer() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../scripts/install-umbrella")
        .canonicalize()
        .expect("scripts/install-umbrella")
}

fn install(prefix: &Path, scratch: &Scratch) -> std::process::Output {
    let (austral, bridge, rlib) = scratch.sources();
    let (worker, cps2cell) = scratch.helpers();
    let rscrate = scratch.rscrate();
    let cell = scratch.cell();
    Command::new("bash")
        .arg(installer())
        .arg("--prefix")
        .arg(prefix)
        .arg("--umbrella")
        .arg(env!("CARGO_BIN_EXE_umbrella"))
        .arg("--austral")
        .arg(&austral)
        .arg("--bridge")
        .arg(&bridge)
        .arg("--adapter-rt")
        .arg(&rlib)
        .arg("--cps-worker")
        .arg(&worker)
        .arg("--cps2cell")
        .arg(&cps2cell)
        .arg("--rscrate")
        .arg(&rscrate)
        .arg("--cell")
        .arg(&cell)
        .output()
        .expect("run the installer")
}

fn doctor(prefix: &Path) -> std::process::Output {
    Command::new(prefix.join("bin/umbrella"))
        .arg("--json")
        .arg("doctor")
        // The point of the test: no ambient path may substitute for the
        // prefix's own layout.
        .env_remove("AUSTRAL_BIN")
        .env_remove("UMBRELLA_ADAPTER_RT_RLIB")
        .output()
        .expect("run the moved driver")
}

fn check<'a>(event: &'a serde_json::Value, name: &str) -> &'a serde_json::Value {
    event["checks"]
        .as_array()
        .expect("checks")
        .iter()
        .find(|check| check["name"] == name)
        .unwrap_or_else(|| panic!("no `{name}` check in {event}"))
}

#[test]
fn a_moved_prefix_finds_every_piece_under_its_new_location() {
    let scratch = Scratch::new();
    let staged = scratch.dir.join("stage");
    let out = install(&staged, &scratch);
    assert!(
        out.status.success(),
        "installer failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    for relative in [
        "bin/umbrella",
        "bin/austral",
        "lib/libaustral_cranelift_bridge.so",
        "lib/libavm_adapter_rt.rlib",
        "bin/cps_worker",
        "bin/cps2cell",
        "share/umbrella/rscrate/Cargo.toml",
        "share/umbrella/rscrate/src/lib.rs",
        "share/umbrella/cells/constant.avm",
    ] {
        assert!(staged.join(relative).is_file(), "missing {relative}");
    }
    assert!(
        !staged.join("share/umbrella/rscrate/target").exists(),
        "the provider crate's build directory was staged"
    );

    let moved = scratch.dir.join("relocated/elsewhere");
    std::fs::create_dir_all(moved.parent().unwrap()).unwrap();
    std::fs::rename(&staged, &moved).expect("move the prefix");

    let out = doctor(&moved);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    assert_eq!(out.status.code(), Some(0), "stderr: {stderr}\nstdout: {stdout}");
    let event: serde_json::Value = serde_json::from_str(stdout.trim()).expect("one JSON event");
    assert_eq!(event["event"], "doctor");
    assert_eq!(event["ok"], true);
    assert_eq!(
        check(&event, "front-end")["detail"],
        moved.join("bin/austral").display().to_string()
    );
    assert_eq!(
        check(&event, "bridge")["detail"],
        moved.join("lib/libaustral_cranelift_bridge.so").display().to_string()
    );
    assert_eq!(
        check(&event, "adapter-runtime")["detail"],
        moved.join("lib/libavm_adapter_rt.rlib").display().to_string()
    );
    assert_eq!(
        check(&event, "cps-worker")["detail"],
        moved.join("bin/cps_worker").display().to_string()
    );
    assert_eq!(
        check(&event, "cps2cell")["detail"],
        moved.join("bin/cps2cell").display().to_string()
    );
    let cells = check(&event, "cells")["detail"].as_str().unwrap();
    assert!(
        cells.contains(&format!(
            "{} (v3)",
            moved.join("share/umbrella/cells/constant.avm").display()
        )),
        "cells detail: {cells}"
    );

    // Relocatable means no reference to where it was staged survives, in the
    // report or on any path it names.
    assert!(
        !stdout.contains(&staged.display().to_string()),
        "the moved prefix still names its old location: {stdout}"
    );
    assert!(!stderr.contains(&staged.display().to_string()), "{stderr}");
}

#[test]
fn the_installer_refuses_a_missing_front_end_by_name() {
    let scratch = Scratch::new();
    let (austral, bridge, rlib) = scratch.sources();
    std::fs::remove_file(&austral).unwrap();
    let prefix = scratch.dir.join("broken");
    let out = Command::new("bash")
        .arg(installer())
        .arg("--prefix")
        .arg(&prefix)
        .arg("--umbrella")
        .arg(env!("CARGO_BIN_EXE_umbrella"))
        .arg("--austral")
        .arg(&austral)
        .arg("--bridge")
        .arg(&bridge)
        .arg("--adapter-rt")
        .arg(&rlib)
        .output()
        .expect("run the installer");
    assert_eq!(out.status.code(), Some(3));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("austral front-end"), "{stderr}");
    assert!(!prefix.join("bin/umbrella").exists(), "a refused install wrote nothing");
}

#[test]
fn the_installer_refuses_a_cell_without_the_avmc_magic() {
    let scratch = Scratch::new();
    let (austral, bridge, rlib) = scratch.sources();
    let cell = scratch.dir.join("broken.avm");
    std::fs::write(&cell, b"NOPE").unwrap();
    let prefix = scratch.dir.join("broken-cell");
    let out = Command::new("bash")
        .arg(installer())
        .arg("--prefix")
        .arg(&prefix)
        .arg("--umbrella")
        .arg(env!("CARGO_BIN_EXE_umbrella"))
        .arg("--austral")
        .arg(&austral)
        .arg("--bridge")
        .arg(&bridge)
        .arg("--adapter-rt")
        .arg(&rlib)
        .arg("--cell")
        .arg(&cell)
        .output()
        .expect("run the installer");
    assert_eq!(out.status.code(), Some(3));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("not an AVMC .avm cell"), "{stderr}");
    assert!(!prefix.join("bin/umbrella").exists(), "a refused install wrote nothing");
}

#[test]
fn the_installer_stages_a_cell_signer_and_doctor_verifies_the_trailer() {
    let scratch = Scratch::new();
    let (austral, bridge, rlib) = scratch.sources();
    let seed = [7u8; 32];
    let key = avm_manifest::verifying_key_bytes(&avm_manifest::signing_key_from_seed(&seed));
    let key_hex: String = key.iter().map(|byte| format!("{byte:02x}")).collect();
    let payload = b"AVMC\x03\x00fixture".to_vec();
    let signature = avm_manifest::sign_raw_ml_dsa65(&seed, &payload);
    let cell = scratch.dir.join("signed.avm");
    let mut signed = payload.clone();
    signed.extend_from_slice(&signature);
    std::fs::write(&cell, &signed).unwrap();
    let prefix = scratch.dir.join("signed-prefix");
    let out = Command::new("bash")
        .arg(installer())
        .arg("--prefix")
        .arg(&prefix)
        .arg("--umbrella")
        .arg(env!("CARGO_BIN_EXE_umbrella"))
        .arg("--austral")
        .arg(&austral)
        .arg("--bridge")
        .arg(&bridge)
        .arg("--adapter-rt")
        .arg(&rlib)
        .arg("--cell")
        .arg(&cell)
        .arg("--cell-signer")
        .arg(&key_hex)
        .output()
        .expect("run the installer");
    assert!(
        out.status.success(),
        "installer failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let store = prefix.join("share/umbrella/trust/store");
    let store_text = std::fs::read_to_string(&store).expect("staged trust store");
    assert!(
        store_text.contains(&format!("cells/signed.avm {key_hex}")),
        "store path binding missing: {store_text}"
    );
    assert!(
        !prefix.join("share/umbrella/trust").join(format!("{}.pub", &key_hex[..16])).exists(),
        "a loose key file was staged beside the trust store"
    );

    let out = doctor(&prefix);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let event: serde_json::Value = serde_json::from_str(stdout.trim()).expect("one JSON event");
    assert_eq!(event["ok"], true);
    let cells = check(&event, "cells")["detail"].as_str().unwrap();
    assert!(cells.contains("signature verified"), "cells detail: {cells}");

    // One changed byte in the signed payload breaks the trailer signature.
    let staged_cell = prefix.join("share/umbrella/cells/signed.avm");
    let mut tampered = std::fs::read(&staged_cell).unwrap();
    tampered[6] ^= 0x01;
    std::fs::write(&staged_cell, tampered).unwrap();
    let out = doctor(&prefix);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert_ne!(out.status.code(), Some(0), "tampered cell accepted: {stdout}");
    let event: serde_json::Value = serde_json::from_str(stdout.trim()).expect("one JSON event");
    assert_eq!(event["ok"], false);
    let cells = check(&event, "cells")["detail"].as_str().unwrap();
    assert!(cells.contains("signature does not verify"), "cells detail: {cells}");
}

#[test]
fn a_key_bound_to_one_cell_does_not_verify_another_cell() {
    let scratch = Scratch::new();
    let (austral, bridge, rlib) = scratch.sources();
    let seed = [7u8; 32];
    let key = avm_manifest::verifying_key_bytes(&avm_manifest::signing_key_from_seed(&seed));
    let key_hex: String = key.iter().map(|byte| format!("{byte:02x}")).collect();
    let payload = b"AVMC\x03\x00fixture".to_vec();
    let signature = avm_manifest::sign_raw_ml_dsa65(&seed, &payload);
    let signed = {
        let mut cell = payload.clone();
        cell.extend_from_slice(&signature);
        cell
    };
    let cell = scratch.dir.join("signed.avm");
    std::fs::write(&cell, &signed).unwrap();
    let prefix = scratch.dir.join("anchor-prefix");
    let out = Command::new("bash")
        .arg(installer())
        .arg("--prefix")
        .arg(&prefix)
        .arg("--umbrella")
        .arg(env!("CARGO_BIN_EXE_umbrella"))
        .arg("--austral")
        .arg(&austral)
        .arg("--bridge")
        .arg(&bridge)
        .arg("--adapter-rt")
        .arg(&rlib)
        .arg("--cell")
        .arg(&cell)
        .arg("--cell-signer")
        .arg(&key_hex)
        .output()
        .expect("run the installer");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));

    // A second cell signed by the same key but with no store entry for its
    // path is refused: the key is bound to `cells/signed.avm` only.
    let other = prefix.join("share/umbrella/cells/other.avm");
    std::fs::write(&other, &signed).unwrap();
    let out = doctor(&prefix);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert_ne!(out.status.code(), Some(0), "unbound cell accepted: {stdout}");
    let event: serde_json::Value = serde_json::from_str(stdout.trim()).expect("one JSON event");
    let cells = check(&event, "cells")["detail"].as_str().unwrap();
    assert!(
        cells.contains("other.avm has no trust-store entry for cells/other.avm"),
        "cells detail: {cells}"
    );
}

#[test]
fn a_loose_pub_key_file_does_not_grant_trust() {
    let scratch = Scratch::new();
    let (austral, bridge, rlib) = scratch.sources();
    let seed = [7u8; 32];
    let key = avm_manifest::verifying_key_bytes(&avm_manifest::signing_key_from_seed(&seed));
    let key_hex: String = key.iter().map(|byte| format!("{byte:02x}")).collect();
    let payload = b"AVMC\x03\x00fixture".to_vec();
    let signature = avm_manifest::sign_raw_ml_dsa65(&seed, &payload);
    let cell = scratch.dir.join("loose.avm");
    let mut signed = payload.clone();
    signed.extend_from_slice(&signature);
    std::fs::write(&cell, &signed).unwrap();
    let prefix = scratch.dir.join("loose-prefix");
    let out = Command::new("bash")
        .arg(installer())
        .arg("--prefix")
        .arg(&prefix)
        .arg("--umbrella")
        .arg(env!("CARGO_BIN_EXE_umbrella"))
        .arg("--austral")
        .arg(&austral)
        .arg("--bridge")
        .arg(&bridge)
        .arg("--adapter-rt")
        .arg(&rlib)
        .arg("--cell")
        .arg(&cell)
        .output()
        .expect("run the installer");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let trust = prefix.join("share/umbrella/trust");
    std::fs::create_dir_all(&trust).unwrap();
    std::fs::write(trust.join(format!("{}.pub", &key_hex[..16])), &key_hex).unwrap();
    let out = doctor(&prefix);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let event: serde_json::Value = serde_json::from_str(stdout.trim()).expect("one JSON event");
    let cells = check(&event, "cells")["detail"].as_str().unwrap();
    assert!(cells.contains("signature not checked"), "cells detail: {cells}");
    assert!(!cells.contains("signature verified"), "cells detail: {cells}");
}

#[test]
fn the_installer_refuses_a_signer_without_a_cell() {
    let scratch = Scratch::new();
    let (austral, bridge, rlib) = scratch.sources();
    let key_hex: String = [b'a'; 3904].iter().map(|b| *b as char).collect();
    let prefix = scratch.dir.join("signer-only");
    let out = Command::new("bash")
        .arg(installer())
        .arg("--prefix")
        .arg(&prefix)
        .arg("--umbrella")
        .arg(env!("CARGO_BIN_EXE_umbrella"))
        .arg("--austral")
        .arg(&austral)
        .arg("--bridge")
        .arg(&bridge)
        .arg("--adapter-rt")
        .arg(&rlib)
        .arg("--cell-signer")
        .arg(&key_hex)
        .output()
        .expect("run the installer");
    assert_eq!(out.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("--cell-signer requires at least one --cell"), "{stderr}");
    assert!(!prefix.join("bin/umbrella").exists(), "a refused install wrote nothing");
}

#[test]
fn the_installer_refuses_a_malformed_cell_signer() {
    let scratch = Scratch::new();
    let (austral, bridge, rlib) = scratch.sources();
    let prefix = scratch.dir.join("bad-signer");
    let out = Command::new("bash")
        .arg(installer())
        .arg("--prefix")
        .arg(&prefix)
        .arg("--umbrella")
        .arg(env!("CARGO_BIN_EXE_umbrella"))
        .arg("--austral")
        .arg(&austral)
        .arg("--bridge")
        .arg(&bridge)
        .arg("--adapter-rt")
        .arg(&rlib)
        .arg("--cell-signer")
        .arg("not-a-key")
        .output()
        .expect("run the installer");
    assert_eq!(out.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("--cell-signer"), "{stderr}");
    assert!(!prefix.join("bin/umbrella").exists(), "a refused install wrote nothing");
}

#[test]
fn the_installer_requires_a_prefix() {
    let out = Command::new("bash")
        .arg(installer())
        .output()
        .expect("run the installer");
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("--prefix DIR is required"));
}
