//! U04 acceptance: the umbrella's entry invocation goes through the bridge's
//! strict path (`compile_entry_i64`), so a module whose entry does not match
//! the caller's `fn() -> i64` contract is refused before any invocation.
//!
//! The front-end is a script that writes a hand-built CPS buffer, which makes
//! the declared signature the test's variable. A `RESULT` line on stdout is
//! the invocation marker: it can only appear after the entry actually ran.

mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("umbrella-entry-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir");
    support::cleanup_on_exit("umbrella-entry");
    dir
}

fn executable(path: &Path, body: &str) {
    std::fs::write(path, body).expect("write script");
    let mut perm = std::fs::metadata(path).expect("meta").permissions();
    perm.set_mode(0o755);
    std::fs::set_permissions(path, perm).expect("chmod");
}

/// A one-function CPS v1 module. `ret` is the declared return-type byte
/// (0x01 Int64 in the admitted case); the body returns the constant 7.
fn cps(entry: &str, params: u32, ret: u8) -> Vec<u8> {
    let mut buf = Vec::new();
    buf.extend_from_slice(&0x43505331u32.to_le_bytes()); // magic v1
    buf.extend_from_slice(&1u32.to_le_bytes()); // one function
    buf.extend_from_slice(&(entry.len() as u32).to_le_bytes());
    buf.extend_from_slice(entry.as_bytes());
    buf.extend_from_slice(&params.to_le_bytes());
    for i in 0..params {
        let p = format!("p{i}");
        buf.extend_from_slice(&(p.len() as u32).to_le_bytes());
        buf.extend_from_slice(p.as_bytes());
    }
    buf.push(ret);
    buf.extend_from_slice(&10u32.to_le_bytes()); // body length
    buf.push(0x07); // Return
    buf.push(0x01); // Int_lit
    buf.extend_from_slice(&7i64.to_le_bytes());
    buf
}

/// POSIX `printf` octal escapes keep the script free of a base64 dependency.
fn octal(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:03o}")).collect()
}

/// A front-end that writes `buffer` to the path in `--emit-cps=…`, writes the
/// empty `--emit-adapters` document (a module with no scalar crossing is a real
/// state, not a missing file) and exits 0.
fn fake_front_end(dir: &Path, buffer: &[u8]) -> PathBuf {
    let path = dir.join("fake-austral");
    executable(
        &path,
        &format!(
            "#!/bin/sh\n\
             for a in \"$@\"; do\n\
               case \"$a\" in\n\
                 --emit-cps=*) out=\"${{a#--emit-cps=}}\" ;;\n\
                 --emit-adapters=*) adapters=\"${{a#--emit-adapters=}}\" ;;\n\
               esac\n\
             done\n\
             [ -n \"$out\" ] && [ -n \"$adapters\" ] || exit 9\n\
             printf '%b' '{}' > \"$out\"\n\
             : > \"$adapters\"\n\
             printf 'CPS JIT: module Entry\\nCPS JIT: Generated 1 functions ({} bytes)\\nCPS JIT: export\\tcompute\\t\\tInt64\\nCPS JIT: Emitted CPS binary to %s\\n' \"$out\" >&2\n\
             exit 0\n",
            octal(buffer),
            buffer.len()
        ),
    );
    path
}

/// A minimal AVCE v1 container: one function named `entry`, one `ret`-sized
/// body, no relocations or imports.
fn avce(entry: &str) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&0x4156_4345u32.to_le_bytes()); // "AVCE"
    b.extend_from_slice(&1u16.to_le_bytes());
    let arch = b"aarch64";
    b.extend_from_slice(&(arch.len() as u32).to_le_bytes());
    b.extend_from_slice(arch);
    b.extend_from_slice(&1u32.to_le_bytes());
    b.extend_from_slice(&(entry.len() as u32).to_le_bytes());
    b.extend_from_slice(entry.as_bytes());
    let body = [0xc0u8, 0x03, 0x5f, 0xd6];
    b.extend_from_slice(&(body.len() as u32).to_le_bytes());
    b.extend_from_slice(&body);
    b.extend_from_slice(&0u32.to_le_bytes()); // relocations
    b.extend_from_slice(&0u32.to_le_bytes()); // imports
    b
}

/// A minimal AVCE v1 container with one function, optionally carrying one
/// relocation to [reloc] and declaring [reloc] as an import.
fn avce_with_reloc(entry: &str, reloc: Option<&str>) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&0x4156_4345u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    let arch = b"aarch64";
    b.extend_from_slice(&(arch.len() as u32).to_le_bytes());
    b.extend_from_slice(arch);
    b.extend_from_slice(&1u32.to_le_bytes());
    b.extend_from_slice(&(entry.len() as u32).to_le_bytes());
    b.extend_from_slice(entry.as_bytes());
    let body = [0x00u8, 0x00, 0x00, 0x94, 0xc0, 0x03, 0x5f, 0xd6];
    b.extend_from_slice(&(body.len() as u32).to_le_bytes());
    b.extend_from_slice(&body);
    match reloc {
        Some(symbol) => {
            b.extend_from_slice(&1u32.to_le_bytes());
            b.extend_from_slice(&0u64.to_le_bytes());
            b.extend_from_slice(&0i64.to_le_bytes());
            let kind = b"Arm64Call";
            b.extend_from_slice(&(kind.len() as u32).to_le_bytes());
            b.extend_from_slice(kind);
            b.extend_from_slice(&(symbol.len() as u32).to_le_bytes());
            b.extend_from_slice(symbol.as_bytes());
            b.extend_from_slice(&1u32.to_le_bytes());
            b.extend_from_slice(&(symbol.len() as u32).to_le_bytes());
            b.extend_from_slice(symbol.as_bytes());
        }
        None => {
            b.extend_from_slice(&0u32.to_le_bytes());
            b.extend_from_slice(&0u32.to_le_bytes());
        }
    }
    b
}

/// A `cps2cell` stand-in that checks its input exists and writes fixed AVCE.
fn fake_cps2cell(dir: &Path, avce: &[u8]) -> PathBuf {
    let path = dir.join("fake-cps2cell");
    executable(
        &path,
        &format!(
            "#!/bin/sh\n\
             [ \"$1\" = \"--allow-all\" ] || exit 8\n\
             shift\n\
             [ -f \"$1\" ] || exit 9\n\
             printf '%b' '{}' > \"$2\"\n\
             exit 0\n",
            octal(avce)
        ),
    );
    path
}

