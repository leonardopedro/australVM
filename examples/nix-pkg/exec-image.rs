//! exec-image — the caller-supplied executor for `avm-pkg load --exec`.
//!
//! The package engine deliberately never jumps into a cell's machine code
//! (`avm-exec` is `unsafe`-free). `load --exec` hands the *relocated* image
//! over as an inherited descriptor (`--image /dev/fd/<n>`, an anonymous
//! memfd) and spawns this program in the runner's sandbox; mapping and
//! calling the image is therefore the caller's job. This file is that caller
//! for the `examples/nix-pkg` integration test.
//!
//! It maps the image at the base `avm-pkg load --base` was given, maps every
//! provider image at the base the loader recorded for it (so the owner's
//! call sites, already patched with those addresses, land in real provider
//! code), resolves the arithmetic helpers to fixed-address stubs (the loader
//! was told the same addresses with `--resolve`), calls `main` and prints the
//! returned word. The CPS engine passes every value in one 64-bit register,
//! so a Float64 result is its IEEE-754 bit pattern in `rax`; the line carries
//! both readings and the caller checks the one its module returns:
//!
//! ```text
//! rax=<i64> f64_bits=<float from those bits>
//! ```
//!
//! AArch64 note (PLAN_lfi.md L4): the loader passes `AVM_CELL_BTI=1` when the
//! image's text has a `bti c` pad at every declared entry, and an AArch64
//! executor mapping that image must then ask for `PROT_BTI` (0x10) — with
//! `mmap`/`mprotect` on the text, or the ELF
//! `GNU_PROPERTY_AARCH64_FEATURE_1_BTI` note — or the pads are advisory. This
//! file maps x86_64 only, so it never sees that variable.
//!
//! The stub page is the same table the AArch64 executor maps (same names, same
//! bodies, same traps), printed with `--stubs` so the caller passes those
//! addresses to `avm-pkg load --resolve` instead of keeping a second copy. The
//! integer arithmetic stubs trap on signed overflow (`jo` → `int3`, so the
//! process dies of `SIGTRAP` instead of wrapping); the Float64 ones do not —
//! IEEE arithmetic has no overflow trap. `--selftest SYMBOL A B [C]` calls one
//! entry directly, which is how the traps are observed rather than claimed.
//!
//! x86_64-linux only. Compile with plain `rustc` (no cargo, no deps); to run the
//! stub page on a non-x86_64 host, build it statically for emulation:
//!
//! ```text
//! rustc --target x86_64-unknown-linux-musl -O \
//!       -C linker=rust-lld -C link-self-contained=yes -o exec-image exec-image.rs
//! qemu-x86_64 ./exec-image --selftest au_f64_lt <bits> <bits>
//! ```

use std::ffi::c_void;
use std::io::Write;

const CELL_BASE: u64 = 0x1000_0000;
const STUB_BASE: u64 = 0x2000_0000;
const PAGE: usize = 4096;

// Helpers the CPS lowering calls. `cell_builder`'s cells import them by these
// names; the loader patches call sites with whatever address the caller passes
// to `--resolve`, so the table — not a constant in a caller — owns the offsets,
// and the first five keep the addresses earlier revisions of this file used.
const TRAPPING_ADD: u64 = 0x00;
const TRAPPING_MUL: u64 = 0x10;
const F_ADD: u64 = 0x20;
const F_SUB: u64 = 0x40;
const F_MUL: u64 = 0x60;
const F_DIV: u64 = 0x80;
const TRAPPING_SUB: u64 = 0xa0;
const IF_EXPR: u64 = 0xc0;
const F_LT: u64 = 0xe0;
const F_LE: u64 = 0x100;
const F_GT: u64 = 0x120;
const F_GE: u64 = 0x140;
const F_EQ: u64 = 0x160;
const F_NE: u64 = 0x180;

