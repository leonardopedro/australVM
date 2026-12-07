//! U27/U28: a fixture workspace built for a *foreign* target is refused by the
//! load path before anything maps it.
//!
//! The build is real, not a header rewritten in a temp file: the workspace
//! under `tests/fixtures/cargo-workspace` is compiled with
//! `cargo build --target <foreign>` into its own target directory, and the
//! refusal is made by the same two functions the binary's build stage calls —
//! `cargo::select_shared_artifact` on the JSON stream, then
//! `cargo::validate_host_shared_library` on the selected file. The header of
//! that file is read here as well, so the test names the foreign machine it
//! actually got instead of trusting the triple it asked for.
//!
//! A host without the foreign target's std and linker cannot produce the
//! artifact. That is an explained gap, printed as `SKIP`, never a pass;
//! `UMBRELLA_REQUIRE_CROSS_TARGET=1` turns it into a failure, which is how the
//! PR job (`.github/workflows/build-and-test.yml`, `umbrella-cross-target`)
//! runs it after installing the cross toolchain. The host-target control runs
//! first in its own test, so a load path that refused every artifact would not
//! pass this file either.
//!
//! Toolchain lookup, in order: `UMBRELLA_CROSS_LINKER` (a full path), then
//! `<arch>-linux-gnu-gcc` on `PATH`, then `cc` (which works where the host's
//! own linker is already multi-arch). Build uses `--offline`: the fixture
//! workspace has no external dependencies.

mod support;

use std::path::{Path, PathBuf};
use std::process::Command;

use umbrella::cargo::{select_shared_artifact, validate_host_shared_library, wanted_from_metadata};

const REQUIRE_ENV: &str = "UMBRELLA_REQUIRE_CROSS_TARGET";

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cargo-workspace")
}

fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "umbrella-cross-target-{}-{tag}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir");
    support::cleanup_on_exit("umbrella-cross-target");
    dir
}

/// `e_machine` of the architecture this test binary was built for. The fixture
/// workspace is dependency-free, so its artifact and the test binary share it.
fn host_machine() -> u16 {
    if cfg!(target_arch = "x86_64") {
        62
    } else if cfg!(target_arch = "aarch64") {
        183
    } else {
        panic!(
            "no ELF machine check for target_arch={} in this test",
            std::env::consts::ARCH
        );
    }
}

/// The foreign Linux triple this host can cross-build for, when the pair is
/// known. `None` on every other host: there is no foreign target to ask for.
fn foreign_target() -> Option<&'static str> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    if cfg!(target_arch = "x86_64") {
        Some("aarch64-unknown-linux-gnu")
    } else if cfg!(target_arch = "aarch64") {
        Some("x86_64-unknown-linux-gnu")
    } else {
        None
    }
}

fn foreign_machine(triple: &str) -> u16 {
    if triple.starts_with("aarch64") {
        183
    } else if triple.starts_with("x86_64") {
        62
    } else {
        panic!("no ELF machine known for the foreign triple {triple}")
    }
}

