//! `lfi-verify` — load-time admission for a `.avm` cell (PLAN_lfi.md L4).
//!
//! The WASM-validation equivalent for cells this tree did not compile itself:
//! `CellView::parse` proves the container is well-formed, and this module then
//! decides the four properties a loader needs **before** it maps the text —
//! each one refusing with [`LFI_VERIFY`], never degrading to a warning:
//!
//! 1. **Entries are call targets.** Every symdef is a function entry, so every
//!    one starts with `bti c` on aarch64 when the cell is admitted with BTI
//!    required. The loader's `LFI-4002` checks only the declared entry; a cell
//!    may declare several, and an indirect call can land on any of them.
//! 2. **Relocations patch code, never the grant.** Every relocation offset
//!    lands inside some symdef's body, so no reloc can rewrite the capability
//!    table, the header or the signature trailer. A reloc naming neither a
//!    symdef nor a declared import has no provider at link time and is refused
//!    here instead of at the first `dlsym`-equivalent miss.
//! 3. **Bodies are disjoint.** A symdef's range overlaps no other symdef's, so
//!    two names cannot describe the same bytes (which would let one symbol
//!    rewrite another's entry word after landing-pad checks).
//! 4. **No supervisor call in the text.** `svc`/`hvc`/`smc` on aarch64 and
//!    `syscall`/`sysenter`/`int 0x80` on x86_64 are refused: a cell cannot ask
//!    the kernel for anything, because the sandbox is the syscall surface it
//!    does not have. This is a *scan*, not a disassembler — it is the one claim
//!    here that is bounded by the instruction forms it names, and the module
//!    documentation says so.
//!
//! The verdict is a [`Report`] on success; the caller prints it and maps. This
//! is deliberately not a proof: `scripts/lfi-object-check` runs
//! `lfi-verify --selftest`, which exercises every refusal on a synthesized cell,
//! and `scripts/verify-invariants` pins the wiring.

use crate::cell_builder::CellView;

/// A cell this verifier refuses to admit. One code, because the message names
/// which property failed; the loader reports it before `mmap`.
pub const LFI_VERIFY: &str = "LFI-4003";

/// The aarch64 landing pad `bti c`, first word of a conforming entry.
const BTI_C: u32 = 0xD503_245F;

/// What a cell was verified as. A loader logs it; nothing here is a capability.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub arch: &'static str,
    /// Declared functions, i.e. symdefs.
    pub functions: usize,
    pub imports: usize,
    pub relocations: usize,
    /// True when the cell carries landing pads and was required to.
    pub bti: bool,
}

/// What the caller requires, not what the cell claims: a `bti` field inside the
/// cell would be self-certification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VerifyOptions {
    /// Require `bti c` at every entry on aarch64 (the `AVM_LFI_BTI=1` posture).
    pub require_bti: bool,
}

impl Default for VerifyOptions {
    fn default() -> Self {
        Self { require_bti: true }
    }
}

fn refuse(message: impl std::fmt::Display) -> String {
    format!("{LFI_VERIFY}: {message}")
}

/// Admit or refuse `bytes` as a loadable `.avm` cell.
pub fn verify_cell(bytes: &[u8], options: &VerifyOptions) -> Result<Report, String> {
    let view = CellView::parse(bytes).map_err(|e| refuse(format!("container: {e}")))?;
    let arch = view
        .arch_str()
        .map_err(|e| refuse(format!("container: {e}")))?;

    // 3. Bodies are disjoint, named uniquely, and long enough to carry an
    // entry word at all.
    let mut symdefs: Vec<(u64, u64, &str)> = Vec::with_capacity(view.symdefs.len());
    for symdef in &view.symdefs {
        if symdef.name.is_empty() {
            return Err(refuse("a symdef has an empty name"));
        }
        if symdef.len < 4 {
            return Err(refuse(format!(
                "symdef '{}' is {} byte(s), shorter than one instruction",
                symdef.name, symdef.len
            )));
        }
        let end = symdef.offset + u64::from(symdef.len);
        symdefs.push((symdef.offset, end, symdef.name.as_str()));
    }
    for (index, (start, end, name)) in symdefs.iter().enumerate() {
        for (other_start, other_end, other) in &symdefs[index + 1..] {
            if start < other_end && other_start < end {
                return Err(refuse(format!(
                    "symdefs '{name}' and '{other}' describe overlapping text"
                )));
            }
        }
    }

    // 2. Every relocation lands inside a function body and names something that
    // exists: a symdef in this cell, or an import the loader will resolve.
    for reloc in &view.relocs {
        let inside = symdefs
            .iter()
            .any(|(start, end, _)| reloc.offset >= *start && reloc.offset < *end);
        if !inside {
            return Err(refuse(format!(
                "relocation at text offset {} is outside every function body",
                reloc.offset
            )));
        }
        let known = view.symdef(&reloc.symbol).is_some()
            || view.imports.iter().any(|import| import == &reloc.symbol);
        if !known {
            return Err(refuse(format!(
                "relocation names '{}', which is neither a symdef nor a declared import",
                reloc.symbol
            )));
        }
    }

    // 1. Every entry is a call target, so every entry carries the landing pad.
    let mut has_pads = false;
    if arch == "aarch64" {
        for symdef in &view.symdefs {
            let body = &view.text[symdef.offset as usize..symdef.offset as usize + 4];
            let word = u32::from_le_bytes(body.try_into().expect("four bytes"));
            if word == BTI_C {
                has_pads = true;
            } else if options.require_bti {
                return Err(refuse(format!(
                    "symdef '{}' begins {word:#010x}, not the `bti c` landing pad ({BTI_C:#010x})",
                    symdef.name
                )));
            }
        }
    }

    // 4. The sandbox has no syscall, so the text may not name one. The scan is
    // word-aligned over each body, which is sound for aarch64 (every
    // instruction is four bytes); x86_64 is scanned bytewise for its three
    // entry forms.
    forbid_supervisor_calls(&view, arch)?;

    Ok(Report {
        arch,
        functions: view.symdefs.len(),
        imports: view.imports.len(),
        relocations: view.relocs.len(),
        bti: has_pads,
    })
}