// `rax = rdi + rsi`, then `jo trap`: `int3` is this host's `SIGTRAP`, the same
// observation the AArch64 page makes with `brk #1`.
const ADD_TRAPPING: [u8; 10] = [
    0x48, 0x89, 0xf8, // mov rax, rdi
    0x48, 0x01, 0xf0, // add rax, rsi
    0x70, 0x01, // jo +1 (over the `ret`, onto `int3`)
    0xc3, // ret
    0xcc, // int3
];
const SUB_TRAPPING: [u8; 10] = [
    0x48, 0x89, 0xf8, // mov rax, rdi
    0x48, 0x29, 0xf0, // sub rax, rsi
    0x70, 0x01, // jo +1
    0xc3, // ret
    0xcc, // int3
];
// `imul` sets OF exactly when the 64-bit product does not fit, including
// INT64_MIN * -1, so no divide-back check is needed.
const MUL_TRAPPING: [u8; 11] = [
    0x48, 0x89, 0xf8, // mov rax, rdi
    0x48, 0x0f, 0xaf, 0xc6, // imul rax, rsi
    0x70, 0x01, // jo +1
    0xc3, // ret
    0xcc, // int3
];
// `cond != 0 ? then : else` — the CPS lowering has already computed both arms.
const IF_BODY: [u8; 12] = [
    0x48, 0x83, 0xff, 0x00, // cmp rdi, 0
    0x48, 0x89, 0xd0, // mov rax, rdx
    0x48, 0x0f, 0x45, 0xc6, // cmovne rax, rsi
    0xc3, // ret
];

/// `movq xmm0, rdi; movq xmm1, rsi; <op>sd xmm0, xmm1; movq rax, xmm0; ret`
/// — the Float64 helpers take and return the IEEE bit pattern in one word, so
/// the CPS ABI is unchanged. The SSE opcodes are add 0x58, sub 0x5c, mul 0x59,
/// div 0x5e.
const fn float_stub(sse: u8) -> [u8; 20] {
    [
        0x66, 0x48, 0x0f, 0x6e, 0xc7, // movq xmm0, rdi
        0x66, 0x48, 0x0f, 0x6e, 0xce, // movq xmm1, rsi
        0xf2, 0x0f, sse, 0xc1, // <op>sd xmm0, xmm1
        0x66, 0x48, 0x0f, 0x7e, 0xc0, // movq rax, xmm0
        0xc3, // ret
    ]
}

const F_ADD_BYTES: [u8; 20] = float_stub(0x58);
const F_SUB_BYTES: [u8; 20] = float_stub(0x5c);
const F_MUL_BYTES: [u8; 20] = float_stub(0x59);
const F_DIV_BYTES: [u8; 20] = float_stub(0x5e);

/// The Float64 comparisons: `ucomisd` then the *ordered* condition. Unordered
/// (NaN) sets ZF=PF=CF=1, so `lt`/`le`/`eq` AND with `setnp` and `gt`/`ge` need
/// only `seta`/`setae` (both require CF=0). `ne` ORs in `setp`, because the
/// bridge's `f64` `!=` — like OCaml's `<>` — is true for a NaN pair.
///
/// The operands arrive as bit patterns in `rdi`/`rsi` (one-word CPS ABI), so the
/// load into `xmm0`/`xmm1` comes first, exactly as in `float_stub`. Without it
/// `ucomisd` reads whatever the caller left in the vector registers, which made
/// `le`/`ge`/`eq`/`ne` agree with the expected answer by accident on zeroed
/// registers while `lt` was wrong — measured under `qemu-x86_64`.
const fn compare_stub(set: u8) -> [u8; 27] {
    [
        0x66, 0x48, 0x0f, 0x6e, 0xc7, // movq xmm0, rdi
        0x66, 0x48, 0x0f, 0x6e, 0xce, // movq xmm1, rsi
        0x66, 0x0f, 0x2e, 0xc1, // ucomisd xmm0, xmm1
        0x0f, set, 0xc0, // set<cc> al
        0x0f, 0x9b, 0xc1, // setnp cl
        0x20, 0xc8, // and al, cl
        0x48, 0x0f, 0xb6, 0xc0, // movzx rax, al
        0xc3, // ret
    ]
}

/// The same, for a condition whose unordered case is the *true* answer.
const fn compare_ne_stub() -> [u8; 27] {
    [
        0x66, 0x48, 0x0f, 0x6e, 0xc7, // movq xmm0, rdi
        0x66, 0x48, 0x0f, 0x6e, 0xce, // movq xmm1, rsi
        0x66, 0x0f, 0x2e, 0xc1, // ucomisd xmm0, xmm1
        0x0f, 0x95, 0xc0, // setne al
        0x0f, 0x9a, 0xc1, // setp cl
        0x08, 0xc8, // or al, cl
        0x48, 0x0f, 0xb6, 0xc0, // movzx rax, al
        0xc3, // ret
    ]
}

