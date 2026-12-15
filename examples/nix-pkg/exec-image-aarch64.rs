//! exec-image-aarch64 — the AArch64 caller-supplied executor for
//! `avm-pkg load --exec`, and the half of PLAN_lfi.md L4 that enforces BTI.
//!
//! The package engine deliberately never jumps into a cell's machine code
//! (`avm-exec` is `unsafe`-free). `load --exec` hands the *relocated* image
//! over as an inherited descriptor (`--image /dev/fd/<n>`, an anonymous
//! memfd) and spawns this program in the runner's sandbox. This executor maps
//! that image executable at the base the loader recorded, maps each provider
//! at its recorded base, and calls the entry.
//!
//! ## BTI
//!
//! `avm-exec` checks the cell's text before it links it: under
//! `AVM_LFI_BTI=1` a declared entry without a `bti c` landing pad is refused
//! (`LFI-4002`), and a conforming image is marked (`LoadedImage::bti`) and
//! handed over with `AVM_CELL_BTI=1` in the child's environment. **This is
//! where that flag becomes enforcement**: the text is mapped `PROT_READ |
//! PROT_EXEC | PROT_BTI` (BTI = 0x10), so the kernel makes every indirect
//! branch into that page land on a `bti` instruction.
//!
//! The flag is not trusted blindly:
//! - every declared symbol's first word must be `bti c`, or the run is refused
//!   with `LFI-4002` — mapping `PROT_BTI` over an unpadded entry would fault at
//!   the first instruction instead of stopping with a reason;
//! - a kernel or CPU that refuses `PROT_BTI` makes the run fail closed, never
//!   silently unprotected.
//!
//! The page's real flags are read back from `/proc/self/smaps` and printed as
//! `bti=on|off` (`bt` in VmFlags), so "the pads are enforced" is an
//! observation rather than a promise. `bti-exec-selfcheck.sh` next to this file
//! runs exactly that.
//!
//! ## What this executor is not
//!
//! It does not allocate or install an arena: a cell whose memory was compiled
//! `--lfi-sandbox` carries its base as an immediate in the checked lowering, so
//! nothing here has to set x21.
//!
//! ## Runtime helpers
//!
//! A cell built from Austral source imports helpers the loader will not invent:
//! arithmetic lowers to `Austral.Pervasive::trappingAdd`/`trappingSubtract`/
//! `trappingMultiply`, and an if-expression to `__if_expr` (three arguments —
//! condition, then, else — because the CPS lowering has already computed both
//! arms). This executor maps one stub page at `STUB_BASE` and prints the table
//! with `--stubs`, so the caller passes exactly those addresses to
//! `avm-pkg load --resolve` instead of hard-coding them in a second place:
//!
//! A Float64 cell imports the bridge's remote names instead:
//! `au_f64_add`/`_subtract`/`_multiply`/`_divide` for arithmetic and
//! `au_f64_lt`/`_le`/`_gt`/`_ge`/`_eq`/`_ne` for comparisons
//! (`Compiler_cps.float_arith_call` and `float_compare_call`), with the value
//! being the IEEE bit pattern in one word. The table names those spellings, not
//! `au_fadd`: the symbol a built cell carries is what `--resolve` has to supply,
//! or the loader refuses the link.
//!
//! ```text
//! Austral.Pervasive::trappingAdd=0x20000000
//! Austral.Pervasive::trappingSubtract=0x20000040
//! Austral.Pervasive::trappingMultiply=0x20000080
//! __if_expr=0x200000c0
//! au_f64_multiply=0x20000180
//! au_f64_gt=0x20000280
//! ```
//!
//! The stubs are hand-encoded (the executor is compiled with plain `rustc` and
//! has no assembler): each starts with `bti c`, so the page can be mapped
//! `PROT_BTI` when the cell's own text is. The three integer arithmetic stubs
//! trap on signed overflow (`brk #1`, so the process dies of `SIGTRAP` instead
//! of wrapping); the float stubs do not — IEEE arithmetic has no overflow trap
//! and the bridge's own `f64` helpers wrap to ±∞ the same way.
//!
//! What the stubs are worth is measured, not assumed: without the table the
//! loader refuses such a cell outright (`unresolved symbol ...`), so the table is
//! what makes it executable; a zero-argument cell folds its arithmetic inline,
//! so `--selftest SYMBOL A B` calls each entry directly and the trap on overflow
//! is an observation (`SIGTRAP`) rather than a claim about machine code nobody
//! executed. `scripts/check-synthesis-verify` drives both, and its Float64
//! candidate is executed with `au_f64_multiply`/`au_f64_gt` resolved from this
//! table.
//!
//! AArch64-linux only. Compile with plain `rustc` (no cargo, no deps).

