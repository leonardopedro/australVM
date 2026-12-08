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
//! "the worker exited with status N before returning a result".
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
//! design), and passing `cap-std` handles across the boundary is still open:
//! this mode maps and calls what the linker produced.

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

// ── the cell image mode ─────────────────────────────────────────────────

const PAGE: u64 = 4096;
/// Linux `PROT_BTI` (asm-generic). Mapping it requires a padded entry.
const PROT_BTI: i32 = 0x10;
/// `bti c`, little-endian.
const BTI_C: [u8; 4] = [0x5f, 0x24, 0x03, 0xd5];

fn hex_bytes(raw: &str) -> Result<Vec<u8>, String> {
    if raw.len() % 2 != 0 {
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
    let symbols = value["symbols"]
        .as_object()
        .ok_or("LFI-7003: the image has no `symbols` table")?;
    let entry_name = optional_flag(args, "entry").unwrap_or_else(|| "main".to_string());
    let entry = symbols
        .get(&entry_name)
        .ok_or_else(|| format!("LFI-7003: the image declares no entry `{entry_name}`"))?;
    let entry = hex_addr(entry.as_str().ok_or("LFI-7003: an entry address is not a string")?)?;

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
    let bti = std::env::var("AVM_CELL_BTI").as_deref() == Ok("1")
        || value["bti"].as_bool() == Some(true);
    if bti && cfg!(target_arch = "aarch64") {
        let missing: Vec<&String> = symbols
            .iter()
            .filter(|(_, addr)| {
                let off = addr
                    .as_str()
                    .and_then(|a| hex_addr(a).ok())
                    .map(|a| a.saturating_sub(base) as usize)
                    .unwrap_or(usize::MAX);
                text.get(off..off + BTI_C.len()) != Some(&BTI_C[..])
            })
            .map(|(name, _)| name)
            .collect();
        if !missing.is_empty() {
            return Err(format!(
                "LFI-4002: AVM_CELL_BTI=1 is set but {} of {} entry point(s) have no `bti c` pad \
                 (first: {:?}); refusing to map PROT_BTI over an unpadded entry",
                missing.len(),
                symbols.len(),
                missing.first(),
            ));
        }
    }

    map_text(base, &text, bti)?;
    for (pbase, ptext) in &providers {
        map_text(*pbase, ptext, bti)?;
    }

    let mut call_args = Vec::new();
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
                let f: unsafe extern "C" fn(i64, i64) -> i64 =
                    std::mem::transmute(entry as usize);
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
            _ => {
                return Err(
                    "LFI-7003: the CPS one-word ABI passes at most four arguments".into()
                )
            }
        }
    };
    println!(
        "entry={} x0={result} f64_bits={:#018x} bti={}",
        entry_name,
        result as u64,
        if page_has_bti(entry) { "on" } else { "off" }
    );
    Ok(())
}
