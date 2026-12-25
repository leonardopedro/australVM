//! `lfi-verify` — admit a `.avm` cell before it is mapped (PLAN_lfi.md L4).
//!
//! ```text
//! lfi-verify [--no-bti] <cell.avm> …
//! lfi-verify --selftest
//! lfi-verify --emit-fixtures <dir>
//! lfi-verify --dump-text <cell.avm>
//! ```
//!
//! A cell path prints one `ok …` line per cell on success and the refusal on
//! standard error, exiting 1 if any cell is refused. `--selftest` synthesizes
//! cells with `avm_exec::build_cell` and requires every refusal to fire, which
//! is what `scripts/lfi-object-check` runs when no cell artifact is at hand —
//! the check is a property of the verifier, not of a particular file.
//!
//! `--no-bti` is the `AVM_LFI_BTI` posture made explicit: without it every
//! aarch64 entry must begin `bti c`.
//!
//! `--emit-fixtures <dir>` writes the selftest's cells and each cell's text
//! section to `<dir>`, so an independent checker can read the same bytes
//! (`scripts/lfi-aarch64-crosscheck` disassembles them with GNU objdump and
//! compares its verdict on the supervisor/system-register property and on the
//! direct-branch property with the scan's).
//!
//! `--dump-text <cell>` writes the cell's text section to standard output — the
//! bytes property 4/5 scan — so an independent disassembler can read a *real*
//! cell, not only the synthesized fixtures.

use avm_exec::cell_builder::{build_cell, AvceDoc, AvceFn, AvceReloc, BuildCell};
use avm_exec::verify::{padded_len, verify_cell, VerifyOptions, LFI_VERIFY};

const BTI_C: u32 = 0xD503_245F;
const SEED: [u8; 32] = [3u8; 32];

fn usage() -> ! {
    eprintln!(
        "usage: lfi-verify [--no-bti] <cell.avm> … | lfi-verify --selftest | lfi-verify --emit-fixtures <dir> | lfi-verify --dump-text <cell.avm>"
    );
    std::process::exit(2)
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut require_bti = true;
    let mut selftest = false;
    let mut emit_fixtures: Option<String> = None;
    let mut dump_text: Option<String> = None;
    let mut cells: Vec<String> = Vec::new();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--no-bti" => require_bti = false,
            "--selftest" => selftest = true,
            "--emit-fixtures" => match args.next() {
                Some(dir) => emit_fixtures = Some(dir),
                None => usage(),
            },
            "--dump-text" => match args.next() {
                Some(path) => dump_text = Some(path),
                None => usage(),
            },
            "-h" | "--help" => usage(),
            other if other.starts_with('-') => {
                eprintln!("lfi-verify: unknown flag {other:?}");
                usage()
            }
            path => cells.push(path.to_string()),
        }
    }
    if selftest {
        if !cells.is_empty() {
            eprintln!("lfi-verify: --selftest takes no cell paths");
            std::process::exit(2);
        }
        std::process::exit(run_selftest());
    }
    if let Some(dir) = emit_fixtures {
        if !cells.is_empty() {
            eprintln!("lfi-verify: --emit-fixtures takes no cell paths");
            std::process::exit(2);
        }
        std::process::exit(emit_fixtures_to(&dir));
    }
    if let Some(path) = dump_text {
        if !cells.is_empty() {
            eprintln!("lfi-verify: --dump-text takes one cell path");
            std::process::exit(2);
        }
        std::process::exit(dump_text_to(&path));
    }
    if cells.is_empty() {
        usage();
    }

    let options = VerifyOptions { require_bti };
    let mut refused = 0;
    for path in &cells {
        match std::fs::read(path) {
            Err(error) => {
                eprintln!("{LFI_VERIFY}: cannot read {path}: {error}");
                refused += 1;
            }
            Ok(bytes) => match verify_cell(&bytes, &options) {
                Ok(report) => println!(
                    "ok {path}: arch={} functions={} imports={} relocations={} bti={}",
                    report.arch,
                    report.functions,
                    report.imports,
                    report.relocations,
                    if report.bti { "on" } else { "off" }
                ),
                Err(error) => {
                    eprintln!("{path}: {error}");
                    refused += 1;
                }
            },
        }
    }
    if refused > 0 {
        eprintln!("lfi-verify: {refused} cell(s) refused");
        std::process::exit(1);
    }
}

/// A cell whose one relocation points into the page padding. `build_cell` will
/// not lay that out (it refuses an offset past the laid-out text), so the
/// fixture is written and signed here — the same bytes and the same signature
/// the builder would produce for a cell that patches outside its own functions.
/// The cell and its text section are returned together so the fixture is also
/// readable by the independent disassembler.
fn outside_body_cell() -> (Vec<u8>, Vec<u8>) {
    use ml_dsa::{KeyInit, MlDsa65, SignatureEncoding, Signer, SigningKey};
    let text_len = 4096usize;
    let mut text = vec![0u8; text_len];
    text[..4].copy_from_slice(&BTI_C.to_le_bytes());
    text[4..8].copy_from_slice(&0xD65F03C0u32.to_le_bytes());
    let caps = br#"{"capabilities":[]}"#;
    let mut b: Vec<u8> = Vec::new();
    b.extend_from_slice(b"AVMC");
    b.extend_from_slice(&avm_exec::cell_builder::AVMC_VERSION.to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes()); // aarch64
    b.extend_from_slice(&[5u8; 32]);
    b.extend_from_slice(&(caps.len() as u32).to_le_bytes());
    b.extend_from_slice(caps);
    b.extend_from_slice(&(text_len as u32).to_le_bytes());
    b.extend_from_slice(&text);
    b.extend_from_slice(&(text_len as u32).to_le_bytes()); // data_start: none
    b.extend_from_slice(&1u32.to_le_bytes()); // one symdef, 0..16
    b.extend_from_slice(&4u32.to_le_bytes());
    b.extend_from_slice(b"main");
    b.extend_from_slice(&0u64.to_le_bytes());
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&0u32.to_le_bytes()); // no imports
    b.extend_from_slice(&1u32.to_le_bytes()); // one reloc, in the padding
    b.extend_from_slice(&256u64.to_le_bytes());
    b.extend_from_slice(&0i64.to_le_bytes());
    for s in ["abs64", "main"] {
        b.extend_from_slice(&(s.len() as u32).to_le_bytes());
        b.extend_from_slice(s.as_bytes());
    }
    let key = SigningKey::<MlDsa65>::new_from_slice(&SEED).expect("32-byte seed");
    b.extend_from_slice(key.sign(&b).to_bytes().as_slice());
    (b, text)
}

fn padded_body(words: &[u32]) -> Vec<u8> {
    let mut body: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
    body.resize(padded_len(body.len()).max(16), 0);
    body
}

fn cell(arch: &str, functions: Vec<AvceFn>, imports: Vec<String>) -> Vec<u8> {
    let avce = AvceDoc {
        arch: arch.to_string(),
        functions,
        data: vec![],
        imports,
    };
    let caps = serde_json::json!({ "capabilities": [] });
    build_cell(&BuildCell {
        drv_hash: [5u8; 32],
        capability_table: &caps,
        avce: &avce,
        signing_seed: &SEED,
    })
    .unwrap_or_else(|error| {
        eprintln!("lfi-verify selftest: the fixture does not build: {error}");
        std::process::exit(1)
    })
}