use std::ffi::c_void;

const PAGE: usize = 4096;
const PROT_READ: i32 = 1;
const PROT_WRITE: i32 = 2;
const PROT_EXEC: i32 = 4;
/// Linux's `PROT_BTI` (asm-generic). The kernel ignores or refuses it on a
/// host without the feature; this executor refuses rather than ignores.
const PROT_BTI: i32 = 0x10;
const MAP_PRIVATE: i32 = 0x02;
const MAP_ANONYMOUS: i32 = 0x20;
const MAP_FIXED: i32 = 0x10;
/// `bti c`, little-endian.
const BTI_C: [u8; 4] = [0x5f, 0x24, 0x03, 0xd5];

/// The stub page's base. Above the cell (0x1000_0000 in every caller here) and
/// below the provider stride, so an executor mapping both never collides.
const STUB_BASE: u64 = 0x2000_0000;

/// (name, byte offset, instructions). AArch64 instructions are 32 bits, little
/// endian; `bti c` leads every entry so a `blr` into the page lands on a pad.
/// `fmov d0, x0` / `fmov d1, x1`, then one scalar-double op, then `fmov x0, d0`:
/// the Float64 helpers also move a single 64-bit word, so the bit pattern is the
/// value and the CPS ABI is unchanged.
const FMOV_D0_X0: u32 = 0x9e670000;
const FMOV_D1_X1: u32 = 0x9e670021;
const FMOV_X0_D0: u32 = 0x9e660000;
/// `fcmp d0, d1` — sets N/Z/C/V the way the ordered/unordered conditions below
/// expect (an unordered pair sets N=0, Z=0, C=1, V=1).
const FCMP_D0_D1: u32 = 0x1e612000;

/// `cset x0, <cond>` — `csinc x0, xzr, xzr, <!cond>`, so the value is 1 exactly
/// when the condition holds and 0 otherwise (the Bool word the CPS ABI wants).
const fn cset(cond: u32) -> u32 {
    0x9a9f07e0 | ((cond ^ 1) << 12)
}

// The AArch64 condition codes the float comparisons use. `mi`/`ls`/`gt`/`ge`
// are the *ordered* forms: an unordered (NaN) pair sets V, which makes each of
// them false, exactly as the bridge's Rust `f64` comparisons behave.
const COND_EQ: u32 = 0x0;
const COND_NE: u32 = 0x1;
const COND_MI: u32 = 0x4;
const COND_LS: u32 = 0x9;
const COND_GE: u32 = 0xA;
const COND_GT: u32 = 0xC;

/// One float comparison stub: compare the two IEEE patterns as doubles, then
/// materialise the ordered condition as 0/1 in x0.
const fn fcmp_stub(cond: u32) -> [u32; 8] {
    [
        0xd503245f,
        FMOV_D0_X0,
        FMOV_D1_X1,
        FCMP_D0_D1,
        cset(cond),
        0xd65f03c0,
        0,
        0,
    ]
}

