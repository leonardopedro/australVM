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

/// A padded aarch64 entry: `bti c; mov x0, #42; ret`.
#[cfg(target_arch = "aarch64")]
const PADDED_42: &str = "5f2403d5400580d2c0035fd6";

/// An image document whose text is `text` and whose loader mark says whether
/// every entry carries the `bti c` pad. Only the BTI cases below use it, and
/// they are aarch64-only, so the helper is too (otherwise it is dead code).
#[cfg(target_arch = "aarch64")]
fn marked_image(text: &str, bti: bool) -> String {
    format!(
        r#"{{"drv_hash":"{}","base":"0x10000000","text":"{text}","symbols":{{"main":"0x10000000"}},"calls":[],"bti":{bti},"providers":[]}}"#,
        "00".repeat(32)
    )
}

/// The `--cap-read` trampoline address these cases were told (`--resolve`).
const CAP_READ: u64 = 0x3000_0000;

/// An image whose `main(handle)` calls the host at [`CAP_READ`] with an
/// embedded relative name and returns what the host returned (the file's byte
/// length, or a negative refusal).
///
/// * aarch64: `x0` is the handle; `x1` names the bytes, `x2` their length.
/// * x86_64: `rdi` is the handle; `rsi` names the bytes, `rdx` their length.
fn cap_read_image(name: &[u8], bump_handle: bool) -> String {
    let base: u64 = 0x1000_0000;
    #[cfg(target_arch = "aarch64")]
    let code = {
        fn movz(rd: u32, imm: u16, hw: u32) -> u32 {
            0xD280_0000 | (hw << 21) | ((imm as u32) << 5) | rd
        }
        fn movk(rd: u32, imm: u16, hw: u32) -> u32 {
            0xF280_0000 | (hw << 21) | ((imm as u32) << 5) | rd
        }
        fn imm64(out: &mut Vec<u8>, rd: u32, value: u64) {
            for hw in 0..4u32 {
                let part = ((value >> (16 * hw)) & 0xffff) as u16;
                let word = if hw == 0 {
                    movz(rd, part, 0)
                } else {
                    movk(rd, part, hw)
                };
                out.extend_from_slice(&word.to_le_bytes());
            }
        }
        // Save the link register on the stack: `blr` overwrites x30, and a
        // callee-saved register would have to be restored before returning.
        // Keeping x30 in x19 (as this did) corrupts the host's frame, which
        // only shows up as an invalid free during teardown on an optimized
        // build. `sub sp, sp, #16; str x30, [sp]` is ABI-clean.
        let mut code = Vec::new();
        code.extend_from_slice(&0xD100_43FFu32.to_le_bytes()); // sub sp, sp, #16
        code.extend_from_slice(&0xF900_03FEu32.to_le_bytes()); // str x30, [sp]
        if bump_handle {
            // add x0, x0, #1
            code.extend_from_slice(&0x9100_0400u32.to_le_bytes());
        }
        // The layout below is fixed, so the name address is known before the
        // instruction that loads it is emitted.
        let name_off = (code.len() + 16 + 4 + 16 + 4 + 12 + 3) & !3;
        let name_addr = base + name_off as u64;
        imm64(&mut code, 1, name_addr); // x1 = name
        code.extend_from_slice(&movz(2, name.len() as u16, 0).to_le_bytes()); // x2 = len
        imm64(&mut code, 9, CAP_READ); // x9 = thunk
        code.extend_from_slice(&0xD63F_0120u32.to_le_bytes()); // blr x9
        code.extend_from_slice(&0xF940_03FEu32.to_le_bytes()); // ldr x30, [sp]
        code.extend_from_slice(&0x9100_43FFu32.to_le_bytes()); // add sp, sp, #16
        code.extend_from_slice(&0xD65F_03C0u32.to_le_bytes()); // ret
        while code.len() % 4 != 0 {
            code.push(0);
        }
        code.extend_from_slice(name);
        code
    };
    #[cfg(target_arch = "x86_64")]
    let code = {
        let mut code = Vec::new();
        if bump_handle {
            // inc rdi
            code.extend_from_slice(&[0x48, 0xFF, 0xC7]);
        }
        // sub rsp, 8; mov rsi, imm64; mov rdx, imm32; mov rax, imm64; call rax;
        // add rsp, 8; ret
        //
        // The SysV ABI needs `rsp` 16-byte aligned *at* the call, and the entry
        // is invoked with `rsp ≡ 8`: the guest adjusts by 8 before calling the
        // host and undoes it after, or the host's `movaps` spills fault.
        let name_off = (code.len() + 4 + 10 + 7 + 10 + 2 + 4 + 1 + 3) & !3;
        let name_addr = base + name_off as u64;
        code.extend_from_slice(&[0x48, 0x83, 0xEC, 0x08]);
        code.extend_from_slice(&[0x48, 0xBE]);
        code.extend_from_slice(&name_addr.to_le_bytes());
        code.extend_from_slice(&[0x48, 0xC7, 0xC2]);
        code.extend_from_slice(&(name.len() as u32).to_le_bytes());
        code.extend_from_slice(&[0x48, 0xB8]);
        code.extend_from_slice(&CAP_READ.to_le_bytes());
        code.extend_from_slice(&[0xFF, 0xD0]);
        code.extend_from_slice(&[0x48, 0x83, 0xC4, 0x08, 0xC3]);
        while code.len() % 4 != 0 {
            code.push(0x90);
        }
        code.extend_from_slice(name);
        code
    };
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    let code: Vec<u8> = Vec::new();
    let text: String = code.iter().map(|b| format!("{b:02x}")).collect();
    format!(
        r#"{{"drv_hash":"{}","base":"0x10000000","text":"{text}","symbols":{{"main":"0x10000000"}},"calls":[],"bti":false,"providers":[]}}"#,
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

#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
fn run_cap_read(
    root: &std::path::Path,
    image_name: &str,
    name: &[u8],
    bump: bool,
) -> (bool, String, String) {
    let image = scratch(image_name);
    std::fs::write(&image, cap_read_image(name, bump)).expect("write the capability image");
    let out = worker()
        .arg("--image")
        .arg(&image)
        .arg("--cap-root")
        .arg(root)
        .arg("--cap-read")
        .arg(format!("{CAP_READ:#x}"))
        .env_remove("AVM_CELL_BTI")
        .output()
        .expect("run cps_worker");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
#[test]
fn a_guest_redeems_a_capability_handle_through_the_host() {
    let root = scratch("cap-root");
    std::fs::create_dir_all(&root).expect("create the granted root");
    std::fs::write(root.join("hello.txt"), b"hello world").expect("write the granted file");

    let (ok, stdout, stderr) = run_cap_read(&root, "cap-read.json", b"hello.txt", false);
    assert!(ok, "the capability read failed: {stderr}");
    assert!(
        stdout.contains("x0=11"),
        "the host read did not return the file's length: {stdout:?}"
    );
}

#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
#[test]
fn a_path_above_the_granted_root_is_refused() {
    let base = scratch("cap-outside");
    let root = base.join("granted");
    std::fs::create_dir_all(&root).expect("create the granted root");
    std::fs::write(root.join("hello.txt"), b"hello world").expect("write the granted file");
    std::fs::write(base.join("secret.txt"), b"not yours").expect("write the outside file");

    let (ok, stdout, stderr) = run_cap_read(&root, "cap-outside.json", b"../secret.txt", false);
    assert!(ok, "the worker itself must not fail: {stderr}");
    assert!(
        stdout.contains("x0=-1"),
        "an ancestor traversal was not refused: {stdout:?}"
    );
}

#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
#[test]
fn an_unissued_handle_is_refused() {
    let root = scratch("cap-unissued");
    std::fs::create_dir_all(&root).expect("create the granted root");
    std::fs::write(root.join("hello.txt"), b"hello world").expect("write the granted file");

    // The entry adds one to the handle it was given: the table holds index 0
    // only, so this must be a refusal even though the path is readable.
    let (ok, stdout, stderr) = run_cap_read(&root, "cap-unissued.json", b"hello.txt", true);
    assert!(ok, "the worker itself must not fail: {stderr}");
    assert!(
        stdout.contains("x0=-1"),
        "a handle the host never issued was accepted: {stdout:?}"
    );
}

/// A padded entry is mapped with `PROT_BTI`; the kernel reports the flag in
/// `/proc/self/smaps`, and the worker prints it as `bti=on`. A host that does
/// not grant BTI must *degrade*: the worker probes `/proc/cpuinfo`, maps the
/// text without the flag, and reports `bti=off (requested but unavailable:
/// <reason>)`. That is an explained gap, not a pass. A kernel that refuses the
/// mapping after a positive probe reports `kernel refused the BTI mapping` and
/// degrades the same way; only a run that neither maps BTI nor explains why is
/// a failure.
#[cfg(target_arch = "aarch64")]
#[test]
fn a_padded_entry_is_mapped_with_bti_when_the_host_grants_it() {
    let path = scratch("cell-image-bti.json");
    std::fs::write(&path, marked_image(PADDED_42, true)).expect("write the padded image");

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
        "a padded entry was refused instead of degrading ({}): {stderr}",
        out.status
    );
    if stdout.contains("bti=on") {
        assert!(
            stdout.contains("x0=42"),
            "the padded entry did not run under PROT_BTI: {stdout:?}"
        );
        return;
    }
    // The host cannot enforce BTI: the run must still happen and must say why.
    assert!(
        stdout.contains("x0=42") && stdout.contains("bti=off (requested but unavailable: "),
        "a padded entry neither mapped BTI nor reported a degradation reason: {stdout:?}"
    );
    eprintln!("SKIP (explained gap, not a pass): this host cannot enforce PROT_BTI: {stdout}");
}

/// The loader's mark is not trusted blindly: with BTI requested, an unpadded
/// entry is refused with `LFI-4002` before the mapping, naming the entry.
#[cfg(target_arch = "aarch64")]
#[test]
fn an_unpadded_entry_is_refused_under_the_bti_opt_in() {
    let path = scratch("cell-image-bti-unpadded.json");
    std::fs::write(&path, marked_image(returning_42(), true)).expect("write the unpadded image");

    let out = worker()
        .arg("--image")
        .arg(&path)
        .env_remove("AVM_CELL_BTI")
        .output()
        .expect("run cps_worker");
    assert_eq!(out.status.code(), Some(71), "the refusal must be LFI-7003");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("LFI-4002") && stderr.contains("\"main\""),
        "an unpadded entry was not refused by name: {stderr:?}"
    );
}

/// A host-call address that falls inside the mapped image would be overwritten
/// by the trampoline, replacing guest text; both host-call options must refuse
/// it before writing anything.
#[test]
fn a_trampoline_inside_the_mapped_image_is_refused() {
    let path = scratch("cell-image-thunk-clash.json");
    std::fs::write(&path, image_document(false)).expect("write the image");

    for flag in ["--cap-read", "--alloc"] {
        let out = worker()
            .arg("--image")
            .arg(&path)
            .arg(flag)
            .arg("0x10000000")
            .env_remove("AVM_CELL_BTI")
            .output()
            .expect("run cps_worker");
        assert_eq!(out.status.code(), Some(71), "{flag} must be refused");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("LFI-7005") && stderr.contains("lies inside a mapped guest image"),
            "{flag} was not refused as a guest-text clash: {stderr:?}"
        );
    }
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