/// Each case says what it requires: `Admit` must verify, `Refuse(needle)` must
/// fail with `LFI_VERIFY` and mention `needle`. A verifier that accepted
/// everything would fail the refusals; one that refused everything would fail
/// the admissions. A case also carries its text section, so the same bytes can
/// be handed to an independent disassembler.
enum Expect {
    Admit,
    Refuse(&'static str),
}

struct Fixture {
    slug: &'static str,
    arch: &'static str,
    cell: Vec<u8>,
    /// The cell's text section: what `verify_cell` scans for property 4.
    text: Vec<u8>,
    expect: Expect,
}

/// One symdef named `main` holding `words`, page-padded the way `build_cell`
/// lays a body out; that padded body is also the cell's whole text section.
fn single(
    slug: &'static str,
    arch: &'static str,
    words: &[u32],
    relocs: Vec<AvceReloc>,
    imports: Vec<String>,
    expect: Expect,
) -> Fixture {
    let body = padded_body(words);
    let text = body.clone();
    Fixture {
        slug,
        arch,
        cell: cell(
            arch,
            vec![AvceFn {
                name: "main".to_string(),
                body,
                relocs,
            }],
            imports,
        ),
        text,
        expect,
    }
}

fn reloc(offset: u64, symbol: &str) -> AvceReloc {
    AvceReloc {
        offset,
        addend: 0,
        kind: "abs64".to_string(),
        symbol: symbol.to_string(),
    }
}

fn fixtures() -> Vec<Fixture> {
    let (outside_cell, outside_text) = outside_body_cell();
    vec![
        single(
            "padded-aarch64-cell",
            "aarch64",
            &[BTI_C, 0xD65F03C0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "reloc-to-import",
            "aarch64",
            &[BTI_C, 0xD65F03C0],
            vec![reloc(4, "uk_version")],
            vec!["uk_version".to_string()],
            Expect::Admit,
        ),
        // The four classes the scan allows inside the system group — hints,
        // barriers, the `msr`-immediate PSTATE write and cache maintenance —
        // are not system-register accesses, and this admission is what proves
        // the allow side is exactly them. Every word assembled with
        // `aarch64-linux-gnu-as` and read back with `objdump`.
        single(
            "barrier-and-daifset",
            "aarch64",
            &[
                BTI_C,
                0xD503_201F, // nop (hint)
                0xD503_233F, // paciasp (hint space)
                0xD503_221F, // esb
                0xD503_3F9F, // dsb sy
                0xD503_3FDF, // isb
                0xD503_42DF, // msr daifset, #2
                0xD65F03C0,  // ret
            ],
            vec![],
            vec![],
            Expect::Admit,
        ),
        // A direct branch whose target is still in this cell's text — including
        // the padding between bodies — is admitted; both fixtures place the
        // branch at offset 4, so the target is the cell's own text.
        single(
            "branch-inside-text",
            "aarch64",
            &[BTI_C, 0x1400_0002, 0xD65F03C0], // b +8, ret
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-into-padding",
            "aarch64",
            &[BTI_C, 0x1400_0010, 0xD65F03C0], // b +64, into the page padding
            vec![],
            vec![],
            Expect::Admit,
        ),
        // The cross-mapping branch: the immediate leaves the text section, so
        // the target is in a mapping this verifier never scanned.
        single(
            "branch-past-text",
            "aarch64",
            &[BTI_C, 0x15FF_FFFF], // b +0x7fffffc
            vec![],
            vec![],
            Expect::Refuse("outside this cell's text"),
        ),
        single(
            "branch-before-text",
            "aarch64",
            &[BTI_C, 0x17FF_FFFE], // b -8 from offset 4
            vec![],
            vec![],
            Expect::Refuse("outside this cell's text"),
        ),
        single(
            "compare-branch-past-text",
            "aarch64",
            &[BTI_C, 0xF401_2000], // cbgt x0, x1, -1024 from offset 4
            vec![],
            vec![],
            Expect::Refuse("outside this cell's text"),
        ),
        single(
            "compare-branch-immediate-past-text",
            "aarch64",
            &[BTI_C, 0x75D7_A000], // cbeq w0, #47, -1024 from offset 4
            vec![],
            vec![],
            Expect::Refuse("outside this cell's text"),
        ),
        single(
            "compare-branch-byte-past-text",
            "aarch64",
            &[BTI_C, 0x7401_A000], // cbbgt w0, w1, -1024 from offset 4
            vec![],
            vec![],
            Expect::Refuse("outside this cell's text"),
        ),
        single(
            "compare-branch-halfword-past-text",
            "aarch64",
            &[BTI_C, 0x7401_E000], // cbhgt w0, w1, -1024 from offset 4
            vec![],
            vec![],
            Expect::Refuse("outside this cell's text"),
        ),
        // The branch-register group: an indirect call and a return are the
        // forms a cell carries (`br x0`, `blr x16`, `ret`), and the exception
        // return is what it may not — `eret` (`0xd69f03e0`) and `drps`
        // (`0xd6bf03e0`) are UNDEFINED at EL0.
        single(
            "indirect-branch-calls",
            "aarch64",
            &[BTI_C, 0xD61F_0000, 0xD63F_0200, 0xD65F03C0], // br x0, blr x16, ret
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "eret-in-text",
            "aarch64",
            &[BTI_C, 0xD69F_03E0],
            vec![],
            vec![],
            Expect::Refuse("eret"),
        ),
        single(
            "drps-in-text",
            "aarch64",
            &[BTI_C, 0xD6BF_03E0],
            vec![],
            vec![],
            Expect::Refuse("drps"),
        ),
        // An indirect branch names no address in its encoding, so the two
        // registers whose contents this tree defines are the part of that form
        // the scan can refuse: `x21` is the sandbox base L5 installs at entry
        // (`enable_pinned_reg`, set by `enter_jit_in`), an arena mapping the
        // cell may write and never execute, and `x18` is the platform register
        // the JIT's register environment reserves.
        single(
            "branch-through-arena-base",
            "aarch64",
            &[BTI_C, 0xD61F_02A0], // br x21
            vec![],
            vec![],
            Expect::Refuse("br x21"),
        ),
        single(
            "branch-through-platform-register",
            "aarch64",
            &[BTI_C, 0xD61F_0240], // br x18
            vec![],
            vec![],
            Expect::Refuse("br x18"),
        ),
        // A `mov` of a named register carries the same address, so the scan's
        // block-local copy tracking refuses the laundered form too — and the
        // same opcode through a copy of a register the tree says nothing about
        // is still admitted, which is what keeps it a bound and not a ban.
        single(
            "branch-through-copied-arena-base",
            "aarch64",
            &[BTI_C, 0xAA15_03E5, 0xD61F_00A0], // mov x5, x21; br x5
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-copied-platform-register",
            "aarch64",
            &[BTI_C, 0xAA12_03E6, 0xD63F_00C0], // mov x6, x18; blr x6
            vec![],
            vec![],
            Expect::Refuse("copied from x18"),
        ),
        // The other spellings of a copy (`orr Xd, Xn, xzr` and the full-width
        // bitfield move behind `lsr #0`) carry the same address to a branch.
        single(
            "branch-through-an-orr-copy-of-the-arena-base",
            "aarch64",
            // orr x5, x21, xzr; br x5
            &[BTI_C, 0xAA1F_02A5, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-bitfield-copy-of-the-arena-base",
            "aarch64",
            // lsr x5, x21, #0; br x5
            &[BTI_C, 0xD340_FEA5, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-logical-copy-of-the-arena-base",
            "aarch64",
            // and x5, x21, x21; br x5
            &[BTI_C, 0x8A15_02A5, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-an-extract-copy-of-the-arena-base",
            "aarch64",
            // extr x5, x20, x21, #0 (copies x21, the second source); br x5
            &[BTI_C, 0x93D5_0285, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-an-eor-copy-of-the-arena-base",
            "aarch64",
            // eor x5, x21, xzr; br x5
            &[BTI_C, 0xCA1F_02A5, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-shifted-zero-copy-of-the-arena-base",
            "aarch64",
            // add x5, x21, xzr, lsl #1; br x5
            &[BTI_C, 0x8B1F_06A5, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-an-al-select-copy-of-the-arena-base",
            "aarch64",
            // csel x5, x21, x20, al; br x5 (the condition is always true)
            &[BTI_C, 0x9A94_E2A5, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-multiply-add-copy-of-the-arena-base",
            "aarch64",
            // madd x5, x20, xzr, x21; br x5 (a zero factor copies the addend)
            &[BTI_C, 0x9B1F_5685, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "store-through-a-conditional-select-copy-of-the-arena-base",
            "aarch64",
            // csel x5, x21, x21, eq; str x5, [x0]
            &[BTI_C, 0x9A95_02A5, 0xF900_0005],
            vec![],
            vec![],
            Expect::Refuse("contains a store of x"),
        ),
        single(
            "store-through-an-nv-select-copy-of-the-arena-base",
            "aarch64",
            // csneg x5, x21, x20, nv; str x5, [x0] (the condition is always true)
            &[BTI_C, 0xDA94_F6A5, 0xF900_0005],
            vec![],
            vec![],
            Expect::Refuse("contains a store of x"),
        ),
        single(
            "store-through-a-multiply-sub-copy-of-the-arena-base",
            "aarch64",
            // msub x5, xzr, x20, x21; str x5, [x0] (a zero factor copies the addend)
            &[BTI_C, 0x9B14_D7E5, 0xF900_0005],
            vec![],
            vec![],
            Expect::Refuse("contains a store of x"),
        ),
        // A vector register is not modelled by the pass, so a move into one
        // is refused at the move: `fmov`/`ins`/`dup` (general) and the SVE
        // scalar `dup`/`insr`.
        single(
            "branch-through-a-vector-copy-of-the-arena-base",
            "aarch64",
            // mov x5, x21; fmov d0, x5; str d0, [x0]; ldr x6, [x0]; br x6
            &[BTI_C, 0xAA15_03E5, 0x9E67_00A0, 0xFD00_0000, 0xF940_0006, 0xD61F_00C0],
            vec![],
            vec![],
            Expect::Refuse("contains a `fmov` of x5"),
        ),
        single(
            "store-through-a-vector-dup-of-the-arena-base",
            "aarch64",
            // dup v0.2d, x21; str q0, [x0]
            &[BTI_C, 0x4E08_0EA0, 0x3D80_0000],
            vec![],
            vec![],
            Expect::Refuse("contains a `dup` of x21"),
        ),
        single(
            "store-through-an-sve-vector-copy-of-the-arena-base",
            "aarch64",
            // mov z0.d, x21 (SVE dup scalar); ret
            &[BTI_C, 0x05E0_3AA0, 0xD65F_03C0],
            vec![],
            vec![],
            Expect::Refuse("contains a `dup (SVE)` of x21"),
        ),
        single(
            "store-through-an-sve-insr-of-the-arena-base",
            "aarch64",
            // insr z0.d, x21; ret
            &[BTI_C, 0x05E4_3AA0, 0xD65F_03C0],
            vec![],
            vec![],
            Expect::Refuse("contains a `insr (SVE)` of x21"),
        ),
        // A plain load or store that writes another register no longer clears
        // the copy provenance: `ldr x6, [x0]` writes x6 only, and a store writes
        // no general register but may alias a tracked slot, so an unrelated
        // load or store between the copy and the branch does not launder it.
        single(
            "branch-through-a-copy-after-an-unrelated-load",
            "aarch64",
            // mov x5, x21; ldr x6, [x0]; br x5
            &[BTI_C, 0xAA15_03E5, 0xF940_0006, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-post-index-load",
            "aarch64",
            // mov x5, x21; ldr x6, [x0], #8; br x5 (writes x6 and x0, not x5)
            &[BTI_C, 0xAA15_03E5, 0xF840_8406, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-an-unrelated-store",
            "aarch64",
            // mov x5, x21; str x0, [x1]; br x5
            &[BTI_C, 0xAA15_03E5, 0xF900_0020, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-pair-load",
            "aarch64",
            // mov x5, x21; ldp x6, x7, [x0]; br x5
            &[BTI_C, 0xAA15_03E5, 0xA940_1C06, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-prefetch",
            "aarch64",
            // mov x5, x21; prfm pldl1keep, [x0]; br x5
            &[BTI_C, 0xAA15_03E5, 0xF980_0000, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-an-unscaled-prefetch",
            "aarch64",
            // mov x5, x21; prfum pldl1keep, [x0, #8]; br x5
            &[BTI_C, 0xAA15_03E5, 0xF880_8000, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-memory-tag-store",
            "aarch64",
            // mov x5, x21; stg x0, [x1]; br x5
            &[BTI_C, 0xAA15_03E5, 0xD920_0820, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-post-index-memory-tag-store",
            "aarch64",
            // mov x5, x21; stg x0, [x1], #16; br x5 (writes x1, not x5)
            &[BTI_C, 0xAA15_03E5, 0xD920_1420, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-writeback-memory-tag-store",
            "aarch64",
            // mov x5, x21; stg x0, [x5], #16; br x5 (the write-back recomputes
            // x5 = x21 + 16, so the copy stays derived from x21)
            &[BTI_C, 0xAA15_03E5, 0xD920_14A0, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-memory-tag-load",
            "aarch64",
            // mov x5, x21; ldg x6, [x0]; br x5 (Rt writes x6)
            &[BTI_C, 0xAA15_03E5, 0xD960_0006, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-memory-tag-load-multiple",
            "aarch64",
            // mov x5, x21; ldgm x6, [x0]; br x5 (Rt writes x6)
            &[BTI_C, 0xAA15_03E5, 0xD9E0_0006, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-memory-tag-load-write",
            "aarch64",
            // mov x5, x21; ldg x5, [x0]; br x5 (Rt overwrites x5)
            &[BTI_C, 0xAA15_03E5, 0xD960_0005, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-an-unprivileged-acquire-load",
            "aarch64",
            // mov x5, x21; ldapur x6, [x0, #8]; br x5 (Rt writes x6)
            &[BTI_C, 0xAA15_03E5, 0xD940_8006, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-an-unprivileged-release-store",
            "aarch64",
            // mov x5, x21; stlur x0, [x1, #8]; br x5
            &[BTI_C, 0xAA15_03E5, 0xD900_8020, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-an-unprivileged-acquire-load-write",
            "aarch64",
            // mov x5, x21; ldapur x5, [x0, #8]; br x5 (Rt overwrites x5)
            &[BTI_C, 0xAA15_03E5, 0xD940_8005, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-a-signed-word-unprivileged-acquire-load",
            "aarch64",
            // mov x5, x21; ldapursb w6, [x0, #1]; br x5 (Wt writes w6)
            &[BTI_C, 0xAA15_03E5, 0x19C0_1006, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-signed-word-unprivileged-acquire-load-write",
            "aarch64",
            // mov x5, x21; ldapursb w5, [x0, #1]; br x5 (Wt overwrites w5)
            &[BTI_C, 0xAA15_03E5, 0x19C0_1005, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-a-signed-halfword-unprivileged-acquire-load",
            "aarch64",
            // mov x5, x21; ldapursh w6, [x0, #2]; br x5 (Wt writes w6)
            &[BTI_C, 0xAA15_03E5, 0x59C0_2006, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-signed-halfword-unprivileged-acquire-load-write",
            "aarch64",
            // mov x5, x21; ldapursh w5, [x0, #2]; br x5 (Wt overwrites w5)
            &[BTI_C, 0xAA15_03E5, 0x59C0_2005, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-a-64-byte-store",
            "aarch64",
            // mov x5, x21; st64b x8, [x1]; br x5 (block x8..x15)
            &[BTI_C, 0xAA15_03E5, 0xF83F_9028, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-64-byte-load",
            "aarch64",
            // mov x5, x21; ld64b x6, [x0]; br x5 (writes x6..x13)
            &[BTI_C, 0xAA15_03E5, 0xF83F_D006, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-64-byte-store-write",
            "aarch64",
            // mov x5, x21; st64bv x5, x8, [x1]; br x5 (status overwrites x5)
            &[BTI_C, 0xAA15_03E5, 0xF825_B028, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-a-64-byte-load-write",
            "aarch64",
            // mov x5, x21; ld64b x5, [x0]; br x5 (writes x5..x12)
            &[BTI_C, 0xAA15_03E5, 0xF83F_D005, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-a-vector-load",
            "aarch64",
            // mov x5, x21; ldr q0, [x0]; br x5 (a vector load writes no GPR)
            &[BTI_C, 0xAA15_03E5, 0x3DC0_0000, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-vector-store",
            "aarch64",
            // mov x5, x21; str q0, [x1]; br x5 (a vector store writes no GPR)
            &[BTI_C, 0xAA15_03E5, 0x3D80_0020, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-post-index-vector-load",
            "aarch64",
            // mov x5, x21; ldr q0, [x0], #16; br x5 (write-back writes x0, not x5)
            &[BTI_C, 0xAA15_03E5, 0x3CC1_0400, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-pre-index-vector-store",
            "aarch64",
            // mov x5, x21; str q0, [x1, #16]!; br x5 (write-back writes x1, not x5)
            &[BTI_C, 0xAA15_03E5, 0x3C81_0C20, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-pre-index-vector-load-write",
            "aarch64",
            // mov x5, x21; ldr q0, [x5, #16]!; br x5 (write-back overwrites x5)
            &[BTI_C, 0xAA15_03E5, 0x3CC1_0CA0, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-a-structure-vector-load",
            "aarch64",
            // mov x5, x21; ld1 {v0.16b}, [x0]; br x5 (a structure load writes no GPR)
            &[BTI_C, 0xAA15_03E5, 0x4C40_7000, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-structure-vector-load-write",
            "aarch64",
            // mov x5, x21; ld1 {v0.16b}, [x5], #16; br x5 (post-index writes x5)
            &[BTI_C, 0xAA15_03E5, 0x4CDF_70A0, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-a-single-structure-vector-store",
            "aarch64",
            // mov x5, x21; st1 {v0.b}[0], [x1]; br x5 (a structure store writes no GPR)
            &[BTI_C, 0xAA15_03E5, 0x0D00_0020, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-single-structure-vector-load-write",
            "aarch64",
            // mov x5, x21; ld1 {v0.b}[0], [x5], #1; br x5 (post-index writes x5)
            &[BTI_C, 0xAA15_03E5, 0x0DDF_00A0, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-a-replicate-vector-load-write",
            "aarch64",
            // mov x5, x21; ld1r {v0.16b}, [x5], x1; br x5 (post-index writes x5)
            &[BTI_C, 0xAA15_03E5, 0x4DC1_C0A0, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-an-addg",
            "aarch64",
            // mov x5, x21; addg x6, x0, #16, #2; br x5 (writes x6, not x5)
            &[BTI_C, 0xAA15_03E5, 0x9181_0806, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-subg-write",
            "aarch64",
            // mov x5, x21; subg x5, x0, #16, #2 (overwrites the copy); br x5
            &[BTI_C, 0xAA15_03E5, 0xD181_0805, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-an-irg",
            "aarch64",
            // mov x5, x21; irg x6, x0, x1; br x5 (writes x6, not x5)
            &[BTI_C, 0xAA15_03E5, 0x9AC1_1006, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-subp-write",
            "aarch64",
            // mov x5, x21; subp x5, x0, x1 (overwrites the copy); br x5
            &[BTI_C, 0xAA15_03E5, 0x9AC1_0005, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-a-signed-load",
            "aarch64",
            // mov x5, x21; ldrsb w6, [x0, #3]!; br x5 (writes x6 and x0, not x5)
            &[BTI_C, 0xAA15_03E5, 0x38C0_3C06, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-signed-load-write",
            "aarch64",
            // mov x5, x21; ldrsw x5, [x0, x1] (overwrites the copy); br x5
            &[BTI_C, 0xAA15_03E5, 0xB8A1_6805, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-a-signed-load-writeback",
            "aarch64",
            // mov x5, x21; ldrsb w6, [x5], #3 (write-back overwrites x5); br x5
            &[BTI_C, 0xAA15_03E5, 0x38C0_34A6, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-a-vector-pair-load",
            "aarch64",
            // mov x5, x21; ldp q0, q1, [x0]; br x5
            &[BTI_C, 0xAA15_03E5, 0xAD40_0400, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-an-sve-load",
            "aarch64",
            // mov x5, x21; ld1b {z0.b}, p0/z, [x0]; br x5 (an SVE load writes no GPR)
            &[BTI_C, 0xAA15_03E5, 0xA400_A000, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-an-sve-store",
            "aarch64",
            // mov x5, x21; st1b {z0.b}, p0, [x1]; br x5 (an SVE store writes no GPR)
            &[BTI_C, 0xAA15_03E5, 0xE400_E020, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-za-tile-load",
            "aarch64",
            // mov x5, x21; ld1b {za0h.b[w12, 0]}, p0/z, [x0, x1]; br x5
            // (an SME ZA load writes no GPR)
            &[BTI_C, 0xAA15_03E5, 0xE001_0000, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-za-tile-store",
            "aarch64",
            // mov x5, x21; st1b {za0h.b[w12, 0]}, p0, [x0, x1]; br x5
            // (an SME ZA store writes no GPR)
            &[BTI_C, 0xAA15_03E5, 0xE021_0000, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-za-multi-vector-load",
            "aarch64",
            // mov x5, x21; ld1q {za10v.q[w15, 0]}, p4/z, [x11, x24, lsl #4]; br x5
            // (an SME ZA multi-vector load writes no GPR)
            &[BTI_C, 0xAA15_03E5, 0xE1D8_F16A, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-za-multi-vector-store",
            "aarch64",
            // mov x5, x21; st1q {za12v.q[w13, 0]}, p4, [x3, x4, lsl #4]; br x5
            // (an SME ZA multi-vector store writes no GPR)
            &[BTI_C, 0xAA15_03E5, 0xE1E4_B06C, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-za-array-load",
            "aarch64",
            // mov x5, x21; ldr za[w15, 12], [x10, #12, mul vl]; br x5
            // (an SME ZA array load writes no GPR)
            &[BTI_C, 0xAA15_03E5, 0xE100_614C, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-za-array-store",
            "aarch64",
            // mov x5, x21; str za[w12, 1], [x9, #1, mul vl]; br x5
            // (an SME ZA array store writes no GPR)
            &[BTI_C, 0xAA15_03E5, 0xE120_0121, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-an-sme-outer-product",
            "aarch64",
            // mov x5, x21; fmopa za0.s, p4/m, p0/m, z17.s, z1.s; br x5
            // (an SME outer product writes ZA and no GPR)
            &[BTI_C, 0xAA15_03E5, 0x8081_1220, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-an-sme2-outer-product",
            "aarch64",
            // mov x5, x21; smopa za0.s, p0/m, p1/m, z0.b, z1.b; br x5
            // (an SME outer product in top byte 0xA0 writes ZA and no GPR)
            &[BTI_C, 0xAA15_03E5, 0xA081_2000, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-an-sme2-multi-vector-load",
            "aarch64",
            // mov x5, x21; ld1d {z0.d-z3.d}, pn8/z, [x0]; br x5
            // (an SME2 multi-vector load writes Z and no GPR)
            &[BTI_C, 0xAA15_03E5, 0xA040_E000, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-an-sme2-multi-vector-store",
            "aarch64",
            // mov x5, x21; st1d {z0.d-z3.d}, pn8, [x0]; br x5
            // (an SME2 multi-vector store writes memory and no GPR)
            &[BTI_C, 0xAA15_03E5, 0xA060_E000, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-an-sme2-multi-vector-store-keeps-the-spill",
            "aarch64",
            // mov x5, x21; str x5, [sp, #16]; st1d {z0.d-z3.d}, pn8, [x0];
            // ldr x9, [sp, #16]; br x9
            // (the store's address is unknown, so it may miss the tracked slot)
            &[BTI_C, 0xAA15_03E5, 0xF900_0BE5, 0xA060_E000, 0xF940_0BE9, 0xD61F_0120],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-za-array-vector-move",
            "aarch64",
            // mov x5, x21; mov z2.s, p0/m, za3h.s[w12, 3]; br x5
            // (a ZA array vector move writes Z and no GPR)
            &[BTI_C, 0xAA15_03E5, 0xC082_01E2, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-zt0-from-gpr",
            "aarch64",
            // mov x5, x21; movt zt0[8], x12; br x5 (writes ZT0, reads x12)
            &[BTI_C, 0xAA15_03E5, 0xC04E_13EC, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-zt0-from-vector",
            "aarch64",
            // mov x5, x21; movt zt0[0, mul vl], z4; br x5 (writes ZT0)
            &[BTI_C, 0xAA15_03E5, 0xC04F_03E4, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-zt0-copy-of-the-arena-base",
            "aarch64",
            // movt zt0[0], x21; movt x5, zt0[0]; br x5
            &[BTI_C, 0xC04E_03F5, 0xC04C_03E5, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("contains a `movt` of x21"),
        ),
        single(
            "branch-through-a-copy-into-a-zt0",
            "aarch64",
            // mov x5, x21; movt zt0[8], x5; movt x6, zt0[8]; br x6
            &[BTI_C, 0xAA15_03E5, 0xC04E_13E5, 0xC04C_13E6, 0xD61F_00C0],
            vec![],
            vec![],
            Expect::Refuse("contains a `movt` of x5"),
        ),
        single(
            "branch-through-a-copy-after-a-movt-from-zt0-write",
            "aarch64",
            // mov x5, x21; movt x5, zt0[16] (the transfer overwrites the copy); br x5
            &[BTI_C, 0xAA15_03E5, 0xC04C_23E5, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-an-sve-vector-load",
            "aarch64",
            // mov x5, x21; ldr z0, [x0]; br x5
            &[BTI_C, 0xAA15_03E5, 0x8580_4000, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-an-sve-vector-store",
            "aarch64",
            // mov x5, x21; str z0, [x1]; br x5
            &[BTI_C, 0xAA15_03E5, 0xE580_4020, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-an-sve-gather-load",
            "aarch64",
            // mov x5, x21; ld1w {z0.s}, p0/z, [x0, z1.s, uxtw]; br x5
            &[BTI_C, 0xAA15_03E5, 0x8501_4000, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-an-sve-prefetch",
            "aarch64",
            // mov x5, x21; prfb pldl1keep, p0, [x0]; br x5
            &[BTI_C, 0xAA15_03E5, 0x85C0_0000, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-an-sve-scalar-count",
            "aarch64",
            // mov x5, x21; cntb x6; br x5 (an SVE scalar count writes x6 only)
            &[BTI_C, 0xAA15_03E5, 0x0420_E3E6, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-an-sve-predicate-count",
            "aarch64",
            // mov x5, x21; cntp x6, p0, p1.b; br x5
            &[BTI_C, 0xAA15_03E5, 0x2520_8026, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-an-sve-last-element",
            "aarch64",
            // mov x5, x21; lasta x6, p0, z1.d; br x5
            &[BTI_C, 0xAA15_03E5, 0x05E0_A026, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-an-sve-address-add",
            "aarch64",
            // mov x5, x21; addvl x6, x7, #1; br x5
            &[BTI_C, 0xAA15_03E5, 0x0427_5026, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-an-sve-zero-address-add",
            "aarch64",
            // mov x5, x21; addvl x6, x5, #0; br x6 (zero immediate is a copy)
            &[BTI_C, 0xAA15_03E5, 0x0425_5006, 0xD61F_00C0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-an-sve-conditional-terminate",
            "aarch64",
            // mov x5, x21; ctermeq x6, x7; br x5 (flags only, no GPR write)
            &[BTI_C, 0xAA15_03E5, 0x25E7_20C0, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-an-sve-vector-arithmetic",
            "aarch64",
            // mov x5, x21; add z0.b, z0.b, z1.b; br x5 (SVE vector arithmetic writes no GPR)
            &[BTI_C, 0xAA15_03E5, 0x0421_0000, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-an-sve-predicate-form",
            "aarch64",
            // mov x5, x21; whilelt p0.s, x0, x1; br x5 (SVE predicate form writes no GPR)
            &[BTI_C, 0xAA15_03E5, 0x25A1_1400, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-an-sve-vector-read",
            "aarch64",
            // mov x5, x21; index z0.d, x5, x1; br x5 (reads the copy, writes a vector)
            &[BTI_C, 0xAA15_03E5, 0x04E1_4CA0, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-simd-vector-arithmetic",
            "aarch64",
            // mov x5, x21; add v0.4s, v0.4s, v1.4s; br x5 (writes no GPR)
            &[BTI_C, 0xAA15_03E5, 0x4EA1_8400, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-scalar-fp-form",
            "aarch64",
            // mov x5, x21; fadd d0, d1, d2; br x5 (writes no GPR)
            &[BTI_C, 0xAA15_03E5, 0x1E62_2820, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-vector-to-gpr-move",
            "aarch64",
            // mov x5, x21; mov x6, v0.d[0] (umov writes x6, not x5); br x5
            &[BTI_C, 0xAA15_03E5, 0x4E08_3C26, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-vector-to-gpr-move-write",
            "aarch64",
            // mov x5, x21; mov x5, v0.d[0] (the move overwrites the copy); br x5
            &[BTI_C, 0xAA15_03E5, 0x4E08_3C25, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-a-fp-to-gpr-conversion",
            "aarch64",
            // mov x5, x21; fcvtzs x6, d1 (writes x6, not x5); br x5
            &[BTI_C, 0xAA15_03E5, 0x9E78_0026, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-fp-to-gpr-conversion-write",
            "aarch64",
            // mov x5, x21; fcvtzs x5, d1 (the conversion overwrites the copy); br x5
            &[BTI_C, 0xAA15_03E5, 0x9E78_0025, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-a-fixed-point-conversion",
            "aarch64",
            // mov x5, x21; fcvtzs x6, d1, #8 (writes x6, not x5); br x5
            &[BTI_C, 0xAA15_03E5, 0x9E58_E026, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-fixed-point-conversion-write",
            "aarch64",
            // mov x5, x21; fcvtzs x5, d1, #8 (overwrites the copy); br x5
            &[BTI_C, 0xAA15_03E5, 0x9E58_E025, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-an-add-with-carry",
            "aarch64",
            // mov x5, x21; adc x6, x1, x2; br x5 (writes x6, not x5)
            &[BTI_C, 0xAA15_03E5, 0x9A02_0026, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-an-add-with-carry-write",
            "aarch64",
            // mov x5, x21; adc x5, x1, x2 (the carry add overwrites the copy); br x5
            &[BTI_C, 0xAA15_03E5, 0x9A02_0025, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-a-conditional-compare",
            "aarch64",
            // mov x5, x21; ccmp x0, x1, #0, eq; br x5 (writes the flags only)
            &[BTI_C, 0xAA15_03E5, 0xFA41_0000, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-flag-manipulation",
            "aarch64",
            // mov x5, x21; rmif x6, #4, #0; br x5 (reads x6, writes the flags only)
            &[BTI_C, 0xAA15_03E5, 0xBA02_04C0, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-setf",
            "aarch64",
            // mov x5, x21; setf8 w6; br x5 (writes the flags only)
            &[BTI_C, 0xAA15_03E5, 0x3A00_08CD, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-chkfeat",
            "aarch64",
            // mov x5, x21; chkfeat x16; br x5 (writes x16, not x5)
            &[BTI_C, 0xAA15_03E5, 0xD503_251F, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-chkfeat-write",
            "aarch64",
            // mov x16, x21; chkfeat x16 (the status replaces the copy); br x16
            &[BTI_C, 0xAA15_03F0, 0xD503_251F, 0xD61F_0200],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-a-gcs-pop",
            "aarch64",
            // mov x5, x21; gcspopm x6 (writes x6); br x5
            &[BTI_C, 0xAA15_03E5, 0xD50B_7726, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-gcs-pop-write",
            "aarch64",
            // mov x5, x21; gcspopm x5 (the pop overwrites the copy); br x5
            &[BTI_C, 0xAA15_03E5, 0xD50B_7725, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-a-gcs-switch",
            "aarch64",
            // mov x5, x21; gcsss2 x6 (writes x6); br x5
            &[BTI_C, 0xAA15_03E5, 0xD50B_7766, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-gcs-switch-write",
            "aarch64",
            // mov x5, x21; gcsss2 x5 (the switch overwrites the copy); br x5
            &[BTI_C, 0xAA15_03E5, 0xD50B_7765, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-a-gcs-push",
            "aarch64",
            // mov x5, x21; gcspushm x6 (stores to the guarded stack, writes no GPR); br x5
            &[BTI_C, 0xAA15_03E5, 0xD50B_7706, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-an-authenticated-load",
            "aarch64",
            // mov x5, x21; ldraa x6, [x0]; br x5 (writes x6, not x5)
            &[BTI_C, 0xAA15_03E5, 0xF820_0406, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-an-authenticated-load-write",
            "aarch64",
            // mov x5, x21; ldraa x5, [x0] (the load overwrites the copy); br x5
            &[BTI_C, 0xAA15_03E5, 0xF820_0405, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-an-authenticated-load-b",
            "aarch64",
            // mov x5, x21; ldrab x6, [x1, #8]; br x5 (writes x6, not x5)
            &[BTI_C, 0xAA15_03E5, 0xF8A0_1426, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-an-authenticated-load-writeback",
            "aarch64",
            // mov x5, x21; ldrab x6, [x5, #8]! (write-back overwrites x5); br x5
            &[BTI_C, 0xAA15_03E5, 0xF8A0_1CA6, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-a-negative-offset-authenticated-load",
            "aarch64",
            // mov x5, x21; ldraa x6, [x1, #-16]; br x5 (writes x6, not x5)
            &[BTI_C, 0xAA15_03E5, 0xF87F_E426, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-negative-offset-authenticated-load-writeback",
            "aarch64",
            // mov x5, x21; ldrab x6, [x5, #-16]! (write-back overwrites x5); br x5
            &[BTI_C, 0xAA15_03E5, 0xF8FF_ECA6, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-a-compare-branch",
            "aarch64",
            // mov x5, x21; cbgt x0, x1, +4; br x5 (writes no GPR)
            &[BTI_C, 0xAA15_03E5, 0xF401_0020, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-data-processing-one-source",
            "aarch64",
            // mov x5, x21; rbit x6, x1; br x5 (writes x6, not x5)
            &[BTI_C, 0xAA15_03E5, 0xDAC0_0026, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-data-processing-one-source-write",
            "aarch64",
            // mov x5, x21; rbit x5, x1 (overwrites the copy); br x5
            &[BTI_C, 0xAA15_03E5, 0xDAC0_0025, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-a-pointer-authentication",
            "aarch64",
            // mov x5, x21; pacia x6, x1; br x5 (writes x6, not x5)
            &[BTI_C, 0xAA15_03E5, 0xDAC1_0026, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-pointer-authentication-write",
            "aarch64",
            // mov x5, x21; pacia x5, x1 (overwrites the copy); br x5
            &[BTI_C, 0xAA15_03E5, 0xDAC1_0025, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-a-minmax-immediate",
            "aarch64",
            // mov x5, x21; smax x6, x1, #1 (writes x6, not x5); br x5
            &[BTI_C, 0xAA15_03E5, 0x91C0_0426, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-minmax-immediate-write",
            "aarch64",
            // mov x5, x21; smax x5, x1, #1 (overwrites the copy); br x5
            &[BTI_C, 0xAA15_03E5, 0x91C0_0425, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-an-unsigned-minmax-immediate",
            "aarch64",
            // mov x5, x21; umin w6, w1, #1 (writes w6, not x5); br x5
            &[BTI_C, 0xAA15_03E5, 0x11CC_0426, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-an-unsigned-minmax-immediate-write",
            "aarch64",
            // mov x5, x21; umin w5, w1, #1 (overwrites the copy); br x5
            &[BTI_C, 0xAA15_03E5, 0x11CC_0425, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-an-unprivileged-atomic",
            "aarch64",
            // mov x5, x21; ldtadd x0, x6, [x1] (Rt writes x6, not x5); br x5
            &[BTI_C, 0xAA15_03E5, 0x5920_0426, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-an-unprivileged-atomic-write",
            "aarch64",
            // mov x5, x21; ldtadd x0, x5, [x1] (Rt overwrites the copy); br x5
            &[BTI_C, 0xAA15_03E5, 0x5920_0425, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-an-unprivileged-swap",
            "aarch64",
            // mov x5, x21; swpt x0, x6, [x1] (Rt writes x6, not x5); br x5
            &[BTI_C, 0xAA15_03E5, 0x5920_8426, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-an-unprivileged-swap-write",
            "aarch64",
            // mov x5, x21; swpt x0, x5, [x1] (Rt overwrites the copy); br x5
            &[BTI_C, 0xAA15_03E5, 0x5920_8425, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-a-memory-copy",
            "aarch64",
            // mov x5, x21; cpyfp [x0]!, [x1]!, x2! (writes x0, x1, x2); br x5
            &[BTI_C, 0xAA15_03E5, 0x1901_0440, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-memory-copy-write",
            "aarch64",
            // mov x5, x21; cpyfp [x5]!, [x1]!, x2! (Xd overwrites the copy); br x5
            &[BTI_C, 0xAA15_03E5, 0x1901_0445, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-a-memory-set",
            "aarch64",
            // mov x5, x21; setp [x0]!, x1!, x2 (writes x0 and x1); br x5
            &[BTI_C, 0xAA15_03E5, 0x19C2_0420, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-memory-set-write",
            "aarch64",
            // mov x5, x21; setp [x5]!, x1!, x2 (Xd overwrites the copy); br x5
            &[BTI_C, 0xAA15_03E5, 0x19C2_0425, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "store-memory-set-arena-base-to-memory",
            "aarch64",
            // mov x5, x21; setp [x0]!, x1!, x5 (stores x5)
            &[BTI_C, 0xAA15_03E5, 0x19C5_0420],
            vec![],
            vec![],
            Expect::Refuse("contains a store of x"),
        ),
        single(
            "branch-through-a-copy-after-an-ordered-pair-load",
            "aarch64",
            // mov x5, x21; ldiapp x0, x1, [x2], #16; br x5
            &[BTI_C, 0xAA15_03E5, 0xD941_0840, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-an-ordered-pair-load-write",
            "aarch64",
            // mov x5, x21; ldiapp x5, x1, [x2], #16; br x5
            &[BTI_C, 0xAA15_03E5, 0xD941_0845, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-an-ordered-pair-load-writeback",
            "aarch64",
            // mov x5, x21; ldiapp x0, x1, [x5], #16; br x5
            &[BTI_C, 0xAA15_03E5, 0xD941_08A0, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-an-ordered-pair-store",
            "aarch64",
            // mov x5, x21; stilp x0, x1, [x2]; br x5
            &[BTI_C, 0xAA15_03E5, 0xD901_1840, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-an-ordered-pair-store-writeback",
            "aarch64",
            // mov x5, x21; stilp x0, x1, [x5, #-16]!; br x5
            &[BTI_C, 0xAA15_03E5, 0xD901_08A0, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-a-load-acquire-pair",
            "aarch64",
            // mov x5, x21; ldap x0, x1, [x2]; br x5
            &[BTI_C, 0xAA15_03E5, 0xD941_5840, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-load-acquire-rcpc-pair",
            "aarch64",
            // mov x5, x21; ldapp x0, x1, [x2]; br x5
            &[BTI_C, 0xAA15_03E5, 0xD941_7840, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-store-release-pair",
            "aarch64",
            // mov x5, x21; stlp x0, x1, [x2]; br x5
            &[BTI_C, 0xAA15_03E5, 0xD901_5840, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "store-ordered-pair-arena-base-to-memory",
            "aarch64",
            // mov x5, x21; stilp x5, x0, [x0]
            &[BTI_C, 0xAA15_03E5, 0xD900_1805],
            vec![],
            vec![],
            Expect::Refuse("contains a store of x"),
        ),
        single(
            "branch-through-a-copy-after-a-checked-pointer-add",
            "aarch64",
            // mov x5, x21; addpt x6, x1, x2 (writes x6, not x5); br x5
            &[BTI_C, 0xAA15_03E5, 0x9A02_2026, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-checked-pointer-add-write",
            "aarch64",
            // mov x5, x21; addpt x5, x1, x2 (overwrites the copy); br x5
            &[BTI_C, 0xAA15_03E5, 0x9A02_2025, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-a-checked-pointer-subtract",
            "aarch64",
            // mov x5, x21; subpt x6, x1, x2 (writes x6, not x5); br x5
            &[BTI_C, 0xAA15_03E5, 0xDA02_2026, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-checked-pointer-subtract-write",
            "aarch64",
            // mov x5, x21; subpt x5, x1, x2 (overwrites the copy); br x5
            &[BTI_C, 0xAA15_03E5, 0xDA02_2025, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-an-acquire-load",
            "aarch64",
            // mov x5, x21; ldapr x6, [x0]; br x5 (writes x6, not x5)
            &[BTI_C, 0xAA15_03E5, 0xF8BF_C006, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-an-acquire-load-write",
            "aarch64",
            // mov x5, x21; ldapr x5, [x0] (the load overwrites the copy); br x5
            &[BTI_C, 0xAA15_03E5, 0xF8BF_C005, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-a-break",
            "aarch64",
            // mov x5, x21; brk #0; br x5 (a trap writes no general register)
            &[BTI_C, 0xAA15_03E5, 0xD420_0000, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-halt",
            "aarch64",
            // mov x5, x21; hlt #0; br x5 (a monitor call writes no general register)
            &[BTI_C, 0xAA15_03E5, 0xD440_0000, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-an-sve-scalar-write",
            "aarch64",
            // mov x5, x21; cntb x5; br x5 (the count overwrites the copy)
            &[BTI_C, 0xAA15_03E5, 0x0420_E3E5, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-an-sve-address-add-write",
            "aarch64",
            // mov x5, x21; addvl x5, x7, #1; br x5 (writes a new address)
            &[BTI_C, 0xAA15_03E5, 0x0427_5025, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-a-vector-load-write",
            "aarch64",
            // mov x5, x21; ldr q0, [x5], #16; br x5 (write-back overwrites x5)
            &[BTI_C, 0xAA15_03E5, 0x3CC1_04A0, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-a-vector-store-write",
            "aarch64",
            // mov x5, x21; str q0, [x5], #16; br x5 (write-back overwrites x5)
            &[BTI_C, 0xAA15_03E5, 0x3C81_04A0, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-an-exclusive-load",
            "aarch64",
            // mov x5, x21; ldxr x6, [x0]; br x5
            &[BTI_C, 0xAA15_03E5, 0xC85F_7C06, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-load-acquire",
            "aarch64",
            // mov x5, x21; ldar x6, [x0]; br x5
            &[BTI_C, 0xAA15_03E5, 0xC8DF_FC06, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-an-exclusive-store",
            "aarch64",
            // mov x5, x21; stxr w6, x0, [x1]; br x5 (status writes x6)
            &[BTI_C, 0xAA15_03E5, 0xC806_7C20, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-an-exclusive-status-write",
            "aarch64",
            // mov x5, x21; stxr w5, x0, [x1]; br x5 (status overwrites x5)
            &[BTI_C, 0xAA15_03E5, 0xC805_7C20, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-an-atomic-load",
            "aarch64",
            // mov x5, x21; ldadd x0, x6, [x1]; br x5 (Rt writes x6)
            &[BTI_C, 0xAA15_03E5, 0xF820_0026, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-an-atomic-swap",
            "aarch64",
            // mov x5, x21; swp x0, x6, [x1]; br x5 (Rt writes x6)
            &[BTI_C, 0xAA15_03E5, 0xF820_8026, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-compare-swap",
            "aarch64",
            // mov x5, x21; cas x0, x6, [x1]; br x5 (Ws writes x0)
            &[BTI_C, 0xAA15_03E5, 0xC8A0_7C26, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-a-compare-swap-pair",
            "aarch64",
            // mov x5, x21; casp x0, x1, x6, x7, [x2]; br x5 (Ws pair writes x0, x1)
            &[BTI_C, 0xAA15_03E5, 0x4820_7C46, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-copy-after-an-atomic-destination-write",
            "aarch64",
            // mov x5, x21; ldadd x0, x5, [x1]; br x5 (Rt writes x5)
            &[BTI_C, 0xAA15_03E5, 0xF820_0025, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-a-copy-after-a-compare-swap-write",
            "aarch64",
            // mov x5, x21; cas x5, x6, [x1]; br x5 (Ws writes x5)
            &[BTI_C, 0xAA15_03E5, 0xC8A5_7C26, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "branch-through-copied-other-register",
            "aarch64",
            &[BTI_C, 0xAA00_03E5, 0xD61F_00A0], // mov x5, x0; br x5
            vec![],
            vec![],
            Expect::Admit,
        ),
        // The pass is a dataflow, so the copy is still proven after control
        // reaches the `br` through a branch target (`b +4`).
        single(
            "branch-through-copied-arena-base-after-a-branch",
            "aarch64",
            // mov x5, x21; b +4; br x5
            &[BTI_C, 0xAA15_03E5, 0x1400_0001, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        // The same shape with one arm overwriting x5 before the join: the
        // one path copies x21 and the other overwrites x5, so the arm that
        // still holds x21 reaches the branch and the cell is refused.
        // `cbz x0, +8` = `0xb4000040`.
        single(
            "branch-through-a-copy-on-one-path-only",
            "aarch64",
            // mov x5, x21; cbz x0, +8; mov x5, x0; br x5
            &[BTI_C, 0xAA15_03E5, 0xB400_0040, 0xAA00_03E5, 0xD61F_00A0],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        // A spill is the other way a copied value outlives the register it
        // was copied into: the pass tracks the `sp`-relative slots a `str`
        // writes and the `ldr` that reads one back.
        single(
            "branch-through-a-spilled-arena-base",
            "aarch64",
            // mov x5, x21; str x5, [sp, #16]; ldr x9, [sp, #16]; br x9
            &[BTI_C, 0xAA15_03E5, 0xF900_0BE5, 0xF940_0BE9, 0xD61F_0120],
            vec![],
            vec![],
            Expect::Refuse("copied from x21"),
        ),
        single(
            "branch-through-a-spilled-other-register",
            "aarch64",
            // mov x5, x0; str x5, [sp, #16]; ldr x9, [sp, #16]; br x9
            &[BTI_C, 0xAA00_03E5, 0xF900_0BE5, 0xF940_0BE9, 0xD61F_0120],
            vec![],
            vec![],
            Expect::Admit,
        ),
        // The value of x21 may leave the registers only through the `sp`-relative
        // slot the pass follows: anywhere else a later load could read it back
        // into a register the branch check cannot attribute, so the store is
        // refused. A store of an ordinary value is still admitted.
        single(
            "store-arena-base-to-memory",
            "aarch64",
            // mov x5, x21; str x5, [x0]
            &[BTI_C, 0xAA15_03E5, 0xF900_0005],
            vec![],
            vec![],
            Expect::Refuse("contains a store of x"),
        ),
        single(
            "store-through-an-add-copy-of-the-arena-base",
            "aarch64",
            // add x5, x21, #0; str x5, [x0]
            &[BTI_C, 0x9100_02A5, 0xF900_0005],
            vec![],
            vec![],
            Expect::Refuse("contains a store of x"),
        ),
        single(
            "store-through-a-variable-shift-copy-of-the-arena-base",
            "aarch64",
            // lsl x5, x21, xzr; str x5, [x0]
            &[BTI_C, 0x9ADF_22A5, 0xF900_0005],
            vec![],
            vec![],
            Expect::Refuse("contains a store of x"),
        ),
        single(
            "store-through-a-rotate-copy-of-the-arena-base",
            "aarch64",
            // ror x5, x21, #0; str x5, [x0]
            &[BTI_C, 0x93D5_02A5, 0xF900_0005],
            vec![],
            vec![],
            Expect::Refuse("contains a store of x"),
        ),
        single(
            "store-through-a-bic-copy-of-the-arena-base",
            "aarch64",
            // bic x5, x21, xzr; str x5, [x0]
            &[BTI_C, 0x8A3F_02A5, 0xF900_0005],
            vec![],
            vec![],
            Expect::Refuse("contains a store of x"),
        ),
        single(
            "store-through-an-extended-zero-copy-of-the-arena-base",
            "aarch64",
            // add x5, x21, xzr, uxtx #3; str x5, [x0]
            &[BTI_C, 0x8B3F_6EA5, 0xF900_0005],
            vec![],
            vec![],
            Expect::Refuse("contains a store of x"),
        ),
        single(
            "store-through-a-narrowed-mov-of-the-arena-base",
            "aarch64",
            // mov w5, w21; strb w5, [x0]
            &[BTI_C, 0x2A15_03E5, 0x3900_0005],
            vec![],
            vec![],
            Expect::Refuse("contains a store of x"),
        ),
        single(
            "store-narrowed-arena-base-to-memory",
            "aarch64",
            // mov x5, x21; strb w5, [x0]
            &[BTI_C, 0xAA15_03E5, 0x3900_0005],
            vec![],
            vec![],
            Expect::Refuse("contains a store of x"),
        ),
        single(
            "store-ordered-arena-base-to-memory",
            "aarch64",
            // mov x5, x21; stlr x5, [x0]
            &[BTI_C, 0xAA15_03E5, 0xC89F_FC05],
            vec![],
            vec![],
            Expect::Refuse("contains a store of x"),
        ),
        single(
            "store-release-unprivileged-arena-base-to-memory",
            "aarch64",
            // mov x5, x21; stlur x5, [x0, #8]
            &[BTI_C, 0xAA15_03E5, 0xD900_8005],
            vec![],
            vec![],
            Expect::Refuse("contains a store of x"),
        ),
        single(
            "store-64-byte-block-arena-base-to-memory",
            "aarch64",
            // mov x5, x21; st64b x0, [x0]
            &[BTI_C, 0xAA15_03E5, 0xF83F_9000],
            vec![],
            vec![],
            Expect::Refuse("contains a store of x"),
        ),
        single(
            "store-memory-tag-pair-arena-base-to-memory",
            "aarch64",
            // mov x5, x21; stgp x5, x6, [x0]
            &[BTI_C, 0xAA15_03E5, 0x6900_1805],
            vec![],
            vec![],
            Expect::Refuse("contains a store of x"),
        ),
        single(
            "store-exclusive-pair-arena-base-to-memory",
            "aarch64",
            // mov x5, x21; stxp w6, x5, x7, [x0]
            &[BTI_C, 0xAA15_03E5, 0xC826_1C05],
            vec![],
            vec![],
            Expect::Refuse("contains a store of x"),
        ),
        single(
            "store-atomic-swap-arena-base-to-memory",
            "aarch64",
            // mov x5, x21; swp x5, x7, [x0]
            &[BTI_C, 0xAA15_03E5, 0xF825_8007],
            vec![],
            vec![],
            Expect::Refuse("contains a store of x"),
        ),
        single(
            "store-compare-swap-arena-base-to-memory",
            "aarch64",
            // mov x5, x21; cas x0, x5, [x0]
            &[BTI_C, 0xAA15_03E5, 0xC8A0_7C05],
            vec![],
            vec![],
            Expect::Refuse("contains a store of x"),
        ),
        single(
            "store-ordinary-value-to-memory",
            "aarch64",
            // mov x5, x0; str x5, [x0]; strb w5, [x0]; ret
            &[BTI_C, 0xAA00_03E5, 0xF900_0005, 0x3900_0005, 0xD65F03C0],
            vec![],
            vec![],
            Expect::Admit,
        ),
        single(
            "unpadded-entry",
            "aarch64",
            &[0xD65F03C0],
            vec![],
            vec![],
            Expect::Refuse("bti c"),
        ),
        single(
            "svc-in-text",
            "aarch64",
            &[BTI_C, 0xD400_0001],
            vec![],
            vec![],
            Expect::Refuse("svc"),
        ),
        single(
            "mrs-in-text",
            "aarch64",
            &[BTI_C, 0xD53B_E040],
            vec![],
            vec![],
            Expect::Refuse("mrs"),
        ),
        single(
            "msr-in-text",
            "aarch64",
            &[BTI_C, 0xD51B_E040],
            vec![],
            vec![],
            Expect::Refuse("msr"),
        ),
        // EL1-only system instructions the two-prefix mask never named. `at`
        // and `tlbi` are refused by encoding class, so a word nobody listed is
        // not admitted by default.
        single(
            "at-in-text",
            "aarch64",
            &[BTI_C, 0xD508_7800], // at s1e1r, x0
            vec![],
            vec![],
            Expect::Refuse("system instruction"),
        ),
        single(
            "tlbi-in-text",
            "aarch64",
            &[BTI_C, 0xD508_871F], // tlbi vmalle1
            vec![],
            vec![],
            Expect::Refuse("system instruction"),
        ),
        single(
            "x86-syscall",
            "x86_64",
            &[0x050F_9090],
            vec![],
            vec![],
            Expect::Refuse("syscall"),
        ),
        Fixture {
            slug: "reloc-outside-body",
            arch: "aarch64",
            cell: outside_cell,
            text: outside_text,
            expect: Expect::Refuse("outside every function body"),
        },
        single(
            "reloc-unknown-symbol",
            "aarch64",
            &[BTI_C, 0xD65F03C0],
            vec![reloc(4, "uk_absent")],
            vec![],
            Expect::Refuse("uk_absent"),
        ),
    ]
}

/// Write the cell's text section to stdout. The container is parsed, not
/// verified: a caller that wants both runs `verify_cell` as well (the
/// crosscheck classifies the refusal and then dumps the bytes the scan read).
fn dump_text_to(path: &str) -> i32 {
    use std::io::Write;
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("lfi-verify: cannot read {path}: {error}");
            return 2;
        }
    };
    let view = match avm_exec::CellView::parse(&bytes) {
        Ok(view) => view,
        Err(error) => {
            eprintln!("{path}: LFI-4003: container: {error}");
            return 1;
        }
    };
    let mut out = std::io::stdout().lock();
    if let Err(error) = out.write_all(view.text).and_then(|()| out.flush()) {
        eprintln!("lfi-verify: cannot write the text section: {error}");
        return 1;
    }
    eprintln!(
        "lfi-verify: dumped arch={} text={} byte(s)",
        view.arch_str().unwrap_or("unknown"),
        view.text.len()
    );
    0
}

fn run_selftest() -> i32 {
    let cases = fixtures();
    let options = VerifyOptions { require_bti: true };
    let mut failed = 0;
    let mut admitted = 0;
    for case in &cases {
        let name = case.slug;
        let verdict = verify_cell(&case.cell, &options);
        let ok = match (&case.expect, &verdict) {
            (Expect::Admit, Ok(_)) => {
                admitted += 1;
                true
            }
            (Expect::Admit, Err(error)) => {
                eprintln!("FAIL {name}: refused: {error}");
                false
            }
            (Expect::Refuse(needle), Err(error)) => {
                error.starts_with(LFI_VERIFY) && error.contains(needle)
            }
            (Expect::Refuse(needle), Ok(_)) => {
                eprintln!("FAIL {name}: admitted, expected a refusal naming {needle:?}");
                false
            }
        };
        if ok {
            println!("ok {name}");
        } else {
            if let (Expect::Refuse(needle), Err(error)) = (&case.expect, &verdict) {
                eprintln!("FAIL {name}: refusal does not name {needle:?}: {error}");
            }
            failed += 1;
        }
    }
    if failed > 0 {
        eprintln!(
            "lfi-verify selftest: {failed} of {} case(s) failed",
            cases.len()
        );
        1
    } else {
        println!(
            "lfi-verify selftest: {} case(s) held ({} admitted, {} refused)",
            cases.len(),
            admitted,
            cases.len() - admitted
        );
        0
    }
}

/// Write each fixture's cell and text section under `dir`, plus a manifest with
/// the fields an independent checker needs:
/// `slug<TAB>arch<TAB>cell<TAB>text<TAB>admit|refuse<TAB>needle`. The paths are
/// relative to `dir`, so the manifest is portable inside the scratch tree.
fn emit_fixtures_to(dir: &str) -> i32 {
    let dir = std::path::Path::new(dir);
    if let Err(error) = std::fs::create_dir_all(dir) {
        eprintln!("lfi-verify: cannot create {}: {error}", dir.display());
        return 1;
    }
    let mut manifest = String::new();
    for case in &fixtures() {
        let cell_name = format!("{}.avm", case.slug);
        let text_name = format!("{}.text", case.slug);
        if let Err(error) = std::fs::write(dir.join(&cell_name), &case.cell) {
            eprintln!("lfi-verify: cannot write {cell_name}: {error}");
            return 1;
        }
        if let Err(error) = std::fs::write(dir.join(&text_name), &case.text) {
            eprintln!("lfi-verify: cannot write {text_name}: {error}");
            return 1;
        }
        match &case.expect {
            Expect::Admit => manifest.push_str(&format!(
                "{}\t{}\t{}\t{}\tadmit\t-\n",
                case.slug, case.arch, cell_name, text_name
            )),
            Expect::Refuse(needle) => manifest.push_str(&format!(
                "{}\t{}\t{}\t{}\trefuse\t{}\n",
                case.slug, case.arch, cell_name, text_name, needle
            )),
        }
    }
    if let Err(error) = std::fs::write(dir.join("manifest.tsv"), &manifest) {
        eprintln!("lfi-verify: cannot write manifest.tsv: {error}");
        return 1;
    }
    println!(
        "lfi-verify: wrote {} fixture(s) to {}",
        fixtures().len(),
        dir.display()
    );
    0
}