fn project_with_provider(dir: &Path, so: &Path) -> PathBuf {
    project_with_providers(dir, &[so])
}

fn project_with_providers(dir: &Path, providers: &[&Path]) -> PathBuf {
    project_document(dir, providers, None, None)
}

fn project_document(
    dir: &Path,
    providers: &[&Path],
    signatures: Option<serde_json::Value>,
    descriptor_sha256: Option<&str>,
) -> PathBuf {
    let path = dir.join("project.json");
    let so = providers[0];
    // D09: a load authorization names the exact library bytes it approves, so the
    // fixture pins the digest of the artifact it just built.
    let library_sha256 = umbrella::trust::sha256_file(so).expect("hash the fixture library");
    let mut trusted = serde_json::json!({
        "lock_sha256": "0".repeat(64),
        "features": [],
        "library_sha256": library_sha256,
        "exports": ["stageprobe_version"]
    });
    if let Some(signatures) = signatures {
        trusted["signatures"] = signatures;
    }
    if let Some(digest) = descriptor_sha256 {
        trusted["descriptor_sha256"] = serde_json::Value::String(digest.to_string());
    }
    std::fs::write(
        &path,
        serde_json::json!({
            "schema": 1,
            "profile": "dev",
            "module": {"name": "entry", "sources": ["unused.aum"]},
            "build": {"allowed": false},
            "load": {"allowed": true, "providers": providers},
            "grants": [{"symbol": "rs_probe"}],
            "trusted": trusted
        })
        .to_string(),
    )
    .expect("write project");
    path
}

fn build_stageprobe(dir: &Path) -> PathBuf {
    let manifest =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/stageprobe/Cargo.toml");
    let target = dir.join("probe-target");
    let out = Command::new("cargo")
        .args(["build", "--release", "--offline", "--manifest-path"])
        .arg(&manifest)
        .arg("--target-dir")
        .arg(&target)
        .env("STAGEPROBE_DIR", dir)
        .output()
        .expect("spawn cargo for fixture");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    target.join("release/libstageprobe.so")
}

/// Run the umbrella against `buffer`, with `--entry <entry>` and `--expect 7`.
fn run(dir: &Path, buffer: &[u8], entry: &str) -> Output {
    let so = build_stageprobe(dir);
    let project = project_with_provider(dir, &so);
    run_with_project(dir, buffer, entry, &project, false)
}