/// `gt`/`ge` are the two comparisons that need no `setnp` guard.
const GT_BYTES: [u8; 22] = [
    0x66, 0x48, 0x0f, 0x6e, 0xc7, // movq xmm0, rdi
    0x66, 0x48, 0x0f, 0x6e, 0xce, // movq xmm1, rsi
    0x66, 0x0f, 0x2e, 0xc1, // ucomisd xmm0, xmm1
    0x0f, 0x97, 0xc0, // seta al  (CF=0 && ZF=0; unordered has CF=1)
    0x48, 0x0f, 0xb6, 0xc0, // movzx rax, al
    0xc3, // ret
];
const GE_BYTES: [u8; 22] = [
    0x66, 0x48, 0x0f, 0x6e, 0xc7, // movq xmm0, rdi
    0x66, 0x48, 0x0f, 0x6e, 0xce, // movq xmm1, rsi
    0x66, 0x0f, 0x2e, 0xc1, // ucomisd xmm0, xmm1
    0x0f, 0x93, 0xc0, // setae al (CF=0; unordered has CF=1)
    0x48, 0x0f, 0xb6, 0xc0, // movzx rax, al
    0xc3, // ret
];
const LT_BYTES: [u8; 27] = compare_stub(0x92); // setb
const LE_BYTES: [u8; 27] = compare_stub(0x96); // setbe
const EQ_BYTES: [u8; 27] = compare_stub(0x94); // sete
const NE_BYTES: [u8; 27] = compare_ne_stub();

/// (symbol the cell imports, offset in the stub page, body).
///
/// A Float64 cell imports the bridge's remote names (`au_f64_multiply`, not
/// `au_fmul`), so both spellings are mapped: the legacy `au_f*` names are what
/// `run.sh` already resolved and they are the same body, so a table that named
/// only one set would either break that script or leave a built cell
/// unlinked.
const STUBS: [(&str, u64, &[u8]); 18] = [
    ("Austral.Pervasive::trappingAdd", TRAPPING_ADD, &ADD_TRAPPING),
    ("Austral.Pervasive::trappingMultiply", TRAPPING_MUL, &MUL_TRAPPING),
    ("Austral.Pervasive::trappingSubtract", TRAPPING_SUB, &SUB_TRAPPING),
    ("__if_expr", IF_EXPR, &IF_BODY),
    ("au_f64_add", F_ADD, &F_ADD_BYTES),
    ("au_fadd", F_ADD, &F_ADD_BYTES),
    ("au_f64_subtract", F_SUB, &F_SUB_BYTES),
    ("au_fsub", F_SUB, &F_SUB_BYTES),
    ("au_f64_multiply", F_MUL, &F_MUL_BYTES),
    ("au_fmul", F_MUL, &F_MUL_BYTES),
    ("au_f64_divide", F_DIV, &F_DIV_BYTES),
    ("au_fdiv", F_DIV, &F_DIV_BYTES),
    ("au_f64_lt", F_LT, &LT_BYTES),
    ("au_f64_le", F_LE, &LE_BYTES),
    ("au_f64_gt", F_GT, &GT_BYTES),
    ("au_f64_ge", F_GE, &GE_BYTES),
    ("au_f64_eq", F_EQ, &EQ_BYTES),
    ("au_f64_ne", F_NE, &NE_BYTES),
];

/// The table `--resolve` wants, as `SYMBOL=0xADDR` lines (one per alias, since
/// the loader matches by name).
fn stub_table() -> String {
    STUBS
        .iter()
        .map(|(name, offset, _)| format!("{name}={:#x}", STUB_BASE + offset))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(all(target_arch = "x86_64", target_os = "linux"))]
mod imp {
    use super::*;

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

    const PROT_READ: i32 = 1;
    const PROT_WRITE: i32 = 2;
    const PROT_EXEC: i32 = 4;
    const MAP_PRIVATE: i32 = 0x02;
    const MAP_ANONYMOUS: i32 = 0x20;
    const MAP_FIXED: i32 = 0x10;

