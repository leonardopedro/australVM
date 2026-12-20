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

/// The optional OS sandbox re-execs the same worker under the user/net/IPC
/// namespaces, seccomp deny-list and Landlock profile in `sandbox.rs`, keeping
/// the image descriptor, stdout and exit status. A host without unprivileged
/// user namespaces cannot exercise it, and the test says so.
#[test]
fn the_os_sandbox_option_runs_the_image_confined() {
    if returning_42().is_empty() {
        eprintln!("SKIP (explained gap, not a pass): no synthesized function for this arch");
        return;
    }
    if !austral_cranelift_bridge::sandbox::supported() {
        eprintln!(
            "SKIP (explained gap, not a pass): this host grants no unprivileged user namespace"
        );
        return;
    }
    let path = scratch("cell-image-os-sandbox.json");
    std::fs::write(&path, image_document(false)).expect("write the image");

    let out = worker()
        .arg("--image")
        .arg(&path)
        .arg("--os-sandbox")
        .env_remove("AVM_CELL_BTI")
        .env_remove("AVM_OS_SANDBOX_ACTIVE")
        .output()
        .expect("run cps_worker");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "the OS-sandboxed image run failed ({}): {stderr}",
        out.status
    );
    assert!(
        stdout.contains("entry=main x0=42"),
        "the confined entry did not return 42: {stdout:?}"
    );
    assert!(
        stdout.contains("sandbox=os"),
        "the run did not report the active OS sandbox: {stdout:?}"
    );
}

/// `avm-pkg load --exec` hands the rendered image as `/dev/fd/<memfd>`; the
/// confined worker must read that descriptor without a filesystem rule.
#[test]
fn the_os_sandbox_option_reads_the_image_from_a_memfd() {
    if returning_42().is_empty() {
        eprintln!("SKIP (explained gap, not a pass): no synthesized function for this arch");
        return;
    }
    if !austral_cranelift_bridge::sandbox::supported() {
        eprintln!(
            "SKIP (explained gap, not a pass): this host grants no unprivileged user namespace"
        );
        return;
    }
    let doc = image_document(false);
    let fd = unsafe { libc::memfd_create(c"avm-image".as_ptr(), 0) };
    assert!(
        fd >= 0,
        "memfd_create failed: {}",
        std::io::Error::last_os_error()
    );
    let bytes = doc.as_bytes();
    let written = unsafe { libc::write(fd, bytes.as_ptr().cast(), bytes.len()) };
    assert_eq!(written, bytes.len() as isize, "short memfd write");
    assert_eq!(unsafe { libc::lseek(fd, 0, libc::SEEK_SET) }, 0);

    let out = worker()
        .arg("--image")
        .arg(format!("/dev/fd/{fd}"))
        .arg("--os-sandbox")
        .env_remove("AVM_CELL_BTI")
        .env_remove("AVM_OS_SANDBOX_ACTIVE")
        .output()
        .expect("run cps_worker");
    unsafe { libc::close(fd) };
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "the OS-sandboxed memfd image run failed ({}): {stderr}",
        out.status
    );
    assert!(
        stdout.contains("entry=main x0=42") && stdout.contains("sandbox=os"),
        "the confined memfd image did not run: {stdout:?}"
    );
}

/// A granted capability root under `--os-sandbox` stays readable: the Landlock
/// rule follows the same `--cap-root`/`--cap-rights` pair the worker parses, so
/// the host read still returns the file's length inside the confinement.
#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
#[test]
fn the_os_sandbox_option_keeps_a_granted_capability_read_working() {
    if !austral_cranelift_bridge::sandbox::supported() {
        eprintln!(
            "SKIP (explained gap, not a pass): this host grants no unprivileged user namespace"
        );
        return;
    }
    let root = scratch("cap-os-sandbox-root");
    std::fs::create_dir_all(&root).expect("create the granted root");
    std::fs::write(root.join("hello.txt"), b"hello world").expect("write the granted file");
    let image = scratch("cap-os-sandbox.json");
    std::fs::write(&image, cap_read_image(b"hello.txt", false)).expect("write the image");

    let out = worker()
        .arg("--image")
        .arg(&image)
        .arg("--cap-root")
        .arg(&root)
        .arg("--cap-read")
        .arg(format!("{CAP_READ:#x}"))
        .arg("--os-sandbox")
        .env_remove("AVM_CELL_BTI")
        .env_remove("AVM_OS_SANDBOX_ACTIVE")
        .output()
        .expect("run cps_worker");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "the OS-sandboxed capability run failed ({}): {stderr}",
        out.status
    );
    assert!(
        stdout.contains("x0=11") && stdout.contains("sandbox=os"),
        "the confined capability read did not return 11: {stdout:?}"
    );
}

/// `--vm-sandbox WRAPPER` refuses loudly when the hypervisor launcher cannot be
/// started: no silent unconfined run.
#[test]
fn the_vm_sandbox_option_refuses_when_the_wrapper_is_missing() {
    if returning_42().is_empty() {
        eprintln!("SKIP (explained gap, not a pass): no synthesized function for this arch");
        return;
    }
    let path = scratch("cell-image-vm-missing.json");
    std::fs::write(&path, image_document(false)).expect("write the image");
    let out = worker()
        .arg("--image")
        .arg(&path)
        .arg("--vm-sandbox")
        .arg("/nonexistent/hypervisor-wrap")
        .env_remove("AVM_CELL_BTI")
        .env_remove("AVM_VM_SANDBOX_ACTIVE")
        .output()
        .expect("run cps_worker");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "a missing wrapper must refuse");
    assert!(
        stderr.contains("LFI-7007"),
        "the refusal did not name LFI-7007: {stderr:?}"
    );
    assert!(
        !stdout.contains("entry="),
        "the worker ran unconfined despite the missing wrapper: {stdout:?}"
    );
}