fn run_with_project(dir: &Path, buffer: &[u8], entry: &str, project: &Path, json: bool) -> Output {
    let austral = fake_front_end(dir, buffer);
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_umbrella"));
    if json {
        cmd.arg("--json");
    }
    cmd.arg("--project")
        .arg(project)
        .arg("--austral")
        .arg(&austral)
        .arg("--entry")
        .arg(entry)
        .arg("--expect")
        .arg("7")
        .arg("--")
        .arg(dir.join("M.aum"))
        .output()
        .expect("run umbrella")
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// The provider fixture's initializer appends `load` to `stages.log` when it is
/// actually mapped, so the log tells "refused before mapping" apart from
/// "mapped and then refused".
fn stages(dir: &Path) -> String {
    std::fs::read_to_string(dir.join("stages.log")).unwrap_or_default()
}

/// U25/D24: `--emit-bundle-manifest` plus `--claim-*` signs the exact emitted
/// bytes into the shared `avm-manifest` ML-DSA-65 envelope.
#[test]
fn the_emitted_bundle_manifest_signs_into_a_d24_claim() {
    let dir = scratch("bundle-claim");
    let so = build_stageprobe(&dir);
    let project = project_with_provider(&dir, &so);
    let austral = fake_front_end(&dir, &cps("compute", 0, 0x01));
    let bundle = dir.join("bundle.json");
    let claim = dir.join("bundle.claim");
    let seed = "44".repeat(32);
    std::fs::write(dir.join("M.aum"), "module Entry;\n").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_umbrella"))
        .arg("--project")
        .arg(&project)
        .arg("--austral")
        .arg(&austral)
        .arg("--entry")
        .arg("compute")
        .arg("--expect")
        .arg("7")
        .arg("--emit-bundle-manifest")
        .arg(&bundle)
        .arg("--claim-out")
        .arg(&claim)
        .arg("--claim-seed")
        .arg(&seed)
        .arg("--claim-epoch")
        .arg("7")
        .arg("--claim-issued-unix")
        .arg("1000")
        .arg("--")
        .arg(dir.join("M.aum"))
        .output()
        .expect("run umbrella");
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let payload = std::fs::read(&bundle).expect("bundle manifest");
    let frame = std::fs::read(&claim).expect("claim envelope");
    let key = avm_manifest::claim::signing_key_from_seed(&[0x44u8; 32]).unwrap();
    let trusted = vec![avm_manifest::claim::verifying_key_bytes(&key)];
    let verified = avm_manifest::claim::verify_claim(
        &frame,
        &avm_manifest::claim::ClaimRequirements {
            trusted_keys: &trusted,
            required_epoch: Some(7),
            max_age_secs: Some(100),
            now_unix: 1050,
            clock_skew_secs: 0,
        },
    )
    .expect("the emitted claim verifies");
    assert_eq!(verified.payload, payload.as_slice());
    assert_eq!(verified.epoch, 7);
    assert_eq!(verified.issued_unix, 1000);
    assert!(
        stderr(&out).contains("wrote claim envelope"),
        "{}",
        stderr(&out)
    );
    assert!(stderr(&out).contains("ML-DSA-65 pubkey"), "{}", stderr(&out));
}

/// U25/PKG03: the same project tree in two roots emits the same bundle
/// identity, even when one run names its project and source relatively and the
/// other names them absolutely from another working directory.
#[test]
fn the_bundle_identity_is_normalized_across_project_roots() {
    let base = scratch("bundle-roots");
    let a = base.join("one");
    let b = base.join("other/deeper/two");
    std::fs::create_dir_all(&a).expect("root a");
    std::fs::create_dir_all(&b).expect("root b");
    let so = build_stageprobe(&a);
    let austral = fake_front_end(&a, &cps("compute", 0, 0x01));
    std::fs::write(a.join("M.aum"), "module Entry;\n").expect("source a");
    std::fs::copy(a.join("M.aum"), b.join("M.aum")).expect("source b");
    project_with_provider(&a, &so);
    let project_b = project_with_provider(&b, &so);
    let run = |cwd: &Path, project: &Path, module: &Path, bundle: &Path| {
        Command::new(env!("CARGO_BIN_EXE_umbrella"))
            .current_dir(cwd)
            .arg("--project")
            .arg(project)
            .arg("--austral")
            .arg(&austral)
            .arg("--entry")
            .arg("compute")
            .arg("--expect")
            .arg("7")
            .arg("--emit-bundle-manifest")
            .arg(bundle)
            .arg("--")
            .arg(module)
            .output()
            .expect("run umbrella")
    };
    let bundle_a = a.join("bundle.json");
    let bundle_b = b.join("bundle.json");
    let out_a = run(&a, Path::new("project.json"), Path::new("M.aum"), &bundle_a);
    assert_eq!(out_a.status.code(), Some(0), "{}", stderr(&out_a));
    let out_b = run(&base, &project_b, &b.join("M.aum"), &bundle_b);
    assert_eq!(out_b.status.code(), Some(0), "{}", stderr(&out_b));
    let bytes_a = std::fs::read(&bundle_a).expect("bundle a");
    let bytes_b = std::fs::read(&bundle_b).expect("bundle b");
    assert_eq!(
        bytes_a, bytes_b,
        "two roots must emit the same normalized bundle identity"
    );
    let parsed: serde_json::Value = serde_json::from_slice(&bytes_a).expect("JSON");
    assert_eq!(parsed["sources"][0]["path"], "M.aum");
    let text = String::from_utf8_lossy(&bytes_a);
    assert!(
        !text.contains(base.to_string_lossy().as_ref()),
        "the bundle identity must not embed the project root: {text}"
    );
}

/// U25: umbrella builds the `.avm` cell itself from its admitted bundle's
/// CPS (`cps2cell` → AVCE → shared cell builder), signs it with the ML-DSA-65
/// seed, and records the requested derivation hash and capability table.
#[test]
fn umbrella_builds_and_signs_a_cell_from_the_admitted_bundle() {
    let dir = scratch("emit-cell");
    let so = build_stageprobe(&dir);
    let project = project_with_provider(&dir, &so);
    let cps_bytes = cps("compute", 0, 0x01);
    let austral = fake_front_end(&dir, &cps_bytes);
    let helper = fake_cps2cell(&dir, &avce("compute"));
    std::fs::write(dir.join("M.aum"), "module Entry;\n").unwrap();
    let caps = dir.join("caps.json");
    std::fs::write(&caps, r#"[{"kind":"fs.read","path":"/data"}]"#).unwrap();
    let cell = dir.join("bundle.avm");
    let seed = "44".repeat(32);
    // D24: the derivation hash is the bundle CPS digest, so the cell binds to
    // its claim payload without a caller-chosen value.
    let mut framed = (cps_bytes.len() as u64).to_le_bytes().to_vec();
    framed.extend_from_slice(&cps_bytes);
    let cps_sha = umbrella::trust::sha256_bytes(&framed);
    let mut expected_drv = [0u8; 32];
    for i in 0..32 {
        expected_drv[i] = u8::from_str_radix(&cps_sha[i * 2..i * 2 + 2], 16).unwrap();
    }
    let out = Command::new(env!("CARGO_BIN_EXE_umbrella"))
        .arg("--project")
        .arg(&project)
        .arg("--austral")
        .arg(&austral)
        .arg("--entry")
        .arg("compute")
        .arg("--expect")
        .arg("7")
        .arg("--emit-cell")
        .arg(&cell)
        .arg("--cell-seed")
        .arg(&seed)
        .arg("--cell-caps")
        .arg(&caps)
        .arg("--cps2cell")
        .arg(&helper)
        .arg("--")
        .arg(dir.join("M.aum"))
        .output()
        .expect("run umbrella");
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(stderr(&out).contains("wrote cell"), "{}", stderr(&out));
    assert!(stderr(&out).contains("ML-DSA-65 pubkey"), "{}", stderr(&out));

    let bytes = std::fs::read(&cell).expect("cell bytes");
    let view = avm_manifest::cell_builder::CellView::parse(&bytes).expect("valid cell layout");
    assert_eq!(view.version, avm_manifest::cell_builder::AVMC_VERSION);
    assert_eq!(view.drv_hash, expected_drv);
    assert_eq!(
        view.capability_table,
        serde_json::json!([{"kind": "fs.read", "path": "/data"}])
    );
    assert_eq!(view.symdefs.len(), 1);
    assert_eq!(view.symdefs[0].name, "compute");
    assert!(view.imports.is_empty());
    let seed_bytes = [0x44u8; 32];
    let key = avm_manifest::signing_key_from_seed(&seed_bytes);
    view.verify_signature(&avm_manifest::verifying_key_bytes(&key))
        .expect("the cell trailer verifies under the requested seed");

    let mut tampered = bytes.clone();
    let last = tampered.len() - 1;
    tampered[last] ^= 1;
    let view = avm_manifest::cell_builder::CellView::parse(&tampered).expect("still parses");
    assert!(
        view.verify_signature(&avm_manifest::verifying_key_bytes(&key))
            .is_err(),
        "a changed signature byte must not verify"
    );

    // The cell is a project-run artifact: without a project document the
    // request is refused before any build or front-end stage.
    let refused = Command::new(env!("CARGO_BIN_EXE_umbrella"))
        .arg("--emit-cell")
        .arg(&cell)
        .arg("--cell-seed")
        .arg(&seed)
        .arg("--")
        .arg(dir.join("M.aum"))
        .output()
        .expect("run umbrella");
    assert_eq!(refused.status.code(), Some(2), "{}", stderr(&refused));
    assert!(
        stderr(&refused).contains("`--emit-cell` requires `--project <json>`"),
        "{}",
        stderr(&refused)
    );

    // An explicit derivation hash that disagrees with the bundle CPS digest is
    // refused: it would build a cell no claim could bind to.
    let wrong = Command::new(env!("CARGO_BIN_EXE_umbrella"))
        .arg("--project")
        .arg(&project)
        .arg("--austral")
        .arg(&austral)
        .arg("--entry")
        .arg("compute")
        .arg("--expect")
        .arg("7")
        .arg("--emit-cell")
        .arg(&cell)
        .arg("--cell-seed")
        .arg(&seed)
        .arg("--cell-drv")
        .arg("55".repeat(32))
        .arg("--cps2cell")
        .arg(&helper)
        .arg("--")
        .arg(dir.join("M.aum"))
        .output()
        .expect("run umbrella");
    assert_ne!(wrong.status.code(), Some(0), "{}", stderr(&wrong));
    assert!(
        stderr(&wrong).contains("does not match the CPS bundle digest"),
        "{}",
        stderr(&wrong)
    );
}

/// EX8d: the compiler's bundle manifest splits modules into separate CPS
/// objects. A repeated cell build reuses both cached AVCE objects instead of
/// running `cps2cell` again, and the merged cell still carries both symbols.
#[test]
fn emit_cell_reuses_per_module_avce_objects() {
    let dir = scratch("emit-cell-codeobj");
    let so = build_stageprobe(&dir);
    let project = project_with_provider(&dir, &so);
    let body = {
        let mut b = vec![0x07, 0x01];
        b.extend_from_slice(&7i64.to_le_bytes());
        b
    };
    let mut funcs = Vec::new();
    for name in ["compute", "extra"] {
        funcs.extend_from_slice(&(name.len() as u32).to_le_bytes());
        funcs.extend_from_slice(name.as_bytes());
        funcs.extend_from_slice(&0u32.to_le_bytes());
        funcs.push(0x01);
        funcs.extend_from_slice(&(body.len() as u32).to_le_bytes());
        funcs.extend_from_slice(&body);
    }
    let mut bundle = Vec::new();
    bundle.extend_from_slice(&0x4350_5332u32.to_le_bytes());
    bundle.extend_from_slice(&1u32.to_le_bytes());
    bundle.extend_from_slice(b"B");
    bundle.extend_from_slice(&2u32.to_le_bytes());
    bundle.extend_from_slice(&funcs);
    let austral = dir.join("fake-austral-manifest");
    executable(
        &austral,
        &format!(
            "#!/bin/sh\n\
             for a in \"$@\"; do\n\
               case \"$a\" in\n\
                 --emit-cps=*) out=\"${{a#--emit-cps=}}\" ;;\n\
                 --emit-adapters=*) adapters=\"${{a#--emit-adapters=}}\" ;;\n\
               esac\n\
             done\n\
             [ -n \"$out\" ] && [ -n \"$adapters\" ] || exit 9\n\
             printf '%b' '{}' > \"$out\"\n\
             : > \"$adapters\"\n\
             printf 'austral.cps-bundle-manifest/1\\n2\\nA\\t1\\nB\\t1\\n' > \"$AUSTRAL_CPS_BUNDLE_MANIFEST\"\n\
             printf 'CPS JIT: module A\\nCPS JIT: module B\\nCPS JIT: Generated 2 functions ({} bytes)\\nCPS JIT: export\\tcompute\\t\\tInt64\\nCPS JIT: export\\textra\\t\\tInt64\\nCPS JIT: Emitted CPS binary to %s\\n' \"$out\" >&2\n\
             exit 0\n",
            octal(&bundle),
            bundle.len()
        ),
    );
    let helper = dir.join("fake-cps2cell-manifest");
    let log = dir.join("cps2cell.log");
    executable(
        &helper,
        &format!(
            "#!/bin/sh\n\
             [ \"$1\" = \"--allow-all\" ] || exit 8\n\
             shift\n\
             [ -f \"$1\" ] || exit 9\n\
             echo call >> '{}'\n\
             if grep -a -q compute \"$1\"; then printf '%b' '{}' > \"$2\"; else printf '%b' '{}' > \"$2\"; fi\n\
             exit 0\n",
            log.display(),
            octal(&avce("compute")),
            octal(&avce("extra"))
        ),
    );
    std::fs::write(dir.join("M.aum"), "module Entry;\n").unwrap();
    let cell = dir.join("bundle.avm");
    let seed = "66".repeat(32);
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_umbrella"))
            .arg("--project")
            .arg(&project)
            .arg("--austral")
            .arg(&austral)
            .arg("--entry")
            .arg("compute")
            .arg("--expect")
            .arg("7")
            .arg("--emit-cell")
            .arg(&cell)
            .arg("--cell-seed")
            .arg(&seed)
            .arg("--cps2cell")
            .arg(&helper)
            .arg("--")
            .arg(dir.join("M.aum"))
            .output()
            .expect("run umbrella")
    };
    let first = run();
    assert_eq!(first.status.code(), Some(0), "{}", stderr(&first));
    let bytes = std::fs::read(&cell).expect("cell bytes");
    let view = avm_manifest::cell_builder::CellView::parse(&bytes).expect("valid cell layout");
    let names: Vec<&str> = view.symdefs.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, vec!["compute", "extra"]);
    assert_eq!(
        std::fs::read_to_string(&log).unwrap().lines().count(),
        2,
        "one cps2cell per module on a cold object cache"
    );
    let second = run();
    assert_eq!(second.status.code(), Some(0), "{}", stderr(&second));
    assert_eq!(
        std::fs::read_to_string(&log).unwrap().lines().count(),
        2,
        "both unchanged module objects are reused on the second cell build"
    );
}