    /// Map an anonymous region at an exact address with the given protection.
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
            return Err(format!("mmap at {addr:#x} ({len} bytes) failed"));
        }
        Ok(p as *mut u8)
    }

    /// Write every entry of [`STUBS`] into the page, then make it executable.
    /// Aliases share an offset and write the same bytes twice, which is how the
    /// two symbol spellings reach one body.
    fn install_stubs() -> Result<(), String> {
        let page = map_at(STUB_BASE, PAGE, PROT_READ | PROT_WRITE)?;
        for (name, offset, bytes) in STUBS.iter() {
            let next = STUBS
                .iter()
                .filter(|(_, o, _)| *o > *offset)
                .map(|(_, o, _)| *o)
                .min()
                .unwrap_or(PAGE as u64);
            assert!(
                *offset + bytes.len() as u64 <= next,
                "stub {name} is {} bytes and would overrun the entry at {next:#x}",
                bytes.len()
            );
            // SAFETY: `offset` is inside the page mapped above and the assert
            // keeps the body from reaching the next entry's first byte.
            unsafe {
                std::ptr::copy_nonoverlapping(
                    bytes.as_ptr(),
                    page.add(*offset as usize),
                    bytes.len(),
                )
            };
        }
        if unsafe { mprotect(page as *mut c_void, PAGE, PROT_READ | PROT_EXEC) } != 0 {
            return Err(format!(
                "mprotect of the stub page failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(())
    }

    /// Call one stub directly: `--selftest SYMBOL A B` prints `result=<i64>`.
    ///
    /// A zero-argument cell folds its constants, so the lowered arithmetic
    /// never reaches the helper and the trap would otherwise be a claim about
    /// machine code nobody executed. Calling the page directly is what makes it
    /// an observation: an overflowing pair dies of `SIGTRAP` here too.
    fn selftest(symbol: &str, args: &[i64]) -> Result<(), String> {
        let offset = STUBS
            .iter()
            .find(|(name, _, _)| *name == symbol)
            .map(|(_, offset, _)| *offset)
            .ok_or_else(|| {
                format!(
                    "--selftest: {:?} is not one of {}",
                    symbol,
                    STUBS.iter().map(|(n, _, _)| *n).collect::<Vec<_>>().join(", ")
                )
            })?;
        install_stubs()?;
        let address = STUB_BASE + offset;
        // SAFETY: the page was mapped RX above, this entry is one of the stubs
        // written there, and the CPS ABI for these helpers is integer arguments
        // in rdi/rsi/rdx with the result in rax. The arity is the caller's to
        // state, so a two-argument call of the three-argument stub is a usage
        // error rather than an uninitialised rdx.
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

    fn hex_bytes(s: &str) -> Result<Vec<u8>, String> {
        if s.len() % 2 != 0 {
            return Err("odd-length hex text".into());
        }
        let mut out = Vec::with_capacity(s.len() / 2);
        let b = s.as_bytes();
        let nib = |c: u8| -> Result<u8, String> {
            match c {
                b'0'..=b'9' => Ok(c - b'0'),
                b'a'..=b'f' => Ok(c - b'a' + 10),
                b'A'..=b'F' => Ok(c - b'A' + 10),
                _ => Err(format!("bad hex digit {:?}", c as char)),
            }
        };
        for pair in b.chunks(2) {
            out.push((nib(pair[0])? << 4) | nib(pair[1])?);
        }
        Ok(out)
    }

    /// The `providers` array: each entry's base and relocated text. The
    /// loader emits only `{"base": "0x…", "text": "…"}` objects there, so
    /// scanning pairs after the `"providers"` key is exact; any other shape
    /// (missing base, missing text, odd hex) fails loudly.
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

    /// The fields this executor needs, read from the staged image
    /// document. A full JSON parser would be a dependency; the loader's
    /// shape is fixed and these scans fail loudly when it changes.
    fn field_from<'a>(doc: &'a str, key: &str) -> Result<&'a str, String> {
        let pat = format!("\"{key}\":");
        let start = doc
            .find(&pat)
            .ok_or_else(|| format!("the image has no `{key}`"))?;
        let rest = &doc[start + pat.len()..];
        let rest = rest.trim_start();
        let rest = rest
            .strip_prefix('"')
            .ok_or_else(|| format!("`{key}` is not a string"))?;
        let end = rest
            .find('"')
            .ok_or_else(|| format!("`{key}` is unterminated"))?;
        Ok(&rest[..end])
    }

    fn hex_u64(v: &str) -> Result<u64, String> {
        u64::from_str_radix(v.trim_start_matches("0x"), 16)
            .map_err(|e| format!("bad hex address {v:?}: {e}"))
    }

    pub fn main() -> Result<(), String> {
        let mut image: Option<std::path::PathBuf> = None;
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
                    // `--selftest` is a terminal mode, so the rest of the
                    // command line is its arguments: numbers up to three, then
                    // anything else stops the list.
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
            .ok_or_else(|| "usage: exec-image (--image PATH | --stubs)".to_string())?;
        let doc = std::fs::read_to_string(&image)
            .map_err(|e| format!("read {}: {e}", image.display()))?;

        let base = hex_u64(field_from(&doc, "base")?)?;
        if base != CELL_BASE {
            return Err(format!(
                "image base {base:#x} is not the {CELL_BASE:#x} this executor maps; \
                 pass `avm-pkg load --base {CELL_BASE:#x}`"
            ));
        }
        let text = hex_bytes(field_from(&doc, "text")?)?;
        // The symbol table is an object; `main` is the entry point.
        let sym_start = doc
            .find("\"symbols\":")
            .ok_or_else(|| "cell.json has no `symbols`".to_string())?;
        let entry = {
            let rest = &doc[sym_start..];
            let pat = "\"main\":";
            let i = rest
                .find(pat)
                .ok_or_else(|| "cell.json's symbol table has no `main`".to_string())?;
            let after = rest[i + pat.len()..].trim_start();
            let after = after
                .strip_prefix('"')
                .ok_or_else(|| "main's address is not a string".to_string())?;
            let end = after.find('"').ok_or_else(|| "main's address is unterminated".to_string())?;
            hex_u64(&after[..end])?
        };

        install_stubs()?;
        let len = text.len().div_ceil(PAGE) * PAGE;

        // Providers are mapped exactly where the loader linked them: the
        // owner's patched call sites carry these absolute addresses. Refuse
        // an overlapping or unaligned layout rather than silently mapping
        // over the owner or the stub page.
        let providers = providers_from(&doc)?;
        let mut spans: Vec<(u64, u64, &str)> = vec![
            (base, base + len as u64, "owner"),
            (STUB_BASE, STUB_BASE + PAGE as u64, "stub page"),
        ];
        for (pbase, ptext) in &providers {
            let plen = ptext.len().div_ceil(PAGE) * PAGE;
            if pbase % PAGE as u64 != 0 {
                return Err(format!("provider base {pbase:#x} is not page-aligned"));
            }
            let pend = pbase
                .checked_add(plen as u64)
                .ok_or_else(|| format!("provider at {pbase:#x} overflows"))?;
            for (s, e, what) in &spans {
                if *pbase < *e && *s < pend {
                    return Err(format!(
                        "provider [{pbase:#x}, {pend:#x}) overlaps {what} [{s:#x}, {e:#x})"
                    ));
                }
            }
            spans.push((*pbase, pend, "provider"));
        }
        for (pbase, ptext) in &providers {
            let plen = ptext.len().div_ceil(PAGE) * PAGE;
            let pcode = map_at(*pbase, plen, PROT_READ | PROT_WRITE)?;
            unsafe {
                std::ptr::copy_nonoverlapping(ptext.as_ptr(), pcode, ptext.len());
            }
            if unsafe { mprotect(pcode as *mut c_void, plen, PROT_READ | PROT_EXEC) } != 0 {
                return Err(format!("mprotect of provider {pbase:#x} failed"));
            }
        }

        let code = map_at(base, len, PROT_READ | PROT_WRITE)?;
        unsafe {
            std::ptr::copy_nonoverlapping(text.as_ptr(), code, text.len());
        }
        if unsafe { mprotect(code as *mut c_void, len, PROT_READ | PROT_EXEC) } != 0 {
            return Err("mprotect of the code page failed".into());
        }
        if entry < base || entry >= base + len as u64 {
            return Err(format!(
                "main at {entry:#x} is outside the mapped image [{base:#x}, {:#x})",
                base + len as u64
            ));
        }

        // One call: the engine returns every value in rax (Int64, Bool as
        // 0/1, and Float64 as its IEEE bit pattern).
        let as_int: extern "C" fn() -> i64 = unsafe { std::mem::transmute(entry as usize) };
        let rax = as_int();

        let mut out = std::io::stdout().lock();
        writeln!(
            out,
            "rax={rax} f64_bits={:?}",
            f64::from_bits(rax as u64)
        )
        .map_err(|e| format!("stdout: {e}"))?;
        Ok(())
    }
}

#[cfg(not(all(target_arch = "x86_64", target_os = "linux")))]
mod imp {
    pub fn main() -> Result<(), String> {
        Err("exec-image is x86_64-linux only".into())
    }
}

fn main() {
    if let Err(e) = imp::main() {
        eprintln!("exec-image: {e}");
        std::process::exit(2);
    }
}
