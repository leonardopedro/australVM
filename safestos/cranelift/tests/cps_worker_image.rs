//! `cps_worker --image` is the executor half of the U26 cell path: `avm-pkg
//! load --exec cps_worker` links a `.avm` cell in `avm-exec` and hands the
//! relocated image to this worker, which maps it and calls its entry.
//!
//! These cases synthesize the loader's document (`avm-exec`'s `render_image`
//! shape) with a two-instruction function, so the worker's mapping, protection
//! change, provider mapping and entry call are measured without a package
//! store or Cross build. Linux-only, like the mmap protocol it drives.

#![cfg(target_os = "linux")]

use std::path::PathBuf;
use std::process::Command;

/// A function that returns 42 in the CPS one-word ABI, per architecture.
fn returning_42() -> &'static str {
    #[cfg(target_arch = "x86_64")]
    {
        // mov eax, 42; ret
        "b82a000000c3"
    }
    #[cfg(target_arch = "aarch64")]
    {
        // mov x0, #42; ret
        "400580d2c0035fd6"
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        ""
    }
}

fn image_document(with_provider: bool) -> String {
    let text = returning_42();
    let providers = if with_provider {
        // A provider is mapped at its recorded base before the entry runs. The
        // text is the same harmless function: what is measured here is that
        // the executor maps it, not symbol resolution (which `avm-exec`'s
        // linker already performed).
        format!(r#"[{{"base":"0x20000000","text":"{text}"}}]"#)
    } else {
        "[]".to_string()
    };
    format!(
        r#"{{"drv_hash":"{}","base":"0x10000000","text":"{text}","symbols":{{"main":"0x10000000"}},"calls":[],"bti":false,"providers":{providers}}}"#,
        "00".repeat(32)
    )
}

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    std::fs::create_dir_all(&dir).expect("create the test scratch dir");
    dir.join(name)
}

fn worker() -> Command {
    Command::new(env!("CARGO_BIN_EXE_cps_worker"))
}

#[test]
fn the_worker_maps_a_linked_image_and_calls_its_entry() {
    if returning_42().is_empty() {
        eprintln!("SKIP (explained gap, not a pass): no synthesized function for this arch");
        return;
    }
    let path = scratch("cell-image-owner.json");
    std::fs::write(&path, image_document(false)).expect("write the image");

    let out = worker()
        .arg("--image")
        .arg(&path)
        .env_remove("AVM_CELL_BTI")
        .output()
        .expect("run cps_worker");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "the image run failed ({}): {stderr}",
        out.status
    );
    assert!(
        stdout.contains("entry=main x0=42"),
        "the entry did not return 42: {stdout:?}"
    );
    assert!(
        stdout.contains("bti=off"),
        "an unmarked image must not be mapped PROT_BTI: {stdout:?}"
    );
}

#[test]
fn a_provider_image_is_mapped_at_its_recorded_base() {
    if returning_42().is_empty() {
        eprintln!("SKIP (explained gap, not a pass): no synthesized function for this arch");
        return;
    }
    let path = scratch("cell-image-provider.json");
    std::fs::write(&path, image_document(true)).expect("write the image");

    let out = worker()
        .arg("--image")
        .arg(&path)
        .env_remove("AVM_CELL_BTI")
        .output()
        .expect("run cps_worker");
    assert!(
        out.status.success(),
        "a provider image was refused: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("entry=main x0=42"),
        "the owner did not run with a provider mapped: {:?}",
        String::from_utf8_lossy(&out.stdout)
    );
}

#[test]
fn an_image_without_the_entry_is_refused_naming_it() {
    let path = scratch("cell-image-no-entry.json");
    let doc = image_document(false).replace("\"symbols\":{\"main\"", "\"symbols\":{\"other\"");
    std::fs::write(&path, doc).expect("write the image");

    let out = worker()
        .arg("--image")
        .arg(&path)
        .output()
        .expect("run cps_worker");
    assert_eq!(out.status.code(), Some(71), "the refusal must be LFI-7003");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("LFI-7003") && stderr.contains("main"),
        "the refusal does not name the missing entry: {stderr:?}"
    );
}