// A cell that does float arithmetic imports the bridge's remote names
// (`Compiler_cps.float_arith_call` / `float_compare_call`), not `au_fadd`: the
// `au_f64_*` spelling is what a built cell carries, so it is what the table has
// to name or the loader refuses the link (`unresolved symbol`).
const STUBS: [(&str, u64, [u32; 8]); 14] = [
    // adds x0, x0, x1; b.vs trap; ret; brk #1
    (
        "Austral.Pervasive::trappingAdd",
        0x00,
        [
            0xd503245f, 0xab010000, 0x54000046, 0xd65f03c0, 0xd4200020, 0, 0, 0,
        ],
    ),
    // subs x0, x0, x1; b.vs trap; ret; brk #1
    (
        "Austral.Pervasive::trappingSubtract",
        0x40,
        [
            0xd503245f, 0xeb010000, 0x54000046, 0xd65f03c0, 0xd4200020, 0, 0, 0,
        ],
    ),
    // The product can only overflow if the high half is not the sign of the low
    // half: smulh x2; mul x0; asr x3, x0, #63; cmp x2, x3; b.ne trap; ret; brk.
    (
        "Austral.Pervasive::trappingMultiply",
        0x80,
        [
            0xd503245f, 0x9b417c02, 0x9b017c00, 0x937ffc03, 0xeb03005f, 0x54000041, 0xd65f03c0,
            0xd4200020,
        ],
    ),
    // cmp x0, #0; csel x0, x1, x2, ne; ret — `cond != 0 ? then : else`
    (
        "__if_expr",
        0xC0,
        [0xd503245f, 0xf100001f, 0x9a821020, 0xd65f03c0, 0, 0, 0, 0],
    ),
    // fadd d0, d0, d1
    (
        "au_f64_add",
        0x100,
        [
            0xd503245f, FMOV_D0_X0, FMOV_D1_X1, 0x1e612800, FMOV_X0_D0, 0xd65f03c0, 0, 0,
        ],
    ),
    // fsub d0, d0, d1
    (
        "au_f64_subtract",
        0x140,
        [
            0xd503245f, FMOV_D0_X0, FMOV_D1_X1, 0x1e613800, FMOV_X0_D0, 0xd65f03c0, 0, 0,
        ],
    ),
    // fmul d0, d0, d1
    (
        "au_f64_multiply",
        0x180,
        [
            0xd503245f, FMOV_D0_X0, FMOV_D1_X1, 0x1e610800, FMOV_X0_D0, 0xd65f03c0, 0, 0,
        ],
    ),
    // fdiv d0, d0, d1
    (
        "au_f64_divide",
        0x1C0,
        [
            0xd503245f, FMOV_D0_X0, FMOV_D1_X1, 0x1e611800, FMOV_X0_D0, 0xd65f03c0, 0, 0,
        ],
    ),
    // The six ordered comparisons the CPS front lowers `< <= > >= = <>` to.
    ("au_f64_lt", 0x200, fcmp_stub(COND_MI)),
    ("au_f64_le", 0x240, fcmp_stub(COND_LS)),
    ("au_f64_gt", 0x280, fcmp_stub(COND_GT)),
    ("au_f64_ge", 0x2C0, fcmp_stub(COND_GE)),
    ("au_f64_eq", 0x300, fcmp_stub(COND_EQ)),
    ("au_f64_ne", 0x340, fcmp_stub(COND_NE)),
];