fn linker_for(triple: &str) -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("UMBRELLA_CROSS_LINKER") {
        return Some(PathBuf::from(path));
    }
    let stem = format!("{}-linux-gnu-gcc", triple.split('-').next().unwrap_or(""));
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join(&stem);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn metadata() -> String {
    let out = Command::new("cargo")
        .arg("metadata")
        .arg("--no-deps")
        .arg("--format-version=1")
        .arg("--manifest-path")
        .arg(workspace().join("Cargo.toml"))
        .output()
        .expect("spawn cargo metadata");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// `alpha` is the fixture's first cdylib (`fixture_alpha`); the selection is by
/// package identity, exactly as the binary does it.
fn wanted() -> umbrella::cargo::Wanted {
    wanted_from_metadata(&metadata(), &workspace().join("alpha")).expect("identity")
}

/// Build the fixture workspace into `target_dir`, optionally for `triple`.
/// `Err` carries cargo's stderr so a test can name why it could not measure.
fn build(target_dir: &Path, triple: Option<&str>) -> Result<String, String> {
    let mut cmd = Command::new("cargo");
    cmd.arg("build")
        .arg("--offline")
        .arg("--message-format=json")
        .arg("--target-dir")
        .arg(target_dir)
        .arg("--manifest-path")
        .arg(workspace().join("Cargo.toml"));
    if let Some(triple) = triple {
        cmd.arg("--target").arg(triple);
        if let Some(linker) = linker_for(triple) {
            let var = format!(
                "CARGO_TARGET_{}_LINKER",
                triple.to_uppercase().replace('-', "_")
            );
            cmd.env(var, linker);
        }
    }
    let out = cmd
        .output()
        .map_err(|e| format!("spawn cargo build: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).into_owned());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Read `e_machine` from an ELF64 little-endian header, asserting the shape the
/// check depends on so a truncated or non-ELF file fails as itself.
fn elf_machine(path: &Path) -> u16 {
    let bytes = std::fs::read(path).expect("read selected artifact");
    assert!(
        bytes.len() >= 20,
        "{} is shorter than an ELF header",
        path.display()
    );
    assert_eq!(&bytes[..4], b"\x7fELF", "{} is not an ELF", path.display());
    assert_eq!(bytes[4], 2, "{} is not ELF64", path.display());
    assert_eq!(bytes[5], 1, "{} is not little-endian", path.display());
    u16::from_le_bytes([bytes[18], bytes[19]])
}

/// The control: the same selection and validation accept a host-target build.
/// Without it, a load path that refused everything would satisfy the foreign
/// test below for the wrong reason. A host build has no cross prerequisite, so
/// this test never skips on Linux.
#[test]
fn the_host_target_artifact_is_accepted_by_the_load_path() {
    let dir = scratch("host");
    let stream = build(&dir, None).expect("the fixture workspace must build for the host");
    let selected =
        select_shared_artifact(&stream, &wanted()).expect("the host build selects its cdylib");
    assert_eq!(elf_machine(&selected), host_machine());
    let platform = validate_host_shared_library(&selected)
        .expect("a host-target artifact must be accepted before mapping");
    if cfg!(target_os = "linux") {
        let platform = platform.expect("Linux validation reports the parsed platform");
        assert_eq!(platform.machine, host_machine());
    }
}

/// U27/U28: the fixture workspace built for a foreign triple is refused before
/// anything maps it, and the refusal names the foreign machine.
#[test]
fn a_foreign_target_artifact_is_refused_before_mapping() {
    let Some(triple) = foreign_target() else {
        let reason = format!(
            "no foreign Linux target is known for host {}",
            std::env::consts::ARCH
        );
        skip_or_fail(&format!(
            "{reason}; the foreign refusal was not measured here"
        ));
        return;
    };
    let dir = scratch("foreign");
    let stream = match build(&dir, Some(triple)) {
        Ok(stream) => stream,
        Err(stderr) => {
            let tail = stderr.lines().rev().take(3).collect::<Vec<_>>();
            skip_or_fail(&format!(
                "cargo could not build the fixture for {triple} (missing std or linker); \
                 the foreign refusal was not measured: {}",
                tail.into_iter().rev().collect::<Vec<_>>().join(" / ")
            ));
            return;
        }
    };
    let selected = select_shared_artifact(&stream, &wanted())
        .unwrap_or_else(|e| panic!("the foreign build must select its cdylib: {e}"));
    let got = elf_machine(&selected);
    assert_eq!(
        got,
        foreign_machine(triple),
        "the artifact must really be built for {triple}, not relabelled"
    );
    assert_ne!(
        got,
        host_machine(),
        "a foreign build must not carry the host's ELF machine"
    );
    let err = validate_host_shared_library(&selected)
        .expect_err("a foreign-target artifact must be refused before mapping");
    assert!(err.contains("foreign-architecture"), "{err}");
    assert!(err.contains("refusing to map"), "{err}");
}

/// A gap is printed and skipped; with `UMBRELLA_REQUIRE_CROSS_TARGET` set it is
/// a failure, because there the environment promised the toolchain exists.
fn skip_or_fail(reason: &str) {
    if std::env::var_os(REQUIRE_ENV).is_some() {
        panic!("{REQUIRE_ENV} is set, so this gap is a failure: {reason}");
    }
    eprintln!("SKIP (explained gap, not a pass): {reason}");
}