/// EX8d: a cross-module call in split per-module AVCE objects resolves against
/// the merged cell's own symdefs rather than forcing a whole-bundle recompile.
#[test]
fn emit_cell_merges_cross_module_imports_without_a_bundle_fallback() {
    let dir = scratch("emit-cell-cross-module");
    let so = build_stageprobe(&dir);
    let project = project_with_provider(&dir, &so);
    let body = {
        let mut b = vec![0x07, 0x01];
        b.extend_from_slice(&7i64.to_le_bytes());
        b
    };
    let mut funcs = Vec::new();
    for name in ["helper", "compute"] {
        funcs.extend_from_slice(&(name.len() as u32).to_le_bytes());
        funcs.extend_from_slice(name.as_bytes());
        funcs.extend_from_slice(&0u32.to_le_bytes());
        funcs.push(0x01);
        funcs.extend_from_slice(&(body.len() as u32).to_le_bytes());
        funcs.extend_from_slice(&body);
    }
    let mut bundle = Vec::new();
    bundle.extend_from_slice(&0x4350_5332u32.to_le_bytes());
    bundle.extend_from_slice(&1u32.to_le_bytes());
    bundle.extend_from_slice(b"B");
    bundle.extend_from_slice(&2u32.to_le_bytes());
    bundle.extend_from_slice(&funcs);
    let austral = dir.join("fake-austral-cross");
    executable(
        &austral,
        &format!(
            "#!/bin/sh\n\
             for a in \"$@\"; do\n\
               case \"$a\" in\n\
                 --emit-cps=*) out=\"${{a#--emit-cps=}}\" ;;\n\
                 --emit-adapters=*) adapters=\"${{a#--emit-adapters=}}\" ;;\n\
               esac\n\
             done\n\
             [ -n \"$out\" ] && [ -n \"$adapters\" ] || exit 9\n\
             printf '%b' '{}' > \"$out\"\n\
             : > \"$adapters\"\n\
             printf 'austral.cps-bundle-manifest/1\\n2\\nA\\t1\\nB\\t1\\n' > \"$AUSTRAL_CPS_BUNDLE_MANIFEST\"\n\
             printf 'CPS JIT: module A\\nCPS JIT: module B\\nCPS JIT: Generated 2 functions ({} bytes)\\nCPS JIT: export\\thetc\\t\\tInt64\\nCPS JIT: export\\tcompute\\t\\tInt64\\nCPS JIT: Emitted CPS binary to %s\\n' \"$out\" >&2\n\
             exit 0\n",
            octal(&bundle),
            bundle.len()
        ),
    );
    let helper = dir.join("fake-cps2cell-cross");
    let log = dir.join("cps2cell-cross.log");
    executable(
        &helper,
        &format!(
            "#!/bin/sh\n\
             [ \"$1\" = \"--allow-all\" ] || exit 8\n\
             shift\n\
             [ -f \"$1\" ] || exit 9\n\
             echo call >> '{}'\n\
             if grep -a -q compute \"$1\"; then printf '%b' '{}' > \"$2\"; else printf '%b' '{}' > \"$2\"; fi\n\
             exit 0\n",
            log.display(),
            octal(&avce_with_reloc("compute", Some("helper"))),
            octal(&avce_with_reloc("helper", None))
        ),
    );
    std::fs::write(dir.join("M.aum"), "module Entry;\n").unwrap();
    let cell = dir.join("bundle.avm");
    let seed = "77".repeat(32);
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_umbrella"))
            .arg("--project")
            .arg(&project)
            .arg("--austral")
            .arg(&austral)
            .arg("--entry")
            .arg("compute")
            .arg("--expect")
            .arg("7")
            .arg("--emit-cell")
            .arg(&cell)
            .arg("--cell-seed")
            .arg(&seed)
            .arg("--cps2cell")
            .arg(&helper)
            .arg("--")
            .arg(dir.join("M.aum"))
            .output()
            .expect("run umbrella")
    };
    let first = run();
    assert_eq!(first.status.code(), Some(0), "{}", stderr(&first));
    let bytes = std::fs::read(&cell).expect("cell bytes");
    let view = avm_manifest::cell_builder::CellView::parse(&bytes).expect("valid cell layout");
    let names: Vec<&str> = view.symdefs.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, vec!["helper", "compute"]);
    assert!(
        view.imports.is_empty(),
        "a locally supplied cross-module symbol is not an external import: {:?}",
        view.imports
    );
    assert_eq!(view.relocs.len(), 1);
    assert_eq!(view.relocs[0].symbol, "helper");
    assert_eq!(
        std::fs::read_to_string(&log).unwrap().lines().count(),
        2,
        "one cps2cell per module; no whole-bundle fallback"
    );
    let second = run();
    assert_eq!(second.status.code(), Some(0), "{}", stderr(&second));
    assert_eq!(
        std::fs::read_to_string(&log).unwrap().lines().count(),
        2,
        "both module objects are reused on the second build"
    );
}