/// The table `--resolve` wants, as `SYMBOL=0xADDR` lines.
fn stub_table() -> String {
    STUBS
        .iter()
        .map(|(name, off, _)| format!("{name}={:#x}", STUB_BASE + off))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Call one stub directly: `--selftest SYMBOL A B` prints `result=<i64>`.
///
/// This exists because the stubs cannot otherwise be measured: a zero-argument
/// cell folds its constants, so the lowered guard keeps arithmetic inline and
/// never reaches the helper. Calling the page directly is what lets the trap on
/// overflow be an observation (`--selftest …` on an overflowing pair dies of
/// `SIGTRAP`) instead of a claim about machine code nobody executed.
fn selftest(symbol: &str, args: &[i64]) -> Result<(), String> {
    let (_, offset, _) = STUBS
        .iter()
        .find(|(name, _, _)| *name == symbol)
        .ok_or_else(|| {
            format!(
                "--selftest: {:?} is not one of {}",
                symbol,
                STUBS.iter().map(|(n, _, _)| *n).collect::<Vec<_>>().join(", ")
            )
        })?;
    install_stubs(false)?;
    let address = STUB_BASE + offset;
    // SAFETY: the page was mapped RX above, this entry is one of the stubs that
    // was written there, and the CPS ABI for these helpers is integer arguments
    // in x0, x1 and (for `__if_expr`) x2, with the result in x0. The arity is
    // the caller's to state, so a two-argument call of the three-argument stub
    // is a usage error rather than an uninitialised x2.
    let result = match args.len() {
        2 => {
            let f: unsafe extern "C" fn(i64, i64) -> i64 =
                unsafe { std::mem::transmute(address as usize) };
            unsafe { f(args[0], args[1]) }
        }
        3 => {
            let f: unsafe extern "C" fn(i64, i64, i64) -> i64 =
                unsafe { std::mem::transmute(address as usize) };
            unsafe { f(args[0], args[1], args[2]) }
        }
        n => return Err(format!("--selftest takes two or three arguments, got {n}")),
    };
    println!("result={result}");
    Ok(())
}

/// Install the stubs once, at the same protection the cell text gets.
fn install_stubs(bti: bool) -> Result<(), String> {
    let page = map_at(STUB_BASE, PAGE, PROT_READ | PROT_WRITE)?;
    for (name, off, words) in STUBS.iter() {
        // A stub ends at its first zero word: the trailing slots are padding.
        let len = words.iter().position(|w| *w == 0).unwrap_or(words.len());
        let mut bytes = Vec::with_capacity(len * 4);
        for word in &words[..len] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        // SAFETY: `off` is a multiple of 0x10 inside the page mapped above, and
        // a stub is at most 32 bytes, so it cannot cross into its neighbour
        // (which starts at the next multiple of 0x10) or off the page.
        assert!(
            bytes.len() <= 0x40,
            "stub {name} is {} bytes and would overrun the next entry",
            bytes.len()
        );
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), page.add(*off as usize), bytes.len())
        };
    }
    // The stub page is written through stores, so the instruction side has to be
    // synchronised before anything branches into it.
    unsafe { flush_icache(STUB_BASE, PAGE as u64) };
    let prot = if bti {
        PROT_READ | PROT_EXEC | PROT_BTI
    } else {
        PROT_READ | PROT_EXEC
    };
    if unsafe { mprotect(page as *mut c_void, PAGE, prot) } != 0 {
        return Err(format!(
            "mprotect of the stub page failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(())
}

extern "C" {
    fn mmap(
        addr: *mut c_void,
        len: usize,
        prot: i32,
        flags: i32,
        fd: i32,
        offset: i64,
    ) -> *mut c_void;
    fn mprotect(addr: *mut c_void, len: usize, prot: i32) -> i32;
}

fn map_at(addr: u64, len: usize, prot: i32) -> Result<*mut u8, String> {
    let p = unsafe {
        mmap(
            addr as *mut c_void,
            len,
            prot,
            MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED,
            -1,
            0,
        )
    };
    if p as isize == -1 {
        return Err(format!(
            "mmap at {addr:#x} ({len} bytes) failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(p as *mut u8)
}

/// AArch64 has no coherent I-cache: stores that write instructions are visible
/// to the data side after the `mprotect`, but the instruction side may still
/// hold the old (or uninitialised) bytes, so the first `blr` faults with
/// SIGILL. Clean to the point of unification, invalidate, and synchronise —
/// the sequence `__clear_cache` performs, written out because the executor is
/// compiled with plain `rustc` and must not depend on a libgcc symbol.
#[cfg(target_arch = "aarch64")]
unsafe fn flush_icache(start: u64, len: u64) {
    let ctr: u64;
    // CTR_EL0: DminLine in bits 19:16, IminLine in bits 3:0, both log2 of words.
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

fn page_down(addr: u64) -> u64 {
    addr & !(PAGE as u64 - 1)
}

fn page_up(addr: u64) -> u64 {
    page_down(addr + PAGE as u64 - 1)
}

fn hex_bytes(s: &str) -> Result<Vec<u8>, String> {
    if s.len() % 2 != 0 {
        return Err("odd-length hex text".into());
    }
    let nib = |c: u8| -> Result<u8, String> {
        match c {
            b'0'..=b'9' => Ok(c - b'0'),
            b'a'..=b'f' => Ok(c - b'a' + 10),
            b'A'..=b'F' => Ok(c - b'A' + 10),
            _ => Err(format!("bad hex digit {:?}", c as char)),
        }
    };
    s.as_bytes()
        .chunks(2)
        .map(|pair| Ok((nib(pair[0])? << 4) | nib(pair[1])?))
        .collect()
}

fn hex_u64(v: &str) -> Result<u64, String> {
    u64::from_str_radix(v.trim_start_matches("0x"), 16)
        .map_err(|e| format!("bad hex address {v:?}: {e}"))
}

/// A `"key": "value"` pair from the loader's document — a full JSON parser
/// would be a dependency, and the loader's shape is fixed (see `avm-exec`'s
/// `render_image`).
fn field_from<'a>(doc: &'a str, key: &str) -> Result<&'a str, String> {
    let pat = format!("\"{key}\":");
    let start = doc
        .find(&pat)
        .ok_or_else(|| format!("the image has no `{key}`"))?;
    let rest = doc[start + pat.len()..].trim_start();
    match rest.strip_prefix('"') {
        Some(s) => {
            let end = s
                .find('"')
                .ok_or_else(|| format!("`{key}` is unterminated"))?;
            Ok(&s[..end])
        }
        None => {
            // Numeric fields (the `bti` flag) arrive unquoted.
            let end = rest
                .find(|c: char| c == ',' || c == '}' || c.is_whitespace())
                .unwrap_or(rest.len());
            Ok(&rest[..end])
        }
    }
}

/// The `"symbols"` object: `{ "name": "0xN", … }`, name → address.
fn symbols_from(doc: &str) -> Result<Vec<(String, u64)>, String> {
    let key = "\"symbols\":";
    let start = doc
        .find(key)
        .ok_or_else(|| "the image has no `symbols`".to_string())?;
    let rest = &doc[start + key.len()..];
    let end = rest
        .find('}')
        .ok_or_else(|| "`symbols` is unterminated".to_string())?;
    let body = &rest[..end];
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(q) = body[i..].find('"') {
        let name_start = i + q + 1;
        let name_end = name_start
            + body[name_start..]
                .find('"')
                .ok_or_else(|| "a symbol name is unterminated".to_string())?;
        let name = body[name_start..name_end].to_string();
        let after = body[name_end..]
            .find(':')
            .ok_or_else(|| format!("symbol {name:?} has no address"))?;
        let raw = &body[name_end + after + 1..];
        // `trim_start` shifts offsets, so the leading whitespace is measured
        // and carried separately rather than lost with the slice.
        let lead = raw.len() - raw.trim_start().len();
        let value = raw[lead..]
            .strip_prefix('"')
            .ok_or_else(|| format!("symbol {name:?}'s address is not a string"))?;
        let vend = value
            .find('"')
            .ok_or_else(|| format!("symbol {name:?}'s address is unterminated"))?;
        out.push((name, hex_u64(&value[..vend])?));
        i = name_end + after + 1 + lead + vend + 2;
        if i >= body.len() {
            break;
        }
    }
    Ok(out)
}

/// Provider images: `{"base": "0x…", "text": "…"}` objects.
fn providers_from(doc: &str) -> Result<Vec<(u64, Vec<u8>)>, String> {
    let key = "\"providers\":";
    let Some(start) = doc.find(key) else {
        return Ok(Vec::new());
    };
    let mut rest = &doc[start + key.len()..];
    let mut out = Vec::new();
    while let Some(bi) = rest.find("\"base\":") {
        let after = rest[bi + 7..].trim_start();
        let after = after
            .strip_prefix('"')
            .ok_or_else(|| "a provider `base` is not a string".to_string())?;
        let end = after
            .find('"')
            .ok_or_else(|| "a provider `base` is unterminated".to_string())?;
        let base = hex_u64(&after[..end])?;
        let after_base = &after[end..];
        let ti = after_base
            .find("\"text\":")
            .ok_or_else(|| "a provider entry has no `text`".to_string())?;
        let after_text = after_base[ti + 7..].trim_start();
        let after_text = after_text
            .strip_prefix('"')
            .ok_or_else(|| "a provider `text` is not a string".to_string())?;
        let tend = after_text
            .find('"')
            .ok_or_else(|| "a provider `text` is unterminated".to_string())?;
        out.push((base, hex_bytes(&after_text[..tend])?));
        rest = &after_text[tend..];
    }
    Ok(out)
}

/// Does every declared entry in this text start with the landing pad?
///
/// The document's symbol list also names entries that are *not* in this text —
/// the stubs this executor installs (`trappingMultiply`, …) and a provider's
/// functions at their own base. Those are checked where they live (the stub
/// page is padded by construction, a provider cell by `lfi-verify`), so an
/// address outside `[base, base + text.len())` is skipped rather than counted
/// as an unpadded entry, which it cannot be: there is no word here to read.
fn entries_are_padded(text: &[u8], base: u64, symbols: &[(String, u64)]) -> Result<(), String> {
    let inside: Vec<&(String, u64)> = symbols
        .iter()
        .filter(|(_, addr)| {
            let off = addr.saturating_sub(base) as usize;
            off + BTI_C.len() <= text.len()
        })
        .collect();
    let missing: Vec<&str> = inside
        .iter()
        .filter(|(_, addr)| {
            let off = addr.saturating_sub(base) as usize;
            text.get(off..off + BTI_C.len()) != Some(&BTI_C[..])
        })
        .map(|(name, _)| name.as_str())
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    Err(format!(
        "LFI-4002: AVM_CELL_BTI=1 is set but {} of {} entry point(s) have no `bti c` pad \
         (first: {:?}); refusing to map PROT_BTI over an unpadded entry, which would fault \
         at its first instruction",
        missing.len(),
        inside.len(),
        missing.first(),
    ))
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

fn main() -> Result<(), String> {
    let mut image: Option<std::path::PathBuf> = None;
    let mut want_bti: Option<bool> = None;
    let mut print_stubs = false;
    let mut selftest_call: Option<(String, Vec<i64>)> = None;
    let mut args = std::env::args_os().skip(1);
    while let Some(a) = args.next() {
        match a.to_str() {
            Some("--stubs") => print_stubs = true,
            Some("--selftest") => {
                let symbol = args
                    .next()
                    .and_then(|s| s.to_str().map(str::to_string))
                    .ok_or_else(|| "--selftest needs SYMBOL A B".to_string())?;
                // `--selftest` is a terminal mode, so the rest of the command
                // line is its arguments: numbers up to three, then anything
                // else stops the list.
                let rest: Vec<String> = args
                    .by_ref()
                    .filter_map(|s| s.to_str().map(str::to_string))
                    .collect();
                let mut numbers = Vec::new();
                for raw in &rest {
                    match raw.parse::<i64>() {
                        Ok(value) if numbers.len() < 3 => numbers.push(value),
                        _ => break,
                    }
                }
                if numbers.len() < 2 {
                    return Err("--selftest needs SYMBOL A B [C]".into());
                }
                selftest_call = Some((symbol, numbers));
            }
            Some("--image") => {
                image = Some(
                    args.next()
                        .map(std::path::PathBuf::from)
                        .ok_or_else(|| "--image needs a path".to_string())?,
                );
            }
            // Lets the self-check pin both halves on one host.
            Some("--no-bti") => want_bti = Some(false),
            Some("--bti") => want_bti = Some(true),
            _ => {}
        }
    }
    if print_stubs {
        println!("{}", stub_table());
        return Ok(());
    }
    if let Some((symbol, numbers)) = selftest_call {
        return selftest(&symbol, &numbers);
    }
    let image = image
        .ok_or_else(|| "usage: exec-image-aarch64 (--image PATH | --stubs)".to_string())?;
    let doc = std::fs::read_to_string(&image)
        .map_err(|e| format!("read {}: {e}", image.display()))?;

    let bti = want_bti.unwrap_or_else(|| {
        std::env::var("AVM_CELL_BTI").as_deref() == Ok("1") || field_from(&doc, "bti") == Ok("true")
    });

    // The helpers the cell's own text imports. Installed before the cell is
    // mapped, so a call is never patched to an unmapped address.
    install_stubs(bti)?;

    let base = hex_u64(field_from(&doc, "base")?)?;
    if base % PAGE as u64 != 0 {
        return Err(format!("image base {base:#x} is not page-aligned"));
    }
    let text = hex_bytes(field_from(&doc, "text")?)?;
    let symbols = symbols_from(&doc)?;
    if symbols.is_empty() {
        return Err("the image declares no entry point".into());
    }
    let entry = symbols
        .iter()
        .find(|(name, _)| name == "main")
        .or_else(|| {
            symbols
                .iter()
                .find(|(name, _)| name == "compute")
                .or_else(|| symbols.first())
        })
        .map(|(name, addr)| (name.clone(), *addr))
        .expect("checked non-empty");

    // The loader already refuses unpadded cell text; this is the second net, at
    // the mapping that would otherwise carry the flag.
    if bti {
        if let Err(e) = entries_are_padded(&text, base, &symbols) {
            // Exit 3, not the generic failure path: a caller distinguishes "the
            // image is not BTI-conforming" from "this executor could not run".
            eprintln!("exec-image-aarch64: {e}");
            std::process::exit(3);
        }
    }

    let span = page_up(base + text.len() as u64) - page_down(base);
    let start = page_down(base);
    let mapped = map_at(start, span as usize, PROT_READ | PROT_WRITE)?;
    // SAFETY: the mapping is `span` bytes starting at `start`, and `base` is
    // inside it, which is what bounds this copy.
    unsafe {
        std::ptr::copy_nonoverlapping(text.as_ptr(), mapped.add((base - start) as usize), text.len())
    };
    unsafe { flush_icache(start, span) };

    for (pbase, ptext) in providers_from(&doc)? {
        let pstart = page_down(pbase);
        let pspan = page_up(pbase + ptext.len() as u64) - pstart;
        let pmapped = map_at(pstart, pspan as usize, PROT_READ | PROT_WRITE)?;
        // SAFETY: same bound as above, for the provider's own mapping.
        unsafe {
            std::ptr::copy_nonoverlapping(
                ptext.as_ptr(),
                pmapped.add((pbase - pstart) as usize),
                ptext.len(),
            )
        };
        unsafe { flush_icache(pstart, pspan) };
        let prot = if bti {
            PROT_READ | PROT_EXEC | PROT_BTI
        } else {
            PROT_READ | PROT_EXEC
        };
        if unsafe { mprotect(pstart as *mut c_void, pspan as usize, prot) } != 0 {
            return Err(format!(
                "mprotect({:#x}, {pspan}, {prot:#x}) failed: {}; refusing to run a provider {}",
                pstart,
                std::io::Error::last_os_error(),
                if bti {
                    "without the BTI guarantee it was promised"
                } else {
                    "executable"
                }
            ));
        }
    }

    let prot = if bti {
        PROT_READ | PROT_EXEC | PROT_BTI
    } else {
        PROT_READ | PROT_EXEC
    };
    if unsafe { mprotect(start as *mut c_void, span as usize, prot) } != 0 {
        return Err(format!(
            "mprotect({start:#x}, {span}, {prot:#x}) failed: {}; refusing to run {}",
            std::io::Error::last_os_error(),
            if bti {
                "text whose BTI pads would not be enforced"
            } else {
                "the image"
            }
        ));
    }

    // The CPS ABI passes every value in one 64-bit register, so a Float64
    // result is its IEEE-754 bit pattern in x0.
    let f: unsafe extern "C" fn() -> i64 = unsafe { std::mem::transmute(entry.1 as usize) };
    let result = unsafe { f() };
    let enforced = page_has_bti(base);
    println!(
        "entry={} x0={result} f64_bits={:#018x} bti={}",
        entry.0,
        result,
        if enforced { "on" } else { "off" }
    );
    // `bti=on` is an observation, not a request: if the flag was honoured the
    // page says so, and the caller can assert it.
    if bti && !enforced {
        eprintln!(
            "exec-image-aarch64: PROT_BTI was requested but the text page does not carry the \
             BTI flag (this kernel or CPU does not support it)"
        );
        std::process::exit(3);
    }
    Ok(())
}