/// The wrapper receives `<worker-exe> [args...]` with the `--vm-sandbox` pair
/// stripped, and the guest worker reports `sandbox=vm` on its run line.
#[test]
fn the_vm_sandbox_option_runs_the_worker_through_the_wrapper() {
    use std::os::unix::fs::PermissionsExt;
    if returning_42().is_empty() {
        eprintln!("SKIP (explained gap, not a pass): no synthesized function for this arch");
        return;
    }
    let dir = scratch("vm-wrap");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create wrapper dir");
    let wrapper = dir.join("wrap.sh");
    let log = dir.join("args.txt");
    std::fs::write(
        &wrapper,
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$WRAP_LOG\"\nexec \"$@\"\n",
    )
    .expect("write wrapper");
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755))
        .expect("chmod wrapper");
    let path = scratch("cell-image-vm.json");
    std::fs::write(&path, image_document(false)).expect("write the image");
    let out = worker()
        .arg("--image")
        .arg(&path)
        .arg("--vm-sandbox")
        .arg(&wrapper)
        .env("WRAP_LOG", &log)
        .env_remove("AVM_CELL_BTI")
        .env_remove("AVM_VM_SANDBOX_ACTIVE")
        .output()
        .expect("run cps_worker");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "the VM-wrapped image run failed ({}): {stderr}",
        out.status
    );
    assert!(
        stdout.contains("entry=main x0=42") && stdout.contains("sandbox=vm"),
        "the wrapped worker did not run and report sandbox=vm: {stdout:?}"
    );
    let logged = std::fs::read_to_string(&log).expect("read wrapper args");
    let lines: Vec<&str> = logged.lines().collect();
    assert_eq!(
        lines.first().copied(),
        Some(env!("CARGO_BIN_EXE_cps_worker")),
        "the wrapper's first argument must be the worker executable: {lines:?}"
    );
    assert!(
        lines.iter().any(|a| *a == "--image"),
        "the wrapper did not receive the worker args: {lines:?}"
    );
    assert!(
        !lines.iter().any(|a| *a == "--vm-sandbox"),
        "the wrapper saw its own flag, which would recurse: {lines:?}"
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

// ── the wider capability-verb table (U26: write, list, stat, delete, rename) ──

/// The other host-verb trampoline addresses these cases were told (`--resolve`).
const CAP_WRITE: u64 = 0x3000_1000;
const CAP_LIST: u64 = 0x3000_2000;
const CAP_STAT: u64 = 0x3000_3000;
const CAP_ALLOC: u64 = 0x3000_4000;
const CAP_DELETE: u64 = 0x3000_5000;
const CAP_RENAME: u64 = 0x3000_6000;

#[cfg(target_arch = "aarch64")]
fn a64_word(out: &mut Vec<u8>, word: u32) {
    out.extend_from_slice(&word.to_le_bytes());
}

#[cfg(target_arch = "aarch64")]
fn a64_movz(rd: u32, imm: u16, hw: u32) -> u32 {
    0xD280_0000 | (hw << 21) | ((imm as u32) << 5) | rd
}

#[cfg(target_arch = "aarch64")]
fn a64_movk(rd: u32, imm: u16, hw: u32) -> u32 {
    0xF280_0000 | (hw << 21) | ((imm as u32) << 5) | rd
}

#[cfg(target_arch = "aarch64")]
fn a64_imm64(out: &mut Vec<u8>, rd: u32, value: u64) {
    for hw in 0..4u32 {
        let part = ((value >> (16 * hw)) & 0xffff) as u16;
        let word = if hw == 0 {
            a64_movz(rd, part, 0)
        } else {
            a64_movk(rd, part, hw)
        };
        out.extend_from_slice(&word.to_le_bytes());
    }
}

/// An image whose `main(handle)` calls one host capability verb:
///
/// * `write`: `au_cap_write(handle, name, name_len, data, data_len)`.
/// * `list`: allocates `out_cap` bytes through `au_alloc`, then calls
///   `au_cap_list(handle, name, name_len, out, out_cap)`.
/// * `stat`: allocates 16 bytes through `au_alloc`, calls
///   `au_cap_stat(handle, name, name_len, out)`, then returns
///   `size | (kind << 32)`.
/// * `delete`: `au_cap_delete(handle, name, name_len)`.
/// * `rename`: `au_cap_rename(handle, name, name_len, data, data_len)`, with
///   `data` as the destination name.
fn cap_verb_image(verb: &str, name: &[u8], data: &[u8], out_cap: usize) -> String {
    let base: u64 = 0x1000_0000;
    #[cfg(target_arch = "aarch64")]
    let code = {
        let emit = |name_addr: u64, data_addr: u64| -> Vec<u8> {
            let mut code = Vec::new();
            if verb == "write" || verb == "delete" || verb == "rename" {
                a64_word(&mut code, 0xD100_43FF); // sub sp, sp, #16
                a64_word(&mut code, 0xF900_03FE); // str x30, [sp]
                a64_imm64(&mut code, 1, name_addr);
                a64_word(&mut code, a64_movz(2, name.len() as u16, 0));
                if verb != "delete" {
                    a64_imm64(&mut code, 3, data_addr);
                    a64_word(&mut code, a64_movz(4, data.len() as u16, 0));
                }
                let target = match verb {
                    "write" => CAP_WRITE,
                    "delete" => CAP_DELETE,
                    _ => CAP_RENAME,
                };
                a64_imm64(&mut code, 9, target);
                a64_word(&mut code, 0xD63F_0120); // blr x9
                a64_word(&mut code, 0xF940_03FE); // ldr x30, [sp]
                a64_word(&mut code, 0x9100_43FF); // add sp, sp, #16
                a64_word(&mut code, 0xD65F_03C0); // ret
            } else {
                a64_word(&mut code, 0xD100_83FF); // sub sp, sp, #32
                a64_word(&mut code, 0xA900_7BF3); // stp x19, x30, [sp]
                a64_word(&mut code, 0xF900_0BF4); // str x20, [sp, #16]
                a64_word(&mut code, 0xAA00_03F4); // mov x20, x0
                a64_word(&mut code, a64_movz(0, out_cap as u16, 0));
                a64_imm64(&mut code, 9, CAP_ALLOC);
                a64_word(&mut code, 0xD63F_0120); // blr x9
                a64_word(&mut code, 0xAA00_03F3); // mov x19, x0
                a64_word(&mut code, 0xAA14_03E0); // mov x0, x20
                a64_imm64(&mut code, 1, name_addr);
                a64_word(&mut code, a64_movz(2, name.len() as u16, 0));
                a64_word(&mut code, 0xAA13_03E3); // mov x3, x19
                if verb == "list" {
                    a64_word(&mut code, a64_movz(4, out_cap as u16, 0));
                    a64_imm64(&mut code, 9, CAP_LIST);
                } else {
                    a64_imm64(&mut code, 9, CAP_STAT);
                }
                a64_word(&mut code, 0xD63F_0120); // blr x9
                if verb == "stat" {
                    a64_word(&mut code, 0xF940_0260); // ldr x0, [x19]
                    a64_word(&mut code, 0xF940_0661); // ldr x1, [x19, #8]
                    a64_word(&mut code, 0xAA01_8000); // orr x0, x0, x1, lsl #32
                }
                a64_word(&mut code, 0xF940_0BF4); // ldr x20, [sp, #16]
                a64_word(&mut code, 0xA940_7BF3); // ldp x19, x30, [sp]
                a64_word(&mut code, 0x9100_83FF); // add sp, sp, #32
                a64_word(&mut code, 0xD65F_03C0); // ret
            }
            code
        };
        let mut code = emit(0, 0);
        let name_off = code.len();
        let name_addr = base + name_off as u64;
        let data_off = (name_off + name.len() + 3) & !3;
        let data_addr = base + data_off as u64;
        code = emit(name_addr, data_addr);
        code.extend_from_slice(name);
        while code.len() < data_off {
            code.push(0);
        }
        code.extend_from_slice(data);
        code
    };
    #[cfg(target_arch = "x86_64")]
    let code = {
        let emit = |name_addr: u64, data_addr: u64| -> Vec<u8> {
            let mut code = Vec::new();
            if verb == "write" || verb == "delete" || verb == "rename" {
                code.extend_from_slice(&[0x48, 0x83, 0xEC, 0x08]); // sub rsp, 8
                code.extend_from_slice(&[0x48, 0xBE]); // mov rsi, imm64
                code.extend_from_slice(&name_addr.to_le_bytes());
                code.extend_from_slice(&[0x48, 0xC7, 0xC2]); // mov rdx, imm32
                code.extend_from_slice(&(name.len() as u32).to_le_bytes());
                if verb != "delete" {
                    code.extend_from_slice(&[0x48, 0xB9]); // mov rcx, imm64
                    code.extend_from_slice(&data_addr.to_le_bytes());
                    code.extend_from_slice(&[0x49, 0xC7, 0xC0]); // mov r8, imm32
                    code.extend_from_slice(&(data.len() as u32).to_le_bytes());
                }
                code.extend_from_slice(&[0x48, 0xB8]); // mov rax, imm64
                let target = match verb {
                    "write" => CAP_WRITE,
                    "delete" => CAP_DELETE,
                    _ => CAP_RENAME,
                };
                code.extend_from_slice(&target.to_le_bytes());
                code.extend_from_slice(&[0xFF, 0xD0]); // call rax
                code.extend_from_slice(&[0x48, 0x83, 0xC4, 0x08, 0xC3]); // add rsp, 8; ret
            } else {
                // r12 holds the handle and r13 the out pointer: both are
                // callee-saved, because the host calls clobber rcx (the old
                // code kept the out pointer in rcx across CAP_STAT and read a
                // clobbered pointer back on x86_64). Two pushes plus the
                // extra 8-byte slot keep rsp 16-byte aligned at each call.
                code.extend_from_slice(&[0x41, 0x54]); // push r12
                code.extend_from_slice(&[0x41, 0x55]); // push r13
                code.extend_from_slice(&[0x48, 0x83, 0xEC, 0x08]); // sub rsp, 8
                code.extend_from_slice(&[0x49, 0x89, 0xFC]); // mov r12, rdi
                code.extend_from_slice(&[0xBF]); // mov edi, imm32
                code.extend_from_slice(&(out_cap as u32).to_le_bytes());
                code.extend_from_slice(&[0x48, 0xB8]); // mov rax, imm64
                code.extend_from_slice(&CAP_ALLOC.to_le_bytes());
                code.extend_from_slice(&[0xFF, 0xD0]); // call rax
                code.extend_from_slice(&[0x4C, 0x89, 0xE7]); // mov rdi, r12 (handle)
                code.extend_from_slice(&[0x49, 0x89, 0xC4]); // mov r12, rax (out pointer; callee-saved)
                code.extend_from_slice(&[0x4C, 0x89, 0xE1]); // mov rcx, r12
                code.extend_from_slice(&[0x48, 0xBE]); // mov rsi, imm64
                code.extend_from_slice(&name_addr.to_le_bytes());
                code.extend_from_slice(&[0x48, 0xC7, 0xC2]); // mov rdx, imm32
                code.extend_from_slice(&(name.len() as u32).to_le_bytes());
                if verb == "list" {
                    code.extend_from_slice(&[0x49, 0xC7, 0xC0]); // mov r8, imm32
                    code.extend_from_slice(&(out_cap as u32).to_le_bytes());
                    code.extend_from_slice(&[0x48, 0xB8]);
                    code.extend_from_slice(&CAP_LIST.to_le_bytes());
                } else {
                    code.extend_from_slice(&[0x48, 0xB8]);
                    code.extend_from_slice(&CAP_STAT.to_le_bytes());
                }
                code.extend_from_slice(&[0xFF, 0xD0]); // call rax
                if verb == "stat" {
                    code.extend_from_slice(&[0x49, 0x8B, 0x04, 0x24]); // mov rax, [r12]
                    code.extend_from_slice(&[0x49, 0x8B, 0x54, 0x24, 0x08]); // mov rdx, [r12+8]
                    code.extend_from_slice(&[0x48, 0xC1, 0xE2, 0x20]); // shl rdx, 32
                    code.extend_from_slice(&[0x48, 0x09, 0xD0]); // or rax, rdx
                }
                code.extend_from_slice(&[0x48, 0x83, 0xC4, 0x08]); // add rsp, 8
                code.extend_from_slice(&[0x41, 0x5D]); // pop r13
                code.extend_from_slice(&[0x41, 0x5C]); // pop r12
                code.extend_from_slice(&[0xC3]); // ret
            }
            code
        };
        let mut code = emit(0, 0);
        let name_off = code.len();
        let name_addr = base + name_off as u64;
        let data_off = (name_off + name.len() + 3) & !3;
        let data_addr = base + data_off as u64;
        code = emit(name_addr, data_addr);
        code.extend_from_slice(name);
        while code.len() < data_off {
            code.push(0x90);
        }
        code.extend_from_slice(data);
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

#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
fn run_verb(root: &std::path::Path, args: &[&str], image: &str) -> (bool, String, String) {
    // Tests run in parallel, so each call writes its own image file rather
    // than racing over one shared name.
    static NEXT_IMAGE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT_IMAGE.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let image_path = scratch(&format!("cap-verb-{n}.json"));
    std::fs::write(&image_path, image).expect("write the capability image");
    let mut cmd = worker();
    cmd.arg("--image")
        .arg(&image_path)
        .arg("--cap-root")
        .arg(root);
    for a in args {
        cmd.arg(a);
    }
    let out = cmd
        .env_remove("AVM_CELL_BTI")
        .env_remove("AVM_OS_SANDBOX_ACTIVE")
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
fn a_guest_writes_a_file_through_the_host_capability() {
    let root = scratch("cap-write-root");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("create the granted root");
    let image = cap_verb_image("write", b"out.txt", b"payload", 0);
    let (ok, stdout, stderr) = run_verb(
        &root,
        &[
            "--cap-rights",
            "read,write,create",
            "--cap-write",
            &format!("{CAP_WRITE:#x}"),
        ],
        &image,
    );
    assert!(ok, "the capability write failed: {stderr}");
    assert!(
        stdout.contains("x0=7"),
        "the host write did not return the byte count: {stdout:?}"
    );
    assert_eq!(
        std::fs::read(root.join("out.txt")).expect("read the written file"),
        b"payload"
    );
}

#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
#[test]
fn a_write_without_the_right_is_refused() {
    let root = scratch("cap-write-denied-root");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("create the granted root");
    let image = cap_verb_image("write", b"out.txt", b"payload", 0);
    let (ok, stdout, stderr) =
        run_verb(&root, &["--cap-write", &format!("{CAP_WRITE:#x}")], &image);
    assert!(ok, "the worker itself must not fail: {stderr}");
    assert!(
        stdout.contains("x0=-1"),
        "a write without the write right was accepted: {stdout:?}"
    );
    assert!(
        !root.join("out.txt").exists(),
        "a refused write created the file"
    );
}

#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
#[test]
fn a_guest_lists_a_directory_through_the_host_capability() {
    let root = scratch("cap-list-root");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("create the granted root");
    std::fs::write(root.join("alpha.txt"), b"a").expect("write alpha.txt");
    std::fs::write(root.join("beta.txt"), b"b").expect("write beta.txt");
    let image = cap_verb_image("list", b".", b"", 64);
    let (ok, stdout, stderr) = run_verb(
        &root,
        &[
            "--cap-list",
            &format!("{CAP_LIST:#x}"),
            "--alloc",
            &format!("{CAP_ALLOC:#x}"),
        ],
        &image,
    );
    assert!(ok, "the capability list failed: {stderr}");
    // "alpha.txt" (9) + "\n" (1) + "beta.txt" (8) = 18 bytes.
    assert!(
        stdout.contains("x0=18"),
        "the host listing did not return the joined length: {stdout:?}"
    );
}

#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
#[test]
fn a_guest_stats_a_file_through_the_host_capability() {
    let root = scratch("cap-stat-root");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("create the granted root");
    std::fs::write(root.join("alpha.txt"), b"12345").expect("write alpha.txt");
    let alloc = format!("{CAP_ALLOC:#x}");
    let stat = format!("{CAP_STAT:#x}");

    let file_image = cap_verb_image("stat", b"alpha.txt", b"", 16);
    let (ok, stdout, stderr) = run_verb(
        &root,
        &["--cap-stat", &stat, "--alloc", &alloc],
        &file_image,
    );
    assert!(ok, "the capability stat failed: {stderr}");
    // 5 bytes, kind 1 (file): 5 | (1 << 32) = 4294967301.
    assert!(
        stdout.contains("x0=4294967301"),
        "the file stat did not report size 5 and kind 1: {stdout:?}"
    );

    let dir_image = cap_verb_image("stat", b".", b"", 16);
    let (ok, stdout, stderr) =
        run_verb(&root, &["--cap-stat", &stat, "--alloc", &alloc], &dir_image);
    assert!(ok, "the directory stat failed: {stderr}");
    // kind 2 (directory): 2 << 32 = 8589934592.
    assert!(
        stdout.contains("x0=8589934592"),
        "the directory stat did not report kind 2: {stdout:?}"
    );
}

#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
#[test]
fn a_guest_deletes_a_file_through_the_host_capability() {
    let root = scratch("cap-delete-root");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("create the granted root");
    std::fs::write(root.join("alpha.txt"), b"a").expect("write alpha.txt");
    let image = cap_verb_image("delete", b"alpha.txt", b"", 0);
    let (ok, stdout, stderr) = run_verb(
        &root,
        &[
            "--cap-delete",
            &format!("{CAP_DELETE:#x}"),
            "--cap-rights",
            "read,list,delete",
        ],
        &image,
    );
    assert!(ok, "the capability delete failed: {stderr}");
    assert!(
        stdout.contains("x0=0"),
        "the delete did not return 0: {stdout:?}"
    );
    assert!(!root.join("alpha.txt").exists(), "the delete left the file");
}

#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
#[test]
fn a_delete_without_the_right_is_refused() {
    let root = scratch("cap-delete-denied-root");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("create the granted root");
    std::fs::write(root.join("alpha.txt"), b"a").expect("write alpha.txt");
    let image = cap_verb_image("delete", b"alpha.txt", b"", 0);
    let (ok, stdout, stderr) = run_verb(
        &root,
        &["--cap-delete", &format!("{CAP_DELETE:#x}")],
        &image,
    );
    assert!(ok, "the worker itself must not fail: {stderr}");
    assert!(
        stdout.contains("x0=-1"),
        "a delete without the delete right was accepted: {stdout:?}"
    );
    assert!(
        root.join("alpha.txt").exists(),
        "a refused delete removed the file"
    );
}

#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
#[test]
fn a_guest_renames_a_file_through_the_host_capability() {
    let root = scratch("cap-rename-root");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("create the granted root");
    std::fs::write(root.join("from.txt"), b"payload").expect("write from.txt");
    let image = cap_verb_image("rename", b"from.txt", b"to.txt", 0);
    let (ok, stdout, stderr) = run_verb(
        &root,
        &[
            "--cap-rename",
            &format!("{CAP_RENAME:#x}"),
            "--cap-rights",
            "read,list,rename",
        ],
        &image,
    );
    assert!(ok, "the capability rename failed: {stderr}");
    assert!(
        stdout.contains("x0=0"),
        "the rename did not return 0: {stdout:?}"
    );
    assert!(
        !root.join("from.txt").exists(),
        "the rename left the old name"
    );
    assert_eq!(
        std::fs::read(root.join("to.txt")).expect("read the renamed file"),
        b"payload"
    );
}

// ── the network verbs (U26: dial, read, write, shutdown, unsupported) ──

const CAP_NET_DIAL: u64 = 0x3000_7000;
const CAP_NET_READ: u64 = 0x3000_8000;
const CAP_NET_WRITE: u64 = 0x3000_9000;
const CAP_NET_SHUTDOWN: u64 = 0x3000_a000;
const CAP_NET_UNSUPPORTED: u64 = 0x3000_b000;

/// An image whose `main(handle)` dials `127.0.0.1:port`, writes `payload`,
/// half-closes its write side (`au_cap_net_shutdown`) and reads up to 16 bytes
/// into a host allocation, returning the read length (0 = EOF, negative =
/// refusal). If dial or write fails the read refuses too, so the returned value
/// is negative.
#[allow(dead_code)]
fn net_exchange_image(host: &[u8], payload: &[u8], port: u16, tls: bool) -> String {
    let base: u64 = 0x1000_0000;
    #[cfg(target_arch = "aarch64")]
    let code = {
        let emit = |host_addr: u64, payload_addr: u64| -> Vec<u8> {
            let mut code = Vec::new();
            a64_word(&mut code, 0xD100_83FF); // sub sp, sp, #32
            a64_word(&mut code, 0xA900_7BF3); // stp x19, x30, [sp]
            a64_word(&mut code, 0xF900_0BF4); // str x20, [sp, #16]
            a64_word(&mut code, 0xAA00_03F3); // mov x19, x0
                                              // dial(handle, host, host_len, port, tls=0)
            a64_word(&mut code, 0xAA13_03E0); // mov x0, x19
            a64_imm64(&mut code, 1, host_addr);
            a64_word(&mut code, a64_movz(2, host.len() as u16, 0));
            a64_word(&mut code, a64_movz(3, port, 0));
            a64_word(&mut code, a64_movz(4, tls as u16, 0));
            a64_imm64(&mut code, 9, CAP_NET_DIAL);
            a64_word(&mut code, 0xD63F_0120); // blr x9
                                              // write(handle, payload, payload_len)
            a64_word(&mut code, 0xAA13_03E0);
            a64_imm64(&mut code, 1, payload_addr);
            a64_word(&mut code, a64_movz(2, payload.len() as u16, 0));
            a64_imm64(&mut code, 9, CAP_NET_WRITE);
            a64_word(&mut code, 0xD63F_0120);
            // shutdown(handle)
            a64_word(&mut code, 0xAA13_03E0);
            a64_imm64(&mut code, 9, CAP_NET_SHUTDOWN);
            a64_word(&mut code, 0xD63F_0120);
            // alloc(16)
            a64_word(&mut code, a64_movz(0, 16, 0));
            a64_imm64(&mut code, 9, CAP_ALLOC);
            a64_word(&mut code, 0xD63F_0120);
            a64_word(&mut code, 0xAA00_03F4); // mov x20, x0
                                              // read(handle, buf, 16)
            a64_word(&mut code, 0xAA13_03E0);
            a64_word(&mut code, 0xAA14_03E1); // mov x1, x20
            a64_word(&mut code, a64_movz(2, 16, 0));
            a64_imm64(&mut code, 9, CAP_NET_READ);
            a64_word(&mut code, 0xD63F_0120);
            a64_word(&mut code, 0xF940_0BF4); // ldr x20, [sp, #16]
            a64_word(&mut code, 0xA940_7BF3); // ldp x19, x30, [sp]
            a64_word(&mut code, 0x9100_83FF); // add sp, sp, #32
            a64_word(&mut code, 0xD65F_03C0); // ret
            code
        };
        let mut code = emit(0, 0);
        let host_off = code.len();
        let host_addr = base + host_off as u64;
        let payload_off = (host_off + host.len() + 3) & !3;
        let payload_addr = base + payload_off as u64;
        code = emit(host_addr, payload_addr);
        code.extend_from_slice(host);
        while code.len() < payload_off {
            code.push(0);
        }
        code.extend_from_slice(payload);
        code
    };
    #[cfg(target_arch = "x86_64")]
    let code = {
        let emit = |host_addr: u64, payload_addr: u64| -> Vec<u8> {
            let mut code = Vec::new();
            code.extend_from_slice(&[0x41, 0x54]); // push r12
            code.extend_from_slice(&[0x41, 0x55]); // push r13
            code.extend_from_slice(&[0x48, 0x83, 0xEC, 0x08]); // sub rsp, 8
            code.extend_from_slice(&[0x49, 0x89, 0xFC]); // mov r12, rdi
                                                         // dial(handle, host, host_len, port, tls=0)
            code.extend_from_slice(&[0x4C, 0x89, 0xE7]); // mov rdi, r12
            code.extend_from_slice(&[0x48, 0xBE]); // mov rsi, imm64
            code.extend_from_slice(&host_addr.to_le_bytes());
            code.extend_from_slice(&[0x48, 0xC7, 0xC2]); // mov rdx, imm32
            code.extend_from_slice(&(host.len() as u32).to_le_bytes());
            code.extend_from_slice(&[0x48, 0xC7, 0xC1]); // mov rcx, imm32
            code.extend_from_slice(&(port as u32).to_le_bytes());
            code.extend_from_slice(&[0x41, 0xB8, tls as u8, 0, 0, 0]); // mov r8d, tls
            code.extend_from_slice(&[0x48, 0xB8]); // mov rax, imm64
            code.extend_from_slice(&CAP_NET_DIAL.to_le_bytes());
            code.extend_from_slice(&[0xFF, 0xD0]); // call rax
                                                   // write(handle, payload, payload_len)
            code.extend_from_slice(&[0x4C, 0x89, 0xE7]);
            code.extend_from_slice(&[0x48, 0xBE]);
            code.extend_from_slice(&payload_addr.to_le_bytes());
            code.extend_from_slice(&[0x48, 0xC7, 0xC2]);
            code.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            code.extend_from_slice(&[0x48, 0xB8]);
            code.extend_from_slice(&CAP_NET_WRITE.to_le_bytes());
            code.extend_from_slice(&[0xFF, 0xD0]);
            // shutdown(handle)
            code.extend_from_slice(&[0x4C, 0x89, 0xE7]);
            code.extend_from_slice(&[0x48, 0xB8]);
            code.extend_from_slice(&CAP_NET_SHUTDOWN.to_le_bytes());
            code.extend_from_slice(&[0xFF, 0xD0]);
            // alloc(16)
            code.extend_from_slice(&[0xBF]); // mov edi, imm32
            code.extend_from_slice(&16u32.to_le_bytes());
            code.extend_from_slice(&[0x48, 0xB8]);
            code.extend_from_slice(&CAP_ALLOC.to_le_bytes());
            code.extend_from_slice(&[0xFF, 0xD0]);
            code.extend_from_slice(&[0x49, 0x89, 0xC5]); // mov r13, rax
                                                         // read(handle, buf, 16)
            code.extend_from_slice(&[0x4C, 0x89, 0xE7]); // mov rdi, r12
            code.extend_from_slice(&[0x4C, 0x89, 0xEE]); // mov rsi, r13
            code.extend_from_slice(&[0x48, 0xC7, 0xC2]); // mov rdx, imm32
            code.extend_from_slice(&16u32.to_le_bytes());
            code.extend_from_slice(&[0x48, 0xB8]);
            code.extend_from_slice(&CAP_NET_READ.to_le_bytes());
            code.extend_from_slice(&[0xFF, 0xD0]);
            code.extend_from_slice(&[0x48, 0x83, 0xC4, 0x08]); // add rsp, 8
            code.extend_from_slice(&[0x41, 0x5D]); // pop r13
            code.extend_from_slice(&[0x41, 0x5C]); // pop r12
            code.extend_from_slice(&[0xC3]); // ret
            code
        };
        let mut code = emit(0, 0);
        let host_off = code.len();
        let host_addr = base + host_off as u64;
        let payload_off = (host_off + host.len() + 3) & !3;
        let payload_addr = base + payload_off as u64;
        code = emit(host_addr, payload_addr);
        code.extend_from_slice(host);
        while code.len() < payload_off {
            code.push(0x90);
        }
        code.extend_from_slice(payload);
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

/// An image whose `main(handle)` calls `au_cap_net_unsupported(handle, op,
/// op_len)` and returns the code (-11 for a named unsupported operation).
#[allow(dead_code)]
fn net_unsupported_image(op: &[u8]) -> String {
    let base: u64 = 0x1000_0000;
    #[cfg(target_arch = "aarch64")]
    let code = {
        let emit = |op_addr: u64| -> Vec<u8> {
            let mut code = Vec::new();
            a64_word(&mut code, 0xD100_43FF); // sub sp, sp, #16
            a64_word(&mut code, 0xF900_03FE); // str x30, [sp]
            a64_imm64(&mut code, 1, op_addr);
            a64_word(&mut code, a64_movz(2, op.len() as u16, 0));
            a64_imm64(&mut code, 9, CAP_NET_UNSUPPORTED);
            a64_word(&mut code, 0xD63F_0120); // blr x9
            a64_word(&mut code, 0xF940_03FE); // ldr x30, [sp]
            a64_word(&mut code, 0x9100_43FF); // add sp, sp, #16
            a64_word(&mut code, 0xD65F_03C0); // ret
            code
        };
        let mut code = emit(0);
        let op_off = code.len();
        let op_addr = base + op_off as u64;
        code = emit(op_addr);
        code.extend_from_slice(op);
        code
    };
    #[cfg(target_arch = "x86_64")]
    let code = {
        let emit = |op_addr: u64| -> Vec<u8> {
            let mut code = Vec::new();
            code.extend_from_slice(&[0x48, 0x83, 0xEC, 0x08]); // sub rsp, 8
            code.extend_from_slice(&[0x48, 0xBE]); // mov rsi, imm64
            code.extend_from_slice(&op_addr.to_le_bytes());
            code.extend_from_slice(&[0x48, 0xC7, 0xC2]); // mov rdx, imm32
            code.extend_from_slice(&(op.len() as u32).to_le_bytes());
            code.extend_from_slice(&[0x48, 0xB8]); // mov rax, imm64
            code.extend_from_slice(&CAP_NET_UNSUPPORTED.to_le_bytes());
            code.extend_from_slice(&[0xFF, 0xD0]); // call rax
            code.extend_from_slice(&[0x48, 0x83, 0xC4, 0x08, 0xC3]); // add rsp, 8; ret
            code
        };
        let mut code = emit(0);
        let op_off = code.len();
        let op_addr = base + op_off as u64;
        code = emit(op_addr);
        code.extend_from_slice(op);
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

#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
fn run_network_exchange(root_name: &str, extra: &[&str]) -> (bool, String, String) {
    let root = scratch(root_name);
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("create the granted root");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    listener
        .set_nonblocking(true)
        .expect("nonblocking listener");
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || -> Result<(), String> {
        use std::io::{Read, Write};
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let (mut stream, _) = loop {
            match listener.accept() {
                Ok(pair) => break pair,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    if std::time::Instant::now() >= deadline {
                        return Err("no connection arrived".to_string());
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(e) => return Err(format!("accept failed: {e}")),
            }
        };
        stream.set_nonblocking(false).ok();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(3)))
            .ok();
        // The guest half-closes after its write, so the request ends at EOF.
        let mut request = Vec::new();
        let mut chunk = [0u8; 16];
        loop {
            let n = stream
                .read(&mut chunk)
                .map_err(|e| format!("read request: {e}"))?;
            if n == 0 {
                break;
            }
            request.extend_from_slice(&chunk[..n]);
        }
        if request != b"ping" {
            return Err(format!("unexpected request: {request:?}"));
        }
        stream
            .write_all(b"pong")
            .map_err(|e| format!("write reply: {e}"))?;
        Ok(())
    });
    let image = net_exchange_image(b"127.0.0.1", b"ping", port, false);
    let endpoint = format!("127.0.0.1:{port}");
    let dial = format!("{CAP_NET_DIAL:#x}");
    let write = format!("{CAP_NET_WRITE:#x}");
    let read = format!("{CAP_NET_READ:#x}");
    let alloc = format!("{CAP_ALLOC:#x}");
    let shutdown = format!("{CAP_NET_SHUTDOWN:#x}");
    let mut args: Vec<&str> = vec![
        "--cap-net-endpoint",
        &endpoint,
        "--cap-net-range",
        "127.0.0.1/32",
        "--cap-net-dial",
        &dial,
        "--cap-net-write",
        &write,
        "--cap-net-shutdown",
        &shutdown,
        "--cap-net-read",
        &read,
        "--alloc",
        &alloc,
    ];
    args.extend_from_slice(extra);
    let result = run_verb(&root, &args, &image);
    server.join().expect("server thread").expect("server side");
    result
}

#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
#[test]
fn a_guest_dials_writes_and_reads_through_the_host_network_capability() {
    let (ok, stdout, stderr) = run_network_exchange("cap-net-root", &[]);
    assert!(ok, "the network exchange failed: {stderr}");
    assert!(
        stdout.contains("x0=4"),
        "the guest did not read the 4-byte reply: {stdout:?}"
    );
}

#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
#[test]
fn the_os_sandbox_option_keeps_a_granted_network_exchange_working() {
    if !austral_cranelift_bridge::sandbox::supported() {
        eprintln!(
            "SKIP (explained gap, not a pass): this host grants no unprivileged user namespace"
        );
        return;
    }
    let (ok, stdout, stderr) = run_network_exchange("cap-net-os-sandbox-root", &["--os-sandbox"]);
    assert!(ok, "the OS-sandboxed network exchange failed: {stderr}");
    assert!(
        stdout.contains("x0=4") && stdout.contains("sandbox=os"),
        "the confined guest did not read the 4-byte reply: {stdout:?}"
    );
}

#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
#[test]
fn a_dial_outside_the_network_grant_is_refused() {
    let root = scratch("cap-net-denied-root");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("create the granted root");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().unwrap().port();
    let other = if port == u16::MAX { 1 } else { port + 1 };
    let image = net_exchange_image(b"127.0.0.1", b"ping", port, false);
    let endpoint = format!("127.0.0.1:{other}");
    let dial = format!("{CAP_NET_DIAL:#x}");
    let write = format!("{CAP_NET_WRITE:#x}");
    let read = format!("{CAP_NET_READ:#x}");
    let alloc = format!("{CAP_ALLOC:#x}");
    let shutdown = format!("{CAP_NET_SHUTDOWN:#x}");
    let (ok, stdout, stderr) = run_verb(
        &root,
        &[
            "--cap-net-endpoint",
            &endpoint,
            "--cap-net-range",
            "127.0.0.1/32",
            "--cap-net-dial",
            &dial,
            "--cap-net-write",
            &write,
            "--cap-net-shutdown",
            &shutdown,
            "--cap-net-read",
            &read,
            "--alloc",
            &alloc,
        ],
        &image,
    );
    assert!(ok, "the worker itself must not fail: {stderr}");
    assert!(
        stdout.contains("x0=-1"),
        "a dial outside the grant was accepted: {stdout:?}"
    );
    drop(listener);
}

#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
#[test]
fn network_verbs_without_a_policy_are_refused() {
    let root = scratch("cap-net-no-policy-root");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("create the granted root");
    let image = net_exchange_image(b"127.0.0.1", b"ping", 9, false);
    let dial = format!("{CAP_NET_DIAL:#x}");
    let write = format!("{CAP_NET_WRITE:#x}");
    let read = format!("{CAP_NET_READ:#x}");
    let alloc = format!("{CAP_ALLOC:#x}");
    let shutdown = format!("{CAP_NET_SHUTDOWN:#x}");
    let (ok, stdout, stderr) = run_verb(
        &root,
        &[
            "--cap-net-dial",
            &dial,
            "--cap-net-write",
            &write,
            "--cap-net-shutdown",
            &shutdown,
            "--cap-net-read",
            &read,
            "--alloc",
            &alloc,
        ],
        &image,
    );
    assert!(ok, "the worker itself must not fail: {stderr}");
    assert!(
        stdout.contains("x0=-1"),
        "a network verb without a policy was accepted: {stdout:?}"
    );
}

#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
#[test]
fn an_unsupported_network_operation_is_named() {
    let root = scratch("cap-net-unsupported-root");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("create the granted root");
    let image = net_unsupported_image(b"udp");
    let unsupported = format!("{CAP_NET_UNSUPPORTED:#x}");
    let (ok, stdout, stderr) = run_verb(
        &root,
        &[
            "--cap-net-endpoint",
            "127.0.0.1:9",
            "--cap-net-range",
            "127.0.0.1/32",
            "--cap-net-unsupported",
            &unsupported,
        ],
        &image,
    );
    assert!(ok, "the worker itself must not fail: {stderr}");
    assert!(
        stdout.contains("x0=-11"),
        "udp was not named as unsupported: {stdout:?}"
    );
}

// ── mTLS client identity (U26: --cap-net-client-cert/--cap-net-client-key) ──

/// A test CA plus a server certificate for `127.0.0.1` and a client
/// certificate signed by that CA, valid 2020-01-01..2048-01-01. The guest and
/// server never leave loopback; the fixture exists only for this test.
const MTLS_CA_PEM: &str = "-----BEGIN CERTIFICATE-----\n\
MIIBezCCASCgAwIBAgIUCo02E2v6uyFlWds8iOqzX5ve+fYwCgYIKoZIzj0EAwIw\n\
GzEZMBcGA1UEAwwQYXZtLW10bHMtdGVzdC1jYTAeFw0yNjEyMTgyMzA4NDlaFw00\n\
ODExMTIyMzA4NDlaMBsxGTAXBgNVBAMMEGF2bS1tdGxzLXRlc3QtY2EwWTATBgcq\n\
hkjOPQIBBggqhkjOPQMBBwNCAAQ61xAx8TEan3Edo+TUBnfaLqIKJujY2zukXFRx\n\
lsyOHdqVxGMkWNbD+MO86FVVnvP0YZ17D1dV24JNjLA67FPyo0IwQDAPBgNVHRMB\n\
Af8EBTADAQH/MA4GA1UdDwEB/wQEAwIBBjAdBgNVHQ4EFgQUmRrrLtQhbaflTnF9\n\
mlC+C3FAu+4wCgYIKoZIzj0EAwIDSQAwRgIhANPdyEbNEn+dNshWLdJjfOip5Yu9\n\
Yp1xPvbuFFo5JNLDAiEAnoUwLdtYjAMhTmvSzVMiOw/1B/9kCgHQneWROtMHEXA=\n\
-----END CERTIFICATE-----\n";
const MTLS_SERVER_PEM: &str = "-----BEGIN CERTIFICATE-----\n\
MIIBozCCAUqgAwIBAgICIAAwCgYIKoZIzj0EAwIwGzEZMBcGA1UEAwwQYXZtLW10\n\
bHMtdGVzdC1jYTAeFw0yMDAxMDEwMDAwMDBaFw00ODAxMDEwMDAwMDBaMBQxEjAQ\n\
BgNVBAMMCTEyNy4wLjAuMTBZMBMGByqGSM49AgEGCCqGSM49AwEHA0IABDJ1Iep8\n\
uUSt84X2iOwm62QHsboByu1zds7Cc/LRK4ZgoYOYDOdzWalkL+4DonEH+xiXjTz/\n\
1P2oMrX7iprG74OjgYQwgYEwCQYDVR0TBAIwADAOBgNVHQ8BAf8EBAMCB4AwEwYD\n\
VR0lBAwwCgYIKwYBBQUHAwEwDwYDVR0RBAgwBocEfwAAATAfBgNVHSMEGDAWgBSZ\n\
Gusu1CFtp+VOcX2aUL4LcUC77jAdBgNVHQ4EFgQUfLm8ygLMWSBpegt9iK6llIcM\n\
kv4wCgYIKoZIzj0EAwIDRwAwRAIgI8SJt4PxY6MIpGVzDAk/OSHAEatP7FlvsdZp\n\
l1l3uw0CIHn13uz0RHwDAgyhsUHPnxpOZCTWTOze8J0cqhrTOwLT\n\
-----END CERTIFICATE-----\n";
const MTLS_SERVER_KEY: &str = "-----BEGIN PRIVATE KEY-----\n\
MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgW9Btrc7qVzPLQs/V\n\
tmtP2DBgqrYZiOkYiE3p2AbKPIGhRANCAAQydSHqfLlErfOF9ojsJutkB7G6Acrt\n\
c3bOwnPy0SuGYKGDmAznc1mpZC/uA6JxB/sYl408/9T9qDK1+4qaxu+D\n\
-----END PRIVATE KEY-----\n";
const MTLS_CLIENT_PEM: &str = "-----BEGIN CERTIFICATE-----\n\
MIIBnDCCAUKgAwIBAgICMAAwCgYIKoZIzj0EAwIwGzEZMBcGA1UEAwwQYXZtLW10\n\
bHMtdGVzdC1jYTAeFw0yMDAxMDEwMDAwMDBaFw00ODAxMDEwMDAwMDBaMB8xHTAb\n\
BgNVBAMMFGF2bS1tdGxzLXRlc3QtY2xpZW50MFkwEwYHKoZIzj0CAQYIKoZIzj0D\n\
AQcDQgAE8V4i+V1d24CbqoLy16u8vzMyTphcEb/gVeW1HErloeiA9vJRrjZCTaYa\n\
saBvJqQGXziI0Ux6O5mIAr1ao3X60aNyMHAwCQYDVR0TBAIwADAOBgNVHQ8BAf8E\n\
BAMCB4AwEwYDVR0lBAwwCgYIKwYBBQUHAwIwHwYDVR0jBBgwFoAUmRrrLtQhbafl\n\
TnF9mlC+C3FAu+4wHQYDVR0OBBYEFIowP6aoSuyC7PS3RzaF5OPaR+ZGMAoGCCqG\n\
SM49BAMCA0gAMEUCICovPI7XUJr7crijsYrc2AfKKE+hYLU88a3arA6jUY1FAiEA\n\
9iVMj7dfqQbXtRvLs3M0gWjDT3VF5VDb8M0MNScjZ2g=\n\
-----END CERTIFICATE-----\n";
const MTLS_CLIENT_KEY: &str = "-----BEGIN PRIVATE KEY-----\n\
MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgB1wEzrqgvNAlCkj9\n\
w5MhcBJAjf/9a8im1I6Z3P6zbU+hRANCAATxXiL5XV3bgJuqgvLXq7y/MzJOmFwR\n\
v+BV5bUcSuWh6ID28lGuNkJNphqxoG8mpAZfOIjRTHo7mYgCvVqjdfrR\n\
-----END PRIVATE KEY-----\n";

#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
#[test]
fn a_guest_dials_with_a_client_identity_through_mtls() {
    use austral_cranelift_bridge::netstd_mod::{pem_blocks, private_key_from_pem};
    use std::io::{Read, Write};
    use std::sync::Arc;

    let root = scratch("cap-mtls-root");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("create the granted root");
    let files = scratch("cap-mtls-files");
    let _ = std::fs::remove_dir_all(&files);
    std::fs::create_dir_all(&files).expect("create the identity dir");
    let ca_file = files.join("ca.pem");
    let cert_file = files.join("client.pem");
    let key_file = files.join("client.key");
    std::fs::write(&ca_file, MTLS_CA_PEM).unwrap();
    std::fs::write(&cert_file, MTLS_CLIENT_PEM).unwrap();
    std::fs::write(&key_file, MTLS_CLIENT_KEY).unwrap();

    let ca_der = pem_blocks(MTLS_CA_PEM.as_bytes(), "CERTIFICATE").unwrap();
    let server_cert = pem_blocks(MTLS_SERVER_PEM.as_bytes(), "CERTIFICATE").unwrap();
    let server_key = private_key_from_pem(MTLS_SERVER_KEY.as_bytes()).unwrap();

    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut roots = rustls::RootCertStore::empty();
    for der in &ca_der {
        roots
            .add(rustls::pki_types::CertificateDer::from(der.clone()))
            .expect("add test CA");
    }
    let verifier = rustls::server::WebPkiClientVerifier::builder_with_provider(
        Arc::new(roots),
        provider.clone(),
    )
    .build()
    .expect("client-cert verifier");
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_client_cert_verifier(verifier)
        .with_single_cert(
            server_cert
                .iter()
                .cloned()
                .map(rustls::pki_types::CertificateDer::from)
                .collect(),
            rustls::pki_types::PrivateKeyDer::Pkcs8(rustls::pki_types::PrivatePkcs8KeyDer::from(
                server_key,
            )),
        )
        .expect("server config");
    let config = Arc::new(config);

    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    listener
        .set_nonblocking(true)
        .expect("nonblocking listener");
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || -> Result<(), String> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let (stream, _) = loop {
            match listener.accept() {
                Ok(pair) => break pair,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    if std::time::Instant::now() >= deadline {
                        return Err("no connection arrived".to_string());
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(e) => return Err(format!("accept failed: {e}")),
            }
        };
        stream.set_nonblocking(false).ok();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(3)))
            .ok();
        let conn =
            rustls::ServerConnection::new(config).map_err(|e| format!("server connection: {e}"))?;
        let mut tls = rustls::StreamOwned::new(conn, stream);
        // The guest half-closes with a TLS `close_notify`, so the request ends
        // at a clean end of stream.
        let mut request = Vec::new();
        let mut chunk = [0u8; 16];
        loop {
            let n = tls
                .read(&mut chunk)
                .map_err(|e| format!("TLS request read (handshake or client cert): {e}"))?;
            if n == 0 {
                break;
            }
            request.extend_from_slice(&chunk[..n]);
        }
        if request != b"ping" {
            return Err(format!("unexpected request: {request:?}"));
        }
        tls.write_all(b"pong")
            .map_err(|e| format!("TLS reply write: {e}"))?;
        tls.flush().map_err(|e| format!("TLS reply flush: {e}"))?;
        Ok(())
    });

    let image = net_exchange_image(b"127.0.0.1", b"ping", port, true);
    let endpoint = format!("127.0.0.1:{port}");
    let dial = format!("{CAP_NET_DIAL:#x}");
    let write = format!("{CAP_NET_WRITE:#x}");
    let read = format!("{CAP_NET_READ:#x}");
    let alloc = format!("{CAP_ALLOC:#x}");
    let shutdown = format!("{CAP_NET_SHUTDOWN:#x}");
    let (ok, stdout, stderr) = run_verb(
        &root,
        &[
            "--cap-net-endpoint",
            &endpoint,
            "--cap-net-range",
            "127.0.0.1/32",
            "--cap-net-ca",
            &ca_file.display().to_string(),
            "--cap-net-client-cert",
            &cert_file.display().to_string(),
            "--cap-net-client-key",
            &key_file.display().to_string(),
            "--cap-net-dial",
            &dial,
            "--cap-net-write",
            &write,
            "--cap-net-shutdown",
            &shutdown,
            "--cap-net-read",
            &read,
            "--alloc",
            &alloc,
        ],
        &image,
    );
    let server_result = server.join().expect("server thread");
    assert!(
        ok,
        "the mTLS exchange failed: {stderr}\nstdout: {stdout}\nserver: {server_result:?}"
    );
    assert!(
        server_result.is_ok(),
        "server side: {server_result:?}; worker ok={ok} stdout={stdout:?} stderr={stderr:?}"
    );
    assert!(
        stdout.contains("x0=4"),
        "the guest did not read the 4-byte TLS reply: {stdout:?}"
    );
}

#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
#[test]
fn a_client_identity_flag_pair_is_required() {
    let root = scratch("cap-mtls-pair-root");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("create the granted root");
    let files = scratch("cap-mtls-pair-files");
    let _ = std::fs::remove_dir_all(&files);
    std::fs::create_dir_all(&files).expect("create the identity dir");
    let ca_file = files.join("ca.pem");
    let cert_file = files.join("client.pem");
    std::fs::write(&ca_file, MTLS_CA_PEM).unwrap();
    std::fs::write(&cert_file, MTLS_CLIENT_PEM).unwrap();

    let image = net_exchange_image(b"127.0.0.1", b"ping", 9, true);
    let (ok, _stdout, stderr) = run_verb(
        &root,
        &[
            "--cap-net-endpoint",
            "127.0.0.1:9",
            "--cap-net-range",
            "127.0.0.1/32",
            "--cap-net-ca",
            &ca_file.display().to_string(),
            "--cap-net-client-cert",
            &cert_file.display().to_string(),
        ],
        &image,
    );
    assert!(!ok, "a lone --cap-net-client-cert was accepted");
    assert!(
        stderr.contains("must be given together"),
        "the pairing refusal was not named: {stderr}"
    );
}

#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
#[test]
fn a_client_identity_without_a_trust_anchor_is_refused() {
    let root = scratch("cap-mtls-anchor-root");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("create the granted root");
    let files = scratch("cap-mtls-anchor-files");
    let _ = std::fs::remove_dir_all(&files);
    std::fs::create_dir_all(&files).expect("create the identity dir");
    let cert_file = files.join("client.pem");
    let key_file = files.join("client.key");
    std::fs::write(&cert_file, MTLS_CLIENT_PEM).unwrap();
    std::fs::write(&key_file, MTLS_CLIENT_KEY).unwrap();

    let image = net_exchange_image(b"127.0.0.1", b"ping", 9, true);
    let (ok, _stdout, stderr) = run_verb(
        &root,
        &[
            "--cap-net-endpoint",
            "127.0.0.1:9",
            "--cap-net-range",
            "127.0.0.1/32",
            "--cap-net-client-cert",
            &cert_file.display().to_string(),
            "--cap-net-client-key",
            &key_file.display().to_string(),
        ],
        &image,
    );
    assert!(!ok, "a client identity without --cap-net-ca was accepted");
    assert!(
        stderr.contains("trust anchor"),
        "the missing-anchor refusal was not named: {stderr}"
    );
}

#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
#[test]
fn client_identity_flags_without_an_endpoint_are_refused() {
    let root = scratch("cap-mtls-endpoint-root");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("create the granted root");
    let image = net_exchange_image(b"127.0.0.1", b"ping", 9, true);
    let (ok, _stdout, stderr) = run_verb(
        &root,
        &[
            "--cap-net-client-cert",
            "/tmp/client.pem",
            "--cap-net-client-key",
            "/tmp/client.key",
        ],
        &image,
    );
    assert!(
        !ok,
        "client identity flags without an endpoint were accepted"
    );
    assert!(
        stderr.contains("need --cap-net-endpoint"),
        "the missing-endpoint refusal was not named: {stderr}"
    );
}
