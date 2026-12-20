//! L7's exec'd worker (`plan_lfi.md`): one module entry in a fresh image.
//!
//! The host spawns this binary with `[limits] isolate = "process"` instead of
//! forking. Nothing of the host's address space survives the `exec`: the
//! worker receives the arena as a memfd, maps it at the address the host's
//! clamp already names, reads the module's CPS bytes from another memfd,
//! compiles them itself and writes `(result, used)` back over a pipe.
//!
//! Exit statuses are the contract with `isolation::call_exec`: `0` means the
//! 16-byte result was written, `70` a refused arena mapping (`LFI-7004`), `71`
//! a refused compile or entry (`LFI-7003`). Anything else reaches the host as
//! "the worker exited with status N before returning a result", and a worker
//! the kernel killed (SIGABRT from `std::process::abort`, or a fault) as "the
//! worker was killed by signal N" -- it has no exit status to report.
//!
//! # The cell image mode (`--image`)
//!
//! `plan_lfi.md` L7 links `.avm` cells in `avm-exec` and hands the relocated
//! image to an executor program; until now that program was an example
//! (`examples/nix-pkg/exec-image*.rs`). With `--image PATH` this same worker
//! is that executor: it maps the image's text (and every provider's text) at
//! the base the linker recorded, calls the declared entry with the CPS
//! one-word ABI, and prints `entry=… x0=… f64_bits=…`. `avm-pkg load --exec
//! cps_worker` therefore runs a linked cell through the same binary that runs
//! an isolated CPS module — the executor half of the U26 cell path. The
//! linkage itself stays in `avm-exec` (the bridge does not depend on it by
//! design).
//!
//! ## Capability handles
//!
//! `--cap-root DIR` (repeatable) opens a directory once through
//! `capstd_mod::InstanceCaps` with `read,list` rights; `--cap-rights RIGHTS`
//! (repeatable, paired with `--cap-root` in order) replaces that default for
//! the matching root with a comma-separated list such as `read,write,create`.
//! The entry receives the roots' **indices** as its first arguments — never a
//! path and never a raw descriptor — followed by any `--arg` values.
//! `--cap-read ADDR` installs a trampoline at the fixed address the loader was
//! told (`--resolve`), so the guest can redeem a handle only by calling the
//! host: `(handle, name_ptr, name_len) -> byte length`, with the name
//! range-checked inside the image the worker mapped and the read performed by
//! the capability set (owner, rights and revocation checks included).
//! `--cap-write ADDR` installs `(handle, name_ptr, name_len, data_ptr,
//! data_len) -> bytes written`; `--cap-list ADDR` installs `(handle, name_ptr,
//! name_len, out_ptr, out_cap) -> bytes written` (newline-separated names);
//! `--cap-stat ADDR` installs `(handle, name_ptr, name_len, out_ptr) -> 0`
//! writing `size` and `kind` as two little-endian `u64` words (kind 1 = file,
//! 2 = directory, 3 = other). `--cap-delete ADDR` installs `(handle, name_ptr,
//! name_len) -> 0` and `--cap-rename ADDR` installs `(handle, from_ptr,
//! from_len, to_ptr, to_len) -> 0`; a refusal is -1. Output buffers must be
//! host allocations from `--alloc`, never the read-only image. This is the
//! WASI-shaped handoff: authority stays in the host table; the guest holds an
//! index.
//!
//! Network verbs need a policy, so there is no ambient socket:
//! `--cap-net-endpoint HOST:PORT` (repeatable), `--cap-net-range CIDR`
//! (repeatable), `--cap-net-ca FILE`, `--cap-net-timeout MS` (default 5000) and
//! the optional mTLS client identity `--cap-net-client-cert FILE` +
//! `--cap-net-client-key FILE` (both or neither; needs `--cap-net-ca`) build a
//! `netstd_mod::NetPolicy` for the roots. Without `--cap-net-endpoint` no
//! policy is issued. `--cap-net-dial ADDR` installs `(handle, host_ptr,
//! host_len, port, tls) -> 0`; `--cap-net-write ADDR` installs `(handle,
//! data_ptr, data_len) -> bytes written`; `--cap-net-read ADDR` installs
//! `(handle, out_ptr, out_cap) -> bytes read` (0 = EOF, output in a host
//! allocation); `--cap-net-shutdown ADDR` installs `(handle) -> 0`;
//! `--cap-net-unsupported ADDR` installs `(handle, op_ptr, op_len) -> -11` for
//! an unsupported operation (UDP, listen, raw) and -1 for any other refusal.
//! The handle is the root index, as for the filesystem verbs.
//!
//! ## Optional OS sandbox
//!
//! `--os-sandbox` re-execs this worker through
//! `austral_cranelift_bridge::sandbox` (user/network/IPC namespaces,
//! `no_new_privs`, the seccomp deny-list and Landlock), inheriting the worker's
//! descriptors so the image/CPS/arena/result handoff is unchanged. The child
//! sees only the worker binary, the standard runtime directories, the `--image`
//! file's directory, the `--cap-root` directories, and the network identity
//! files. A root granted write/create/delete/rename is the only writable
//! directory. The profile is uniform over the `--image` and L7 modes; an empty
//! network namespace means the guest network verbs need no ambient socket and
//! fail when no endpoint is reachable. L7's parent enables the flag with
//! `AUSTRALVM_CPS_WORKER_OS_SANDBOX=1` (`isolation::call_exec`). The explicit
//! flag refuses to run unconfined when the host grants no user namespace.
//!
//! ## Optional VM sandbox
//!
//! `--vm-sandbox WRAPPER` re-execs the worker through an operator-supplied
//! hypervisor launcher command as `<WRAPPER> <worker-exe> [worker args...]`,
//! with `AVM_VM_SANDBOX_ACTIVE=1`. The wrapper must run that command inside the
//! VM guest and preserve descriptors 0..5, so the image/CPS/arena/result
//! handoff is unchanged. The flag strips its own pair from the forwarded args;
//! a launch failure or a non-zero guest exit refuses with `LFI-7007`, never an
//! unconfined fallback. L7's parent enables it with
//! `AUSTRALVM_CPS_WORKER_VM_WRAPPER` (`isolation::call_exec`). No VMM launcher
//! ships in this tree (cloud-hypervisor needs a guest image and KVM), so this
//! is the host-side extension point, not a claim that a VM is present.
//!
//! `--cap-name TEXT` (repeatable) allocates `TEXT` on the host and passes
//! `(pointer, length)` to the entry after the root indices. It exists for a
//! caller that has no `.rodata` of its own; a cell that carries a data region
//! (version 3) can name a file with its own string literal, and the name check
//! admits the cell's data bytes because they are part of the mapped text. The
//! pointer is in the host ranges (or the image) the name check admits, and
//! nowhere else.
//!
//! ## BTI is probed, then claimed honestly
//!
//! `PROT_BTI` needs both a padded entry and a host that supports it. When an
//! image requests BTI, the worker probes `/proc/cpuinfo` for the `bti` feature
//! and, if the host cannot enforce it, maps the text without `PROT_BTI` and
//! reports `bti=off (requested but unavailable: <reason>)`. A kernel that
//! refuses the mapping after the probe says supported degrades the same way and
//! reports the kernel's error. The refusal is not silently swallowed: the
//! report says why the protection is absent.

use std::io::Read;
use std::os::fd::FromRawFd;