fn forbid_supervisor_calls(view: &CellView<'_>, arch: &str) -> Result<(), String> {
    for symdef in &view.symdefs {
        let start = symdef.offset as usize;
        let body = &view.text[start..start + symdef.len as usize];
        match arch {
            "aarch64" => {
                let (words, _) = body.as_chunks::<4>();
                for (index, word) in words.iter().enumerate() {
                    let word = u32::from_le_bytes(*word);
                    let supervisor_call = match word & 0xFFE0_001F {
                        0xD400_0001 => Some("svc"),
                        0xD400_0002 => Some("hvc"),
                        0xD400_0003 => Some("smc"),
                        _ => None,
                    };
                    if let Some(name) = supervisor_call {
                        return Err(refuse(format!(
                            "symdef '{}' contains `{name}` at offset {}: a cell has no kernel entry point",
                            symdef.name,
                            start + index * 4
                        )));
                    }
                }
            }
            "x86_64" => {
                for index in 0..body.len().saturating_sub(1) {
                    let two = &body[index..index + 2];
                    let name = match two {
                        [0x0F, 0x05] => Some("syscall"),
                        [0x0F, 0x34] => Some("sysenter"),
                        [0xCD, 0x80] => Some("int 0x80"),
                        _ => None,
                    };
                    if let Some(name) = name {
                        return Err(refuse(format!(
                            "symdef '{}' contains `{name}` at offset {}: a cell has no kernel entry point",
                            symdef.name,
                            start + index
                        )));
                    }
                }
            }
            other => {
                return Err(refuse(format!(
                    "no supervisor-call scan for arch '{other}' (the parse admits only x86_64 and aarch64)"
                )))
            }
        }
    }
    Ok(())
}

