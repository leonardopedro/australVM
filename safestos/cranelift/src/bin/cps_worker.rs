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