/// Parse one `--flag` value; every flag is required exactly once.
fn flag(args: &[String], name: &str) -> Result<String, String> {
    let mut found = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == &format!("--{name}") {
            if found.is_some() {
                return Err(format!("LFI-7003: --{name} given twice"));
            }
            found = iter
                .next()
                .ok_or_else(|| format!("LFI-7003: --{name} needs a value"))?
                .clone()
                .into();
        }
    }
    found.ok_or_else(|| format!("LFI-7003: missing --{name}"))
}

fn repeated(args: &[String], name: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == &format!("--{name}") {
            if let Some(value) = iter.next() {
                out.push(value.clone());
            }
        }
    }
    out
}

fn number<T: std::str::FromStr>(args: &[String], name: &str) -> Result<T, String> {
    let raw = flag(args, name)?;
    raw.parse::<T>()
        .map_err(|_| format!("LFI-7003: --{name} '{raw}' is not a number"))
}

/// Like [`flag`], but a missing flag is `None` rather than an error: `--image`
/// selects a mode, so its absence means the CPS mode below.
fn optional_flag(args: &[String], name: &str) -> Option<String> {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == &format!("--{name}") {
            return iter.next().cloned();
        }
    }
    None
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        // 70/71 are the two refusals the parent words differently; everything
        // else is a crash and reaches it as "exited with status N".
        let code = if error.starts_with("LFI-7004") {
            70
        } else {
            71
        };
        std::process::exit(code);
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--vm-sandbox")
        && std::env::var("AVM_VM_SANDBOX_ACTIVE").ok().as_deref() != Some("1")
    {
        let wrapper = flag(&args, "vm-sandbox")?;
        return run_vm_sandboxed(&args, &wrapper);
    }
    if args.iter().any(|a| a == "--os-sandbox")
        && std::env::var("AVM_OS_SANDBOX_ACTIVE").ok().as_deref() != Some("1")
    {
        return run_os_sandboxed(&args);
    }
    if let Some(image) = optional_flag(&args, "image") {
        return run_image(&args, &image);
    }
    let base: u64 = number(&args, "base")?;
    let len: usize = number(&args, "len")?;
    let used: usize = number(&args, "used")?;
    let fuel: i64 = number(&args, "fuel")?;
    let entry = flag(&args, "entry")?;
    let call_args: Vec<i64> = repeated(&args, "arg")
        .iter()
        .map(|raw| {
            raw.parse::<i64>()
                .map_err(|_| format!("LFI-7003: --arg '{raw}' is not an integer"))
        })
        .collect::<Result<_, _>>()?;

    // Descriptor numbers are the handoff contract with `isolation::call_exec`.
    const CPS_FD: i32 = 3;
    const ARENA_FD: i32 = 4;
    const RESULT_FD: i32 = 5;

    // The arena first: the clamp's base is baked into the CLIF at emission, so
    // the mapping has to exist before the compile below.
    let arena_fd = unsafe { std::os::fd::OwnedFd::from_raw_fd(ARENA_FD) };
    austral_cranelift_bridge::cps::install_arena_from_fd(
        std::os::fd::AsRawFd::as_raw_fd(&arena_fd),
        base,
        len,
        used,
    )?;

    let mut cps = Vec::new();
    {
        let mut cps_file = unsafe { std::fs::File::from_raw_fd(CPS_FD) };
        cps_file
            .read_to_end(&mut cps)
            .map_err(|e| format!("LFI-7003: cannot read the CPS image: {e}"))?;
    }

    let (result, reached) =
        austral_cranelift_bridge::module::run_guest_in_arena(&cps, &entry, base, &call_args, fuel)?;

    let payload = [result as u64, reached as u64];
    let bytes = unsafe {
        std::slice::from_raw_parts(
            payload.as_ptr().cast::<u8>(),
            std::mem::size_of_val(&payload),
        )
    };
    let mut written = 0;
    while written < bytes.len() {
        let n = unsafe {
            libc::write(
                RESULT_FD,
                bytes[written..].as_ptr().cast::<libc::c_void>(),
                bytes.len() - written,
            )
        };
        if n <= 0 {
            return Err("LFI-7003: cannot write the result to the host".to_string());
        }
        written += n as usize;
    }
    Ok(())
}

/// Push `path` onto `list` once, resolved when it exists so two spellings of
/// one directory do not become two Landlock rules.
fn push_sandbox_dir(list: &mut Vec<std::path::PathBuf>, path: std::path::PathBuf) {
    let resolved = std::fs::canonicalize(&path).unwrap_or(path);
    if !list.contains(&resolved) {
        list.push(resolved);
    }
}

/// The confinement profile for `--os-sandbox`, derived from the same flags the
/// worker itself parses. Writable directories exist only for capability roots
/// whose granted rights include a mutating operation; every other input is
/// readable, never writable.
fn os_sandbox_profile(
    args: &[String],
) -> Result<austral_cranelift_bridge::sandbox::SandboxProfile, String> {
    use austral_cranelift_bridge::capstd_mod::caps::FsRights;
    let mut writable = Vec::new();
    let mut readable = Vec::new();
    let roots = repeated(args, "cap-root");
    let rights_args = repeated(args, "cap-rights");
    for (index, root) in roots.iter().enumerate() {
        let rights = match rights_args.get(index) {
            Some(text) => FsRights::parse(text)
                .map_err(|e| format!("LFI-7003: --cap-rights {text:?}: {e}"))?,
            None => FsRights::READ.union(FsRights::LIST),
        };
        let may_write = rights.contains(FsRights::WRITE)
            || rights.contains(FsRights::CREATE)
            || rights.contains(FsRights::DELETE)
            || rights.contains(FsRights::RENAME);
        if may_write {
            push_sandbox_dir(&mut writable, std::path::PathBuf::from(root));
        } else {
            push_sandbox_dir(&mut readable, std::path::PathBuf::from(root));
        }
    }
    for name in ["cap-net-ca", "cap-net-client-cert", "cap-net-client-key"] {
        if let Some(path) = optional_flag(args, name) {
            let path = std::path::Path::new(&path);
            let parent = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| std::path::Path::new("."));
            push_sandbox_dir(&mut readable, parent.to_path_buf());
        }
    }
    if let Some(path) = optional_flag(args, "image") {
        // avm-pkg hands the image as `/dev/fd/<memfd>`; the descriptor needs no
        // directory grant, and `/dev`/`/proc` are already below. A real path
        // needs its directory so Landlock lets the read through.
        if !path.starts_with("/dev/fd/") {
            let path = std::path::Path::new(&path);
            if let Some(parent) = path.parent() {
                push_sandbox_dir(&mut readable, parent.to_path_buf());
            }
        }
    }
    for dir in [
        "/lib",
        "/lib64",
        "/usr/lib",
        "/usr/lib64",
        "/etc",
        "/nix/store",
        "/run/current-system",
        "/proc",
        "/dev",
    ] {
        push_sandbox_dir(&mut readable, std::path::PathBuf::from(dir));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Ok(real) = std::fs::canonicalize(&exe) {
            if let Some(parent) = real.parent() {
                push_sandbox_dir(&mut readable, parent.to_path_buf());
            }
        }
    }
    // A worker with an explicitly granted network policy keeps the host
    // network namespace; `NetPolicy` still gates every dial. Without a grant
    // the empty network namespace stays in place.
    let share_network = !repeated(args, "cap-net-endpoint").is_empty();
    Ok(austral_cranelift_bridge::sandbox::SandboxProfile {
        writable_dirs: writable,
        readable_dirs: readable,
        memory_max_bytes: None,
        share_network,
    })
}