/// The text length a cell whose body is `per_body` bytes would have after the
/// page padding — used by the fixtures to place a body at a known offset.
pub fn padded_len(per_body: usize) -> usize {
    per_body.div_ceil(crate::cell_builder::PAGE) * crate::cell_builder::PAGE
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cell_builder::{build_cell, AvceDoc, AvceFn, AvceReloc, BuildCell};

    const SEED: [u8; 32] = [7u8; 32];

    fn avce(arch: &str, functions: Vec<AvceFn>, imports: Vec<String>) -> AvceDoc {
        AvceDoc {
            arch: arch.to_string(),
            functions,
            imports,
        }
    }

    fn padded_body(words: &[u32]) -> Vec<u8> {
        let mut body: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        body.resize(padded_len(body.len()).max(16), 0);
        body
    }

    fn cell(doc: &AvceDoc) -> Vec<u8> {
        let caps = serde_json::json!({ "capabilities": [] });
        build_cell(&BuildCell {
            drv_hash: [1u8; 32],
            capability_table: &caps,
            avce: doc,
            signing_seed: &SEED,
        })
        .expect("the fixture builds")
    }

    fn entry() -> AvceFn {
        AvceFn {
            name: "main".to_string(),
            body: padded_body(&[BTI_C, 0xD65F03C0]),
            relocs: Vec::new(),
        }
    }

    #[test]
    fn a_padded_aarch64_cell_is_admitted() {
        let bytes = cell(&avce("aarch64", vec![entry()], vec![]));
        let report = verify_cell(&bytes, &VerifyOptions::default()).expect("admitted");
        assert_eq!(report.arch, "aarch64");
        assert_eq!(report.functions, 1);
        assert!(report.bti);
    }

    #[test]
    fn an_unpadded_entry_is_refused_under_the_opt_in_and_admitted_without_it() {
        let body = padded_body(&[0xD65F03C0]);
        let bytes = cell(&avce(
            "aarch64",
            vec![AvceFn {
                name: "main".to_string(),
                body,
                relocs: Vec::new(),
            }],
            vec![],
        ));
        let refused =
            verify_cell(&bytes, &VerifyOptions { require_bti: true }).expect_err("no landing pad");
        assert!(refused.starts_with(LFI_VERIFY), "{refused}");
        assert!(refused.contains("bti c"), "{refused}");
        let admitted = verify_cell(&bytes, &VerifyOptions { require_bti: false })
            .expect("admitted without the requirement");
        assert!(!admitted.bti);
    }

    #[test]
    fn a_supervisor_call_in_the_text_is_refused() {
        for (arch, body_words, name) in [
            ("aarch64", vec![BTI_C, 0xD4000001], "svc"),
            ("x86_64", vec![0x050F_9090], "syscall"),
        ] {
            let doc = avce(
                arch,
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&body_words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect_err("a supervisor call has no place in a cell");
            assert!(refused.starts_with(LFI_VERIFY), "{refused}");
            assert!(refused.contains(name), "{arch}: {refused}");
        }
    }

    /// A cell whose one relocation points into the page padding: `build_cell`
    /// will not lay that out (it refuses an offset past the laid-out text), so
    /// the fixture is written here, signed the same way the builder signs.
    fn cell_with_reloc_at(offset: u64, symbol: &str) -> Vec<u8> {
        use ml_dsa::{KeyInit, MlDsa65, SignatureEncoding, Signer, SigningKey};
        let text_len = 4096usize;
        let mut text = vec![0u8; text_len];
        text[..4].copy_from_slice(&BTI_C.to_le_bytes());
        text[4..8].copy_from_slice(&0xD65F03C0u32.to_le_bytes());
        let caps = br#"{"capabilities":[]}"#;
        let mut b: Vec<u8> = Vec::new();
        b.extend_from_slice(b"AVMC");
        b.extend_from_slice(&crate::cell_builder::AVMC_VERSION.to_le_bytes());
        b.extend_from_slice(&2u16.to_le_bytes()); // aarch64
        b.extend_from_slice(&[1u8; 32]);
        b.extend_from_slice(&(caps.len() as u32).to_le_bytes());
        b.extend_from_slice(caps);
        b.extend_from_slice(&(text_len as u32).to_le_bytes());
        b.extend_from_slice(&text);
        // One symdef covering 0..16 of the text.
        b.extend_from_slice(&1u32.to_le_bytes());
        b.extend_from_slice(&4u32.to_le_bytes());
        b.extend_from_slice(b"main");
        b.extend_from_slice(&0u64.to_le_bytes());
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes()); // no imports
        b.extend_from_slice(&1u32.to_le_bytes()); // one reloc
        b.extend_from_slice(&offset.to_le_bytes());
        b.extend_from_slice(&0i64.to_le_bytes());
        for s in ["abs64", symbol] {
            b.extend_from_slice(&(s.len() as u32).to_le_bytes());
            b.extend_from_slice(s.as_bytes());
        }
        let key = SigningKey::<MlDsa65>::new_from_slice(&SEED).expect("32-byte seed");
        b.extend_from_slice(key.sign(&b).to_bytes().as_slice());
        b
    }

    #[test]
    fn a_relocation_outside_every_body_or_naming_an_unknown_symbol_is_refused() {
        // Offset 256 is inside the text section and outside every symdef —
        // exactly the slot a cell would use to patch its own header or
        // capability table.
        let refused = verify_cell(&cell_with_reloc_at(256, "main"), &VerifyOptions::default())
            .expect_err("a reloc must patch a body");
        assert!(refused.contains("outside every function body"), "{refused}");
        // The same fixture at offset 4 (inside `main`) is admitted, so the
        // refusal above is the offset and not the fixture.
        verify_cell(&cell_with_reloc_at(4, "main"), &VerifyOptions::default())
            .expect("an in-body reloc to a symdef is admitted");

        let unknown = avce(
            "aarch64",
            vec![AvceFn {
                name: "main".to_string(),
                body: padded_body(&[BTI_C, 0xD65F03C0]),
                relocs: vec![AvceReloc {
                    offset: 4,
                    addend: 0,
                    kind: "abs64".to_string(),
                    symbol: "uk_absent".to_string(),
                }],
            }],
            vec![],
        );
        let refused = verify_cell(&cell(&unknown), &VerifyOptions::default())
            .expect_err("an unprovided symbol is refused at load, not at link");
        assert!(refused.contains("uk_absent"), "{refused}");
    }

    #[test]
    fn a_relocation_to_a_declared_import_is_admitted() {
        let doc = avce(
            "aarch64",
            vec![AvceFn {
                name: "main".to_string(),
                body: padded_body(&[BTI_C, 0xD65F03C0]),
                relocs: vec![AvceReloc {
                    offset: 4,
                    addend: 0,
                    kind: "abs64".to_string(),
                    symbol: "uk_version".to_string(),
                }],
            }],
            vec!["uk_version".to_string()],
        );
        let report = verify_cell(&cell(&doc), &VerifyOptions::default()).expect("admitted");
        assert_eq!(report.imports, 1);
        assert_eq!(report.relocations, 1);
    }
}
