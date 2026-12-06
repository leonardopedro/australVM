//! `lfi-verify` — admit a `.avm` cell before it is mapped (PLAN_lfi.md L4).
//!
//! ```text
//! lfi-verify [--no-bti] <cell.avm> …
//! lfi-verify --selftest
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

use avm_exec::cell_builder::{build_cell, AvceDoc, AvceFn, AvceReloc, BuildCell};
use avm_exec::verify::{padded_len, verify_cell, VerifyOptions, LFI_VERIFY};

const BTI_C: u32 = 0xD503_245F;
const SEED: [u8; 32] = [3u8; 32];

fn usage() -> ! {
    eprintln!("usage: lfi-verify [--no-bti] <cell.avm> … | lfi-verify --selftest");
    std::process::exit(2)
}

fn main() {
    let args = std::env::args().skip(1);
    let mut require_bti = true;
    let mut selftest = false;
    let mut cells: Vec<String> = Vec::new();
    for arg in args {
        match arg.as_str() {
            "--no-bti" => require_bti = false,
            "--selftest" => selftest = true,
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
fn outside_body_cell() -> Vec<u8> {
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
    b
}

fn padded_body(words: &[u32]) -> Vec<u8> {
    let mut body: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
    body.resize(padded_len(body.len()).max(16), 0);
    body
}

fn function(name: &str, words: &[u32], relocs: Vec<AvceReloc>) -> AvceFn {
    AvceFn {
        name: name.to_string(),
        body: padded_body(words),
        relocs,
    }
}

fn cell(arch: &str, functions: Vec<AvceFn>, imports: Vec<String>) -> Vec<u8> {
    let avce = AvceDoc {
        arch: arch.to_string(),
        functions,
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

/// Each case says what it requires: `Admit` must verify, `Refuse(code, needle)`
/// must fail with that code and mention `needle`. A verifier that accepted
/// everything would fail the four refusals; one that refused everything would
/// fail the admission.
enum Expect {
    Admit,
    Refuse(&'static str),
}

fn run_selftest() -> i32 {
    let cases: Vec<(&str, Vec<u8>, Expect)> = vec![
        (
            "padded aarch64 cell is admitted",
            cell(
                "aarch64",
                vec![function("main", &[BTI_C, 0xD65F03C0], vec![])],
                vec![],
            ),
            Expect::Admit,
        ),
        (
            "a relocation to a declared import is admitted",
            cell(
                "aarch64",
                vec![function(
                    "main",
                    &[BTI_C, 0xD65F03C0],
                    vec![AvceReloc {
                        offset: 4,
                        addend: 0,
                        kind: "abs64".to_string(),
                        symbol: "uk_version".to_string(),
                    }],
                )],
                vec!["uk_version".to_string()],
            ),
            Expect::Admit,
        ),
        (
            "an unpadded entry is refused",
            cell(
                "aarch64",
                vec![function("main", &[0xD65F03C0], vec![])],
                vec![],
            ),
            Expect::Refuse("bti c"),
        ),
        (
            "an svc in the text is refused",
            cell(
                "aarch64",
                vec![function("main", &[BTI_C, 0xD4000001], vec![])],
                vec![],
            ),
            Expect::Refuse("svc"),
        ),
        (
            "a syscall in x86_64 text is refused",
            cell(
                "x86_64",
                vec![function("main", &[0x050F_9090], vec![])],
                vec![],
            ),
            Expect::Refuse("syscall"),
        ),
        (
            "a relocation outside every body is refused",
            outside_body_cell(),
            Expect::Refuse("outside every function body"),
        ),
        (
            "a relocation naming no provider is refused",
            cell(
                "aarch64",
                vec![function(
                    "main",
                    &[BTI_C, 0xD65F03C0],
                    vec![AvceReloc {
                        offset: 4,
                        addend: 0,
                        kind: "abs64".to_string(),
                        symbol: "uk_absent".to_string(),
                    }],
                )],
                vec![],
            ),
            Expect::Refuse("uk_absent"),
        ),
    ];

    let options = VerifyOptions { require_bti: true };
    let mut failed = 0;
    for (name, bytes, expect) in &cases {
        let verdict = verify_cell(bytes, &options);
        let ok = match (expect, &verdict) {
            (Expect::Admit, Ok(_)) => true,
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
            if let (Expect::Refuse(needle), Err(error)) = (expect, &verdict) {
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
            2,
            cases.len() - 2
        );
        0
    }
}