/// Re-exec this worker through the operator's hypervisor wrapper, removing the
/// `--vm-sandbox WRAPPER` pair from the forwarded arguments and marking the
/// child as VM-confined so it does not wrap itself again.
fn run_vm_sandboxed(args: &[String], wrapper: &str) -> Result<(), String> {
    let exe = std::env::current_exe()
        .map_err(|e| format!("LFI-7007: --vm-sandbox cannot resolve the worker path: {e}"))?;
    let mut command = std::process::Command::new(wrapper);
    command.arg(&exe);
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--vm-sandbox" {
            let _ = iter.next();
            continue;
        }
        command.arg(arg);
    }
    command.env("AVM_VM_SANDBOX_ACTIVE", "1");
    let status = command.status().map_err(|e| {
        format!("LFI-7007: --vm-sandbox cannot start the hypervisor wrapper '{wrapper}': {e}")
    })?;
    use std::os::unix::process::ExitStatusExt;
    match status.code() {
        Some(0) => Ok(()),
        Some(70) => Err("LFI-7004: the VM-wrapped worker refused the arena mapping".into()),
        Some(code) => Err(format!(
            "LFI-7007: the VM-wrapped worker exited with status {code}"
        )),
        None => Err(format!(
            "LFI-7007: the VM-wrapped worker was killed by signal {}",
            status.signal().unwrap_or(0)
        )),
    }
}

/// Re-exec this worker under `sandbox.rs`'s user/net/IPC namespace, seccomp and
/// Landlock profile, then propagate the confined child's outcome.
fn run_os_sandboxed(args: &[String]) -> Result<(), String> {
    if !austral_cranelift_bridge::sandbox::supported() {
        return Err(
            "LFI-7003: --os-sandbox needs unprivileged user namespaces with their capabilities and Landlock, which this host refuses"
                .into(),
        );
    }
    let exe = std::env::current_exe()
        .map_err(|e| format!("LFI-7003: --os-sandbox cannot resolve the worker path: {e}"))?;
    let profile = os_sandbox_profile(args)?;
    let mut command = austral_cranelift_bridge::sandbox::sandboxed_command_with_io(&exe, &profile);
    command.args(args);
    command.env("AVM_OS_SANDBOX_ACTIVE", "1");
    let status = command
        .status()
        .map_err(|e| format!("LFI-7003: cannot start the OS-sandboxed worker: {e}"))?;
    use std::os::unix::process::ExitStatusExt;
    match status.code() {
        Some(0) => Ok(()),
        Some(70) => Err("LFI-7004: the OS-sandboxed worker refused the arena mapping".into()),
        Some(code) => Err(format!(
            "LFI-7003: the OS-sandboxed worker exited with status {code}"
        )),
        None => Err(format!(
            "LFI-7003: the OS-sandboxed worker was killed by signal {}",
            status.signal().unwrap_or(0)
        )),
    }
}

// ── the cell image mode ─────────────────────────────────────────────────

const PAGE: u64 = 4096;
/// Linux `PROT_BTI` (asm-generic). Mapping it requires a padded entry.
const PROT_BTI: i32 = 0x10;
/// `bti c`, little-endian.
const BTI_C: [u8; 4] = [0x5f, 0x24, 0x03, 0xd5];

fn hex_bytes(raw: &str) -> Result<Vec<u8>, String> {
    if !raw.len().is_multiple_of(2) {
        return Err("LFI-7003: the image text has an odd number of hex digits".into());
    }
    raw.as_bytes()
        .chunks(2)
        .map(|pair| {
            let nib = |c: u8| -> Result<u8, String> {
                match c {
                    b'0'..=b'9' => Ok(c - b'0'),
                    b'a'..=b'f' => Ok(c - b'a' + 10),
                    b'A'..=b'F' => Ok(c - b'A' + 10),
                    _ => Err(format!("LFI-7003: bad hex digit {:?}", c as char)),
                }
            };
            Ok((nib(pair[0])? << 4) | nib(pair[1])?)
        })
        .collect()
}

fn hex_addr(raw: &str) -> Result<u64, String> {
    u64::from_str_radix(raw.trim_start_matches("0x"), 16)
        .map_err(|e| format!("LFI-7003: bad image address {raw:?}: {e}"))
}

fn page_down(addr: u64) -> u64 {
    addr & !(PAGE - 1)
}

fn page_up(addr: u64) -> u64 {
    page_down(addr.saturating_add(PAGE - 1))
}