/// EX8d: `--emit-cell-dir` writes one signed `.avm` cell per bundle module
/// (last module = owner, earlier modules = providers). Cross-module imports
/// stay in each cell so `avm-exec`'s linker resolves them against the
/// provider cells at load time, and the CodeObj cache still skips unchanged
/// modules on a warm build.
#[test]
fn emit_cell_dir_writes_per_module_cells_for_linker() {
    let dir = scratch("emit-cell-dir");
    let so = build_stageprobe(&dir);
    let project = project_with_provider(&dir, &so);
    let body = {
        let mut b = vec![0x07, 0x01];
        b.extend_from_slice(&7i64.to_le_bytes());
        b
    };
    let mut funcs = Vec::new();
    for name in ["helper", "compute"] {
        funcs.extend_from_slice(&(name.len() as u32).to_le_bytes());
        funcs.extend_from_slice(name.as_bytes());
        funcs.extend_from_slice(&0u32.to_le_bytes());
        funcs.push(0x01);
        funcs.extend_from_slice(&(body.len() as u32).to_le_bytes());
        funcs.extend_from_slice(&body);
    }
    let mut bundle = Vec::new();
    bundle.extend_from_slice(&0x4350_5332u32.to_le_bytes());
    bundle.extend_from_slice(&1u32.to_le_bytes());
    bundle.extend_from_slice(b"B");
    bundle.extend_from_slice(&2u32.to_le_bytes());
    bundle.extend_from_slice(&funcs);
    let austral = dir.join("fake-austral-split");
    executable(
        &austral,
        &format!(
            "#!/bin/sh\n\
             for a in \"$@\"; do\n\
               case \"$a\" in\n\
                 --emit-cps=*) out=\"${{a#--emit-cps=}}\" ;;\n\
                 --emit-adapters=*) adapters=\"${{a#--emit-adapters=}}\" ;;\n\
               esac\n\
             done\n\
             [ -n \"$out\" ] && [ -n \"$adapters\" ] || exit 9\n\
             printf '%b' '{}' > \"$out\"\n\
             : > \"$adapters\"\n\
             printf 'austral.cps-bundle-manifest/1\\n2\\nA\\t1\\nB\\t1\\n' > \"$AUSTRAL_CPS_BUNDLE_MANIFEST\"\n\
             printf 'CPS JIT: module A\\nCPS JIT: module B\\nCPS JIT: Generated 2 functions ({} bytes)\\nCPS JIT: export\\thetc\\t\\tInt64\\nCPS JIT: export\\tcompute\\t\\tInt64\\nCPS JIT: Emitted CPS binary to %s\\n' \"$out\" >&2\n\
             exit 0\n",
            octal(&bundle),
            bundle.len()
        ),
    );
    let helper = dir.join("fake-cps2cell-split");
    let log = dir.join("cps2cell-split.log");
    executable(
        &helper,
        &format!(
            "#!/bin/sh\n\
             [ \"$1\" = \"--allow-all\" ] || exit 8\n\
             shift\n\
             [ -f \"$1\" ] || exit 9\n\
             echo call >> '{}'\n\
             if grep -a -q compute \"$1\"; then printf '%b' '{}' > \"$2\"; else printf '%b' '{}' > \"$2\"; fi\n\
             exit 0\n",
            log.display(),
            octal(&avce_with_reloc("compute", Some("helper"))),
            octal(&avce_with_reloc("helper", None))
        ),
    );
    std::fs::write(dir.join("M.aum"), "module Entry;\n").unwrap();
    let cells_dir = dir.join("cells");
    let seed = "77".repeat(32);
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_umbrella"))
            .arg("--project")
            .arg(&project)
            .arg("--austral")
            .arg(&austral)
            .arg("--entry")
            .arg("compute")
            .arg("--expect")
            .arg("7")
            .arg("--emit-cell-dir")
            .arg(&cells_dir)
            .arg("--cell-seed")
            .arg(&seed)
            .arg("--cps2cell")
            .arg(&helper)
            .arg("--")
            .arg(dir.join("M.aum"))
            .output()
            .expect("run umbrella")
    };
    let first = run();
    assert_eq!(first.status.code(), Some(0), "{}", stderr(&first));
    assert!(
        stderr(&first).contains("wrote cell manifest"),
        "{}",
        stderr(&first)
    );
    assert_eq!(
        std::fs::read_to_string(&log).unwrap().lines().count(),
        2,
        "one cps2cell per module on a cold object cache"
    );
    let manifest: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(cells_dir.join("cells.json")).expect("cells manifest"),
    )
    .expect("manifest JSON");
    assert_eq!(manifest["schema"], "umbrella.cells/1");
    let cells = manifest["cells"].as_array().expect("cells array");
    assert_eq!(cells.len(), 2);
    assert_eq!(cells[0]["module"], "A");
    assert_eq!(cells[0]["role"], "provider");
    assert_eq!(cells[0]["file"], "00-A.avm");
    assert_eq!(cells[1]["module"], "B");
    assert_eq!(cells[1]["role"], "owner");
    assert_eq!(cells[1]["file"], "01-B.avm");

    let seed_bytes = [0x77u8; 32];
    let key = avm_manifest::signing_key_from_seed(&seed_bytes);
    let pubkey = avm_manifest::verifying_key_bytes(&key);
    let provider_bytes = std::fs::read(cells_dir.join("00-A.avm")).expect("provider cell");
    let provider =
        avm_manifest::cell_builder::CellView::parse(&provider_bytes).expect("valid provider cell");
    provider
        .verify_signature(&pubkey)
        .expect("provider signature verifies");
    let provider_names: Vec<&str> = provider.symdefs.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(provider_names, vec!["helper"]);
    assert!(provider.imports.is_empty());
    let provider_drv: String = provider
        .drv_hash
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(cells[0]["drv_hash"], provider_drv.as_str());

    let owner_bytes = std::fs::read(cells_dir.join("01-B.avm")).expect("owner cell");
    let owner =
        avm_manifest::cell_builder::CellView::parse(&owner_bytes).expect("valid owner cell");
    owner
        .verify_signature(&pubkey)
        .expect("owner signature verifies");
    let owner_names: Vec<&str> = owner.symdefs.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(owner_names, vec!["compute"]);
    assert_eq!(owner.imports, vec!["helper".to_string()]);
    assert_eq!(owner.relocs.len(), 1);
    assert_eq!(owner.relocs[0].symbol, "helper");
    let owner_drv: String = owner
        .drv_hash
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(cells[1]["drv_hash"], owner_drv.as_str());

    // Link the emitted owner cell against the provider cell through the real
    // `avm-exec` linker (`avm-pkg load --provider`). The owner's relocation to
    // `helper` is unresolvable without the provider, so a successful load is
    // the linker resolving the split cells' symbol against the provider's
    // image base. The binary is outside this crate; if it is not built on this
    // host the structural assertions above still hold and this step is named.
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let avm_pkg = std::env::var_os("AVM_PKG")
        .map(PathBuf::from)
        .or_else(|| {
            ["debug", "release"]
                .iter()
                .map(|profile| {
                    manifest_dir.join(format!(
                        "../safestos/pkg/target/{profile}/avm-pkg"
                    ))
                })
                .find(|candidate| candidate.is_file())
        });
    if let Some(avm_pkg) = avm_pkg {
        let policy = manifest_dir.join("../safestos/pkg/policies/allow.cedar");
        let key_hex: String = pubkey.iter().map(|b| format!("{b:02x}")).collect();
        let loaded = Command::new(&avm_pkg)
            .arg("load")
            .arg(cells_dir.join("01-B.avm"))
            .arg("--policy")
            .arg(&policy)
            .arg("--provider")
            .arg(cells_dir.join("00-A.avm"))
            .arg("--key")
            .arg(&key_hex)
            .output()
            .expect("run avm-pkg load");
        assert_eq!(
            loaded.status.code(),
            Some(0),
            "avm-pkg load must link the owner against the provider: {}{}",
            stdout(&loaded),
            stderr(&loaded)
        );
        let report: serde_json::Value =
            serde_json::from_slice(&loaded.stdout).expect("load report JSON");
        assert_eq!(report["calls"], serde_json::json!(["helper"]));
        assert_eq!(report["providers"][0]["imports"], serde_json::json!([]));
    } else {
        eprintln!("avm-pkg not built on this host; split-cell linking not exercised");
    }

    let second = run();
    assert_eq!(second.status.code(), Some(0), "{}", stderr(&second));
    assert_eq!(
        std::fs::read_to_string(&log).unwrap().lines().count(),
        2,
        "both unchanged module objects are reused on the second split build"
    );
}

#[test]
fn two_provider_libraries_are_refused_before_mapping() {
    let dir = scratch("two-providers");
    let so = build_stageprobe(&dir);
    let project = project_with_providers(&dir, &[&so, &so]);
    let austral = fake_front_end(&dir, &cps("compute", 0, 0x01));
    let out = Command::new(env!("CARGO_BIN_EXE_umbrella"))
        .arg("--project")
        .arg(&project)
        .arg("--austral")
        .arg(&austral)
        .arg("--entry")
        .arg("compute")
        .arg("--expect")
        .arg("7")
        .arg("--")
        .arg(dir.join("M.aum"))
        .output()
        .expect("run umbrella");
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("declares 2 provider libraries"),
        "{}",
        stderr(&out)
    );
    assert!(!stdout(&out).contains("RESULT"), "{}", stdout(&out));
}

/// A front-end that records each invocation's arguments before writing the
/// same artifact `fake_front_end` writes.
fn recording_front_end(dir: &Path, buffer: &[u8]) -> PathBuf {
    let path = dir.join("recording-austral");
    let log = dir.join("invocations.log");
    executable(
        &path,
        &format!(
            "#!/bin/sh\n\
             printf '%s\\n' \"$@\" >> '{}'\n\
             for a in \"$@\"; do\n\
               case \"$a\" in\n\
                 --emit-cps=*) out=\"${{a#--emit-cps=}}\" ;;\n\
                 --emit-adapters=*) adapters=\"${{a#--emit-adapters=}}\" ;;\n\
               esac\n\
             done\n\
             [ -n \"$out\" ] && [ -n \"$adapters\" ] || exit 9\n\
             printf '%b' '{}' > \"$out\"\n\
             : > \"$adapters\"\n\
             printf 'CPS JIT: module Entry\\nCPS JIT: Generated 1 functions ({} bytes)\\nCPS JIT: export\\tcompute\\t\\tInt64\\nCPS JIT: Emitted CPS binary to %s\\n' \"$out\" >&2\n\
             exit 0\n",
            log.display(),
            octal(buffer),
            buffer.len()
        ),
    );
    path
}