/// Map anonymous memory at an exact address.
fn map_at(addr: u64, len: u64, prot: i32) -> Result<*mut u8, String> {
    let p = unsafe {
        libc::mmap(
            addr as *mut libc::c_void,
            len as usize,
            prot,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED,
            -1,
            0,
        )
    };
    if p as isize == -1 {
        return Err(format!(
            "LFI-7004: cannot map the image at {addr:#x} ({len} bytes): {}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(p.cast())
}

/// Copy `text` to `base` and make it executable at the page granularity.
/// Why this host cannot enforce `PROT_BTI`, or `None` when it can. Linux
/// exposes the CPU capability as the `bti` feature in `/proc/cpuinfo`; the
/// kernel additionally refuses the flag on an older kernel or under a
/// hypervisor that hides it, which [`map_text`]'s error path reports.
fn bti_unavailable_reason() -> Option<String> {
    if !cfg!(target_arch = "aarch64") {
        return Some("not an AArch64 host".to_string());
    }
    match std::fs::read_to_string("/proc/cpuinfo") {
        Ok(cpuinfo) => {
            let advertised = cpuinfo.lines().any(|line| {
                line.starts_with("Features")
                    && line
                        .split_once(':')
                        .is_some_and(|(_, f)| f.split_whitespace().any(|f| f == "bti"))
            });
            if advertised {
                None
            } else {
                Some("this CPU does not advertise `bti` in /proc/cpuinfo".to_string())
            }
        }
        Err(e) => Some(format!(
            "cannot read /proc/cpuinfo to probe BTI support: {e}"
        )),
    }
}

fn map_text(base: u64, text: &[u8], bti: bool) -> Result<u64, String> {
    if text.is_empty() {
        return Err("LFI-7003: an image region has no text".into());
    }
    let start = page_down(base);
    let len = page_up(base.saturating_add(text.len() as u64)) - start;
    let ptr = map_at(start, len, libc::PROT_READ | libc::PROT_WRITE)?;
    let off = (base - start) as usize;
    unsafe {
        std::ptr::copy_nonoverlapping(text.as_ptr(), ptr.add(off), text.len());
    }
    let mut prot = libc::PROT_READ | libc::PROT_EXEC;
    if bti {
        prot |= PROT_BTI;
    }
    let rc = unsafe { libc::mprotect(ptr.cast(), len as usize, prot) };
    if rc != 0 {
        return Err(format!(
            "LFI-7004: cannot make the image at {base:#x} executable{}",
            if bti {
                " with PROT_BTI (the kernel refused the BTI mapping)"
            } else {
                ""
            }
        ));
    }
    #[cfg(target_arch = "aarch64")]
    unsafe {
        flush_icache(start, len)
    };
    Ok(start)
}

/// AArch64 has no coherent I-cache: the `mprotect` above does not invalidate
/// the instruction side, so clean, invalidate and synchronise explicitly.
#[cfg(target_arch = "aarch64")]
unsafe fn flush_icache(start: u64, len: u64) {
    let ctr: u64;
    unsafe { std::arch::asm!("mrs {}, ctr_el0", out(reg) ctr) };
    let dline = 4u64 << ((ctr >> 16) & 0xf);
    let iline = 4u64 << (ctr & 0xf);
    let end = start + len;
    let mut p = start & !(dline - 1);
    while p < end {
        unsafe { std::arch::asm!("dc cvau, {p}", p = in(reg) p) };
        p += dline;
    }
    unsafe { std::arch::asm!("dsb ish") };
    let mut p = start & !(iline - 1);
    while p < end {
        unsafe { std::arch::asm!("ic ivau, {p}", p = in(reg) p) };
        p += iline;
    }
    unsafe {
        std::arch::asm!("dsb ish");
        std::arch::asm!("isb");
    }
}

/// Does the page holding `addr` carry the BTI flag? The kernel reports
/// `PROT_BTI` as `bt` in `/proc/self/smaps` VmFlags.
fn page_has_bti(addr: u64) -> bool {
    let Ok(smaps) = std::fs::read_to_string("/proc/self/smaps") else {
        return false;
    };
    let mut in_range = false;
    for line in smaps.lines() {
        if let Some((range, _)) = line.split_once(char::is_whitespace) {
            if let Some((start, end)) = range.split_once('-') {
                let (Ok(s), Ok(e)) = (u64::from_str_radix(start, 16), u64::from_str_radix(end, 16))
                else {
                    continue;
                };
                in_range = addr >= s && addr < e;
                continue;
            }
        }
        if in_range && line.starts_with("VmFlags:") {
            return line.split_whitespace().any(|f| f == "bt");
        }
    }
    false
}

/// `--image PATH` (`avm-pkg load --exec cps_worker`): map a linked cell image
/// and call its entry. See this file's header for the split of work.
fn run_image(args: &[String], path: &str) -> Result<(), String> {
    let doc = std::fs::read_to_string(path)
        .map_err(|e| format!("LFI-7003: cannot read the image {path}: {e}"))?;
    let value: serde_json::Value = serde_json::from_str(&doc)
        .map_err(|e| format!("LFI-7003: the image {path} is not the loader's JSON: {e}"))?;
    let base = hex_addr(
        value["base"]
            .as_str()
            .ok_or("LFI-7003: the image has no `base`")?,
    )?;
    let text = hex_bytes(
        value["text"]
            .as_str()
            .ok_or("LFI-7003: the image has no `text`")?,
    )?;
    // Offsets at or after `data_start` are the cell's read-only data (a
    // string literal, a constant table), not instructions. A version-2 image
    // has no data region, so the whole text is code.
    let data_start = match value["data_start"].as_str() {
        Some(raw) => hex_addr(raw)?,
        None => text.len() as u64,
    }
    .min(text.len() as u64) as usize;
    let symbols = value["symbols"]
        .as_object()
        .ok_or("LFI-7003: the image has no `symbols` table")?;
    let entry_name = optional_flag(args, "entry").unwrap_or_else(|| "main".to_string());
    let entry = symbols
        .get(&entry_name)
        .ok_or_else(|| format!("LFI-7003: the image declares no entry `{entry_name}`"))?;
    let entry = hex_addr(
        entry
            .as_str()
            .ok_or("LFI-7003: an entry address is not a string")?,
    )?;

    let mut providers = Vec::new();
    if let Some(list) = value["providers"].as_array() {
        for (n, provider) in list.iter().enumerate() {
            let pbase = hex_addr(
                provider["base"]
                    .as_str()
                    .ok_or_else(|| format!("LFI-7003: provider {n} has no `base`"))?,
            )?;
            let ptext = hex_bytes(
                provider["text"]
                    .as_str()
                    .ok_or_else(|| format!("LFI-7003: provider {n} has no `text`"))?,
            )?;
            providers.push((pbase, ptext));
        }
    }

    // The loader marks an image whose entries all carry a `bti c` pad. The
    // flag is not trusted blindly: every declared symbol must start with the
    // pad, or mapping PROT_BTI would fault at the first instruction.
    let requested_bti =
        std::env::var("AVM_CELL_BTI").as_deref() == Ok("1") || value["bti"].as_bool() == Some(true);
    if requested_bti && cfg!(target_arch = "aarch64") {
        // Only symbols whose address lies in this image's text are entries to
        // pad-check. A resolved import points at a host thunk outside the
        // image (and is deliberately not part of the executable text), so
        // counting it as an unpadded entry would refuse every importing cell.
        let entries: Vec<(&String, usize)> = symbols
            .iter()
            .filter_map(|(name, addr)| {
                let addr = addr.as_str().and_then(|a| hex_addr(a).ok())?;
                let off = addr.checked_sub(base)? as usize;
                (off < data_start).then_some((name, off))
            })
            .collect();
        let missing: Vec<&String> = entries
            .iter()
            .filter(|(_, off)| text.get(*off..*off + BTI_C.len()) != Some(&BTI_C[..]))
            .map(|(name, _)| *name)
            .collect();
        if !missing.is_empty() {
            return Err(format!(
                "LFI-4002: AVM_CELL_BTI=1 is set but {} of {} entry point(s) have no `bti c` pad \
                 (first: {:?}); refusing to map PROT_BTI over an unpadded entry",
                missing.len(),
                entries.len(),
                missing.first(),
            ));
        }
    }

    // Probe before mapping: a host without BTI cannot enforce the flag, and a
    // padded cell there is still a valid cell. Degrade to an unprotected (but
    // honest) mapping and carry the reason into the report instead of failing
    // the load on a protection the host does not offer.
    let mut bti = requested_bti;
    let mut bti_degraded: Option<String> = None;
    if bti {
        if let Some(reason) = bti_unavailable_reason() {
            bti = false;
            bti_degraded = Some(reason);
        }
    }
    let map = |addr: u64, bytes: &[u8], bti: &mut bool, degraded: &mut Option<String>| {
        match map_text(addr, bytes, *bti) {
            Ok(start) => Ok(start),
            Err(e) if *bti => {
                // The probe said supported but this kernel refused the flag:
                // retry unprotected and report the kernel's reason.
                *bti = false;
                *degraded = Some(e);
                map_text(addr, bytes, false)
            }
            Err(e) => Err(e),
        }
    };
    map(base, &text, &mut bti, &mut bti_degraded)?;
    for (pbase, ptext) in &providers {
        map(*pbase, ptext, &mut bti, &mut bti_degraded)?;
    }

    // The mapped ranges, for checking a host call's guest pointers. A name
    // pointer must name bytes inside an image this run mapped; the entry can
    // therefore not redirect the host at its own stack or environment.
    GUEST_REGIONS.with(|regions| {
        let mut regions = regions.borrow_mut();
        regions.clear();
        regions.push((base, base + text.len() as u64));
        for (pbase, ptext) in &providers {
            regions.push((*pbase, *pbase + ptext.len() as u64));
        }
    });

    // Capability roots: the host opens each directory once, with read+list
    // rights unless `--cap-rights` names others for that root, and the guest
    // receives the *table index* — never the path and never the descriptor.
    // The `--cap-* ADDR` options install the host calls that are the only way
    // to redeem a handle.
    let roots = repeated(args, "cap-root");
    let rights_args = repeated(args, "cap-rights");
    if rights_args.len() > roots.len() {
        return Err(format!(
            "LFI-7003: {} --cap-rights value(s) for {} --cap-root(s)",
            rights_args.len(),
            roots.len()
        ));
    }
    // A guest gets network authority only from an explicit policy. Without
    // `--cap-net-endpoint` no policy is built and every network verb refuses.
    let net_endpoints = repeated(args, "cap-net-endpoint");
    let net_ranges = repeated(args, "cap-net-range");
    let net_timeout = optional_flag(args, "cap-net-timeout");
    let net_ca = optional_flag(args, "cap-net-ca");
    let net_client_cert = optional_flag(args, "cap-net-client-cert");
    let net_client_key = optional_flag(args, "cap-net-client-key");
    if net_endpoints.is_empty()
        && (!net_ranges.is_empty()
            || net_timeout.is_some()
            || net_ca.is_some()
            || net_client_cert.is_some()
            || net_client_key.is_some())
    {
        return Err("LFI-7003: --cap-net-range/--cap-net-timeout/--cap-net-ca/\
             --cap-net-client-cert/--cap-net-client-key need --cap-net-endpoint"
            .to_string());
    }
    if !net_endpoints.is_empty() && roots.is_empty() {
        return Err("LFI-7003: --cap-net-endpoint needs at least one --cap-root".to_string());
    }
    let net_timeout_ms: u64 = match &net_timeout {
        Some(raw) => raw
            .parse()
            .map_err(|_| format!("LFI-7003: --cap-net-timeout '{raw}' is not a number"))?,
        None => 5000,
    };
    let net_ca_der = match &net_ca {
        Some(path) => {
            let bytes = std::fs::read(path)
                .map_err(|e| format!("LFI-7003: cannot read --cap-net-ca {path:?}: {e}"))?;
            austral_cranelift_bridge::netstd_mod::certs_from_pem(&bytes)
                .map_err(|e| format!("LFI-7003: --cap-net-ca {path:?}: {e}"))?
        }
        None => Vec::new(),
    };
    // mTLS client identity: a certificate chain and its PKCS#8 key, read and
    // parsed here; `NetPolicy` refuses an identity without a trust anchor.
    let net_client =
        match (&net_client_cert, &net_client_key) {
            (Some(cert_path), Some(key_path)) => {
                let cert = std::fs::read(cert_path).map_err(|e| {
                    format!("LFI-7003: cannot read --cap-net-client-cert {cert_path:?}: {e}")
                })?;
                let key = std::fs::read(key_path).map_err(|e| {
                    format!("LFI-7003: cannot read --cap-net-client-key {key_path:?}: {e}")
                })?;
                Some(
                    austral_cranelift_bridge::netstd_mod::ClientIdentity::from_bytes(&cert, &key)
                        .map_err(|e| format!("LFI-7003: --cap-net-client-*: {e}"))?,
                )
            }
            (None, None) => None,
            _ => return Err(
                "LFI-7003: --cap-net-client-cert and --cap-net-client-key must be given together"
                    .to_string(),
            ),
        };
    for (index, path) in roots.iter().enumerate() {
        let rights = match rights_args.get(index) {
            Some(text) => {
                use austral_cranelift_bridge::capstd_mod::caps::FsRights;
                FsRights::parse(text)
                    .map_err(|e| format!("LFI-7003: --cap-rights {text:?}: {e}"))?
            }
            None => {
                use austral_cranelift_bridge::capstd_mod::caps::FsRights;
                FsRights::READ.union(FsRights::LIST)
            }
        };
        let net = if net_endpoints.is_empty() {
            None
        } else {
            Some(
                austral_cranelift_bridge::netstd_mod::NetPolicy::with_client_identity(
                    &net_endpoints,
                    &net_ranges,
                    net_ca_der.clone(),
                    std::time::Duration::from_millis(net_timeout_ms),
                    net_client.clone(),
                )
                .map_err(|e| format!("LFI-7003: --cap-net-*: {e}"))?,
            )
        };
        open_capability_root(path, index, rights, net)?;
    }
    if let Some(raw) = optional_flag(args, "cap-read") {
        let addr = hex_addr(&raw)?;
        install_thunk(addr, cap_read_dispatch as *const () as usize, "--cap-read")?;
    }
    if let Some(raw) = optional_flag(args, "cap-write") {
        let addr = hex_addr(&raw)?;
        install_thunk(
            addr,
            cap_write_dispatch as *const () as usize,
            "--cap-write",
        )?;
    }
    if let Some(raw) = optional_flag(args, "cap-list") {
        let addr = hex_addr(&raw)?;
        install_thunk(addr, cap_list_dispatch as *const () as usize, "--cap-list")?;
    }
    if let Some(raw) = optional_flag(args, "cap-stat") {
        let addr = hex_addr(&raw)?;
        install_thunk(addr, cap_stat_dispatch as *const () as usize, "--cap-stat")?;
    }
    if let Some(raw) = optional_flag(args, "cap-delete") {
        let addr = hex_addr(&raw)?;
        install_thunk(
            addr,
            cap_delete_dispatch as *const () as usize,
            "--cap-delete",
        )?;
    }
    if let Some(raw) = optional_flag(args, "cap-rename") {
        let addr = hex_addr(&raw)?;
        install_thunk(
            addr,
            cap_rename_dispatch as *const () as usize,
            "--cap-rename",
        )?;
    }
    for (flag_name, target) in [
        ("cap-net-dial", cap_net_dial_dispatch as *const () as usize),
        ("cap-net-read", cap_net_read_dispatch as *const () as usize),
        (
            "cap-net-write",
            cap_net_write_dispatch as *const () as usize,
        ),
        (
            "cap-net-shutdown",
            cap_net_shutdown_dispatch as *const () as usize,
        ),
        (
            "cap-net-unsupported",
            cap_net_unsupported_dispatch as *const () as usize,
        ),
    ] {
        if let Some(raw) = optional_flag(args, flag_name) {
            let addr = hex_addr(&raw)?;
            install_thunk(addr, target, &format!("--{flag_name}"))?;
        }
    }
    // A cell that names a file has to build the name first, and the CPS
    // string/span lowering calls `au_alloc` for it. The JIT registers that
    // symbol; an image does not, so the loader resolves it to this fixed
    // address and the host answers with the module heap (no arena installed
    // here, so the bridge's `au_alloc` is its ordinary `malloc` path).
    if let Some(raw) = optional_flag(args, "alloc") {
        let addr = hex_addr(&raw)?;
        install_thunk(addr, alloc_dispatch as *const () as usize, "--alloc")?;
    }

    // Capability handles come first, then host-allocated names, then `--arg`
    // values: the entry's signature is the contract, and a handle it was not
    // given cannot be guessed past the table index check. A name is passed as
    // its (pointer, length) pair because an object's string literal lives in a
    // data section the flat cell format does not carry.
    let mut call_args: Vec<i64> = (0..roots.len() as i64).collect();
    for name in repeated(args, "cap-name") {
        let bytes = name.as_bytes();
        let len = i64::try_from(bytes.len())
            .map_err(|_| "LFI-7003: --cap-name is too long".to_string())?;
        let ptr = alloc_dispatch(len);
        if ptr == 0 {
            return Err(format!(
                "LFI-7005: cannot allocate the --cap-name text {name:?}"
            ));
        }
        // SAFETY: `alloc_dispatch` returned a live buffer of at least `len`
        // bytes and the copy stays inside it.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr as *mut u8, bytes.len()) };
        call_args.push(ptr);
        call_args.push(len);
    }
    for raw in repeated(args, "arg") {
        call_args.push(
            raw.parse::<i64>()
                .map_err(|_| format!("LFI-7003: --arg '{raw}' is not an integer"))?,
        );
    }
    let result = unsafe {
        // The CPS one-word ABI passes each value in one 64-bit register; the
        // entry returns its result in the first one.
        match call_args.as_slice() {
            [] => {
                let f: unsafe extern "C" fn() -> i64 = std::mem::transmute(entry as usize);
                f()
            }
            [a] => {
                let f: unsafe extern "C" fn(i64) -> i64 = std::mem::transmute(entry as usize);
                f(*a)
            }
            [a, b] => {
                let f: unsafe extern "C" fn(i64, i64) -> i64 = std::mem::transmute(entry as usize);
                f(*a, *b)
            }
            [a, b, c] => {
                let f: unsafe extern "C" fn(i64, i64, i64) -> i64 =
                    std::mem::transmute(entry as usize);
                f(*a, *b, *c)
            }
            [a, b, c, d] => {
                let f: unsafe extern "C" fn(i64, i64, i64, i64) -> i64 =
                    std::mem::transmute(entry as usize);
                f(*a, *b, *c, *d)
            }
            [a, b, c, d, e] => {
                let f: unsafe extern "C" fn(i64, i64, i64, i64, i64) -> i64 =
                    std::mem::transmute(entry as usize);
                f(*a, *b, *c, *d, *e)
            }
            [a, b, c, d, e, f6] => {
                let f: unsafe extern "C" fn(i64, i64, i64, i64, i64, i64) -> i64 =
                    std::mem::transmute(entry as usize);
                f(*a, *b, *c, *d, *e, *f6)
            }
            _ => return Err("LFI-7003: the CPS one-word ABI passes at most six arguments".into()),
        }
    };
    let bti_state = if page_has_bti(entry) { "on" } else { "off" };
    let mut sandbox_state = String::new();
    if std::env::var("AVM_VM_SANDBOX_ACTIVE").ok().as_deref() == Some("1") {
        sandbox_state.push_str(" sandbox=vm");
    }
    if std::env::var("AVM_OS_SANDBOX_ACTIVE").ok().as_deref() == Some("1") {
        sandbox_state.push_str(" sandbox=os");
    }
    println!(
        "entry={} x0={result} f64_bits={:#018x} bti={bti_state}{}{sandbox_state}",
        entry_name,
        result as u64,
        match &bti_degraded {
            Some(reason) => format!(" (requested but unavailable: {reason})"),
            None => String::new(),
        }
    );
    Ok(())
}

// ── capability handles across the boundary ──────────────────────────────

/// One granted root: the capability set the host built for it, and the local
/// handle that set minted. The guest sees only the vector index.
struct RootCapability {
    caps: austral_cranelift_bridge::capstd_mod::caps::InstanceCaps,
    handle: u64,
}

thread_local! {
    static ROOT_CAPABILITIES: std::cell::RefCell<Vec<RootCapability>> =
        const { std::cell::RefCell::new(Vec::new()) };
    static GUEST_REGIONS: std::cell::RefCell<Vec<(u64, u64)>> =
        const { std::cell::RefCell::new(Vec::new()) };
    // The spans `--alloc` handed the guest. A string literal's bytes live here,
    // not in the mapped text, so the name check has to admit the host's own
    // allocations — bounded, and only ranges this process created.
    static HOST_RANGES: std::cell::RefCell<Vec<(u64, u64)>> =
        const { std::cell::RefCell::new(Vec::new()) };
    // One `Net` handle per root index, opened on first use. The guest reaches
    // it with the same root index it uses for the filesystem verbs.
    static NET_HANDLES: std::cell::RefCell<Vec<(usize, u64)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// The `--alloc ADDR` host function: the module heap a CPS string/span literal
/// allocates through. Each successful allocation is recorded so
/// [`cap_read_dispatch`] can tell a host-owned buffer from the guest's stack.
extern "C" fn alloc_dispatch(size: i64) -> i64 {
    const MAX_ALLOC: i64 = 1 << 20;
    if size <= 0 || size > MAX_ALLOC {
        return 0;
    }
    let ptr = austral_cranelift_bridge::au_alloc(size);
    if !ptr.is_null() {
        HOST_RANGES.with(|ranges| {
            let mut ranges = ranges.borrow_mut();
            if ranges.len() < 1024 {
                ranges.push((ptr as u64, ptr as u64 + size as u64));
            }
        });
    }
    ptr as i64
}

/// Open one `--cap-root` directory through `InstanceCaps` (the same D09 table
/// the JIT's `au_cap_*` symbols use): the path is canonicalized and opened
/// once, `O_NOFOLLOW`, and the handle carries exactly `rights` — opening a
/// handle grants nothing more.
fn open_capability_root(
    path: &str,
    index: usize,
    rights: austral_cranelift_bridge::capstd_mod::caps::FsRights,
    net: Option<austral_cranelift_bridge::netstd_mod::NetPolicy>,
) -> Result<(), String> {
    use austral_cranelift_bridge::capstd_mod::caps::InstanceCaps;
    let mut caps = InstanceCaps::new_with_grants(
        "cell",
        std::path::Path::new(path),
        Vec::new(),
        rights,
        Vec::new(),
        None,
    )
    .map_err(|e| format!("LFI-7005: capability root {path:?}: {e}"))?;
    if let Some(policy) = net {
        caps = caps.with_net_policy(policy);
    }
    let handle = caps
        .open_root(0)
        .map_err(|e| format!("LFI-7005: capability root {path:?}: {e}"))?;
    ROOT_CAPABILITIES.with(|roots| {
        let mut roots = roots.borrow_mut();
        if roots.len() != index {
            return Err(format!(
                "LFI-7005: capability root {index} opened out of order"
            ));
        }
        roots.push(RootCapability { caps, handle });
        Ok(())
    })
}

fn range_contains(start: u64, end: u64, ptr: u64, len: u64) -> bool {
    match ptr.checked_add(len) {
        Some(finish) => ptr >= start && finish <= end,
        None => false,
    }
}

/// Is `[ptr, ptr + len)` inside a mapped guest image or a host allocation?
/// Input buffers may be either; output buffers must be host allocations
/// ([`host_range_ok`]) because the mapped image is read-only.
fn guest_range_ok(ptr: u64, len: u64) -> bool {
    let in_guest = GUEST_REGIONS.with(|regions| {
        regions
            .borrow()
            .iter()
            .any(|(start, end)| range_contains(*start, *end, ptr, len))
    });
    in_guest || host_range_ok(ptr, len)
}

fn host_range_ok(ptr: u64, len: u64) -> bool {
    HOST_RANGES.with(|ranges| {
        ranges
            .borrow()
            .iter()
            .any(|(start, end)| range_contains(*start, *end, ptr, len))
    })
}

/// Read a guest-supplied UTF-8 name after checking its range. `None` is a
/// refusal (bad length, out-of-range pointer or non-UTF-8 bytes).
fn guest_name(name: u64, len: i64) -> Option<String> {
    const MAX_NAME: i64 = 4096;
    if !(0..=MAX_NAME).contains(&len) {
        return None;
    }
    if len == 0 {
        return Some(String::new());
    }
    if !guest_range_ok(name, len as u64) {
        return None;
    }
    // SAFETY: the range was just checked against the regions this worker
    // mapped, and the mapping lives for the whole call.
    let bytes = unsafe { std::slice::from_raw_parts(name as *const u8, len as usize) };
    std::str::from_utf8(bytes).ok().map(str::to_string)
}

/// The `--cap-read ADDR` host function: `(handle, name_ptr, name_len) ->
/// length`. It is the only redemption path: the name is read from the guest's
/// image or a span `--alloc` handed it (range-checked either way), the handle
/// is a table index the host recorded,
/// and the read goes through the capability set, which enforces the rights and
/// the owning module. A refusal is a negative result, never a zero-length
/// success.
extern "C" fn cap_read_dispatch(handle: i64, name: u64, len: i64) -> i64 {
    let Some(relative) = guest_name(name, len) else {
        return -1;
    };
    ROOT_CAPABILITIES.with(|roots| {
        let roots = roots.borrow();
        let Some(root) = roots.get(handle as usize) else {
            return -1;
        };
        match root.caps.read(root.handle, "cell", &relative) {
            Ok(bytes) => bytes.len() as i64,
            Err(_) => -1,
        }
    })
}

/// The `--cap-write ADDR` host function: `(handle, name_ptr, name_len,
/// data_ptr, data_len) -> bytes written`. The data may live in the mapped
/// image (a string literal) or a host allocation; the capability set decides
/// whether the handle carries `write`/`create` and charges the quota before
/// the target is touched.
extern "C" fn cap_write_dispatch(
    handle: i64,
    name: u64,
    len: i64,
    data: u64,
    data_len: i64,
) -> i64 {
    const MAX_WRITE: i64 = 1 << 20;
    if !(0..=MAX_WRITE).contains(&data_len) || !guest_range_ok(data, data_len as u64) {
        return -1;
    }
    let Some(relative) = guest_name(name, len) else {
        return -1;
    };
    // SAFETY: the data range was checked against the mapped image or a host
    // allocation, and it lives for the whole call.
    let bytes = unsafe { std::slice::from_raw_parts(data as *const u8, data_len as usize) };
    ROOT_CAPABILITIES.with(|roots| {
        let roots = roots.borrow();
        let Some(root) = roots.get(handle as usize) else {
            return -1;
        };
        match root.caps.write(root.handle, "cell", &relative, bytes) {
            Ok(written) => written as i64,
            Err(_) => -1,
        }
    })
}

/// The `--cap-list ADDR` host function: `(handle, name_ptr, name_len, out_ptr,
/// out_cap) -> bytes written`. Names are newline-separated in sorted order;
/// a buffer too small for the whole listing is refused rather than truncated.
/// The output buffer must be a host allocation (`--alloc`), never the read-only
/// image.
extern "C" fn cap_list_dispatch(handle: i64, name: u64, len: i64, out: u64, out_cap: i64) -> i64 {
    const MAX_LIST: i64 = 1 << 20;
    if !(0..=MAX_LIST).contains(&out_cap) || !host_range_ok(out, out_cap as u64) {
        return -1;
    }
    let Some(relative) = guest_name(name, len) else {
        return -1;
    };
    ROOT_CAPABILITIES.with(|roots| {
        let roots = roots.borrow();
        let Some(root) = roots.get(handle as usize) else {
            return -1;
        };
        let Ok(names) = root.caps.list(root.handle, "cell", &relative) else {
            return -1;
        };
        let listing = names.join("\n");
        if listing.len() as i64 > out_cap {
            return -1;
        }
        // SAFETY: the output range was checked against a host allocation and
        // the copy stays inside it.
        unsafe {
            std::ptr::copy_nonoverlapping(listing.as_ptr(), out as *mut u8, listing.len());
        }
        listing.len() as i64
    })
}

/// The `--cap-stat ADDR` host function: `(handle, name_ptr, name_len, out_ptr)
/// -> 0`. Writes `size` and `kind` as two little-endian `u64` words to a host
/// allocation (kind 1 = file, 2 = directory, 3 = other); a refusal is -1.
extern "C" fn cap_stat_dispatch(handle: i64, name: u64, len: i64, out: u64) -> i64 {
    const STAT_WORDS: usize = 16;
    if !host_range_ok(out, STAT_WORDS as u64) {
        return -1;
    }
    let Some(relative) = guest_name(name, len) else {
        return -1;
    };
    ROOT_CAPABILITIES.with(|roots| {
        let roots = roots.borrow();
        let Some(root) = roots.get(handle as usize) else {
            return -1;
        };
        let Ok(stat) = root.caps.stat(root.handle, "cell", &relative) else {
            return -1;
        };
        let kind: u64 = match stat.kind {
            austral_cranelift_bridge::capstd_mod::caps::FileKind::File => 1,
            austral_cranelift_bridge::capstd_mod::caps::FileKind::Directory => 2,
            austral_cranelift_bridge::capstd_mod::caps::FileKind::Other => 3,
        };
        let words = [stat.size.to_le_bytes(), kind.to_le_bytes()];
        // SAFETY: the output range was checked against a host allocation and
        // the copy stays inside it.
        unsafe {
            std::ptr::copy_nonoverlapping(words.as_ptr().cast::<u8>(), out as *mut u8, STAT_WORDS);
        }
        0
    })
}

/// The `--cap-delete ADDR` host function: `(handle, name_ptr, name_len) -> 0`.
/// The capability set needs `delete` on the handle and refuses a directory.
/// A refusal is -1.
extern "C" fn cap_delete_dispatch(handle: i64, name: u64, len: i64) -> i64 {
    let Some(relative) = guest_name(name, len) else {
        return -1;
    };
    ROOT_CAPABILITIES.with(|roots| {
        let roots = roots.borrow();
        let Some(root) = roots.get(handle as usize) else {
            return -1;
        };
        match root.caps.delete(root.handle, "cell", &relative) {
            Ok(()) => 0,
            Err(_) => -1,
        }
    })
}

/// The `--cap-rename ADDR` host function: `(handle, from_ptr, from_len,
/// to_ptr, to_len) -> 0`. Both names are read through [`guest_name`]; the
/// capability set needs `rename` on the handle and refuses to overwrite the
/// target. A refusal is -1.
extern "C" fn cap_rename_dispatch(
    handle: i64,
    from: u64,
    from_len: i64,
    to: u64,
    to_len: i64,
) -> i64 {
    let Some(from_relative) = guest_name(from, from_len) else {
        return -1;
    };
    let Some(to_relative) = guest_name(to, to_len) else {
        return -1;
    };
    ROOT_CAPABILITIES.with(|roots| {
        let roots = roots.borrow();
        let Some(root) = roots.get(handle as usize) else {
            return -1;
        };
        match root
            .caps
            .rename(root.handle, "cell", &from_relative, &to_relative)
        {
            Ok(()) => 0,
            Err(_) => -1,
        }
    })
}

/// Run `f` with the root capability named by `handle` and its `Net` handle,
/// opening the network handle on first use. A root without a policy, or an
/// index the host never issued, refuses with `None`.
fn with_net<T>(handle: i64, f: impl FnOnce(&RootCapability, u64) -> T) -> Option<T> {
    if handle < 0 {
        return None;
    }
    ROOT_CAPABILITIES.with(|roots| {
        let roots = roots.borrow();
        let root = roots.get(handle as usize)?;
        let net = NET_HANDLES.with(|handles| {
            let mut handles = handles.borrow_mut();
            if let Some((_, net)) = handles.iter().find(|(index, _)| *index == handle as usize) {
                return Some(*net);
            }
            match root
                .caps
                .open(austral_cranelift_bridge::capstd_mod::caps::Kind::Net)
            {
                Ok(net) => {
                    if handles.len() < 64 {
                        handles.push((handle as usize, net));
                    }
                    Some(net)
                }
                Err(_) => None,
            }
        });
        net.map(|net| f(root, net))
    })
}

/// The `--cap-net-dial ADDR` host function: `(handle, host_ptr, host_len, port,
/// tls) -> 0`. The endpoint and address range are checked by the `NetPolicy`
/// the host built at startup; a refusal is -1.
extern "C" fn cap_net_dial_dispatch(
    handle: i64,
    host: u64,
    host_len: i64,
    port: i64,
    tls: i64,
) -> i64 {
    if !(0..=65535).contains(&port) {
        return -1;
    }
    let Some(name) = guest_name(host, host_len) else {
        return -1;
    };
    with_net(handle, |root, net| {
        match root.caps.dial(net, "cell", &name, port as u16, tls != 0) {
            Ok(_) => 0,
            Err(_) => -1,
        }
    })
    .unwrap_or(-1)
}

/// The `--cap-net-write ADDR` host function: `(handle, data_ptr, data_len) ->
/// bytes written`. The data may live in the mapped image or a host allocation;
/// a refusal is -1.
extern "C" fn cap_net_write_dispatch(handle: i64, data: u64, data_len: i64) -> i64 {
    const MAX_NET: i64 = 1 << 20;
    if !(0..=MAX_NET).contains(&data_len) || !guest_range_ok(data, data_len as u64) {
        return -1;
    }
    // SAFETY: the data range was checked against the mapped image or a host
    // allocation, and it lives for the whole call.
    let bytes = unsafe { std::slice::from_raw_parts(data as *const u8, data_len as usize) };
    with_net(handle, |root, net| {
        match root.caps.net_write(net, "cell", bytes) {
            Ok(written) => written as i64,
            Err(_) => -1,
        }
    })
    .unwrap_or(-1)
}

/// The `--cap-net-read ADDR` host function: `(handle, out_ptr, out_cap) ->
/// bytes read`; 0 is EOF. The output buffer must be a host allocation
/// (`--alloc`), never the read-only image. A refusal is -1.
extern "C" fn cap_net_read_dispatch(handle: i64, out: u64, out_cap: i64) -> i64 {
    const MAX_NET: i64 = 1 << 20;
    if !(0..=MAX_NET).contains(&out_cap) {
        return -1;
    }
    if out_cap == 0 {
        return 0;
    }
    if !host_range_ok(out, out_cap as u64) {
        return -1;
    }
    with_net(handle, |root, net| {
        match root.caps.net_read(net, "cell", out_cap as usize) {
            Ok(data) => {
                let len = data.len().min(out_cap as usize);
                // SAFETY: the output range was checked against a host
                // allocation and the copy stays inside it.
                unsafe {
                    std::ptr::copy_nonoverlapping(data.as_ptr(), out as *mut u8, len);
                }
                len as i64
            }
            Err(_) => -1,
        }
    })
    .unwrap_or(-1)
}

/// The `--cap-net-shutdown ADDR` host function: `(handle) -> 0`. Half-closes
/// the write side of a dialed connection; a refusal is -1.
extern "C" fn cap_net_shutdown_dispatch(handle: i64) -> i64 {
    with_net(handle, |root, net| {
        match root.caps.net_shutdown(net, "cell") {
            Ok(()) => 0,
            Err(_) => -1,
        }
    })
    .unwrap_or(-1)
}

/// The `--cap-net-unsupported ADDR` host function: `(handle, op_ptr, op_len)`.
/// Names UDP, listen and raw sockets as `-11` (the unsupported-operation
/// code) and refuses any other operation with -1.
extern "C" fn cap_net_unsupported_dispatch(handle: i64, op: u64, op_len: i64) -> i64 {
    let Some(operation) = guest_name(op, op_len) else {
        return -1;
    };
    if handle < 0 {
        return -1;
    }
    ROOT_CAPABILITIES.with(|roots| {
        let roots = roots.borrow();
        let Some(root) = roots.get(handle as usize) else {
            return -1;
        };
        let Some(policy) = root.caps.net_policy() else {
            return -1;
        };
        match policy.unsupported(&operation) {
            austral_cranelift_bridge::netstd_mod::NetError::Unsupported(_) => -11,
            _ => -1,
        }
    })
}

/// Install a trampoline at `addr` that jumps to `target`: a fixed address the
/// loader was told about with `--resolve`, turned into a real host call. The
/// page must not overlap any image, or the mapping below would replace guest
/// text with the thunk. `flag` names the option in refusals, so a `--alloc`
/// mistake is not reported as a `--cap-read` one.
fn install_thunk(addr: u64, target: usize, flag: &str) -> Result<(), String> {
    let start = page_down(addr);
    let clash = GUEST_REGIONS.with(|regions| {
        regions
            .borrow()
            .iter()
            .any(|(s, e)| start < *e && start.saturating_add(PAGE) > *s)
    });
    if clash {
        return Err(format!(
            "LFI-7005: {flag} {addr:#x} lies inside a mapped guest image"
        ));
    }
    let off = (addr - start) as usize;
    let mut code = Vec::new();
    if cfg!(target_arch = "aarch64") {
        // ldr x9, #8; br x9; <u64 target>
        code.extend_from_slice(&0x5800_0049u32.to_le_bytes());
        code.extend_from_slice(&0xD61F_0120u32.to_le_bytes());
        code.extend_from_slice(&(target as u64).to_le_bytes());
    } else if cfg!(target_arch = "x86_64") {
        // mov rax, imm64; jmp rax
        code.extend_from_slice(&[0x48, 0xB8]);
        code.extend_from_slice(&(target as u64).to_le_bytes());
        code.extend_from_slice(&[0xFF, 0xE0]);
    } else {
        return Err(format!(
            "LFI-7005: {flag} has no trampoline for this architecture"
        ));
    }
    let ptr = map_at(start, PAGE, libc::PROT_READ | libc::PROT_WRITE)?;
    if off + code.len() > PAGE as usize {
        return Err(format!("LFI-7005: {flag} {addr:#x} leaves its page"));
    }
    unsafe {
        std::ptr::copy_nonoverlapping(code.as_ptr(), ptr.add(off), code.len());
    }
    let rc =
        unsafe { libc::mprotect(ptr.cast(), PAGE as usize, libc::PROT_READ | libc::PROT_EXEC) };
    if rc != 0 {
        return Err(format!(
            "LFI-7005: cannot make the {flag} thunk at {addr:#x} executable"
        ));
    }
    #[cfg(target_arch = "aarch64")]
    unsafe {
        flush_icache(start, PAGE)
    };
    Ok(())
}