/// U17: a two-module list is one front-end invocation and one artifact. The
/// recording front-end writes one log line per argument per invocation, so the
/// number of `compile` commands and the presence of `--emit-cps-bundle` are
/// measured instead of inferred from the umbrella's own reporting.
#[test]
fn a_two_module_list_is_one_bundled_front_end_invocation() {
    let dir = scratch("bundle");
    let so = build_stageprobe(&dir);
    let project = project_with_provider(&dir, &so);
    let austral = recording_front_end(&dir, &cps("compute", 0, 0x01));
    let out = Command::new(env!("CARGO_BIN_EXE_umbrella"))
        .arg("--project")
        .arg(&project)
        .arg("--austral")
        .arg(&austral)
        .arg("--entry")
        .arg("compute")
        .arg("--expect")
        .arg("7")
        .arg("--")
        .arg(dir.join("M.aum"))
        .arg(dir.join("N.aum"))
        .output()
        .expect("run umbrella");
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(stdout(&out).trim(), "RESULT 7", "{}", stderr(&out));
    let log = std::fs::read_to_string(dir.join("invocations.log")).expect("invocation log");
    assert_eq!(
        log.lines().filter(|line| *line == "compile").count(),
        1,
        "one compile, not one per dependency prefix:\n{log}"
    );
    assert!(log.lines().any(|line| line == "--emit-cps-bundle"), "{log}");
    assert!(
        log.contains(&dir.join("M.aum").display().to_string())
            && log.contains(&dir.join("N.aum").display().to_string()),
        "both modules in the one invocation:\n{log}"
    );
}

/// U17: the argument order is not the build order. `Client` imports `Lib` but
/// is passed first; the umbrella reads the declarations and hands the compiler
/// `Lib` before `Client`, measured from the recording front-end's own argv.
#[test]
fn a_client_listed_before_its_dependency_is_compiled_after_it() {
    let dir = scratch("order");
    let so = build_stageprobe(&dir);
    let project = project_with_provider(&dir, &so);
    let austral = recording_front_end(&dir, &cps("compute", 0, 0x01));
    let client = dir.join("Client.aum");
    let lib = dir.join("Lib.aum");
    std::fs::write(
        &client,
        "module body Client is\n    import Lib (seven);\nend module body.\n",
    )
    .expect("client source");
    std::fs::write(
        &lib,
        "module body Lib is\n    function seven(): Int64 is\n        return 7;\n    end;\nend module body.\n",
    )
    .expect("lib source");
    let out = Command::new(env!("CARGO_BIN_EXE_umbrella"))
        .arg("--project")
        .arg(&project)
        .arg("--austral")
        .arg(&austral)
        .arg("--entry")
        .arg("compute")
        .arg("--expect")
        .arg("7")
        .arg("--")
        .arg(&client)
        .arg(&lib)
        .output()
        .expect("run umbrella");
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let log = std::fs::read_to_string(dir.join("invocations.log")).expect("invocation log");
    let lib_at = log.find(&lib.display().to_string()).expect("lib in argv");
    let client_at = log.find(&client.display().to_string()).expect("client in argv");
    assert!(
        lib_at < client_at,
        "the dependency must be compiled first even when listed second:\n{log}"
    );
}

#[test]
fn a_matching_entry_runs_and_reports_the_result() {
    let dir = scratch("ok");
    let out = run(&dir, &cps("compute", 0, 0x01), "compute");
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        stdout(&out).trim(),
        "RESULT 7",
        "the entry must actually run"
    );
}

#[test]
fn a_wrong_arity_entry_is_refused_before_invocation() {
    let dir = scratch("arity");
    let out = run(&dir, &cps("compute", 1, 0x01), "compute");
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains("declares 1 parameter") && stderr(&out).contains("passes 0"),
        "{}",
        stderr(&out)
    );
    assert!(
        !stdout(&out).contains("RESULT"),
        "a refused entry must never be invoked: {}",
        stdout(&out)
    );
}

#[test]
fn a_non_i64_return_is_refused_before_invocation() {
    let dir = scratch("float");
    let out = run(&dir, &cps("compute", 0, 0x05), "compute");
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("Float64"), "{}", stderr(&out));
    assert!(!stdout(&out).contains("RESULT"), "{}", stdout(&out));
}

#[test]
fn a_missing_entry_is_refused_by_name() {
    let dir = scratch("missing");
    let out = run(&dir, &cps("compute", 0, 0x01), "other");
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(err.contains("'other'") && err.contains("compute"), "{err}");
    assert!(!stdout(&out).contains("RESULT"), "{}", stdout(&out));
}

/// U10: a pinned typed signature is admitted exactly. `compute` takes no
/// parameters and returns Int64, so a pin with a parameter must refuse before
/// the entry can execute.
#[test]
fn a_changed_typed_signature_is_refused_before_invocation() {
    let dir = scratch("signature-pin");
    let so = build_stageprobe(&dir);
    let project = project_document(
        &dir,
        &[&so],
        Some(serde_json::json!([
            {"name": "compute", "params": ["Int64"], "returns": "Int64"}
        ])),
        None,
    );
    let out = run_with_project(&dir, &cps("compute", 0, 0x01), "compute", &project, false);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    let err = stderr(&out);
    assert!(err.contains("trusted signatures refused"), "{err}");
    assert!(err.contains("`compute` pinned"), "{err}");
    assert!(!stdout(&out).contains("RESULT"), "{}", stdout(&out));
    // The pin is checked before admission, so the provider's initializer never
    // ran; before this ordering the marker read `load`.
    assert!(
        !stages(&dir).contains("load"),
        "a refused contract must not map a provider: {:?}",
        stages(&dir)
    );
}

#[test]
fn a_changed_descriptor_digest_is_refused_before_native_work() {
    let dir = scratch("descriptor-pin");
    let so = build_stageprobe(&dir);
    let project = project_document(&dir, &[&so], None, Some(&"0".repeat(64)));
    let out = run_with_project(&dir, &cps("compute", 0, 0x01), "compute", &project, false);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    let err = stderr(&out);
    assert!(err.contains("trusted descriptor refused"), "{err}");
    assert!(!stdout(&out).contains("RESULT"), "{}", stdout(&out));
    assert!(
        !stages(&dir).contains("load"),
        "a refused descriptor must not map a provider: {:?}",
        stages(&dir)
    );
}

/// U10: a successful artifact can produce the pins its project document needs,
/// so the trust record is generated from what actually ran instead of copied by
/// hand. Every pin in the file must match the artifact and descriptor the run
/// admitted.
#[test]
fn a_successful_artifact_can_emit_its_trust_record() {
    let dir = scratch("trust-record");
    let so = build_stageprobe(&dir);
    let project = project_with_provider(&dir, &so);
    let record_path = dir.join("pins.json");
    let austral = fake_front_end(&dir, &cps("compute", 0, 0x01));
    let out = Command::new(env!("CARGO_BIN_EXE_umbrella"))
        .arg("--project")
        .arg(&project)
        .arg("--austral")
        .arg(&austral)
        .arg("--emit-trust-record")
        .arg(&record_path)
        .arg("--entry")
        .arg("compute")
        .arg("--expect")
        .arg("7")
        .arg("--")
        .arg(dir.join("M.aum"))
        .output()
        .expect("run umbrella");
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let record: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(&record_path).expect("the record was written"),
    )
    .expect("the record is JSON");
    assert_eq!(record["signatures"][0]["name"], "compute");
    assert_eq!(record["signatures"][0]["params"], serde_json::json!([]));
    assert_eq!(record["signatures"][0]["returns"], "Int64");
    assert_eq!(
        record["descriptor_sha256"],
        umbrella::trust::sha256_bytes(b""),
        "the empty adapter document is pinned by its digest"
    );
}

/// U10: the typed artifact event names the exports and the descriptor blocks
/// (with the digest a project can pin), not just their count.
/// U18: with no `--cache-dir`, a project document's directory is the cache
/// home. Two identical invocations of the real binary must compile once: the
/// recording front-end's log is the measurement, and the second run's stderr
/// names the hit.
#[test]
fn a_project_run_warms_a_project_relative_front_end_cache() {
    let dir = scratch("binary-cache");
    let so = build_stageprobe(&dir);
    let project = project_with_provider(&dir, &so);
    let austral = recording_front_end(&dir, &cps("compute", 0, 0x01));
    let module = dir.join("M.aum");
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_umbrella"))
            .arg("--project")
            .arg(&project)
            .arg("--austral")
            .arg(&austral)
            .arg("--entry")
            .arg("compute")
            .arg("--expect")
            .arg("7")
            .arg("--")
            .arg(&module)
            .output()
            .expect("run umbrella")
    };
    let invocations = || {
        std::fs::read_to_string(dir.join("invocations.log"))
            .unwrap_or_default()
            .lines()
            .filter(|line| *line == "compile")
            .count()
    };

    let first = run();
    assert_eq!(first.status.code(), Some(0), "{}", stderr(&first));
    assert_eq!(stdout(&first).trim(), "RESULT 7", "{}", stderr(&first));
    assert_eq!(invocations(), 1, "the cold run compiles once");
    assert!(
        dir.join(".umbrella-cache").is_dir(),
        "the cache defaults next to the project document"
    );

    let second = run();
    assert_eq!(second.status.code(), Some(0), "{}", stderr(&second));
    assert_eq!(stdout(&second).trim(), "RESULT 7", "{}", stderr(&second));
    assert!(
        stderr(&second).contains("front-end cache hit"),
        "a warm run must say so: {}",
        stderr(&second)
    );
    assert_eq!(
        invocations(),
        1,
        "the warm run must not spawn the compiler again"
    );
}

#[test]
fn the_artifact_event_carries_exports_and_descriptor_data() {
    let dir = scratch("artifact-event");
    let so = build_stageprobe(&dir);
    let project = project_with_provider(&dir, &so);
    let out = run_with_project(&dir, &cps("compute", 0, 0x01), "compute", &project, true);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let event = stdout(&out)
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .find(|event| event["event"] == "artifact")
        .expect("artifact event");
    assert_eq!(event["exports"][0]["name"], "compute");
    assert_eq!(event["exports"][0]["returns"], "Int64");
    assert_eq!(event["adapters"], serde_json::json!([]));
    assert_eq!(
        event["adapters_sha256"],
        umbrella::trust::sha256_bytes(b""),
        "the empty descriptor document is still identified by its digest"
    );
}
