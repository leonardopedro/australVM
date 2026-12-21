//! `lfi-verify` — load-time admission for a `.avm` cell (PLAN_lfi.md L4).
//!
//! The WASM-validation equivalent for cells this tree did not compile itself:
//! `CellView::parse` proves the container is well-formed, and this module then
//! decides the five properties a loader needs **before** it maps the text —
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
//!    here instead of at the first `dlsym`-equivalent miss. A cell may also
//!    carry a read-only **data region** (version 3's `data_start`); its
//!    symdefs are data, so a reloc may land in one, but a data symbol is not
//!    an entry and the bytes at or after `data_start` are never scanned as
//!    instructions (a string literal is not a `b`, a `svc`, or a landing pad).
//! 3. **Bodies are disjoint.** A symdef's range overlaps no other symdef's, so
//!    two names cannot describe the same bytes (which would let one symbol
//!    rewrite another's entry word after landing-pad checks).
//! 4. **No supervisor call or system register in the text.** `svc`/`hvc`/`smc`
//!    on aarch64 and `syscall`/`sysenter`/`int 0x80` on x86_64 are refused: a
//!    cell cannot ask the kernel for anything, because the sandbox is the
//!    syscall surface it does not have. The aarch64 `mrs`/`msr` **register**
//!    forms are refused too: they read or write privileged and counter state,
//!    and `cntvct_el0`/`pmccntr_el0` are the clock a timing side channel
//!    needs — the tier's rule is that a module has no clock. The rest of the
//!    system group (`0xD5…`) is an **allowlist** rather than a mask over the
//!    two `mrs`/`msr` prefixes: a cell may carry only hints (including the
//!    `bti` landing pads and `paciasp`/`autiasp`), barriers, `msr`-immediate
//!    `daifset`/`daifclr` PSTATE writes and `dc`/`ic` cache maintenance, and
//!    every other `0xD5` word is refused — `at`, `sys`, `sysl` and `tlbi` are
//!    EL1-only, so a scan that named only two prefixes admitted them. The
//!    **branch-register group** (`0xD6…`/`0xD7…`, class bits `1101011`) is an
//!    allowlist for the same reason: `br`, `blr` and `ret` are the forms a cell
//!    may carry, and `eret` (`0xd69f03e0`) and `drps` (`0xd6bf03e0`) are refused
//!    by name — both return from an exception a cell never took and are
//!    UNDEFINED at EL0, so leaving them out is what makes "no supervisor
//!    instruction" a property of the scan rather than of the hardware. The scan
//!    covers the **whole text section**, not
//!    only each symdef's recorded range, so a branch into text between bodies
//!    (this is a scan, not a disassembler, and an immediate is not decoded)
//!    finds no unscanned byte; the loader runs it over the cell and every
//!    provider before `link_cells`, which is what makes a linked helper's text
//!    reachable only through bytes this scan has seen.
//! 5. **A direct branch stays inside the cell.** Every `b`, `bl`, `b.cond`,
//!    `cbz`/`cbnz`, `tbz`/`tbnz` and compare-and-branch (`cb*`/`cbb*`/`cbh*`)
//!    immediate is decoded and its target must land in this cell's text section. A link to another cell is the
//!    `Arm64Call` relocation's job — its word holds a zero immediate before
//!    linking — so a branch that already leaves the cell here is a jump into a
//!    mapping this verifier never scanned. Register-indirect `br`/`blr` name no
//!    target in the instruction and are covered by the landing pads (property
//!    1) and by the sandbox mapping, which is armed read/write and never
//!    executable (`cps.rs`), not by this decode — a jump into module-written
//!    words faults on fetch instead of executing them.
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
    /// Data symbols carried in the cell's data region (not entry points).
    pub data: usize,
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
    let data_start = view.data_start;
    let is_data = |offset: u64| offset >= data_start as u64;
    let mut symdefs: Vec<(u64, u64, &str)> = Vec::with_capacity(view.symdefs.len());
    for symdef in &view.symdefs {
        if symdef.name.is_empty() {
            return Err(refuse("a symdef has an empty name"));
        }
        if symdef.len == 0 {
            return Err(refuse(format!("symdef '{}' has no bytes", symdef.name)));
        }
        if !is_data(symdef.offset) && symdef.len < 4 {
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
    // A data symbol is not an entry: its bytes are literal data, not code.
    let mut has_pads = false;
    if arch == "aarch64" {
        for symdef in view.symdefs.iter().filter(|s| !is_data(s.offset)) {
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
    // word-aligned over the whole text section, which is sound for aarch64
    // (every instruction is four bytes); x86_64 is scanned bytewise for its
    // three entry forms. Covering the whole section, not each symdef's
    // recorded range, is what makes a linked helper's text reachable only
    // through scanned bytes: a body can branch to an offset no symdef names
    // (this is a scan, not a disassembler), and the loader runs this same
    // scan over every provider before `link_cells`.
    forbid_supervisor_calls(&view, arch)?;

    Ok(Report {
        arch,
        functions: view.symdefs.iter().filter(|s| !is_data(s.offset)).count(),
        imports: view.imports.len(),
        relocations: view.relocs.len(),
        data: view.symdefs.iter().filter(|s| is_data(s.offset)).count(),
        bti: has_pads,
    })
}

fn forbid_supervisor_calls(view: &CellView<'_>, arch: &str) -> Result<(), String> {
    // Name the symdef an offset falls in, so a refusal reads the same whether
    // the call sits in a recorded body or in the text between two of them.
    let owner = |at: usize| -> String {
        view.symdefs
            .iter()
            .find(|s| at >= s.offset as usize && at < s.offset as usize + s.len as usize)
            .map(|s| format!("symdef '{}'", s.name))
            .unwrap_or_else(|| "text outside every function body".to_string())
    };
    // Only the code region is scanned. Version 3 puts data after
    // `data_start`, and a string literal's bytes are not instructions (word
    // patterns in arbitrary data would otherwise read as `svc` or a branch).
    let code = &view.text[..view.data_start.min(view.text.len())];
    match arch {
        "aarch64" => {
            let (words, _) = view.text[..code.len()].as_chunks::<4>();
            // Provenance is a forward must-analysis over the control-flow
            // graph, not a straight-line table: a `mov` chain that crosses a
            // branch target keeps its origin when every path into that word
            // agrees on it, and loses it where two paths disagree. The graph
            // has one node per decoded word. A conditional branch carries an
            // edge to its target and to its fall-through; an unconditional
            // `b` only to its target; `bl` leaves for its callee and no edge
            // comes back (a return is not this pass's to follow); and
            // `br`/`blr`/`ret` end a path, because what they reach is not in
            // the encoding. A target the scan cannot decode has no successor,
            // and the word it lands on is scanned on its own terms.
            let successors: Vec<Vec<usize>> = words
                .iter()
                .enumerate()
                .map(|(index, word)| {
                    let word = u32::from_le_bytes(*word);
                    let fallthrough = (index + 1 < words.len()).then_some(index + 1);
                    match branch_target(word, index * 4) {
                        Some((target, name)) => {
                            let lands =
                                (target >= 0 && (target as usize) < code.len() && target % 4 == 0)
                                    .then_some(target as usize / 4);
                            match name {
                                "b" | "bl" => lands.into_iter().collect(),
                                _ => lands.into_iter().chain(fallthrough).collect(),
                            }
                        }
                        None if matches!(
                            word & 0xFFFF_FC1F,
                            0xD61F_0000 | 0xD63F_0000 | 0xD65F_0000
                        ) =>
                        {
                            Vec::new()
                        }
                        None => fallthrough.into_iter().collect(),
                    }
                })
                .collect();
            // `states[i]` is the state entering word `i`; `None` is "no path on
            // this graph has reached it yet". Every entry is seeded with the
            // empty state, because a function may be called from anywhere and
            // starts with nothing proven.
            let mut states: Vec<Option<State>> = vec![None; words.len()];
            let mut work: std::collections::VecDeque<usize> = std::collections::VecDeque::new();
            for symdef in &view.symdefs {
                let at = symdef.offset as usize;
                if at < code.len() && at % 4 == 0 && states[at / 4].is_none() {
                    states[at / 4] = Some(State::empty());
                    work.push_back(at / 4);
                }
            }
            while let Some(index) = work.pop_front() {
                let state = states[index].expect("a queued word has a state");
                let out = transfer(u32::from_le_bytes(words[index]), index * 4, state);
                for &successor in &successors[index] {
                    let merged = match states[successor] {
                        // Only what every predecessor agrees on survives a
                        // join; anything else is not proven.
                        Some(existing) => merge(existing, out),
                        None => out,
                    };
                    if states[successor] != Some(merged) {
                        states[successor] = Some(merged);
                        work.push_back(successor);
                    }
                }
            }
            for (index, word) in words.iter().enumerate() {
                let offset = index * 4;
                let word = u32::from_le_bytes(*word);
                let supervisor_call = match word & 0xFFE0_001F {
                    0xD400_0001 => Some("svc"),
                    0xD400_0002 => Some("hvc"),
                    0xD400_0003 => Some("smc"),
                    _ => None,
                };
                if let Some(name) = supervisor_call {
                    return Err(refuse(format!(
                        "{} contains `{name}` at offset {offset}: a cell has no kernel entry point",
                        owner(offset)
                    )));
                }
                // A cell has no system register either. `mrs`/`msr` (the
                // register forms, whose fixed 12-bit prefix separates them
                // from the `0xD50` barriers and cache maintenance the
                // executor itself uses) read or write privileged and
                // counter state: `cntvct_el0` and `pmccntr_el0` are the
                // clock a timing side channel needs, and the tier's rule
                // is that a module has no clock at all. A solution that
                // admitted a counter read here would make that rule
                // self-certified by the cell.
                let system_register = match word & 0xFFF0_0000 {
                    0xD530_0000 => Some("mrs"),
                    0xD510_0000 => Some("msr"),
                    _ => None,
                };
                if let Some(name) = system_register {
                    return Err(refuse(format!(
                        "{} contains `{name}` at offset {offset}: a cell has no system register (a clock is a side channel)",
                        owner(offset)
                    )));
                }
                // The rest of the system group is an allowlist, not a mask over
                // the two `mrs`/`msr` prefixes: those prefixes named two classes
                // of a six-class space, so `at s1e1r, x0` (`0xd5087800`) and
                // `tlbi vmalle1` (`0xd508871f`) — both assembled and read back
                // for this check — were admitted. The four classes an EL0 cell
                // and this executor genuinely use are the whole allow side;
                // every other `0xD5` word is EL1-only or a system-register
                // transfer already refused above.
                if word & 0xFF00_0000 == 0xD500_0000
                    && !matches!(word >> 12, 0xD5032 | 0xD5033 | 0xD5034 | 0xD50B7)
                {
                    return Err(refuse(format!(
                        "{} contains the system instruction {word:#010x} at offset {offset}: a cell may carry only hints (`0xd5032…`), barriers (`0xd5033…`), `msr`-immediate PSTATE writes (`0xd5034…`) and `dc`/`ic` maintenance (`0xd50b7…`); `at`, `sys`, `sysl` and `tlbi` are EL1-only",
                        owner(offset)
                    )));
                }
                // The branch-register group is the other place a word names
                // control flow, and it is an allowlist for the same reason the
                // system group is: `br`/`blr`/`ret` are what a cell carries (an
                // indirect call's target is in a register this decode cannot
                // see, and the landing pads gate where it may land), while
                // `eret` and `drps` return from an exception a cell never took.
                // Both are UNDEFINED at EL0; refusing them keeps the "no
                // supervisor instruction" claim a property of the scan. Every
                // other word in the class is refused with its encoding, so a
                // form nobody listed is not admitted by default. What the three
                // admitted forms read is bounded too, where a register's
                // contents can be named (see the `x18`/`x21` case below), and
                // the block's `mov` copies are followed so a laundered copy of
                // one of those registers is refused with it.
                if word >> 25 == 0x6B {
                    let named = match word {
                        0xD69F_03E0 => Some("eret"),
                        0xD6BF_03E0 => Some("drps"),
                        _ => None,
                    };
                    // Bits 9:5 are Rn; 31 is UNDEFINED for all three forms.
                    let call =
                        matches!(word & 0xFFFF_FC1F, 0xD61F_0000 | 0xD63F_0000 | 0xD65F_0000)
                            && (word >> 5) & 0x1F != 31;
                    if call {
                        // An indirect branch reads a register, not an
                        // immediate, so the scan sees no address to check. Two
                        // registers can still be named from this tree's own
                        // conventions instead of guessed: x21 is where L5's
                        // pinned register holds the sandbox base at entry
                        // (`enter_jit_in` sets it), a non-executable arena
                        // mapping, and x18 is the platform register the JIT's
                        // register environment reserves and no lowering writes.
                        // A branch through either is a jump to an address no
                        // scan here ever admitted. Every other register stays
                        // admitted: its contents are a value this decode cannot
                        // see, and the landing pads are what bound those.
                        let register = (word >> 5) & 0x1F;
                        let form = match word & 0xFFFF_FC1F {
                            0xD61F_0000 => "br",
                            0xD63F_0000 => "blr",
                            _ => "ret",
                        };
                        if let Some(why) = named_register(register) {
                            return Err(refuse(format!(
                                "{} contains `{form} x{register}` at offset {offset}: {why}, so the branch targets an address this scan never admitted",
                                owner(offset)
                            )));
                        }
                        // A copy of one of those registers carries the same
                        // address, so the provenance entering this word is
                        // read here too — through a spill and a reload as well
                        // as through a `mov` chain.
                        let provenance =
                            states[index].unwrap_or(State::empty()).regs[register as usize];
                        if let Some((origin, copied_at)) = provenance {
                            let why = named_register(origin as u32).unwrap_or("a named register");
                            return Err(refuse(format!(
                                "{} contains `{form} x{register}` at offset {offset}: x{register} was copied from x{origin} at offset {copied_at} ({why}), so the branch targets an address this scan never admitted",
                                owner(offset)
                            )));
                        }
                    }
                    if !call {
                        let refused = match named {
                            Some(name) => format!(
                                "{} contains `{name}` at offset {offset}: a cell may carry only `br`, `blr` and `ret` from the branch-register group, and `eret`/`drps` return from an exception a cell never took",
                                owner(offset)
                            ),
                            None => format!(
                                "{} contains the branch-register instruction {word:#010x} at offset {offset}: a cell may carry only `br`, `blr` and `ret`",
                                owner(offset)
                            ),
                        };
                        return Err(refuse(refused));
                    }
                }
                // The value of x18/x21 may leave the registers only through
                // the `sp`-relative slot the pass follows (above). Any other
                // store puts it in memory at an address this decode cannot
                // attribute, and a later load from that address puts it back
                // into a register the branch check above cannot see. So the
                // store itself is the last place it can be refused, and it is:
                // `str`/`stur` in every addressing form and size (byte,
                // half-word, 32- and 64-bit), the store pair, the exclusive
                // and atomic stores, the unprivileged-release `stlur` and the
                // 64-byte `st64b` family are decoded far enough to name the
                // registers they write to memory.
                if !matches!(effect(word), Some(Effect::StoreStack { .. })) {
                    let mut sources = [0usize; 10];
                    let mut count = 0;
                    if let Some((first, pair)) = store_sources(word) {
                        sources[count] = first;
                        count += 1;
                        if let Some(second) = pair {
                            sources[count] = second;
                            count += 1;
                        }
                    }
                    if let Some((first, span)) = block_store_sources(word) {
                        for step in 0..span {
                            sources[count] = (first + step) & 0x1F;
                            count += 1;
                        }
                    }
                    let state = states[index].unwrap_or(State::empty());
                    for &src in &sources[..count] {
                        // The register itself, or the register it copied.
                        let (named, copy) = match state.regs[src] {
                            Some((origin, copied_at)) => (origin as u32, Some(copied_at)),
                            None => (src as u32, None),
                        };
                        let Some(why) = named_register(named) else {
                            continue;
                        };
                        let copied = match copy {
                            Some(copied_at) => {
                                format!(": it was copied from x{named} at offset {copied_at}")
                            }
                            None => String::new(),
                        };
                        return Err(refuse(format!(
                            "{} contains a store of x{src} at offset {offset}: x{src} holds an address this scan never admitted{copied} ({why}), and a store anywhere but the `sp`-relative slot this scan follows would let a later load branch to it",
                            owner(offset)
                        )));
                    }
                }
                // A vector register is the other place an address can leave
                // the general registers the pass follows: a move into one is
                // refused here, because a later SIMD store reads a register
                // this decode does not model. The forms are the general-to-FP
                // scalar moves (`fmov`), `ins (general)` and `dup (general)`,
                // and the SVE scalar `dup`/`insr`.
                if let Some((src, form)) = vector_copy_source(word) {
                    let state = states[index].unwrap_or(State::empty());
                    let (named, copy) = match state.regs[src] {
                        Some((origin, copied_at)) => (origin as u32, Some(copied_at)),
                        None => (src as u32, None),
                    };
                    if let Some(why) = named_register(named) {
                        let copied = match copy {
                            Some(copied_at) => {
                                format!(": it was copied from x{named} at offset {copied_at}")
                            }
                            None => String::new(),
                        };
                        return Err(refuse(format!(
                            "{} contains a `{form}` of x{src} into a vector register at offset {offset}: x{src} holds an address this scan never admitted{copied} ({why}), and this scan does not follow vector registers, so a SIMD store could write it to memory untracked",
                            owner(offset)
                        )));
                    }
                }
                // A vector register is not followed, so a SIMD/FP load of a
                // tracked slot would move a spilled x18/x21 into a vector
                // register that a later move back into a general register
                // could branch through. Refuse the load where the slot is
                // known to hold such a value; a load from an unrelated slot
                // or base stays admitted.
                if let Some(access) = vector_memory_access(word) {
                    if access.load {
                        let state = states[index].unwrap_or(State::empty());
                        let base_offset = if access.base == 31 {
                            Some(0)
                        } else {
                            state.frames[access.base]
                        };
                        let affine_base = access.base != 31
                            && state.frames[access.base].is_none()
                            && state.affine & (1u32 << access.base) != 0;
                        let overlapping = if affine_base {
                            state.stack.iter().flatten().next().copied()
                        } else {
                            match base_offset {
                                Some(base_offset) => match access.offset {
                                    Some(offset) => {
                                        let start = base_offset + offset;
                                        tracked_slot_overlap(&state, start, start + access.bytes)
                                    }
                                    None => state.stack.iter().flatten().next().copied(),
                                },
                                None => None,
                            }
                        };
                        if let Some((slot, origin, copied_at)) = overlapping {
                            let why = named_register(origin as u32)
                                .unwrap_or("a named register");
                            if affine_base {
                                return Err(refuse(format!(
                                    "{} contains a vector load through a frame-derived base at unknown offset at offset {offset}: the base could alias the tracked slot at {slot}, which holds an address this scan never admitted (it was copied from x{origin} at offset {copied_at} ({why})), and this scan does not follow vector registers, so a later move into a general register could branch to it",
                                    owner(offset)
                                )));
                            }
                            return Err(refuse(format!(
                                "{} contains a vector load from the tracked slot at {slot} at offset {offset}: the slot holds an address this scan never admitted (it was copied from x{origin} at offset {copied_at} ({why})), and this scan does not follow vector registers, so a later move into a general register could branch to it",
                                owner(offset)
                            )));
                        }
                    }
                }
                // A scalar load through a frame-derived base whose offset is
                // no longer known can alias any tracked slot as well. Refuse
                // it instead of letting the load drop the tracked fact.
                let affine_load_base = match effect(word) {
                    Some(Effect::LoadFrame { base, .. })
                    | Some(Effect::LoadFrameWriteback { base, .. })
                    | Some(Effect::LoadPairFrame { base, .. })
                    | Some(Effect::LoadBlockFrame { base, .. })
                    | Some(Effect::AtomicLoadFrame { base, .. }) => Some(base),
                    _ => None,
                };
                if let Some(base) = affine_load_base {
                    if base != 31 {
                        let state = states[index].unwrap_or(State::empty());
                        if state.frames[base].is_none()
                            && state.affine & (1u32 << base) != 0
                        {
                            if let Some((slot, origin, copied_at)) =
                                state.stack.iter().flatten().next().copied()
                            {
                                let why = named_register(origin as u32)
                                    .unwrap_or("a named register");
                                return Err(refuse(format!(
                                    "{} contains a load through a frame-derived base at unknown offset at offset {offset}: the base could alias the tracked slot at {slot}, which holds an address this scan never admitted (it was copied from x{origin} at offset {copied_at} ({why})), and this scan follows only exact `sp` offsets",
                                    owner(offset)
                                )));
                            }
                        }
                    }
                }
                // ZT0 is the same kind of unmodelled destination: `movt
                // zt0[...], Xt` moves a general register into ZT0, and a
                // later `movt Xt, zt0[...]` can move it back into a general
                // register the branch check does not see.
                if let Some(src) = zt0_copy_source(word) {
                    let state = states[index].unwrap_or(State::empty());
                    let (named, copy) = match state.regs[src] {
                        Some((origin, copied_at)) => (origin as u32, Some(copied_at)),
                        None => (src as u32, None),
                    };
                    if let Some(why) = named_register(named) {
                        let copied = match copy {
                            Some(copied_at) => {
                                format!(": it was copied from x{named} at offset {copied_at}")
                            }
                            None => String::new(),
                        };
                        return Err(refuse(format!(
                            "{} contains a `movt` of x{src} into ZT0 at offset {offset}: x{src} holds an address this scan never admitted{copied} ({why}), and this scan does not follow ZT0, so a `movt` back into a general register could branch to it",
                            owner(offset)
                        )));
                    }
                }
                // A direct branch is the one place an immediate names an
                // address, so it is also the one place a `.avm` cell could
                // jump into a mapping nobody scanned. Cross-cell calls are
                // the linker's `Arm64Call` relocation (zero immediate before
                // linking), so a target already outside this text is refused.
                if let Some((target, name)) = branch_target(word, offset) {
                    let inside = target >= 0 && (target as usize) + 4 <= code.len();
                    if !inside {
                        return Err(refuse(format!(
                            "{} contains `{name}` at offset {offset} branching to {target}, outside this cell's text ({} byte(s)): a direct branch may not leave the cell",
                            owner(offset),
                            code.len()
                        )));
                    }
                }
            }
        }
        "x86_64" => {
            for index in 0..code.len().saturating_sub(1) {
                let two = &code[index..index + 2];
                let name = match two {
                    [0x0F, 0x05] => Some("syscall"),
                    [0x0F, 0x34] => Some("sysenter"),
                    [0xCD, 0x80] => Some("int 0x80"),
                    _ => None,
                };
                if let Some(name) = name {
                    return Err(refuse(format!(
                        "{} contains `{name}` at offset {index}: a cell has no kernel entry point",
                        owner(index)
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
    Ok(())
}

/// The registers whose contents this tree defines, and why a branch through
/// one is a jump to an address the scan never admitted.
fn named_register(register: u32) -> Option<&'static str> {
    match register {
        18 => Some("x18 is the platform register this tree's register environment reserves"),
        21 => Some(
            "x21 is where L5's pinned register holds the sandbox base at entry (a non-executable arena mapping)",
        ),
        _ => None,
    }
}

/// What each register is known to hold, per word of the scan: the register a
/// `mov` chain copied it from and the offset of the first copy. `None` is "not
/// known to hold a named register", which admits the branch.
type Provenance = [Option<(usize, usize)>; 32];

/// The stack slots a `str` whose base is `sp` has written, as
/// `(offset, origin, first copy)`. A spill is the one way a copied value
/// outlives the register it was copied into, so a `ldr` from the same offset
/// reads the fact back. The table is small and hashed rather than keyed by
/// every offset a frame could name, because one state is carried per word of
/// the graph; a slot only answers a load that names its offset *exactly*, so
/// two offsets that collide can only drop a fact (the load is then unattributed
/// and admitted), never attribute one slot's value to another.
const STACK_SLOTS: usize = 64;

/// The whole must-analysis state at one word: what the registers hold, what
/// each register is known to equal relative to `sp` (a frame-derived base,
/// `Some(offset)` means `sp + offset`), and what the `sp`-relative slots hold.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct State {
    regs: Provenance,
    frames: [Option<i64>; 32],
    /// Registers known to equal `sp + offset` where the offset is not a
    /// constant (a register-offset post-index moved a frame-derived base).
    /// Bit N is xN; a register with a known `frames` offset does not set it.
    affine: u32,
    stack: [Option<(i64, usize, usize)>; STACK_SLOTS],
}

impl State {
    /// Nothing is known: every register and every slot is unattributed.
    fn empty() -> State {
        State {
            regs: [None; 32],
            frames: [None; 32],
            affine: 0,
            stack: [None; STACK_SLOTS],
        }
    }
}

/// The bucket a `sp`-relative byte offset hashes to. Spills sit within a few
/// hundred bytes of each other, and `STACK_SLOTS` buckets cover 512 bytes of
/// offsets, so a collision needs two slots a whole 512 bytes apart.
fn stack_slot(offset: i64) -> usize {
    ((offset >> 3).rem_euclid(STACK_SLOTS as i64)) as usize
}

/// How a pre- or post-index vector access updates its base register. A
/// register-offset post-index changes the base by a value the scan does not
/// follow.
#[derive(Clone, Copy)]
enum Writeback {
    Known(i64),
    Unknown,
}

/// A SIMD/FP load or store that names a base register. `offset` is `None` for
/// a register-offset form whose index is not the zero register.
struct VectorMemory {
    base: usize,
    offset: Option<i64>,
    bytes: i64,
    load: bool,
    writeback: Option<Writeback>,
}

/// Validate the addressing mode of an advanced SIMD structure access. These
/// classes have no pre-index or immediate-offset form: either bit 23 is clear
/// and the address is `base`, or bit 23 is set and the base is written back
/// after the access by the structure's byte size (when bits 20:16 are all
/// ones) or by a register the scan does not follow.
fn structure_post_index(word: u32, bytes: i64) -> Option<Option<Writeback>> {
    let offset_register = (word >> 16) & 0x1F;
    if word & 0x0080_0000 == 0 {
        if offset_register == 0 {
            return Some(None);
        }
        // The ordered `ldap1`/`stl1` forms are single-lane 64-bit accesses
        // whose bits 20:16 are one and bit 21 is clear; they have no
        // writeback and bits 15:10 are fixed to the `d` lane pattern.
        if offset_register == 1
            && word & 0x0020_0000 == 0
            && word & 0x0000_FC00 == 0x0000_8400
        {
            return Some(None);
        }
        return None;
    }
    if offset_register == 31 {
        Some(Some(Writeback::Known(bytes)))
    } else {
        Some(Some(Writeback::Unknown))
    }
}

/// The number of bytes a SIMD/FP scalar load or store transfers. The size is
/// bits 31:30 for the byte/half/single/double widths, and bit 23 with size
/// zero is the 128-bit `q` spelling.
fn simd_load_store_bytes(word: u32) -> i64 {
    let size = word >> 30;
    if word & 0x0080_0000 != 0 && size == 0 {
        16
    } else {
        1 << size
    }
}

/// Decode the SIMD/FP load and store forms whose address comes from a base
/// register: the scalar unsigned-offset, unscaled, pre/post-index and
/// register-offset classes, the scalar pair, and the unprivileged
/// `ldapur`/`stlur` pair. The masks are the ones the pass uses elsewhere, so a
/// word only has one classification.
fn vector_memory_access(word: u32) -> Option<VectorMemory> {
    let base = ((word >> 5) & 0x1F) as usize;
    let load = word & 0x0040_0000 != 0;
    if word & 0x3F00_0000 == 0x3D00_0000 {
        let bytes = simd_load_store_bytes(word);
        let offset = i64::from((word >> 10) & 0xFFF) * bytes;
        return Some(VectorMemory {
            base,
            offset: Some(offset),
            bytes,
            load,
            writeback: None,
        });
    }
    if word & 0x3F00_0000 == 0x3C00_0000 {
        let bytes = simd_load_store_bytes(word);
        let imm9 = i64::from(((((word >> 12) & 0x1FF) as i32) << 23) >> 23);
        let (offset, writeback) = match (word >> 10) & 3 {
            0 => (Some(imm9), None),
            1 => (Some(0), Some(Writeback::Known(imm9))),
            2 => {
                let rm = (word >> 16) & 0x1F;
                (if rm == 31 { Some(0) } else { None }, None)
            }
            _ => (Some(imm9), Some(Writeback::Known(imm9))),
        };
        return Some(VectorMemory {
            base,
            offset,
            bytes,
            load,
            writeback,
        });
    }
    let pair = word & 0x3E40_0000;
    if pair == 0x2C40_0000 || pair == 0x2C00_0000 {
        let bytes = match word >> 30 {
            0 => 4,
            1 => 8,
            _ => 16,
        };
        let imm7 = i64::from(((((word >> 15) & 0x7F) as i32) << 25) >> 25) * bytes;
        let (offset, writeback) = match (word >> 23) & 3 {
            0 | 2 => (Some(imm7), None),
            1 => (Some(0), Some(Writeback::Known(imm7))),
            _ => (Some(imm7), Some(Writeback::Known(imm7))),
        };
        return Some(VectorMemory {
            base,
            offset,
            bytes: bytes * 2,
            load,
            writeback,
        });
    }
    if matches!(word & 0x3F60_0C00, 0x1D40_0800 | 0x1D00_0800) {
        let bytes = simd_load_store_bytes(word);
        let imm9 = i64::from(((((word >> 12) & 0x1FF) as i32) << 23) >> 23);
        return Some(VectorMemory {
            base,
            offset: Some(imm9),
            bytes,
            load,
            writeback: None,
        });
    }
    // Advanced SIMD load/store multiple structures (`ld1`-`ld4`,
    // `st1`-`st4` over one to four registers). The opcode in bits 15:12 names
    // the structure count, each register is 16 bytes when Q (bit 30) is set
    // and 8 bytes otherwise, and the address is the base register with no
    // immediate offset.
    if word & 0xBF00_0000 == 0x0C00_0000 {
        if word & 0x0020_0000 != 0 {
            return None;
        }
        let count: i64 = match (word >> 12) & 0xF {
            0x0 | 0x2 => 4,
            0x4 | 0x6 => 3,
            0x7 => 1,
            0x8 | 0xA => 2,
            _ => return None,
        };
        let width = if word & 0x4000_0000 != 0 { 16 } else { 8 };
        let bytes = count * width;
        let writeback = structure_post_index(word, bytes)?;
        return Some(VectorMemory {
            base,
            offset: Some(0),
            bytes,
            load,
            writeback,
        });
    }
    // Advanced SIMD load/store single structures: single-lane accesses, the
    // replicate `ld1r`-`ld4r` forms and the ordered `ldap1`/`stl1`. Bits 21
    // and 13 give the structure count minus one as `1 + bit21 + 2 * bit13`;
    // bits 15:14 select the element width (`11` is replication, the other
    // values are single-lane forms).
    if word & 0xBF00_0000 == 0x0D00_0000 {
        let count = 1
            + i64::from(word & 0x0020_0000 != 0)
            + 2 * i64::from(word & 0x0000_2000 != 0);
        let top = (word >> 14) & 3;
        let element: i64 = if top == 3 {
            if !load || word & 0x0000_1000 != 0 {
                return None;
            }
            1 << ((word >> 10) & 3)
        } else {
            match top {
                0 => 1,
                1 if word & 0x0000_0400 == 0 => 2,
                2 => match (word >> 10) & 3 {
                    0 => 4,
                    1 if word & 0x0000_1000 == 0 => 8,
                    _ => return None,
                },
                _ => return None,
            }
        };
        let bytes = count * element;
        let writeback = structure_post_index(word, bytes)?;
        return Some(VectorMemory {
            base,
            offset: Some(0),
            bytes,
            load,
            writeback,
        });
    }
    None
}

/// The tracked slot whose 8-byte range overlaps `[start, end)`, if any.
fn tracked_slot_overlap(state: &State, start: i64, end: i64) -> Option<(i64, usize, usize)> {
    state.stack.iter().flatten().find_map(|&(stored_at, origin, copied_at)| {
        (stored_at < end && stored_at + 8 > start).then_some((stored_at, origin, copied_at))
    })
}

/// Join two states where two control-flow paths meet: keep only the entries
/// both agree on, which is what makes the branch check a must-analysis instead
/// of a guess about which path ran.
fn merge(a: State, b: State) -> State {
    let mut out = State::empty();
    for register in 0..32 {
        if a.regs[register].is_some() && a.regs[register] == b.regs[register] {
            out.regs[register] = a.regs[register];
        }
    }
    for register in 0..32 {
        if a.frames[register].is_some() && a.frames[register] == b.frames[register] {
            out.frames[register] = a.frames[register];
        }
    }
    out.affine = a.affine & b.affine;
    for slot in 0..STACK_SLOTS {
        if a.stack[slot].is_some() && a.stack[slot] == b.stack[slot] {
            out.stack[slot] = a.stack[slot];
        }
    }
    out
}

/// Apply one word to the state entering it. A word the pass does not decode
/// clears the state rather than keep a copy alive across an instruction that
/// may have overwritten it — the pass refuses only what it can prove.
fn transfer(word: u32, at: usize, mut state: State) -> State {
    match effect(word) {
        Some(Effect::Copy { dst, src }) => {
            let copy = if named_register(src as u32).is_some() {
                Some((src, at))
            } else {
                state.regs[src]
            };
            let (frame, affine) = if src == 31 {
                (Some(0), false)
            } else {
                (
                    state.frames[src],
                    state.frames[src].is_none() && state.affine & (1u32 << src) != 0,
                )
            };
            clear_write(&mut state, dst);
            if dst != 31 {
                state.regs[dst] = copy;
                state.frames[dst] = frame;
                if affine {
                    state.affine |= 1u32 << dst;
                }
            } else {
                // A copy into `sp` still carries the source's provenance,
                // while `clear_write` already dropped every `sp`-relative
                // slot and frame offset.
                state.regs[31] = copy;
            }
        }
        Some(Effect::CopyTruncated { dst, src }) => {
            // A 32-bit copy still carries the named-register provenance of
            // its source (a truncated arena-base address is still derived
            // from it), but it zero-extends instead of copying the 64-bit
            // value, so it no longer names the source's `sp`-relative frame
            // slot.
            let copy = if named_register(src as u32).is_some() {
                Some((src, at))
            } else {
                state.regs[src]
            };
            clear_write(&mut state, dst);
            if dst != 31 {
                state.regs[dst] = copy;
                state.frames[dst] = None;
            } else {
                state.regs[31] = copy;
            }
        }
        Some(Effect::AdjustFrame { dst, base, delta }) => {
            if dst == 31 {
                if base == 31 {
                    shift_sp(&mut state, delta);
                } else {
                    clear_write(&mut state, dst);
                }
            } else {
                // A zero immediate is the identity copy the later ADD/SUB
                // immediate decode also names; a nonzero immediate keeps no
                // provenance, but a frame-derived base still names an offset.
                let copy = if delta == 0 {
                    if named_register(base as u32).is_some() {
                        Some((base, at))
                    } else {
                        state.regs[base]
                    }
                } else {
                    None
                };
                let (frame, affine) = if base == 31 {
                    (Some(delta), false)
                } else if let Some(offset) = state.frames[base] {
                    (Some(offset + delta), false)
                } else if state.affine & (1u32 << base) != 0 {
                    (None, true)
                } else {
                    (None, false)
                };
                clear_write(&mut state, dst);
                state.regs[dst] = copy;
                state.frames[dst] = frame;
                if affine {
                    state.affine |= 1u32 << dst;
                }
            }
        }
        Some(Effect::AdjustFrameByRegister {
            dst,
            base,
            index,
            subtract,
            extended,
        }) => {
            let sp_relative = |state: &State, register: usize, allow_sp: bool| {
                (allow_sp && register == 31)
                    || (register != 31
                        && (state.frames[register].is_some()
                            || state.affine & (1u32 << register) != 0))
            };
            let untracked = |state: &State, register: usize| {
                register != 31
                    && state.frames[register].is_none()
                    && state.affine & (1u32 << register) == 0
            };
            let affine = (sp_relative(&state, base, extended)
                && untracked(&state, index))
                || (!subtract
                    && sp_relative(&state, index, false)
                    && untracked(&state, base));
            clear_write(&mut state, dst);
            if dst != 31 && affine {
                state.affine |= 1u32 << dst;
            }
        }
        Some(Effect::Writes { dst }) => {
            clear_write(&mut state, dst);
        }
        Some(Effect::StoreStack { offset, src }) => {
            // The slot holds whatever `src` held *here*: a store of a register
            // with no provenance overwrites an older fact, so a later load from
            // that slot does not inherit it. A direct store of a named register
            // has not gone through a `mov`, so its origin is recorded here too.
            let provenance = if named_register(src as u32).is_some() {
                Some((src, at))
            } else {
                state.regs[src]
            };
            let slot = stack_slot(offset);
            state.stack[slot] =
                provenance.map(|(origin, copied_at)| (offset, origin, copied_at));
        }
        Some(Effect::LoadStack { dst, offset }) => {
            let provenance = match state.stack[stack_slot(offset)] {
                Some((stored_at, origin, copied_at)) if stored_at == offset => {
                    Some((origin, copied_at))
                }
                _ => None,
            };
            clear_write(&mut state, dst);
            state.regs[dst] = provenance;
        }
        Some(Effect::LoadFrame { dst, base, offset }) => {
            let base_offset = if base == 31 {
                Some(0)
            } else {
                state.frames[base]
            };
            let provenance = base_offset.and_then(|base_offset| {
                let slot = base_offset + offset;
                match state.stack[stack_slot(slot)] {
                    Some((stored_at, origin, copied_at)) if stored_at == slot => {
                        Some((origin, copied_at))
                    }
                    _ => None,
                }
            });
            clear_write(&mut state, dst);
            state.regs[dst] = provenance;
        }
        Some(Effect::LoadFrameWriteback {
            dst,
            base,
            address_offset,
            base_delta,
        }) => {
            let base_offset = if base == 31 {
                Some(0)
            } else {
                state.frames[base]
            };
            let provenance = base_offset.and_then(|base_offset| {
                let slot = base_offset + address_offset;
                match state.stack[stack_slot(slot)] {
                    Some((stored_at, origin, copied_at)) if stored_at == slot => {
                        Some((origin, copied_at))
                    }
                    _ => None,
                }
            });
            if dst != 31 {
                clear_write(&mut state, dst);
                state.regs[dst] = provenance;
            }
            if base_delta != 0 {
                let final_base = base_offset.map(|offset| offset + base_delta);
                if base == 31 {
                    shift_sp(&mut state, base_delta);
                } else {
                    let was_affine = state.frames[base].is_none()
                        && state.affine & (1u32 << base) != 0;
                    state.regs[base] = None;
                    state.frames[base] = final_base;
                    if final_base.is_some() || !was_affine {
                        state.affine &= !(1u32 << base);
                    }
                }
            }
        }
        Some(Effect::StoreFrame {
            base,
            offset,
            src,
            src2,
            writeback,
        }) => {
            let base_offset = if base == 31 {
                Some(0)
            } else {
                state.frames[base]
            };
            if let Some(base_offset) = base_offset {
                let write = |state: &mut State, slot_offset: i64, register: usize| {
                    let provenance = if named_register(register as u32).is_some() {
                        Some((register, at))
                    } else {
                        state.regs[register]
                    };
                    let slot = base_offset + slot_offset;
                    state.stack[stack_slot(slot)] =
                        provenance.map(|(origin, copied_at)| (slot, origin, copied_at));
                };
                write(&mut state, offset, src);
                if let Some(src2) = src2 {
                    write(&mut state, offset + 8, src2);
                }
                if let Some(delta) = writeback {
                    if delta != 0 {
                        if base == 31 {
                            shift_sp(&mut state, delta);
                        } else {
                            state.regs[base] = None;
                            state.frames[base] = Some(base_offset + delta);
                            state.affine &= !(1u32 << base);
                        }
                    }
                }
            } else {
                state.stack = [None; STACK_SLOTS];
                if matches!(writeback, Some(delta) if delta != 0) {
                    state.regs[base] = None;
                }
            }
        }
        Some(Effect::StoreFrameBytes {
            base,
            offset,
            bytes,
            writeback,
        }) => {
            let base_offset = if base == 31 {
                Some(0)
            } else {
                state.frames[base]
            };
            match base_offset {
                Some(base_offset) => {
                    let start = base_offset + offset;
                    let end = start + bytes;
                    for slot in &mut state.stack {
                        if let Some((stored_at, _, _)) = *slot {
                            if stored_at < end && stored_at + 8 > start {
                                *slot = None;
                            }
                        }
                    }
                }
                None => {
                    state.stack = [None; STACK_SLOTS];
                }
            }
            if let Some(delta) = writeback {
                if delta != 0 {
                    if base == 31 {
                        shift_sp(&mut state, delta);
                    } else {
                        let was_affine = state.frames[base].is_none()
                            && state.affine & (1u32 << base) != 0;
                        state.regs[base] = None;
                        state.frames[base] = base_offset.map(|value| value + delta);
                        if base_offset.is_some() || !was_affine {
                            state.affine &= !(1u32 << base);
                        }
                    }
                }
            }
        }
        Some(Effect::VectorMemory {
            base,
            offset,
            bytes,
            load,
            writeback,
        }) => {
            let base_offset = if base == 31 {
                Some(0)
            } else {
                state.frames[base]
            };
            if load {
                apply_vector_writeback(&mut state, base, base_offset, writeback);
            } else {
                match (base_offset, offset) {
                    (Some(base_offset), Some(offset)) => {
                        let start = base_offset + offset;
                        let end = start + bytes;
                        for slot in &mut state.stack {
                            if let Some((stored_at, _, _)) = *slot {
                                if stored_at < end && stored_at + 8 > start {
                                    *slot = None;
                                }
                            }
                        }
                    }
                    _ => state.stack = [None; STACK_SLOTS],
                }
                apply_vector_writeback(&mut state, base, base_offset, writeback);
            }
        }
        Some(Effect::AtomicLoadFrame {
            base,
            dst,
            dst2,
            bytes,
        }) => {
            let base_offset = if base == 31 {
                Some(0)
            } else {
                state.frames[base]
            };
            let load = |at: i64| {
                base_offset.and_then(|base_offset| {
                    let slot = base_offset + at;
                    match state.stack[stack_slot(slot)] {
                        Some((stored_at, origin, copied_at)) if stored_at == slot => {
                            Some((origin, copied_at))
                        }
                        _ => None,
                    }
                })
            };
            let first = load(0);
            let second = load(8);
            if let Some(dst) = dst {
                clear_write(&mut state, dst);
                state.regs[dst] = first;
            }
            if let Some(dst2) = dst2 {
                clear_write(&mut state, dst2);
                state.regs[dst2] = second;
            }
            match base_offset {
                Some(base_offset) => {
                    let start = base_offset;
                    let end = start + bytes;
                    for slot in &mut state.stack {
                        if let Some((stored_at, _, _)) = *slot {
                            if stored_at < end && stored_at + 8 > start {
                                *slot = None;
                            }
                        }
                    }
                }
                None => {
                    state.stack = [None; STACK_SLOTS];
                }
            }
        }
        Some(Effect::AtomicStoreFrame { base, bytes, mask }) => {
            for register in 0..32 {
                if mask & (1 << register) != 0 {
                    state.regs[register] = None;
                    state.frames[register] = None;
                    state.affine &= !(1u32 << register);
                }
            }
            let base_offset = if base == 31 {
                Some(0)
            } else {
                state.frames[base]
            };
            match base_offset {
                Some(base_offset) => {
                    let start = base_offset;
                    let end = start + bytes;
                    for slot in &mut state.stack {
                        if let Some((stored_at, _, _)) = *slot {
                            if stored_at < end && stored_at + 8 > start {
                                *slot = None;
                            }
                        }
                    }
                }
                None => {
                    state.stack = [None; STACK_SLOTS];
                }
            }
        }
        Some(Effect::LoadPairFrame {
            dst,
            dst2,
            base,
            offset,
            writeback,
        }) => {
            let base_offset = if base == 31 {
                Some(0)
            } else {
                state.frames[base]
            };
            let load = |at: i64| {
                base_offset.and_then(|base_offset| {
                    let slot = base_offset + offset + at;
                    match state.stack[stack_slot(slot)] {
                        Some((stored_at, origin, copied_at)) if stored_at == slot => {
                            Some((origin, copied_at))
                        }
                        _ => None,
                    }
                })
            };
            let first = load(0);
            let second = load(8);
            if dst != 31 {
                clear_write(&mut state, dst);
                state.regs[dst] = first;
            }
            if dst2 != 31 {
                clear_write(&mut state, dst2);
                state.regs[dst2] = second;
            }
            if let Some(delta) = writeback {
                if delta != 0 {
                    let final_base = base_offset.map(|offset| offset + delta);
                    if base == 31 {
                        shift_sp(&mut state, delta);
                    } else {
                        let was_affine = state.frames[base].is_none()
                            && state.affine & (1u32 << base) != 0;
                        state.regs[base] = None;
                        state.frames[base] = final_base;
                        if final_base.is_some() || !was_affine {
                            state.affine &= !(1u32 << base);
                        }
                    }
                }
            }
        }
        Some(Effect::LoadBlockFrame { dst, base }) => {
            let base_offset = if base == 31 {
                Some(0)
            } else {
                state.frames[base]
            };
            let mut provenance = [None; 8];
            for step in 0..8 {
                let slot = base_offset.map(|base_offset| base_offset + (step as i64) * 8);
                provenance[step] = slot.and_then(|slot| match state.stack[stack_slot(slot)] {
                    Some((stored_at, origin, copied_at)) if stored_at == slot => {
                        Some((origin, copied_at))
                    }
                    _ => None,
                });
            }
            for step in 0..8 {
                let register = (dst + step) & 0x1F;
                clear_write(&mut state, register);
                state.regs[register] = provenance[step];
            }
        }
        Some(Effect::Registers { mask, store }) => {
            for register in 0..32 {
                if mask & (1 << register) != 0 {
                    state.regs[register] = None;
                    state.frames[register] = None;
                    state.affine &= !(1u32 << register);
                }
            }
            // Bit 31 is `sp`: a write to it (a load/store write-back through
            // sp) moves the base every slot was named against. A store
            // through any base may also alias a tracked slot, but it does
            // not change the other registers' frame offsets.
            if store {
                state.stack = [None; STACK_SLOTS];
            }
            if mask & (1 << 31) != 0 {
                state.stack = [None; STACK_SLOTS];
                state.frames = [None; 32];
                state.affine = 0;
            }
        }
        Some(Effect::Inert) => {}
        None => state = State::empty(),
    }
    state
}

/// Apply a vector access's base-register writeback. A register-offset
/// post-index changes the base by a value the scan does not follow, so the
/// base loses both its provenance and its frame offset.
fn apply_vector_writeback(
    state: &mut State,
    base: usize,
    base_offset: Option<i64>,
    writeback: Option<Writeback>,
) {
    let Some(writeback) = writeback else {
        return;
    };
    if matches!(writeback, Writeback::Known(0)) {
        return;
    }
    if base == 31 {
        match writeback {
            Writeback::Known(delta) => shift_sp(state, delta),
            Writeback::Unknown => {
                state.stack = [None; STACK_SLOTS];
                state.frames = [None; 32];
                state.affine = 0;
            }
        }
        return;
    }
    let was_affine = state.frames[base].is_none() && state.affine & (1u32 << base) != 0;
    state.regs[base] = None;
    match writeback {
        Writeback::Known(delta) => {
            state.frames[base] = base_offset.map(|value| value + delta);
            if base_offset.is_some() || !was_affine {
                state.affine &= !(1u32 << base);
            }
        }
        Writeback::Unknown => {
            state.frames[base] = None;
            if base_offset.is_some() || was_affine {
                state.affine |= 1u32 << base;
            } else {
                state.affine &= !(1u32 << base);
            }
        }
    }
}

/// Move `sp` by a known delta: every slot and frame offset is named against
/// `sp`, so their offsets shift by the same amount. Moving `sp` does not
/// change the memory, so a spilled value stays tracked at its new offset; a
/// nonzero write also ends any provenance held in `sp` itself.
fn shift_sp(state: &mut State, delta: i64) {
    if delta == 0 {
        return;
    }
    let mut stack = [None; STACK_SLOTS];
    for (stored_at, origin, copied_at) in state.stack.iter().flatten().copied() {
        let shifted = stored_at - delta;
        stack[stack_slot(shifted)] = Some((shifted, origin, copied_at));
    }
    state.stack = stack;
    for offset in &mut state.frames {
        if let Some(value) = *offset {
            *offset = Some(value - delta);
        }
    }
    state.regs[31] = None;
}

/// Clear what a write to `dst` ends: its provenance and its frame offset. A
/// write to `sp` (register 31) moves the base every slot and frame offset was
/// named against, so everything relative to it is dropped.
fn clear_write(state: &mut State, dst: usize) {
    state.regs[dst] = None;
    state.frames[dst] = None;
    state.affine &= !(1u32 << dst);
    if dst == 31 {
        state.stack = [None; STACK_SLOTS];
        state.frames = [None; 32];
        state.affine = 0;
    }
}

/// What a word does to the register provenance. Only the forms this pass
/// decodes are named; anything else is `None`, which clears the provenance
/// (never fails open on a register the word might overwrite).
enum Effect {
    /// `mov Xd, Xm` — `Xd` now holds whatever `Xm` held.
    Copy { dst: usize, src: usize },
    CopyTruncated { dst: usize, src: usize },
    /// `add`/`sub Xd, Xbase, #imm` (64-bit immediate): when `Xbase` is `sp` or
    /// another register known to equal `sp + offset`, `Xd` equals `sp` plus
    /// the adjusted offset. Any other base clears `Xd`.
    AdjustFrame { dst: usize, base: usize, delta: i64 },
    /// `add`/`sub Xd, Xbase, Xindex` where the offset is another register:
    /// when exactly one operand is `sp`-relative (known frame offset or
    /// affine) and the other is untracked, `Xd` is still a frame-derived base
    /// at an unknown offset. `extended` allows register 31 as `sp` in the
    /// base operand.
    AdjustFrameByRegister {
        dst: usize,
        base: usize,
        index: usize,
        subtract: bool,
        extended: bool,
    },
    /// A decoded write to `dst`, which ends any copy that lived there.
    Writes { dst: usize },
    /// A decoded load or store that writes the general registers named by
    /// `mask` (bit N is xN). A load writes its destination (and its base when
    /// it writes back), so an unrelated copy stays live across it; a store
    /// writes only its write-back base, and `store` drops the tracked `sp`
    /// slots because a store through an unknown base can alias them.
    Registers { mask: u32, store: bool },
    /// `str Xt, [sp, #imm]` — that `sp`-relative slot now holds what `src`
    /// held here.
    StoreStack { offset: i64, src: usize },
    /// `ldr Xt, [sp, #imm]` — `dst` now holds what that slot held.
    LoadStack { dst: usize, offset: i64 },
    /// A 64-bit immediate load through a base that may equal `sp + offset`:
    /// named relative to `sp`, it reads the tracked slot at `base + offset`.
    LoadFrame {
        dst: usize,
        base: usize,
        offset: i64,
    },
    /// A 64-bit pre- or post-index load through a frame-derived base: the
    /// address is `base + address_offset`, and `base` itself is updated by
    /// `base_delta` afterwards.
    LoadFrameWriteback {
        dst: usize,
        base: usize,
        address_offset: i64,
        base_delta: i64,
    },
    /// A 64-bit `str`/`stur`/`stp` through a base that may equal `sp +
    /// offset`: writes one or two tracked slots at the effective offset and
    /// leaves the other tracked slots alive. A pre- or post-index form also
    /// updates `base` by the delta.
    StoreFrame {
        base: usize,
        offset: i64,
        src: usize,
        src2: Option<usize>,
        writeback: Option<i64>,
    },
    /// A narrower store (or a 32-bit/64-bit non-temporal pair store) through a
    /// base that may equal `sp + offset`: clears only the tracked slots its
    /// byte range covers, and updates `base` on a write-back form.
    StoreFrameBytes {
        base: usize,
        offset: i64,
        bytes: i64,
        writeback: Option<i64>,
    },
    /// A SIMD/FP scalar, pair or unprivileged load/store through a base that
    /// may equal `sp + offset`. A load writes no general register except a
    /// written-back base; a store overwrites only the tracked slots its byte
    /// range covers, or clears them all when the address is not known.
    VectorMemory {
        base: usize,
        offset: Option<i64>,
        bytes: i64,
        load: bool,
        writeback: Option<Writeback>,
    },
    /// A 64-bit atomic read-modify-write or compare-and-swap through a base
    /// that may equal `sp + offset`: the old memory value reaches one or two
    /// destination registers and the store clears only the tracked slots its
    /// `bytes` range covers.
    AtomicLoadFrame {
        base: usize,
        dst: Option<usize>,
        dst2: Option<usize>,
        bytes: i64,
    },
    /// An atomic, exclusive or ordered store that writes a result or status
    /// register in `mask` and `bytes` bytes of memory through a base that may
    /// equal `sp + offset`. Only the tracked slots its byte range covers are
    /// cleared, or all of them when the address is not known.
    AtomicStoreFrame {
        base: usize,
        bytes: i64,
        mask: u32,
    },
    /// A 64-bit `ldp` pair load through a base that may equal `sp + offset`:
    /// reads the two tracked slots at `base + offset` and `base + offset + 8`.
    /// A pre- or post-index form also updates `base` by the delta.
    LoadPairFrame {
        dst: usize,
        dst2: usize,
        base: usize,
        offset: i64,
        writeback: Option<i64>,
    },
    /// A 64-byte `ld64b` block load through a base that may equal `sp +
    /// offset`: reads eight tracked slots into `dst` through `dst + 7`.
    LoadBlockFrame {
        dst: usize,
        base: usize,
    },
    /// A word that writes no general-purpose register.
    Inert,
}

/// Classify `word` for the copy-tracking pass. The masks are the A64 class
/// bits of the data-processing forms whose destination is bits 4:0; every
/// unmasked form is reported as undecoded on purpose.
fn effect(word: u32) -> Option<Effect> {
    // The spill/fill pair: a `str`/`ldr` of a 64-bit register through `sp`, in
    // the unsigned-offset (`imm12 * 8`) or the unscaled `stur`/`ldur` form
    // (`simm9`). Only a base of `sp` names a slot the pass follows; the same
    // forms with another base fall through to the general load/store decode
    // below, which names the registers they write without attributing a slot.
    for (store, load) in [
        (0xF900_0000u32, 0xF940_0000u32),
        (0xF800_0000u32, 0xF840_0000u32),
    ] {
        let mask = if store == 0xF900_0000 {
            0xFFC0_0000
        } else {
            0xFFE0_0C00
        };
        let class = word & mask;
        if class != store && class != load {
            continue;
        }
        let rt = (word & 0x1F) as usize;
        let offset = if store == 0xF900_0000 {
            i64::from((word >> 10) & 0xFFF) * 8
        } else {
            let imm9 = (word >> 12) & 0x1FF;
            i64::from(((imm9 as i32) << 23) >> 23)
        };
        if (word >> 5) & 0x1F == 31 {
            return Some(if class == store {
                Effect::StoreStack { offset, src: rt }
            } else if rt == 31 {
                Effect::Inert
            } else {
                Effect::LoadStack { dst: rt, offset }
            });
        }
        // The same two 64-bit forms through another base: a load is a stack
        // read only if the state knows that base is `sp + offset`; a store is
        // a tracked write only in that case, and otherwise clears every slot.
        let base = ((word >> 5) & 0x1F) as usize;
        return Some(if class == load {
            if rt == 31 {
                Effect::Inert
            } else {
                Effect::LoadFrame {
                    dst: rt,
                    base,
                    offset,
                }
            }
        } else {
            Effect::StoreFrame {
                base,
                offset,
                src: rt,
                src2: None,
                writeback: None,
            }
        });
    }
    // A 64-bit `add`/`sub` immediate names a frame-derived base when its source
    // is `sp` or another such base; transfer checks the state. The shift bit
    // (bit 22) scales the immediate by 4096 when set, and bit 30 selects sub.
    if matches!(word & 0xFF80_0000, 0x9100_0000 | 0xD100_0000) {
        let dst = (word & 0x1F) as usize;
        let base = ((word >> 5) & 0x1F) as usize;
        let mut immediate = i64::from((word >> 10) & 0xFFF);
        if word & 0x0040_0000 != 0 {
            immediate <<= 12;
        }
        let delta = if word & 0x4000_0000 != 0 {
            -immediate
        } else {
            immediate
        };
        if dst == 31 {
            if delta == 0 {
                // A zero-offset write of `sp` from itself leaves the base in
                // place; from another register it is a copy into `sp`, whose
                // provenance is kept while the `sp`-relative slots drop.
                if base == 31 {
                    return Some(Effect::Inert);
                }
                return Some(Effect::Copy { dst, src: base });
            }
            if base == 31 {
                // `add`/`sub sp, sp, #imm` moves the base by a known amount;
                // the tracked offsets shift with it instead of being dropped.
                return Some(Effect::AdjustFrame { dst, base, delta });
            }
            // Any other write to `sp` ends the tracked slots and frame offsets.
            return Some(Effect::Writes { dst });
        }
        return Some(Effect::AdjustFrame { dst, base, delta });
    }
    // A 64-bit single load with pre- or post-index through another base:
    // the base is written back, and the load reads the slot at the effective
    // offset before the update (post-index) or after it (pre-index).
    // Bit 21 is fixed clear in this class; masking it out would collide with
    // authenticated loads such as `ldraa` (`0xF820_0405`).
    let single_indexed = word & 0xFFE0_0C00;
    if single_indexed == 0xF840_0400 || single_indexed == 0xF840_0C00 {
        let rt = (word & 0x1F) as usize;
        let rn = ((word >> 5) & 0x1F) as usize;
        let imm9 = (word >> 12) & 0x1FF;
        let offset = i64::from(((imm9 as i32) << 23) >> 23);
        let pre_indexed = single_indexed == 0xF840_0C00;
        return Some(Effect::LoadFrameWriteback {
            dst: rt,
            base: rn,
            address_offset: if pre_indexed { offset } else { 0 },
            base_delta: offset,
        });
    }
    if single_indexed == 0xF800_0400 || single_indexed == 0xF800_0C00 {
        let rt = (word & 0x1F) as usize;
        let rn = ((word >> 5) & 0x1F) as usize;
        let imm9 = (word >> 12) & 0x1FF;
        let offset = i64::from(((imm9 as i32) << 23) >> 23);
        let pre_indexed = single_indexed == 0xF800_0C00;
        return Some(Effect::StoreFrame {
            base: rn,
            offset: if pre_indexed { offset } else { 0 },
            src: rt,
            src2: None,
            writeback: Some(offset),
        });
    }
    // A 64-bit `stp` from a signed offset, post-index or pre-index writes the
    // two slots at its effective address and leaves the other slots alive.
    let store_pair_class = word & 0xFFC0_0000;
    if matches!(
        store_pair_class,
        0xA900_0000 | 0xA880_0000 | 0xA980_0000
    ) {
        let rt = (word & 0x1F) as usize;
        let rn = ((word >> 5) & 0x1F) as usize;
        let rt2 = ((word >> 10) & 0x1F) as usize;
        let imm7 = ((word >> 15) & 0x7F) as i32;
        let offset = i64::from((imm7 << 25) >> 25) * 8;
        let (address_offset, writeback) = match store_pair_class {
            0xA900_0000 => (offset, None),
            0xA880_0000 => (0, Some(offset)),
            _ => (offset, Some(offset)),
        };
        return Some(Effect::StoreFrame {
            base: rn,
            offset: address_offset,
            src: rt,
            src2: Some(rt2),
            writeback,
        });
    }
    // A 64-bit `ldp` (including the non-temporal `ldnp`) from a signed offset,
    // post-index or pre-index: `[base, #imm]` loads two consecutive 8-byte
    // slots, so a frame-derived base may read two tracked spills at once. The
    // post-index form loads before the base update; the pre-index form loads
    // from the updated address.
    let pair_class = word & 0xFFC0_0000;
    if matches!(
        pair_class,
        0xA840_0000 | 0xA940_0000 | 0xA8C0_0000 | 0xA9C0_0000
    ) {
        let rt = (word & 0x1F) as usize;
        let rn = ((word >> 5) & 0x1F) as usize;
        let rt2 = ((word >> 10) & 0x1F) as usize;
        let imm7 = ((word >> 15) & 0x7F) as i32;
        let offset = i64::from((imm7 << 25) >> 25) * 8;
        let (address_offset, writeback) = match pair_class {
            0xA840_0000 | 0xA940_0000 => (offset, None),
            0xA8C0_0000 => (0, Some(offset)),
            _ => (offset, Some(offset)),
        };
        if rt == 31 && rt2 == 31 && writeback.is_none() {
            return Some(Effect::Inert);
        }
        return Some(Effect::LoadPairFrame {
            dst: rt,
            dst2: rt2,
            base: rn,
            offset: address_offset,
            writeback,
        });
    }
    // Copies that are not spelled `mov`. The assembler accepts several
    // identities and an attacker can write their encodings directly, so each
    // is decoded: the logical shifted-register forms, an ADD/SUB with a zero
    // immediate, shift or extended operand, and a bitfield move that extracts
    // the whole register (`lsl`/`lsr`/`asr #0`, the full-width
    // `ubfm`/`sbfm`/`bfm`). A zero source clears the destination instead of
    // copying, because register 31 is `sp` in some of these forms and the
    // zero register in others.
    let dst = (word & 0x1F) as usize;
    // Logical (shifted register): opc is bits 30:29 (AND, ORR, EOR, ANDS), N
    // in bit 21 inverts Rm (BIC/BICS/ORN/EON), and imm6 in bits 15:10 is the
    // shift amount. Register 31 is the zero register, so a zero shifted by
    // any amount is still zero, and any shift type by a zero amount is the
    // identity.
    if word & 0x1F00_0000 == 0x0A00_0000 {
        if dst == 31 {
            return Some(Effect::Inert);
        }
        let opc = (word >> 29) & 3;
        let invert = word & 0x0020_0000 != 0;
        let rn = (word >> 5) & 0x1F;
        let rm = (word >> 16) & 0x1F;
        let imm6 = (word >> 10) & 0x3F;
        let src = match (opc, invert) {
            // AND/ANDS copy xn when both operands are the same register and
            // the shift is zero; a zero source writes zero.
            (0 | 3, false) if rn == rm && imm6 == 0 && rn != 31 => Some(rn),
            // BIC/BICS (`and` with inverted Rm) copy xn when Rm is the zero
            // register, because ~0 is all ones.
            (0 | 3, true) if rm == 31 && rn != 31 => Some(rn),
            // ORR/EOR with Rm zero copy xn whatever the shift; with Rn zero
            // they copy Rm when the shift is zero. `orr xd, xn, xn` with a
            // zero shift is a copy too (an `eor` of a register with itself
            // writes zero).
            (1 | 2, false) if rm == 31 && rn != 31 => Some(rn),
            (1 | 2, false) if rn == 31 && imm6 == 0 && rm != 31 => Some(rm),
            (1, false) if rn == rm && imm6 == 0 && rn != 31 => Some(rn),
            _ => None,
        };
        if let Some(src) = src {
            return Some(if word & 0x8000_0000 == 0 {
                Effect::CopyTruncated {
                    dst,
                    src: src as usize,
                }
            } else {
                Effect::Copy {
                    dst,
                    src: src as usize,
                }
            });
        }
    }
    // The variable shifts with a zero count (`lsl`/`lsr`/`asr`/`ror` with the
    // zero register as the count) are identities; a nonzero count register is
    // not a copy.
    if matches!(
        word & 0x7FE0_FC00,
        0x1AC0_2000 | 0x1AC0_2400 | 0x1AC0_2800 | 0x1AC0_2C00
    ) && (word >> 16) & 0x1F == 31
    {
        if dst == 31 {
            return Some(Effect::Inert);
        }
        let rn = (word >> 5) & 0x1F;
        return Some(if rn == 31 {
            Effect::Writes { dst }
        } else if word & 0x8000_0000 == 0 {
            Effect::CopyTruncated {
                dst,
                src: rn as usize,
            }
        } else {
            Effect::Copy {
                dst,
                src: rn as usize,
            }
        });
    }
    // ADD/SUB (with carry): `adc`/`adcs`/`sbc`/`sbcs` (also spelled
    // `ngc`/`ngcs` when Rn is the zero register). They write Rd (bits 4:0);
    // register 31 is the zero register, so a destination of 31 writes nothing.
    if word & 0x1FE0_FC00 == 0x1A00_0000 {
        return Some(if dst == 31 {
            Effect::Inert
        } else {
            Effect::Writes { dst }
        });
    }
    // Conditional compare (`ccmp`/`ccmn`, register and immediate): reads two
    // general registers and writes the condition flags only, so a copy stays
    // live across it. Bit 29 is fixed set and bits 10 and 4 fixed clear.
    if word & 0x3FE0_0410 == 0x3A40_0000 {
        return Some(Effect::Inert);
    }
    // Flag-manipulation forms (`rmif`, `setf8`, `setf16`): they read a general
    // register and write only the condition flags, so a copy stays live across
    // them. `rmif` is 64-bit only; the two `setf` forms take a 32-bit source.
    if word & 0xFFE0_7C00 == 0xBA00_0400
        || word & 0xFFFF_FC00 == 0x3A00_0800
        || word & 0xFFFF_FC00 == 0x3A00_4800
    {
        return Some(Effect::Inert);
    }
    // `csel xd, xn, xn, cond` picks between two copies of xn, so it copies xn
    // whatever the condition. A condition of `al` or `nv` is always true, so any
    // of the four conditional-select operations (`csel`, `csinc`, `csinv`,
    // `csneg`) copies Rn whatever Rm is. Register 31 is the zero register here,
    // so a zero Rn writes zero instead.
    if word & 0x7FE0_0C00 == 0x1A80_0000 {
        if dst == 31 {
            return Some(Effect::Inert);
        }
        let rn = (word >> 5) & 0x1F;
        let rm = (word >> 16) & 0x1F;
        if rn == rm {
            return Some(if rn == 31 {
                Effect::Writes { dst }
            } else if word & 0x8000_0000 == 0 {
                Effect::CopyTruncated {
                    dst,
                    src: rn as usize,
                }
            } else {
                Effect::Copy {
                    dst,
                    src: rn as usize,
                }
            });
        }
    }
    if word & 0x3FE0_0800 == 0x1A80_0000 {
        if dst == 31 {
            return Some(Effect::Inert);
        }
        let cond = (word >> 12) & 0xF;
        if cond == 0xE || cond == 0xF {
            let rn = (word >> 5) & 0x1F;
            return Some(if rn == 31 {
                Effect::Writes { dst }
            } else if word & 0x8000_0000 == 0 {
                Effect::CopyTruncated {
                    dst,
                    src: rn as usize,
                }
            } else {
                Effect::Copy {
                    dst,
                    src: rn as usize,
                }
            });
        }
    }
    // Data processing (3 source) multiply-add/sub: `madd`/`msub` and the
    // long `smaddl`/`smsubl`/`umaddl`/`umsubl` compute `Ra ± Rn * Rm`. A zero
    // multiplicand (Rn or Rm = 31, the zero register) makes the product zero,
    // so the instruction copies Ra whatever the other factor is. The high-half
    // multiplies (`smulh`/`umulh`) have no addend and are not this shape; their
    // Ra field is the zero register, so with a zero factor they write zero.
    if word & 0x7F00_0000 == 0x1B00_0000 {
        if dst == 31 {
            return Some(Effect::Inert);
        }
        let op31 = (word >> 21) & 7;
        let wide = word & 0x8000_0000 != 0;
        if op31 == 0 || (wide && (op31 == 1 || op31 == 5)) {
            let rn = (word >> 5) & 0x1F;
            let rm = (word >> 16) & 0x1F;
            if rn == 31 || rm == 31 {
                let ra = (word >> 10) & 0x1F;
                return Some(if ra == 31 {
                    Effect::Writes { dst }
                } else if !wide {
                    Effect::CopyTruncated {
                        dst,
                        src: ra as usize,
                    }
                } else {
                    Effect::Copy {
                        dst,
                        src: ra as usize,
                    }
                });
            }
        }
    }
    // `extr xd, xn, xm, #0` extracts the whole low register of the pair, so it
    // copies xm whatever xn is (`ror #0` is the same when both are the same).
    // N must match the width (sf) and the lsb must be 0.
    if (word & 0x7FE0_FC00) == (0x1380_0000 | (((word >> 31) & 1) << 22)) {
        if dst == 31 {
            return Some(Effect::Inert);
        }
        let rm = ((word >> 16) & 0x1F) as usize;
        return Some(if rm == 31 {
            Effect::Writes { dst }
        } else if word & 0x8000_0000 == 0 {
            Effect::CopyTruncated { dst, src: rm }
        } else {
            Effect::Copy { dst, src: rm }
        });
    }
    // ADD/SUB (immediate) with a zero immediate (`add`, `adds`, `sub`, `subs`,
    // with or without the `lsl #12` shift). Rn=31 is `sp` here, so copying it
    // is a copy of register 31.
    if word & 0x1F80_0000 == 0x1100_0000 && (word >> 10) & 0xFFF == 0 {
        let src = ((word >> 5) & 0x1F) as usize;
        if dst == 31 {
            if word & 0x2000_0000 != 0 {
                return Some(Effect::Inert);
            }
            if word & 0x8000_0000 != 0 {
                if src == 31 {
                    return Some(Effect::Inert);
                }
                return Some(Effect::Copy { dst, src });
            }
            return Some(Effect::CopyTruncated { dst, src });
        }
        return Some(if word & 0x8000_0000 == 0 {
            Effect::CopyTruncated { dst, src }
        } else {
            Effect::Copy { dst, src }
        });
    }
    // ADD/SUB (shifted register). Register 31 is the zero register in this
    // form, so Rm=31 adds/subtracts zero whatever the shift, and for ADD a
    // zero Rn leaves Rm when the shift amount is zero. `sub` with a zero
    // *first* operand is a negation, not a copy.
    if word & 0x1F20_0000 == 0x0B00_0000 {
        if dst == 31 {
            return Some(Effect::Inert);
        }
        let rn = (word >> 5) & 0x1F;
        let rm = (word >> 16) & 0x1F;
        let add = word & 0x4000_0000 == 0;
        let imm6 = (word >> 10) & 0x3F;
        let src = if rm == 31 {
            Some(rn)
        } else if add && rn == 31 && imm6 == 0 {
            Some(rm)
        } else {
            None
        };
        if let Some(src) = src {
            return Some(if src == 31 {
                Effect::Writes { dst }
            } else if word & 0x8000_0000 == 0 {
                Effect::CopyTruncated {
                    dst,
                    src: src as usize,
                }
            } else {
                Effect::Copy {
                    dst,
                    src: src as usize,
                }
            });
        }
        return Some(Effect::AdjustFrameByRegister {
            dst,
            base: rn as usize,
            index: rm as usize,
            subtract: !add,
            extended: false,
        });
    }
    // ADD/SUB (extended register) with Rm the zero register: extending zero is
    // zero whatever the option and shift, so the word copies Rn. Rn=31 is `sp`
    // in this form, not the zero register.
    if word & 0x5F20_0000 == 0x0B20_0000 || word & 0x5F20_0000 == 0x4B20_0000 {
        if (word >> 16) & 0x1F == 31 {
            let src = ((word >> 5) & 0x1F) as usize;
            let wide = word & 0x8000_0000 != 0;
            if dst == 31 {
                if word & 0x2000_0000 != 0 {
                    return Some(Effect::Inert);
                }
                if wide {
                    if src == 31 {
                        return Some(Effect::Inert);
                    }
                    return Some(Effect::Copy { dst, src });
                }
                return Some(Effect::CopyTruncated { dst, src });
            }
            return Some(if wide {
                Effect::Copy { dst, src }
            } else {
                Effect::CopyTruncated { dst, src }
            });
        }
        if dst != 31 {
            let rn = ((word >> 5) & 0x1F) as usize;
            let rm = ((word >> 16) & 0x1F) as usize;
            return Some(Effect::AdjustFrameByRegister {
                dst,
                base: rn,
                index: rm,
                subtract: word & 0x4000_0000 != 0,
                extended: true,
            });
        }
    }
    // Bitfield move with immr=0 and imms=width-1 extracts the whole register.
    // N must match the width and opc=11 is the reserved encoding.
    if word & 0x1F80_0000 == 0x1300_0000 {
        if dst == 31 {
            return Some(Effect::Inert);
        }
        let wide = word & 0x8000_0000 != 0;
        let opc = (word >> 29) & 0x3;
        let n = (word >> 22) & 1;
        let immr = (word >> 16) & 0x3F;
        let imms = (word >> 10) & 0x3F;
        if opc != 3
            && n == u32::from(wide)
            && immr == 0
            && imms == if wide { 63 } else { 31 }
        {
            let rn = (word >> 5) & 0x1F;
            return Some(if rn == 31 {
                Effect::Writes { dst }
            } else if !wide {
                Effect::CopyTruncated {
                    dst,
                    src: rn as usize,
                }
            } else {
                Effect::Copy {
                    dst,
                    src: rn as usize,
                }
            });
        }
    }
    // Data processing (1 source): `rbit`, `rev16`, `rev32`, `rev`, `clz`, `cls`,
    // and the pointer-authentication forms (`pacia`/`pacib`/`pacda`/`pacdb`,
    // `autia`/`autib`/`autda`/`autdb`, `paciza`/`pacizb`/`pacdza`/`pacdzb`,
    // `autiza`/`autizb`/`autdza`/`autdzb`, `xpaci`/`xpacd`). The class fixes
    // bits 30:21; every valid form writes Rd (bits 4:0) and nothing else.
    // Register 31 there is the zero register, so it writes no general
    // register and leaves the tracked slots live.
    if word & 0x7FE0_0000 == 0x5AC0_0000 {
        return Some(if dst == 31 {
            Effect::Inert
        } else {
            Effect::Writes { dst }
        });
    }
    // Min/max (immediate) (FEAT_CSSC): `smax`/`smin`/`umax`/`umin` with an
    // 8-bit immediate. The class fixes bits 30:20 (mask 0x7FF0_0000 ==
    // 0x11C0_0000), bits 19:18 select the operation, bits 17:10 the immediate
    // and bits 4:0 the destination; every form writes only Rd, and register
    // 31 there is the zero register, so it writes no general register and
    // leaves the tracked slots live.
    if word & 0x7FF0_0000 == 0x11C0_0000 {
        return Some(if dst == 31 {
            Effect::Inert
        } else {
            Effect::Writes { dst }
        });
    }
    // System-encoding forms that write a general register, which the system
    // group rule below would otherwise treat as inert. `chkfeat x16` is the
    // hint-space word `0xd503251f` and replaces x16 with the feature status.
    // `gcspopm Xt` and `gcsss2 Xt` are SYS aliases (`sys #3, C7, C7, #1/#3`)
    // that write the popped or switched guarded-stack address into Xt.
    // `gcspushm Xt` and `gcsss1 Xt` store to the guarded stack (the input
    // register is only read), so they drop the tracked slots like a store.
    if word == 0xD503_251F {
        return Some(Effect::Writes { dst: 16 });
    }
    let sys_rt = word & 0xFFFF_FFE0;
    if sys_rt == 0xD50B_7720 || sys_rt == 0xD50B_7760 {
        return Some(if dst == 31 {
            Effect::Inert
        } else {
            Effect::Registers {
                mask: 1 << dst,
                store: false,
            }
        });
    }
    if sys_rt == 0xD50B_7700 || sys_rt == 0xD50B_7740 {
        return Some(Effect::Registers {
            mask: 0,
            store: true,
        });
    }
    // Tagged add/subtract (`addg`/`subg`, FEAT_MTE): fixed bits 0xFFC0_C000
    // give 0x9180_0000 and 0xD180_0000 (bits 15:14 are fixed clear, the uimm6
    // in bits 21:16 is scaled by 16, and the tag shift is in bits 13:10).
    // They write the destination in bits 4:0; register 31 there is `sp`, so a
    // write to it drops the tracked slots. A sample of 20,000 words in the
    // two classes disassembles only to `addg`/`subg`, with the printed
    // immediate and tag matching those fields on every form.
    if word & 0xFFC0_C000 == 0x9180_0000 || word & 0xFFC0_C000 == 0xD180_0000 {
        return Some(Effect::Writes { dst });
    }
    // Tagged tag-arithmetic (`subp`/`subps`, `irg`, `gmi`; FEAT_MTE): the
    // class fixed bits 0xDFE0_E800 give 0x9AC0_0000 (bit 12 and bit 10 select
    // the operation, bit 29 is the flag-setting S bit for `subp`/`subps`).
    // `subp`/`subps` write bits 4:0, where register 31 is `xzr` (the `subps`
    // spelling with `Rd=xzr` disassembles as `cmpp` and writes only flags);
    // `irg` writes bits 4:0, where register 31 is `sp`; `gmi` writes bits 4:0,
    // where register 31 is `xzr`. A sample of 20,000 words in each of the
    // four bit-12/bit-10 classes disassembles only to these forms, with the
    // printed destination matching bits 4:0 on every valid form and every
    // other combination an undefined encoding.
    if word & 0xDFE0_E800 == 0x9AC0_0000 {
        let op = ((word >> 12) & 1, (word >> 10) & 1);
        let sets_flags = word & 0x2000_0000 != 0;
        return match op {
            (0, 0) => Some(if dst == 31 {
                Effect::Inert
            } else {
                Effect::Writes { dst }
            }),
            (1, 0) if !sets_flags => Some(Effect::Writes { dst }),
            (1, 1) if !sets_flags => Some(if dst == 31 {
                Effect::Inert
            } else {
                Effect::Writes { dst }
            }),
            _ => None,
        };
    }
    // Checked pointer add/subtract (`addpt`/`subpt`, FEAT_CPA): fixed bits
    // 31 and 29:21 and 15:13 give 0x9A00_2000 in mask 0xBFE0_E000, bit 30
    // selects subtract, bits 20:16 hold Rm, bits 12:10 the left shift, bits
    // 9:5 Rn and bits 4:0 Rd. Every valid form writes only Rd (register 31
    // is `sp`, which drops the tracked slots), so the destination and nothing
    // else is cleared. A sample of 20,000 words in the class disassembles
    // only to `addpt`/`subpt`, with the printed destination matching bits 4:0
    // on every form.
    if word & 0xBFE0_E000 == 0x9A00_2000 {
        return Some(Effect::Writes { dst });
    }
    // Exception generation: `svc`/`hvc`/`smc` are refused by the scan, and
    // every other word of this class (`brk`, `hlt`, `dcps1`-`dcps3`,
    // `tenter`, `tcancel` and the undefined encodings between them) writes no
    // general-purpose register, so a copy stays live across it.
    if word & 0xFF00_0000 == 0xD400_0000 {
        return Some(Effect::Inert);
    }
    // `bl` and `blr` write the link register; the other branches write none.
    if word & 0xFC00_0000 == 0x9400_0000 || word & 0xFFFF_FC1F == 0xD63F_0000 {
        return Some(Effect::Writes { dst: 30 });
    }
    // Compare-and-branch (`cbgt`/`cbge`/`cbhi`/`cbhs`/`cbeq`/`cbne`, their
    // immediate, `cbb*` byte and `cbh*` halfword register forms, FEAT_CMPBR):
    // a conditional direct branch reads its register operands and writes no
    // general-purpose register, so a copy stays live across it.
    if compare_branch_delta(word).is_some() {
        return Some(Effect::Inert);
    }
    // b, cbz/cbnz, tbz/tbnz, b.cond, br, ret, and the system group's hints,
    // barriers, PSTATE writes and `dc`/`ic` maintenance.
    if word & 0xFC00_0000 == 0x1400_0000
        || matches!(word & 0x7E00_0000, 0x3400_0000 | 0x3600_0000)
        || word & 0xFF00_0000 == 0x5400_0000
        || matches!(word & 0xFFFF_FC1F, 0xD61F_0000 | 0xD65F_0000)
        || word & 0xFF00_0000 == 0xD500_0000
    {
        return Some(Effect::Inert);
    }
    // Loads and stores that write general registers without being a copy. An
    // ordinary load or store used to fall through to `None`, which cleared the
    // whole state and so laundered every copy made before it. These are the
    // plain integer loads and stores (every size and addressing form), the
    // literal loads and the pair forms. A load writes its destination (and its
    // base when the addressing mode writes back); a store writes only its
    // write-back base, and because a store through a base other than `sp` can
    // still alias a tracked slot, every store drops the slot table.
    let rn = (word >> 5) & 0x1F;
    let rt = (word & 0x1F) as usize;
    let rt2 = ((word >> 10) & 0x1F) as usize;
    // Authenticated loads (`ldraa`/`ldrab`, FEAT_PAuth): a load reads a signed
    // address from memory and writes Rt (bits 4:0; 31 is the zero register),
    // and the pre-index form (bit 11 set) also writes its base Rn (bits 9:5;
    // 31 is `sp`). The signed-offset form writes Rt only, and bit 23 selects
    // LDRAA or LDRAB. The offset is 10-bit signed, with its sign bit in bit 22
    // and the low nine bits in bits 20:12 (bit 21 is fixed set), so the mask
    // leaves bit 22 clear; a negative offset would otherwise miss the class.
    // The offset is scaled by 8. A frame-derived base names the tracked slot
    // at that offset; the pre-index form reads the updated address and moves
    // the base (a move of `sp` drops the tracked slots).
    if word & 0xFF20_0400 == 0xF820_0400 {
        let base = rn as usize;
        let signed = (((word >> 22) & 1) << 9) | ((word >> 12) & 0x1FF);
        let offset = i64::from(((signed as i32) << 22) >> 22) * 8;
        if word & 0x0800 == 0 {
            return Some(if rt == 31 {
                Effect::Inert
            } else {
                Effect::LoadFrame {
                    dst: rt,
                    base,
                    offset,
                }
            });
        }
        return Some(Effect::LoadFrameWriteback {
            dst: rt,
            base,
            address_offset: offset,
            base_delta: offset,
        });
    }
    // Acquire loads (`ldapr`/`ldaprb`/`ldaprh`, FEAT_LRCPC2): a load with no
    // write-back and no store. The class fixes bits 31:30 (size), 29:14 and
    // 11:10; Rn is bits 9:5 and Rt bits 4:0. A load writes Rt (31 is the zero
    // register) and leaves the tracked slots live.
    if word & 0x3FFF_FC00 == 0x38BF_C000 {
        return Some(if rt == 31 {
            Effect::Inert
        } else if word >> 30 == 3 {
            Effect::LoadFrame {
                dst: rt,
                base: rn as usize,
                offset: 0,
            }
        } else {
            Effect::Registers {
                mask: 1 << rt,
                store: false,
            }
        });
    }
    // Memory-tag stores (`stzgm`, `stgm`, `stg`, `stzg`, `st2g`, `stz2g`):
    // they write a tag, not the register's value, so a copy stays live across
    // them. A post- or pre-index form writes its base back, so that base is
    // cleared. The tag loads (`ldg`/`ldgm`, classes 1 and 3 with mode 0) write
    // Rt only and no base, so a copy in another register stays live across
    // them; a load into the copy's own register clears it.
    if word & 0xFF20_0000 == 0xD920_0000 {
        let tag_class = (word >> 22) & 3;
        let tag_mode = (word >> 10) & 3;
        if (tag_class == 1 || tag_class == 3) && tag_mode == 0 {
            return Some(if rt == 31 {
                Effect::Inert
            } else {
                Effect::Registers {
                    mask: 1 << rt,
                    store: false,
                }
            });
        }
        let tag_store = match (tag_class, tag_mode) {
            (0, 0) | (2, 0) => (word >> 12) & 0x1FF == 0, // stzgm / stgm
            _ => true,
        };
        if tag_store {
            // `stzg`/`stz2g` zero 16 or 32 bytes of data, so clear only the
            // tracked slots their byte range covers. `stzgm` zeroes a block
            // whose size is identified in `DCZID_EL0.BS`, so it keeps the
            // full clear. The other tag stores write only the tag memory:
            // the 8-byte values in the tracked slots do not change, so a
            // spill survives them. A write-back still moves its base, and a
            // write-back to `sp` drops the `sp`-relative slots.
            if tag_class == 1 || tag_class == 3 {
                let imm9 = (word >> 12) & 0x1FF;
                let offset = i64::from(((imm9 as i32) << 23) >> 23) * 16;
                let bytes = if tag_class == 1 { 16 } else { 32 };
                let (address_offset, writeback) = match tag_mode {
                    1 => (0, Some(offset)),
                    3 => (offset, Some(offset)),
                    _ => (offset, None),
                };
                return Some(Effect::StoreFrameBytes {
                    base: rn as usize,
                    offset: address_offset,
                    bytes,
                    writeback,
                });
            }
            let zeroing = tag_class == 0 && tag_mode == 0;
            return Some(Effect::Registers {
                mask: if word & 0x0400 != 0 { 1 << rn } else { 0 },
                store: zeroing,
            });
        }
    }
    // Prefetch (`prfm` in the unsigned-offset and register-offset forms,
    // `prfum` in the unscaled form, and the PC-relative literal form). It
    // reads an address and writes no general-purpose register, so a copy
    // stays live across it.
    if word & 0xFFC0_0000 == 0xF980_0000
        || word & 0xFFC0_0000 == 0xF880_0000
        || word & 0xFFE0_0C00 == 0xF8A0_0800
        || word & 0xFF00_0000 == 0xD800_0000
    {
        return Some(Effect::Inert);
    }
    // SIMD/FP scalar, pair and unprivileged load/store forms. They access
    // vector registers and write no general-purpose register, except that a
    // pre- or post-index form writes its base back. Bit 22 is the load bit:
    // set means load, clear means store.
    if let Some(access) = vector_memory_access(word) {
        return Some(Effect::VectorMemory {
            base: access.base,
            offset: access.offset,
            bytes: access.bytes,
            load: access.load,
            writeback: access.writeback,
        });
    }
    // SIMD/FP literal load: no base register and no general register write.
    if word & 0x3F00_0000 == 0x1C00_0000 {
        return Some(Effect::Registers {
            mask: 0,
            store: false,
        });
    }
    // SIMD/FP data processing (bits 28..25 = 0111 or 1111, so bits 27..25 = 111): the forms that
    // move a vector element or convert an FP value into a general-purpose
    // register write bits 4:0 and are decoded first. These are the advanced
    // SIMD copy forms (`umov`, `smov` and the `mov` alias; fixed bits
    // 0xBFE0_FC00 give 0x0E00_3C00 or 0x0E00_2C00), the scalar FP one-source
    // class (`0x7F20_FC00 == 0x1E20_0000`) with a general-register destination
    // opcode (`fcvt*` to integer, `fmov` to GPR and `fjcvtzs`), and the
    // fixed-point conversion class (`0x7F20_0000 == 0x1E00_0000`) when it
    // converts toward zero into an integer (`fcvtzs`/`fcvtzu`, opcode 0x18 or
    // 0x19). Register 31 is the zero register in each of them. Every other
    // form in the group writes vector, predicate or FP registers or flags, and
    // no general-purpose register — including the forms that read one (`dup`,
    // `ins`, `scvtf`, ...), so a copy in a general register stays live across
    // them.
    let simd_gpr_write = word & 0xBFE0_FC00 == 0x0E00_3C00
        || word & 0xBFE0_FC00 == 0x0E00_2C00
        || (word & 0x7F20_FC00 == 0x1E20_0000
            && matches!(
                (word >> 16) & 0x1F,
                0x00 | 0x01 | 0x04 | 0x05 | 0x06 | 0x08 | 0x09 | 0x0E | 0x10 | 0x11 | 0x18 | 0x19 | 0x1E
            ))
        || (word & 0x7F20_0000 == 0x1E00_0000
            && matches!((word >> 16) & 0x1F, 0x18 | 0x19));
    if simd_gpr_write {
        return Some(if dst == 31 {
            Effect::Inert
        } else {
            Effect::Registers {
                mask: 1 << dst,
                store: false,
            }
        });
    }
    if word & 0x0E00_0000 == 0x0E00_0000 {
        return Some(Effect::Registers {
            mask: 0,
            store: false,
        });
    }
    // SVE non-memory scalar forms that write a general-purpose register: the
    // vector-length count, scalar increment/decrement and saturating families,
    // the predicate count and first/last-element forms, and the vector-length
    // address arithmetic. They write the destination in bits 4:0. In the count,
    // last-element and predicate forms register 31 is the zero register (no
    // write); in `addvl`/`addpl`/`addsvl`/`addspl` it is `sp`. The vector and
    // predicate forms in the same SVE space write no general register and are
    // decoded below.
    if word & 0xFF30_FC00 == 0x0420_E000
        || word & 0xFF30_FC00 == 0x0430_E000
        || word & 0xFF30_FC00 == 0x0430_E400
        || word & 0xFF20_FC00 == 0x0420_F000
        || word & 0xFF20_FC00 == 0x0420_F400
        || word & 0xFF20_FC00 == 0x0420_F800
        || word & 0xFF20_FC00 == 0x0420_FC00
        || word & 0xFF3F_FE00 == 0x252C_8800
        || word & 0xFF3F_FE00 == 0x252D_8800
        || word & 0xFF3F_FA00 == 0x2528_8800
        || word & 0xFF3F_FA00 == 0x2529_8800
        || word & 0xFF3F_FA00 == 0x252A_8800
        || word & 0xFF3F_FA00 == 0x252B_8800
        || word & 0xFF3F_C200 == 0x2521_8000
        || word & 0xFF3F_C200 == 0x2522_8000
        || word & 0xFF3F_E000 == 0x0520_A000
        || word & 0xFF3F_E000 == 0x0521_A000
        || word & 0xFF3F_E000 == 0x0530_A000
        || word & 0xFF3F_E000 == 0x0531_A000
        || word & 0xFFFF_F800 == 0x04BF_5000
        || word & 0xFFFF_F800 == 0x04BF_5800
        || (word & 0xFF3F_C000 == 0x2520_8000
            && (word & 0x200 == 0 || word & 0x3800 == 0))
    {
        let dst = (word & 0x1F) as usize;
        return Some(Effect::Registers {
            mask: if dst == 31 { 0 } else { 1 << dst },
            store: false,
        });
    }
    // SVE address arithmetic (`addvl`, `addpl`, `addsvl`, `addspl`): with a
    // zero immediate the word copies Rn (bits 20:16) whatever the VL, so it is
    // a copy and not merely a write; with any other immediate it writes the
    // destination. Register 31 is `sp` in these forms, so writing it drops the
    // `sp`-relative slots.
    if word & 0xFFE0_F800 == 0x0420_5000
        || word & 0xFFE0_F800 == 0x0420_5800
        || word & 0xFFE0_F800 == 0x0460_5000
        || word & 0xFFE0_F800 == 0x0460_5800
    {
        let dst = (word & 0x1F) as usize;
        let src = ((word >> 16) & 0x1F) as usize;
        if (word >> 5) & 0x3F == 0 {
            if dst == 31 && src == 31 {
                return Some(Effect::Inert);
            }
            return Some(Effect::Copy { dst, src });
        }
        return Some(Effect::Registers {
            mask: 1 << dst,
            store: false,
        });
    }
    // SVE compare-and-terminate (`ctermeq`/`ctermne`): reads two general
    // registers and writes the condition flags only, so a copy stays live.
    if word & 0xFFA0_FC0F == 0x25A0_2000 {
        return Some(Effect::Inert);
    }
    // SVE non-memory vector and predicate forms: the same SVE group with bit
    // 31 clear. Some read general-purpose registers as operands (`whilelt`,
    // `index`, `psel`, ...), but they write only vector or predicate registers,
    // so a copy stays live. The general-purpose-writing scalar forms above are
    // matched first. A sample of 1.2 million words in this space disassembles
    // only to these forms or to undefined encodings, and the only general-
    // register operands are reads.
    if word & 0x9E00_0000 == 0x0400_0000 {
        return Some(Effect::Registers {
            mask: 0,
            store: false,
        });
    }
    // SVE loads and stores: the SVE group has bits 28..25 = 0010, and its
    // memory space is bits 31..29 = 100..111 (mask 0x9E00_0000 ==
    // 0x8400_0000; a sample of 400,000 words in that mask disassembles only
    // to SVE loads, stores and prefetches). They write vector or predicate
    // registers and no general-purpose register; the store half is op0 111
    // (bits 30..29 both set), and a store drops the tracked slots. The same
    // space holds the SVE prefetches (op0 100/110), which write no register
    // and keep the slots.
    if word & 0x9E00_0000 == 0x8400_0000 {
        return Some(Effect::Registers {
            mask: 0,
            store: word & 0x6000_0000 == 0x6000_0000,
        });
    }
    // SME ZA memory forms (`ld1b`/`ld1h`/`ld1w`/`ld1d` and `st1b`/`st1h`/
    // `st1w`/`st1d` into a ZA tile slice): fixed bits 31:24 = 0xE0 and bit 4
    // clear, with the size in bits 23:22 and the store bit 21 (a sample of
    // 50,000 class words disassembles only to these eight forms, with the
    // store bit matching each mnemonic). They write ZA or memory and no
    // general-purpose register; a store drops the tracked slots.
    if word & 0xFF00_0010 == 0xE000_0000 {
        return Some(Effect::Registers {
            mask: 0,
            store: word & 0x0020_0000 != 0,
        });
    }
    // SME ZA array and multi-vector memory forms (`ldr za[...]`/`str za[...]`
    // and `ld1q`/`st1q`): the array class has fixed bits 0xFFDF_9C10 ==
    // 0xE100_0000, and the multi-vector class fixed bits 0xFFC0_0010 ==
    // 0xE1C0_0000, both with the store bit 21. A sample of 60,000 class words
    // disassembles only to these forms, with bit 21 matching the store
    // mnemonic, and none writes a general-purpose register or a base back;
    // a store drops the tracked slots.
    if word & 0xFFDF_9C10 == 0xE100_0000 || word & 0xFFC0_0010 == 0xE1C0_0000 {
        return Some(Effect::Registers {
            mask: 0,
            store: word & 0x0020_0000 != 0,
        });
    }
    // SME2 ZT0 transfers (`movt`) sit inside the SME 0xC0 space: fixed bits
    // 0xFFFC_8FE0 == 0xC04C_03E0, with bits 17:16 selecting the direction.
    // 00 is `movt Xt, zt0[...]` and writes the general-purpose register in
    // bits 4:0 (31 is the zero register); 10 is `movt zt0[...], Xt` and 11 is
    // `movt zt0[...], Zt`, which write ZT0 and no general-purpose register.
    // A sample of 9,000 words around the mask disassembles only to these
    // forms or undefined encodings (direction 01 is undefined), and a sample
    // of 500,000 words in each of the four SME top bytes finds no other form
    // that writes a general-purpose register.
    if word & 0xFFFC_8FE0 == 0xC04C_03E0 {
        return Some(Effect::Registers {
            mask: if (word >> 16) & 3 == 0 && dst != 31 {
                1 << dst
            } else {
                0
            },
            store: false,
        });
    }
    // SME2 multi-vector loads and stores (`ld1b`/`ld1h`/`ld1w`/`ld1d`,
    // `st1*`, `ldnt1*`, `stnt1*` with a predicate-as-counter `pn8`-`pn15`
    // and a list or range of vector registers) occupy the `0xA0`/`0xA1`
    // top bytes with bit 23 clear and bit 22 set. Bit 21 selects a store.
    // They write vector registers and no general-purpose register, have
    // no write-back form, and the store half drops the tracked slots. A
    // sample of 60,000 words in the `0xA0`/`0xA1` space disassembles only
    // to these forms (bit 23 clear) or the outer products below (bit 23 set).
    if word & 0xFEC0_0000 == 0xA040_0000 {
        return Some(Effect::Registers {
            mask: 0,
            store: word & 0x0020_0000 != 0,
        });
    }
    // SME non-memory instructions: outer products (`fmopa`/`fmops`,
    // `smopa`/`umopa`/`sumopa`/`usmopa` and their `*s` forms, plus the
    // SME2 four-way outer products) in top bytes 0x80/0x81 and in the
    // 0xA0/0xA1 space with bit 23 set, and ZA array vector, LUTI and ZA
    // move forms in top bytes 0xC0/0xC1. They write ZA, ZT0 or
    // vector/predicate state and no general-purpose register (the `movt`
    // direction that writes one is decoded above), and none accesses
    // memory, so a copy stays live across them.
    if word & 0xFE00_0000 == 0x8000_0000
        || word & 0xFE00_0000 == 0xC000_0000
        || word & 0xFE80_0000 == 0xA080_0000
    {
        return Some(Effect::Registers {
            mask: 0,
            store: false,
        });
    }
    // Integer load/store, unsigned offset (`[base, #imm]`): scaled, no
    // write-back. The class covers every size; the signed-load classes
    // (`ldrsb`/`ldrsh`/`ldrsw`) are the 0x3980/0x39c0 spellings. PRFM is the
    // size-11 spelling of the 0x3980 class and is decoded above.
    if word & 0x3FC0_0000 == 0x3900_0000 {
        let bytes = 1i64 << (word >> 30);
        let offset = i64::from((word >> 10) & 0xFFF) * bytes;
        return Some(Effect::StoreFrameBytes {
            base: rn as usize,
            offset,
            bytes,
            writeback: None,
        });
    }
    let unsigned_load = word & 0x3FC0_0000 == 0x3940_0000
        || (matches!(word & 0x3FC0_0000, 0x3980_0000 | 0x39C0_0000) && word >> 30 != 3);
    if unsigned_load {
        return Some(if rt == 31 {
            Effect::Inert
        } else {
            Effect::Registers {
                mask: 1 << rt,
                store: false,
            }
        });
    }
    // A 64-bit single load/store whose register offset is `xzr`: register 31
    // is the zero register here, so the option and shift in bits 15:10 do not
    // change the zero offset. Treat it like the immediate zero-offset form so
    // a reload through it still names the tracked slot.
    let zero_register_offset = word & 0xFFE0_0C00;
    if zero_register_offset == 0xF860_0800 || zero_register_offset == 0xF820_0800 {
        let load = zero_register_offset == 0xF860_0800;
        let rm = (word >> 16) & 0x1F;
        if rm == 31 {
            if load {
                return Some(if rt == 31 {
                    Effect::Inert
                } else if rn == 31 {
                    Effect::LoadStack { dst: rt, offset: 0 }
                } else {
                    Effect::LoadFrame {
                        dst: rt,
                        base: rn as usize,
                        offset: 0,
                    }
                });
            }
            return Some(if rn == 31 {
                Effect::StoreStack { offset: 0, src: rt }
            } else {
                Effect::StoreFrame {
                    base: rn as usize,
                    offset: 0,
                    src: rt,
                    src2: None,
                    writeback: None,
                }
            });
        }
    }
    // A 64-bit unprivileged load (`ldtr`) reads `[base, #simm9]` with no
    // write-back. Through `sp` or a frame-derived base it reads the tracked
    // slot at its signed offset, like the unscaled `ldur` form.
    if word & 0xFFE0_0C00 == 0xF840_0800 {
        let rt = (word & 0x1F) as usize;
        let rn = ((word >> 5) & 0x1F) as usize;
        let imm9 = (word >> 12) & 0x1FF;
        let offset = i64::from(((imm9 as i32) << 23) >> 23);
        return Some(if rt == 31 {
            Effect::Inert
        } else {
            Effect::LoadFrame {
                dst: rt,
                base: rn,
                offset,
            }
        });
    }
    // Integer load/store, unscaled, post-index, pre-index, unprivileged and
    // register offset. Bit 10 is set in the post- and pre-index forms, the
    // only two that write the base back. The signed loads (`ldrsb`/`ldrsh`/
    // `ldrsw`, opc 10 and 11) have the same class shapes; opc 10 sign-extends
    // to 64 bits and opc 11 to 32, and both still write only Rt (and the base
    // on write-back). The unprivileged signed `ldursb`/`ldursh`/`ldursw` and
    // `ldtrsb`/`ldtrsh`/`ldtrsw` are the write-back-clear forms here.
    let writeback = word & 0x0400 != 0;
    if matches!(
        word & 0x3FE0_0C00,
        0x3840_0000 | 0x3840_0400 | 0x3840_0C00 | 0x3840_0800 | 0x3860_0800
            | 0x3880_0000 | 0x3880_0400 | 0x3880_0C00 | 0x3880_0800 | 0x38A0_0800
            | 0x38C0_0000 | 0x38C0_0400 | 0x38C0_0C00 | 0x38C0_0800 | 0x38E0_0800
    ) {
        let mut mask = 0u32;
        if rt != 31 {
            mask |= 1 << rt;
        }
        if writeback {
            mask |= 1 << rn;
        }
        return Some(Effect::Registers { mask, store: false });
    }
    let store_class = word & 0x3FE0_0C00;
    if matches!(
        store_class,
        0x3800_0000 | 0x3800_0400 | 0x3800_0C00 | 0x3800_0800
    ) || (store_class == 0x3820_0800 && (word >> 16) & 0x1F == 31)
    {
        let bytes = 1i64 << (word >> 30);
        let offset = if store_class == 0x3820_0800 {
            0
        } else {
            let imm9 = (word >> 12) & 0x1FF;
            i64::from(((imm9 as i32) << 23) >> 23)
        };
        let (address_offset, writeback) = match store_class {
            0x3800_0400 => (0, Some(offset)),
            0x3800_0C00 => (offset, Some(offset)),
            0x3820_0800 => (0, None),
            _ => (offset, None),
        };
        return Some(Effect::StoreFrameBytes {
            base: rn as usize,
            offset: address_offset,
            bytes,
            writeback,
        });
    }
    if store_class == 0x3820_0800 {
        return Some(Effect::Registers {
            mask: 0,
            store: true,
        });
    }
    // Compare-and-swap (`casp` before `cas`, because `stxp`/`ldxp` share
    // the class bits): the pair form writes the Ws pair (Rs and Rs+1, bits
    // 20:16 and the next register) — the old value of memory on failure —
    // and the single form writes Ws (bits 20:16). The new value in the Rt
    // field is only read. Both store to memory, so the tracked slots drop.
    if matches!(
        word & 0xFFE0_7C00,
        0x0820_7C00 | 0x0860_7C00 | 0x4820_7C00 | 0x4860_7C00
    ) {
        let ws = ((word >> 16) & 0x1F) as u32;
        let pair_bytes = if word & 0x4000_0000 != 0 { 16 } else { 8 };
        if word & 0x4000_0000 != 0 && ws != 31 {
            return Some(Effect::AtomicLoadFrame {
                base: rn as usize,
                dst: Some(ws as usize),
                dst2: (ws | 1 != 31).then_some((ws | 1) as usize),
                bytes: pair_bytes,
            });
        }
        let mut mask = 0u32;
        if ws != 31 {
            mask |= 1 << ws;
        }
        if ws | 1 != 31 {
            mask |= 1 << (ws | 1);
        }
        return Some(Effect::AtomicStoreFrame {
            base: rn as usize,
            bytes: pair_bytes,
            mask,
        });
    }
    if matches!(word & 0x3FE0_7C00, 0x08A0_7C00 | 0x08E0_7C00) {
        let ws = (word >> 16) & 0x1F;
        let bytes = if word >> 30 == 3 { 8 } else { 4 };
        if word >> 30 == 3 && ws != 31 {
            return Some(Effect::AtomicLoadFrame {
                base: rn as usize,
                dst: Some(ws as usize),
                dst2: None,
                bytes,
            });
        }
        return Some(Effect::AtomicStoreFrame {
            base: rn as usize,
            bytes,
            mask: if ws == 31 { 0 } else { 1 << ws },
        });
    }
    // Atomic read-modify-write (`swp` and the LSE arithmetic forms
    // `ldadd`/`stadd`, `ldclr`/`stclr`, `ldeor`/`steor`, `ldset`/`stset`,
    // `ldsmax`/`stsmax`, `ldsmin`/`stsmin`, `ldumax`/`stumax`,
    // `ldumin`/`stumin`): the returning `ld*` and `swp` spellings write Rt
    // (bits 4:0), the store-only `st*` spellings have Rt = 31 (the zero
    // register), and all of them write memory. The opcode field (bits
    // 15:12) is 0..=8; the 64-byte block forms share the class with
    // another opcode and stay undecoded.
    if word & 0x3F20_0C00 == 0x3820_0000 && matches!((word >> 12) & 0xF, 0..=8) {
        let bytes = if word >> 30 == 3 { 8 } else { 4 };
        if word >> 30 == 3 && rt != 31 {
            return Some(Effect::AtomicLoadFrame {
                base: rn as usize,
                dst: Some(rt),
                dst2: None,
                bytes,
            });
        }
        return Some(Effect::AtomicStoreFrame {
            base: rn as usize,
            bytes,
            mask: if rt == 31 { 0 } else { 1 << rt },
        });
    }
    // Unprivileged atomic read-modify-write (`ldtadd`/`ldtclr`/`ldtset`/
    // `swpt`, FEAT_LSUI, with or without acquire/release and 32- or 64-bit
    // size): the fixed bits give 0x1920_0000 in mask 0xBF20_0000, and bits
    // 15:10 hold the operation (0x01 add, 0x05 clear, 0x0D set, 0x21 swap).
    // The returning forms write Rt (bits 4:0; 31 is the zero register and the
    // `stt*` aliases), and every form writes memory, so the tracked slots drop.
    if word & 0xBF20_0000 == 0x1920_0000
        && matches!((word >> 10) & 0x3F, 0x01 | 0x05 | 0x0D | 0x21)
    {
        let bytes = if word & 0x4000_0000 != 0 { 8 } else { 4 };
        if word & 0x4000_0000 != 0 && rt != 31 {
            return Some(Effect::AtomicLoadFrame {
                base: rn as usize,
                dst: Some(rt),
                dst2: None,
                bytes,
            });
        }
        return Some(Effect::AtomicStoreFrame {
            base: rn as usize,
            bytes,
            mask: if rt == 31 { 0 } else { 1 << rt },
        });
    }
    // The 64-byte block forms (LS64): `ld64b` writes the eight registers
    // starting at Rt (bits 4:0) and no base, and `st64b`/`st64bv`/`st64bv0`
    // store to memory and write the status register Ws (bits 20:16; `st64b`
    // has the zero register there). This class shares its bits with `swp`,
    // so the opcode field is checked too (9..=11 for the stores, 0xD for the
    // load). The load reads eight consecutive slots from its base, so it
    // attributes them through `LoadBlockFrame`.
    if word & 0xFFE0_CC00 == 0xF820_8000 && matches!((word >> 12) & 0xF, 9..=11) {
        let ws = (word >> 16) & 0x1F;
        return Some(Effect::AtomicStoreFrame {
            base: rn as usize,
            bytes: 64,
            mask: if ws == 31 { 0 } else { 1 << ws },
        });
    }
    if word & 0xFFE0_CC00 == 0xF820_C000 && (word >> 12) & 0xF == 0xD {
        return Some(Effect::LoadBlockFrame {
            dst: rt,
            base: rn as usize,
        });
    }
    // Load/store exclusive and ordered forms: `ldxr`/`ldaxr` and
    // `ldar`/`ldlar` write Rt, `ldxp`/`ldaxp` write Rt and Rt2, `stxr`/
    // `stlxr`/`stxp`/`stlxp` write the status register Ws (bits 20:16), and
    // `stlr`/`stllr` write no general register. The mask drops the size
    // (bits 31:30) and the acquire/release bit (bit 15). A store drops the
    // tracked slots like any other store.
    let excl = word & 0x3FE0_0000;
    let single = word & 0x7C00 == 0x7C00;
    if single || excl == 0x0820_0000 || excl == 0x0860_0000 {
        match excl {
            0x0800_0000 | 0x0820_0000 => {
                let ws = (word >> 16) & 0x1F;
                let bytes = if word & 0x3FE0_0000 == 0x0820_0000 {
                    2 * (1i64 << (word >> 30))
                } else {
                    1i64 << (word >> 30)
                };
                return Some(Effect::AtomicStoreFrame {
                    base: rn as usize,
                    bytes,
                    mask: if ws == 31 { 0 } else { 1 << ws },
                });
            }
            0x0840_0000 | 0x08C0_0000 => {
                if rt == 31 {
                    return Some(Effect::Inert);
                }
                if word >> 30 == 3 {
                    return Some(Effect::LoadFrame {
                        dst: rt,
                        base: rn as usize,
                        offset: 0,
                    });
                }
                return Some(Effect::Registers {
                    mask: 1 << rt,
                    store: false,
                });
            }
            0x0860_0000 => {
                if word >> 30 == 3 {
                    return Some(Effect::LoadPairFrame {
                        dst: rt,
                        dst2: rt2,
                        base: rn as usize,
                        offset: 0,
                        writeback: None,
                    });
                }
                let mut mask = 0u32;
                if rt != 31 {
                    mask |= 1 << rt;
                }
                if rt2 != 31 {
                    mask |= 1 << rt2;
                }
                return Some(Effect::Registers {
                    mask,
                    store: false,
                });
            }
            0x0880_0000 => {
                return Some(Effect::StoreFrameBytes {
                    base: rn as usize,
                    offset: 0,
                    bytes: 1i64 << (word >> 30),
                    writeback: None,
                })
            }
            _ => {}
        }
    }
    // Memory copy and memory set (`FEAT_MOPS`): `cpyfp`/`cpyfm`/`cpyfe`,
    // `cpyp`/`cpym`/`cpye`, `setp`/`setm`/`sete`, `setgp`/`setgm`/`setge`
    // and their option variants share fixed bits 29:24 = 011001 (bit 26
    // selects the forward-only or bidirectional copy), bit 21 clear, bit 11
    // clear and bit 10 set, with bits 23:22 selecting prologue/main/epilogue
    // or the memory-set group. Rd (bits 4:0) is Xd, Rn (bits 9:5) is the
    // count Xn, and Rs (bits 20:16) is the source pointer Xs in a copy or the
    // data byte Xs in a set. Every form writes memory; a copy writes all
    // three general registers and a set writes Xd and Xn only (Xzr in a
    // written field is not a general register). A sample of 20,000 words in
    // the class disassembles only to these forms or to undefined encodings.
    if word & 0xFB20_0C00 == 0x1900_0400 {
        let rd = (word & 0x1F) as u32;
        let rn = ((word >> 5) & 0x1F) as u32;
        let rs = ((word >> 16) & 0x1F) as u32;
        let mut mask = 0u32;
        if rd != 31 {
            mask |= 1 << rd;
        }
        if rn != 31 {
            mask |= 1 << rn;
        }
        // In the memory-set group (op1 = 11) Rs is the data source and is
        // only read; in a copy the source pointer is written back too.
        if (word >> 22) & 3 != 3 && rs != 31 {
            mask |= 1 << rs;
        }
        return Some(Effect::Registers {
            mask,
            store: true,
        });
    }
    // Ordered, acquire and release pair forms (FEAT_LRCPC3 `ldiapp`/`stilp`
    // and FEAT_LSCP `ldap`/`ldapp`/`stlp`): the fixed bits give 0x9900_0800
    // in mask 0xBFA0_8C00. Bit 30 selects the 32- or 64-bit form, bit 22
    // selects load or store, bit 13 distinguishes the RCpc `ldapp` form,
    // and bits 15:12 select post/pre-index writeback (0000) or a no-offset
    // form (0001, 0101, 0111). Rt (bits 4:0) and Rt2 (bits 20:16) are the
    // two transfer registers; Rn (bits 9:5) is the base. A load writes both
    // transfer registers and, when bits 15:12 are zero, the base; a store
    // writes memory and writes the base only in the pre-index form. The
    // defined stores are the pre-index `stilp [base, #-16/-8]!`, the
    // no-offset `stilp [base]` and the 64-bit no-offset `stlp [base]`. They
    // clear only the bytes they store, through `StoreFrameBytes`; an
    // undefined store encoding still drops every slot. Register 31 in a
    // load destination is `xzr`; a base of 31 is `sp` and clears the slots
    // when it writes back. A 64-bit load reads two consecutive slots, so it
    // attributes them through `LoadPairFrame`; the 32-bit load truncates
    // and stays unattributed.
    if word & 0xBFA0_8C00 == 0x9900_0800 {
        let rt = (word & 0x1F) as u32;
        let rt2 = ((word >> 16) & 0x1F) as u32;
        let rn = ((word >> 5) & 0x1F) as u32;
        let load = word & 0x0040_0000 != 0;
        let form = (word >> 12) & 0xF;
        let writeback = form == 0;
        let wide = word & 0x4000_0000 != 0;
        if !load {
            let bytes = if wide { 16 } else { 8 };
            if writeback {
                return Some(Effect::StoreFrameBytes {
                    base: rn as usize,
                    offset: -bytes,
                    bytes,
                    writeback: Some(-bytes),
                });
            }
            if form == 1 || (wide && form == 5) {
                return Some(Effect::StoreFrameBytes {
                    base: rn as usize,
                    offset: 0,
                    bytes,
                    writeback: None,
                });
            }
            return Some(Effect::Registers {
                mask: 0,
                store: true,
            });
        }
        if wide {
            if rt == 31 && rt2 == 31 && !writeback {
                return Some(Effect::Inert);
            }
            return Some(Effect::LoadPairFrame {
                dst: rt as usize,
                dst2: rt2 as usize,
                base: rn as usize,
                offset: 0,
                writeback: writeback.then_some(16),
            });
        }
        let mut mask = 0u32;
        if rt != 31 {
            mask |= 1 << rt;
        }
        if rt2 != 31 {
            mask |= 1 << rt2;
        }
        if writeback {
            mask |= 1 << rn;
        }
        return Some(Effect::Registers {
            mask,
            store: false,
        });
    }
    // The unprivileged acquire/release forms (FEAT_LRCPC): `ldapur`/`ldapurb`/
    // `ldapurh`/`ldapursb`/`ldapursh`/`ldapursw` write Rt only and have no
    // write-back, and `stlur`/`stlurb`/`stlurh` write no general-purpose
    // register and store to memory. The 64-bit plain `ldapur` reads
    // `[base, #simm9]`, so it attributes the tracked slot like a frame load. The unprivileged bit (bit 24) keeps their
    // class distinct from the unscaled load/store forms above. The bit-22
    // opcode field splits the signed loads into the 64-bit destination class
    // (`0x1980_0000`) and the 32-bit `ldapursb`/`ldapursh` class
    // (`0x19C0_0000`), whose destination is the W register in bits 4:0.
    if matches!(word & 0x3FE0_0C00, 0x1940_0000 | 0x1980_0000 | 0x19C0_0000) {
        if word & 0x3FE0_0C00 == 0x1940_0000 && word >> 30 == 3 && rt != 31 {
            let imm9 = (word >> 12) & 0x1FF;
            let offset = i64::from(((imm9 as i32) << 23) >> 23);
            return Some(Effect::LoadFrame {
                dst: rt,
                base: rn as usize,
                offset,
            });
        }
        return Some(if rt == 31 {
            Effect::Inert
        } else {
            Effect::Registers {
                mask: 1 << rt,
                store: false,
            }
        });
    }
    if word & 0x3FE0_0C00 == 0x1900_0000 {
        let imm9 = (word >> 12) & 0x1FF;
        let offset = i64::from(((imm9 as i32) << 23) >> 23);
        return Some(Effect::StoreFrameBytes {
            base: rn as usize,
            offset,
            bytes: 1i64 << (word >> 30),
            writeback: None,
        });
    }
    // Loads (literal, PC-relative): no base register, so they write only the
    // destination. PRFM (bits 31:30 = 11) writes no register and is decoded
    // above; the reserved size stays undecoded.
    if word & 0x3F00_0000 == 0x1800_0000 && word >> 30 != 3 {
        return Some(if rt == 31 {
            Effect::Inert
        } else {
            Effect::Registers {
                mask: 1 << rt,
                store: false,
            }
        });
    }
    // Load/store pair (signed offset, pre-index, post-index and no-allocate).
    // The 32-bit pair loads (`ldp w`, `ldnp w`, `ldpsw`) truncate and stay
    // unattributed, but only their pre- and post-index forms write the base
    // back. A non-write-back load through `sp` or a frame-derived base must
    // leave the tracked slots and the base's frame offset intact.
    if word & 0x3E40_0000 == 0x2840_0000 {
        let pair_class = word & 0xFFC0_0000;
        let writeback = matches!(
            pair_class,
            0x28C0_0000 | 0x29C0_0000 | 0x68C0_0000 | 0x69C0_0000
        );
        let mut mask = 0u32;
        if rt != 31 {
            mask |= 1 << rt;
        }
        if rt2 != 31 {
            mask |= 1 << rt2;
        }
        if writeback {
            mask |= 1 << rn;
        }
        return Some(Effect::Registers { mask, store: false });
    }
    if word & 0x3E40_0000 == 0x2800_0000 {
        let size = word >> 30;
        let scale = if size == 3 { 8 } else { 4 };
        let imm7 = ((word >> 15) & 0x7F) as i32;
        let offset = i64::from((imm7 << 25) >> 25) * scale;
        let pair_class = word & 0xFFC0_0000;
        let (address_offset, writeback) = match pair_class {
            0x2800_0000 | 0x2900_0000 | 0xA800_0000 | 0xA900_0000 => (offset, None),
            0x2880_0000 | 0xA880_0000 => (0, Some(offset)),
            _ => (offset, Some(offset)),
        };
        return Some(Effect::StoreFrameBytes {
            base: rn as usize,
            offset: address_offset,
            bytes: scale * 2,
            writeback,
        });
    }
    let writes_rd = word & 0x1F80_0000 == 0x1100_0000 // add/sub (immediate)
        || word & 0x1F20_0000 == 0x0B00_0000 // add/sub (shifted register)
        || word & 0x1F20_0000 == 0x0B20_0000 // add/sub (extended register)
        || word & 0x1F00_0000 == 0x0A00_0000 // logical (shifted register)
        || word & 0x1F80_0000 == 0x1200_0000 // logical (immediate)
        || word & 0x1F80_0000 == 0x1280_0000 // move wide
        || word & 0x1F80_0000 == 0x1300_0000 // bitfield
        || word & 0x1F80_0000 == 0x1380_0000 // extract
        || word & 0x1FE0_0000 == 0x1A80_0000 // conditional select
        || word & 0x1FE0_0000 == 0x1AC0_0000 // data-processing (2 source)
        || word & 0x1F00_0000 == 0x1B00_0000 // data-processing (3 source)
        || word & 0x1F00_0000 == 0x1000_0000; // adr/adrp
    if writes_rd {
        let dst = (word & 0x1F) as usize;
        if dst == 31 {
            if word & 0x1F80_0000 == 0x1100_0000 {
                // ADD/SUB (immediate): S=0 writes sp, S=1 writes xzr.
                return Some(if word & 0x2000_0000 != 0 {
                    Effect::Inert
                } else {
                    Effect::Writes { dst }
                });
            }
            if word & 0x1F20_0000 == 0x0B20_0000 {
                // ADD/SUB (extended register): S=0 writes sp, S=1 writes xzr.
                return Some(if word & 0x2000_0000 != 0 {
                    Effect::Inert
                } else {
                    Effect::Writes { dst }
                });
            }
            if word & 0x1F80_0000 == 0x1200_0000 {
                // Logical (immediate): AND/ORR/EOR write sp, ANDS writes xzr.
                return Some(if (word >> 29) & 3 == 3 {
                    Effect::Inert
                } else {
                    Effect::Writes { dst }
                });
            }
            // The remaining classes treat register 31 as xzr.
            return Some(Effect::Inert);
        }
        return Some(Effect::Writes { dst });
    }
    None
}

/// The registers a store writes to memory: the source, and the second source
/// of a store pair. Every addressing form of the store is decoded (unsigned
/// offset, unscaled, pre- and post-index, register offset) and the store pair
/// in its forms, because the check that uses this needs the register a store
/// *reads* — not the address it writes to, which is the part this scan cannot
/// follow. The size in bits 31:30 is dropped by the masks: a byte, half-word
/// or 32-bit store of the same register writes fewer bytes, but it still
/// writes that register's value to memory, which is what this check reads.
fn store_sources(word: u32) -> Option<(usize, Option<usize>)> {
    let rt = (word & 0x1F) as usize;
    // `str/strb/strh Wt, [Xn, #imm]` (unsigned offset); the 64-bit form is the
    // same class with bits 31:30 set.
    if word & 0x3FC0_0000 == 0x3900_0000 {
        return Some((rt, None));
    }
    // Unscaled, post-index, pre-index and register-offset forms, and the
    // unprivileged `sttr` (the same form with bit 11 set).
    if matches!(
        word & 0x3FE0_0C00,
        0x3800_0000 | 0x3800_0400 | 0x3800_0C00 | 0x3800_0800 | 0x3820_0800
    ) {
        return Some((rt, None));
    }
    // The exclusive and ordered stores — `stxr`/`stlxr` and `stlr`/`stllr` —
    // name their source in bits 4:0, as the single store does. The mask keeps
    // the load/store bit (22), so their load twins (`ldxr`/`ldaxr`,
    // `ldar`/`ldlar`) are not read as stores: those bits 4:0 are a destination.
    if matches!(word & 0x3FE0_7C00, 0x0800_7C00 | 0x0880_7C00) {
        return Some((rt, None));
    }
    // The exclusive pair (`stxp`/`stlxp`) stores two registers, Rt and Rt2;
    // its load twins (`ldxp`/`ldaxp`) keep bit 22 (L), so they are not read as
    // stores. The mask keeps the class bits and bit 15 (the release bit), and
    // drops the size, Rs, Rt2, Rn and Rt.
    if matches!(word & 0xFFE0_8000, 0xC820_0000 | 0xC820_8000) {
        return Some((rt, Some(((word >> 10) & 0x1F) as usize)));
    }
    // Compare-and-swap stores the new value in Rt (`cas`, in every size, with
    // or without acquire/release) or in the Rt pair (`casp`, 32- and 64-bit).
    // The compare value in Rs is only read. CASP keeps its size bits in the
    // mask so an `stxp` whose Rt2 is `xzr` cannot be read as a CASP.
    if matches!(word & 0x3FE0_7C00, 0x08A0_7C00 | 0x08E0_7C00) {
        return Some((rt, None));
    }
    if matches!(
        word & 0xFFE0_7C00,
        0x0820_7C00 | 0x0860_7C00 | 0x4820_7C00 | 0x4860_7C00
    ) {
        return Some((rt, Some(rt | 1)));
    }
    // The atomic read-modify-write stores (`swp`, `stadd`/`ldadd`,
    // `stclr`/`ldclr`, `steor`/`ldeor`, `stsmax`/`ldsmax`, `stsmin`/`ldsmin`,
    // `stumax`/`ldumax`, `stumin`/`ldumin`, `stset`/`ldset`) take their operand
    // from Rs (bits 20:16), not Rt: for `swp` Rs is the value written and Rt
    // the old value read back, and for the arithmetic forms the value written
    // includes Rs. The mask keeps the class bits and bit 11:10, so both the
    // store-only `st*` and the returning `ld*` spellings are read, in every
    // size. The opc field (15:12) is checked to be one of the LSE opcodes
    // (0..=8): the 64-byte store class shares the class bits but its opcode
    // field is 9, A, B (or D for `ld64b`), and is read by
    // `block_store_sources` instead. The plain load/store register-offset forms
    // have a nonzero option/shift in bits 14:10 and do not match.
    if word & 0x3F20_0C00 == 0x3820_0000 && matches!((word >> 12) & 0xF, 0..=8) {
        return Some((((word >> 16) & 0x1F) as usize, None));
    }
    // The unprivileged atomic read-modify-write stores (`ldtadd`/`ldtclr`/
    // `ldtset`/`swpt`, and the `stt*` aliases) take their stored value from
    // Rs (bits 20:16); the returning forms also write Rt, which `effect`
    // names. The class mask and opcode field are the same as above.
    if word & 0xBF20_0000 == 0x1920_0000
        && matches!((word >> 10) & 0x3F, 0x01 | 0x05 | 0x0D | 0x21)
    {
        return Some((((word >> 16) & 0x1F) as usize, None));
    }
    // The store half of the ordered, acquire and release pair forms (`stilp`
    // and `stlp`, FEAT_LRCPC3/FEAT_LSCP): the same mask selects the class, a
    // clear bit 22 selects a store, and Rt (bits 4:0) and Rt2 (bits 20:16)
    // are the two stored registers.
    if word & 0xBFA0_8C00 == 0x9900_0800 && word & 0x0040_0000 == 0 {
        return Some((
            (word & 0x1F) as usize,
            Some(((word >> 16) & 0x1F) as usize),
        ));
    }
    // The memory-set forms (`setp`/`setm`/`sete`, `setgp`/`setgm`/`setge`
    // and their option variants, FEAT_MOPS) store the least significant byte
    // of Rs (bits 20:16), their third operand. A memory-copy form stores bytes
    // read from memory, not a general register, so it is not read as a
    // register store source.
    if word & 0xFB20_0C00 == 0x1900_0400 && (word >> 22) & 3 == 3 {
        return Some((((word >> 16) & 0x1F) as usize, None));
    }
    // The unprivileged release stores (`stlur`/`stlurb`/`stlurh`, FEAT_LRCPC)
    // name their source in bits 4:0 like the unscaled store. The mask keeps the
    // load/store bit (22), so their acquire twins `ldapur`/`ldapurb`/`ldapurh`
    // are not read as stores.
    if word & 0x3FE0_0C00 == 0x1900_0000 {
        return Some((rt, None));
    }
    // `stp Wt, Wt2, [Xn, …]` in the 64-bit and the 32-bit size — no-allocate,
    // signed offset, pre- and post-index. The addressing mode lives in bits
    // 24:23, so the mask keeps bits 29:25 and the L bit (22), which separates a
    // store pair from a load pair, and drops the size (31:30).
    if word & 0x3E40_0000 == 0x2800_0000 {
        return Some((rt, Some(((word >> 10) & 0x1F) as usize)));
    }
    None
}

/// The general register a move into a SIMD/FP register reads: `fmov`
/// (general), `ins (general)`, `dup (general)` and the SVE scalar
/// `dup`/`insr`. A vector register is not followed by the copy pass, so a
/// move of a named register there is refused before it can reach a SIMD store
/// the scan cannot read. The destination is bits 4:0 where these forms have
/// it; the source is Rn (bits 9:5) in every one of them.
fn vector_copy_source(word: u32) -> Option<(usize, &'static str)> {
    let source = ((word >> 5) & 0x1F) as usize;
    // FMOV Sd, Wn / Dd, Xn / Vd.D[1], Xn: the scalar general-to-FP moves.
    if word & 0xFFFF_FC00 == 0x1E27_0000
        || word & 0xFFFF_FC00 == 0x9E67_0000
        || word & 0xFFFF_FC00 == 0x9EAF_0000
    {
        return Some((source, "fmov"));
    }
    // INS (general): `mov vN.d[1], xM` and the narrower element moves.
    if word & 0xFFE0_FC00 == 0x4E00_1C00 {
        return Some((source, "ins"));
    }
    // DUP (general): `dup vN.2d, xM` and the narrower widths, Q=0 or Q=1.
    if word & 0xBFE0_FC00 == 0x0E00_0C00 {
        return Some((source, "dup"));
    }
    // SVE DUP (scalar) and INSR (scalar): `mov zN.d, xM`, `insr zN.d, xM`.
    if word & 0xFF3F_FC00 == 0x0520_3800 {
        return Some((source, "dup (SVE)"));
    }
    if word & 0xFF3F_FC00 == 0x0524_3800 {
        return Some((source, "insr (SVE)"));
    }
    None
}

/// The general register a move into ZT0 reads: `movt zt0[...], Xt` (SME2,
/// direction 2). ZT0 is not followed by the copy pass, so a move of a named
/// register there is refused before a later `movt Xt, zt0[...]` can return
/// it to a general register. The source is bits 4:0.
fn zt0_copy_source(word: u32) -> Option<usize> {
    if word & 0xFFFC_8FE0 == 0xC04C_03E0 && (word >> 16) & 3 == 2 {
        return Some((word & 0x1F) as usize);
    }
    None
}

/// The registers a 64-byte store writes to memory: `st64b`, `st64bv` and
/// `st64bv0` store the eight registers starting at Rt (bits 4:0). Their load
/// twin `ld64b` has opcode 0xD in bits 15:12 where the stores have 0x9/0xA/0xB,
/// and `swp` has opcode 0x8, so the opcode field is checked too — the class
/// mask alone would read a `swp` as an eight-register block store.
/// `st64bv`/`st64bv0` name their status result in Rs (bits 20:16), which is
/// written rather than stored and is not a source.
fn block_store_sources(word: u32) -> Option<(usize, usize)> {
    if word & 0xFFE0_CC00 == 0xF820_8000 && matches!((word >> 12) & 0xF, 9..=11) {
        return Some(((word & 0x1F) as usize, 8));
    }
    None
}

/// The byte offset of a compare-and-branch (`cb<cc>` register, its immediate
/// form, and the 32-bit `cbb<cc>` byte and `cbh<cc>` halfword register forms,
/// FEAT_CMPBR), or `None` when `word` is not one. Bits 30:25 are fixed
/// `111010`; bit 31 selects the 64-bit register/immediate width, bit 24 the
/// immediate form, bits 23:21 one of the six allocated conditions (0..=3, 6,
/// 7), and bits 15:14 the register operand kind (`00` base, `10` `cbb`, `11`
/// `cbh`; `01` is undefined). In the immediate form bit 15 is the low bit of
/// the 6-bit immediate and bit 14 is zero. The `cbb` and `cbh` forms exist
/// only with `sf == 0` and have no immediate form. The target is a signed
/// 9-bit word offset in bits 13:5 (range -1024..+1020 bytes).
fn compare_branch_delta(word: u32) -> Option<i64> {
    if word & 0x7E00_0000 != 0x7400_0000 || !matches!((word >> 21) & 7, 0..=3 | 6 | 7) {
        return None;
    }
    let immediate = word & 0x0100_0000 != 0;
    let form = (word >> 14) & 3;
    if form == 1 || (immediate && form == 3) || (!immediate && form != 0 && word & 0x8000_0000 != 0)
    {
        return None;
    }
    let imm9 = (word >> 5) & 0x1FF;
    Some((((imm9 as i64) << 55) >> 55) * 4)
}

/// The target of a direct branch, as an instruction offset from the start of
/// the text, or `None` when `word` is not a branch. The encodings are the
/// A64 ones: `b`/`bl` (imm26 words), `b.cond`, `cbz`/`cbnz`, `tbz`/`tbnz` and
/// compare-and-branch (imm19/imm14/imm9 words, sign-extended). `br`/`blr`
/// name a register, so they carry no target and are not decoded here.
fn branch_target(word: u32, at: usize) -> Option<(i64, &'static str)> {
    if let Some(delta) = compare_branch_delta(word) {
        return Some((at as i64 + delta, "compare-and-branch"));
    }
    let signed = |value: u32, bits: u32| -> i64 {
        let shift = 64 - bits;
        ((value as i64) << shift) >> shift
    };
    let (delta, name) = match word & 0xFC00_0000 {
        0x1400_0000 => (signed(word & 0x03FF_FFFF, 26) * 4, "b"),
        0x9400_0000 => (signed(word & 0x03FF_FFFF, 26) * 4, "bl"),
        _ => match word & 0x7E00_0000 {
            0x3400_0000 => (signed((word >> 5) & 0x7FFFF, 19) * 4, "cbz/cbnz"),
            0x3600_0000 => (signed((word >> 5) & 0x3FFF, 14) * 4, "tbz/tbnz"),
            _ => match word & 0xFF00_0000 {
                0x5400_0000 => (signed((word >> 5) & 0x7FFFF, 19) * 4, "b.cond"),
                _ => return None,
            },
        },
    };
    Some((at as i64 + delta, name))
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
            data: vec![],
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

    #[test]
    fn a_system_register_access_in_the_text_is_refused() {
        // Encodings measured with `aarch64-linux-gnu-as`/`objdump`; the register
        // forms share the `0xD53`/`0xD51` 12-bit prefix, which is why the scan
        // is a mask and not a table of individual registers.
        for (word, name) in [
            (0xD53B_E040u32, "mrs"), // mrs x0, cntvct_el0
            (0xD53B_9D00, "mrs"),    // mrs x0, pmccntr_el0
            (0xD51B_E040, "msr"),    // msr cntvct_el0, x0
        ] {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&[BTI_C, word]),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect_err("a system-register access has no place in a cell");
            assert!(refused.starts_with(LFI_VERIFY), "{refused}");
            assert!(refused.contains(name), "{refused}");
        }
    }

    /// The system group is an allowlist: an EL1-only word the old two-prefix
    /// mask did not name is refused by its encoding class rather than admitted.
    /// `at s1e1r, x0` and `tlbi vmalle1` were measured with
    /// `aarch64-linux-gnu-as`; both pass the `0xD530`/`0xD510` masks.
    #[test]
    fn a_system_instruction_outside_the_allowed_classes_is_refused() {
        for (word, name) in [
            (0xD508_7800u32, "at s1e1r, x0"),
            (0xD508_871F, "tlbi vmalle1"),
            (0xD508_751F, "ic iallu"),
        ] {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&[BTI_C, word, 0xD65F03C0]),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect_err("an EL1-only system instruction has no place in a cell");
            assert!(refused.starts_with(LFI_VERIFY), "{name}: {refused}");
            assert!(
                refused.contains("system instruction"),
                "{name}: the refusal must say what class it refused: {refused}"
            );
            assert!(
                refused.contains(&format!("{word:#010x}")),
                "{name}: {refused}"
            );
        }
    }

    #[test]
    fn barriers_and_cache_maintenance_are_not_mistaken_for_system_registers() {
        // The four classes the scan allows inside the system group, every word
        // assembled with `aarch64-linux-gnu-as` and read back with `objdump`:
        // hints (`nop`, `paciasp`, `autiasp`, `esb`), barriers (`dsb`, `isb`),
        // the `msr`-immediate PSTATE write (`daifset`), and cache maintenance
        // (`dc cvau`, `ic ivau`). The executor emits several of these itself.
        for word in [
            0xD503201Fu32, // nop
            0xD503233F,    // paciasp
            0xD50323BF,    // autiasp
            0xD503221F,    // esb
            0xD5033F9F,    // dsb sy
            0xD5033FDF,    // isb
            0xD50342DF,    // msr daifset, #2
            0xD50B7B20,    // dc cvau, x0
            0xD50B7520,    // ic ivau, x0
        ] {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&[BTI_C, word, 0xD65F03C0]),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect("a barrier or cache op is not a system-register access");
        }
    }

    /// The branch-register group is an allowlist too. An indirect call and a
    /// return are the forms a cell carries; the exception return (`eret`) and
    /// the debug restore (`drps`) are refused by name, because both return from
    /// an exception a cell never took and are UNDEFINED at EL0. `br x0`,
    /// `blr x16` and `ret` were assembled with `aarch64-linux-gnu-as`; `eret`
    /// (`0xd69f03e0`) and `drps` (`0xd6bf03e0`) as `objdump` prints them.
    #[test]
    fn the_branch_register_group_admits_only_calls_and_returns() {
        for word in [0xD61F_0000u32, 0xD63F_0200, 0xD65F_03C0] {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&[BTI_C, word]),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            verify_cell(&cell(&doc), &VerifyOptions::default())
                .unwrap_or_else(|error| panic!("{word:#010x}: {error}"));
        }
        for (word, name) in [(0xD69F_03E0u32, "eret"), (0xD6BF_03E0, "drps")] {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&[BTI_C, word, 0xD65F03C0]),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect_err("an exception return has no place in a cell");
            assert!(refused.starts_with(LFI_VERIFY), "{name}: {refused}");
            assert!(
                refused.contains(&format!("`{name}`")),
                "{name}: the refusal must name the form: {refused}"
            );
        }
    }

    /// The register an indirect branch reads is the one address in this class
    /// the decode cannot see, so the two registers whose contents this tree
    /// *can* name are refused: `x21` holds the sandbox base L5 installs at
    /// entry, `x18` is the platform register. A branch through any other
    /// register stays admitted — `x16` is what a veneer's `blr x16` reads — so
    /// the check is a named bound, not a ban on indirect branches.
    #[test]
    fn an_indirect_branch_through_a_nameable_register_is_refused() {
        for (word, form, register) in [
            (0xD61F_02A0u32, "br", "x21"),
            (0xD63F_02A0, "blr", "x21"),
            (0xD65F_02A0, "ret", "x21"),
            (0xD61F_0240, "br", "x18"),
            (0xD63F_0240, "blr", "x18"),
        ] {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&[BTI_C, word, 0xD65F03C0]),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect_err("a branch through the arena base or platform register has no target");
            assert!(
                refused.starts_with(LFI_VERIFY),
                "{form} {register}: {refused}"
            );
            assert!(
                refused.contains(&format!("`{form} {register}`")),
                "{form} {register}: the refusal must name the form and register: {refused}"
            );
            assert!(
                refused.contains("an address this scan never admitted"),
                "{form} {register}: the refusal must say what it bounds: {refused}"
            );
        }
        // The same opcode through a register the tree says nothing about is
        // still admitted, so the bound cannot pass by refusing the class.
        for word in [0xD61F_0200u32, 0xD63F_0200, 0xD65F_03C0] {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&[BTI_C, word]),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            verify_cell(&cell(&doc), &VerifyOptions::default())
                .unwrap_or_else(|error| panic!("{word:#010x}: {error}"));
        }
    }

    /// A copy of a named register carries the same address, so the block's
    /// `mov` chains are followed: the bound is on what the register holds, not
    /// only on the number the branch word names. Encodings assembled with
    /// `aarch64-linux-gnu-as` (`mov x5, x21` = `0xaa1503e5`, `mov x6, x18` =
    /// `0xaa1203e6`, `mov x7, x5` = `0xaa0503e7`).
    #[test]
    fn an_indirect_branch_through_a_copied_register_is_refused() {
        for (words, form, origin) in [
            (vec![BTI_C, 0xAA15_03E5, 0xD61F_00A0], "br x5", "x21"),
            (vec![BTI_C, 0xAA12_03E6, 0xD63F_00C0], "blr x6", "x18"),
            (
                vec![BTI_C, 0xAA15_03E5, 0xAA05_03E7, 0xD65F_00E0],
                "ret x7",
                "x21",
            ),
        ] {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect_err("a branch through a copy of a named register has no target");
            assert!(refused.starts_with(LFI_VERIFY), "{form}: {refused}");
            assert!(
                refused.contains(&format!("`{form}`")),
                "{form}: the refusal must name the form and register: {refused}"
            );
            assert!(
                refused.contains(&format!("copied from {origin}")),
                "{form}: the refusal must say where the value came from: {refused}"
            );
        }
    }

    /// The other spellings of a register copy are followed too: the 32-bit
    /// `mov`, `orr` with a zero operand, an ADD/SUB whose immediate or zero
    /// register operand is zero, the full-width bitfield moves (which print as
    /// `lsl`/`lsr`/`asr #0`), the logical forms with the same register in both
    /// operands (`and`/`ands`/`orr xd, xn, xn`), the variable shifts by zero,
    /// `csel` with both sources the same register, `al`/`nv` conditional
    /// selects in all four operations (which copy the first source whatever
    /// the second is), a multiply-add/sub with a zero multiplicand (which
    /// copies its addend), and `extr`/`ror #0` (which copies the second
    /// source, whatever the first is). Each encoding is assembled with
    /// `aarch64-linux-gnu-as` and read back with `objdump`.
    #[test]
    fn a_copy_alias_is_followed_to_a_branch_and_a_store() {
        let aliases = [
            0x2A15_03E5,    // mov w5, w21
            0x2A1F_02A5,    // orr w5, w21, wzr
            0x0B1F_02A5,    // add w5, w21, wzr
            0x5300_7EA5,    // lsr w5, w21, #0
            0x0A15_02A5,    // and w5, w21, w21
            0x2A15_02A5,    // orr w5, w21, w21
            0x1ADF_22A5,    // lsl w5, w21, wzr
            0x1ADF_26A5,    // lsr w5, w21, wzr
            0x1A95_12A5,    // csel w5, w21, w21, ne
            0x1395_02A5,    // ror w5, w21, #0
            0x1395_0285,    // extr w5, w20, w21, #0
            0x1A94_E2A5,    // csel w5, w21, w20, al
            0x5A94_F6A5,    // csneg w5, w21, w20, nv
            0x1B1F_5685,    // madd w5, w20, wzr, w21
            0x1B14_57E5,    // madd w5, wzr, w20, w21
            0xAA1F_02A5,    // orr x5, x21, xzr
            0x9100_02A5,    // add x5, x21, #0
            0xB100_02A5,    // adds x5, x21, #0
            0xD100_02A5,    // sub x5, x21, #0
            0xF100_02A5,    // subs x5, x21, #0
            0x9140_02A5,    // add x5, x21, #0, lsl #12
            0x8B1F_02A5,    // add x5, x21, xzr
            0xCB1F_02A5,    // sub x5, x21, xzr
            0x8B1F_06A5,    // add x5, x21, xzr, lsl #1
            0x8B5F_0AA5,    // add x5, x21, xzr, lsr #2
            0xCB1F_16A5,    // sub x5, x21, xzr, lsl #5
            0x8B3F_62A5,    // add x5, x21, xzr, uxtx #0
            0x8B3F_6EA5,    // add x5, x21, xzr, uxtx #3
            0x8B15_03E5,    // add x5, xzr, x21
            0xD340_FEA5,    // lsr x5, x21, #0
            0x9340_FEA5,    // asr x5, x21, #0
            0x8A15_02A5,    // and x5, x21, x21
            0xEA15_02A5,    // ands x5, x21, x21
            0xAA15_02A5,    // orr x5, x21, x21
            0xAA1F_0EA5,    // orr x5, x21, xzr, lsl #3
            0xAADF_1EA5,    // orr x5, x21, xzr, ror #7
            0xCA1F_02A5,    // eor x5, x21, xzr
            0xCA1F_12A5,    // eor x5, x21, xzr, lsl #4
            0xCA15_03E5,    // eor x5, xzr, x21
            0x8A3F_02A5,    // bic x5, x21, xzr
            0xEA3F_02A5,    // bics x5, x21, xzr
            0x9ADF_22A5,    // lsl x5, x21, xzr
            0x9ADF_26A5,    // lsr x5, x21, xzr
            0x9ADF_2AA5,    // asr x5, x21, xzr
            0x9ADF_2EA5,    // ror x5, x21, xzr
            0x9A95_02A5,    // csel x5, x21, x21, eq
            0x93D5_02A5,    // ror x5, x21, #0
            0x93D5_0285,    // extr x5, x20, x21, #0
            0x9A94_E2A5,    // csel x5, x21, x20, al
            0x9A94_F2A5,    // csel x5, x21, x20, nv
            0x9A94_E6A5,    // csinc x5, x21, x20, al
            0x9A94_F6A5,    // csinc x5, x21, x20, nv
            0xDA94_E2A5,    // csinv x5, x21, x20, al
            0xDA94_F2A5,    // csinv x5, x21, x20, nv
            0xDA94_E6A5,    // csneg x5, x21, x20, al
            0xDA94_F6A5,    // csneg x5, x21, x20, nv
            0x9B1F_5685,    // madd x5, x20, xzr, x21
            0x9B14_57E5,    // madd x5, xzr, x20, x21
            0x9B1F_D685,    // msub x5, x20, xzr, x21
            0x9B14_D7E5,    // msub x5, xzr, x20, x21
            0x9B3F_5685,    // smaddl x5, w20, wzr, x21
            0x9B34_57E5,    // smaddl x5, wzr, w20, x21
            0x9B3F_D685,    // smsubl x5, w20, wzr, x21
            0x9BBF_5685,    // umaddl x5, w20, wzr, x21
            0x9BB4_57E5,    // umaddl x5, wzr, w20, x21
            0x9BBF_D685,    // umsubl x5, w20, wzr, x21
            0x9B1F_57E5,    // madd x5, xzr, xzr, x21
        ];
        for alias in aliases {
            // alias; br x5
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&[BTI_C, alias, 0xD61F_00A0]),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect_err("a copy alias of x21 must not reach an indirect branch");
            assert!(
                refused.contains("`br x5`") && refused.contains("copied from x21"),
                "{alias:#010x}: {refused}"
            );
            // alias; str x5, [x0]
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&[BTI_C, alias, 0xF900_0005]),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect_err("a copy alias of x21 must not reach a store");
            assert!(
                refused.contains("contains a store of x5"),
                "{alias:#010x}: {refused}"
            );
        }
    }

    /// Words that only look like a copy are not one: a nonzero immediate, a
    /// negation (`sub x5, xzr, x21`), an `and`/`orr` with a different second
    /// register, a nonzero shift of a nonzero source, an `orn` that computes
    /// all ones, an `and` with a zero source that computes zero, a `csel`
    /// with different sources, a conditional select that computes a different
    /// value (`csinc`/`csinv`), a zero-producing `eor`/`bic`, and a move of
    /// the zero register itself all leave the destination without a named
    /// origin, so the branch stays admitted.
    #[test]
    fn a_non_copy_arithmetic_is_not_read_as_a_copy() {
        for word in [
            0x9100_06A5u32, // add x5, x21, #1
            0xCB15_03E5,    // sub x5, xzr, x21 (neg)
            0xAA00_02A5,    // orr x5, x21, x0
            0xAA1F_03E5,    // mov x5, xzr
            0x8B15_07E5,    // add x5, xzr, x21, lsl #1
            0xCA15_07E5,    // eor x5, xzr, x21, lsl #1
            0xAA15_07E5,    // orr x5, xzr, x21, lsl #1
            0xAA3F_02A5,    // orn x5, x21, xzr (all ones)
            0x8A1F_02A5,    // and x5, x21, xzr (zero)
            0x8A14_02A5,    // and x5, x21, x20
            0xAA14_02A5,    // orr x5, x21, x20
            0x9AD4_22A5,    // lsl x5, x21, x20
            0x9A94_02A5,    // csel x5, x21, x20, eq
            0x93D5_06A5,    // ror x5, x21, #1
            0x93D4_02A5,    // extr x5, x21, x20, #0 (second source is x20)
            0x93D5_1285,    // extr x5, x20, x21, #4 (nonzero lsb)
            0xDA95_02A5,    // csinv x5, x21, x21, eq
            0x9A95_06A5,    // csinc x5, x21, x21, eq
            0xDA95_06A5,    // csneg x5, x21, x21, eq (prints as cneg)
            0x9A95_E3E5,    // csel x5, xzr, x21, al (zero source)
            0x9A95_F7E5,    // csinc x5, xzr, x21, nv (zero source)
            0x9B14_5685,    // madd x5, x20, x20, x21 (nonzero product)
            0x9B15_7E85,    // madd x5, x20, x21, xzr (zero addend)
            0x9B5F_7E85,    // smulh x5, x20, xzr (high half is zero)
            0x9BDF_7E85,    // umulh x5, x20, xzr (high half is zero)
            0x8A35_02A5,    // bic x5, x21, x21 (zero)
            0xCA15_02A5,    // eor x5, x21, x21 (zero)
        ] {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&[BTI_C, word, 0xD61F_00A0]),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            verify_cell(&cell(&doc), &VerifyOptions::default())
                .unwrap_or_else(|error| panic!("{word:#010x}: {error}"));
        }
    }

    /// A spill is the other way a copied value outlives the register it was
    /// copied into, so the pass tracks the `sp`-relative slots a `str` writes
    /// and the `ldr` that reads one back. Both addressing forms a register
    /// allocator spills with are decoded: the unsigned offset (`str`/`ldr`
    /// `[sp, #imm]`) and the unscaled `stur`/`ldur`.
    #[test]
    fn a_spilled_copy_of_the_arena_base_is_refused() {
        for words in [
            // mov x5, x21; str x5, [sp, #16]; ldr x9, [sp, #16]; br x9
            vec![BTI_C, 0xAA15_03E5, 0xF900_0BE5, 0xF940_0BE9, 0xD61F_0120],
            // mov x5, x21; stur x5, [sp, #-8]; ldur x9, [sp, #-8]; br x9
            vec![BTI_C, 0xAA15_03E5, 0xF81F_83E5, 0xF85F_83E9, 0xD61F_0120],
        ] {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect_err("a spill does not launder a copy of the arena base");
            assert!(refused.contains("`br x9`"), "{refused}");
            assert!(refused.contains("copied from x21"), "{refused}");
        }
    }

    /// A direct spill of x18/x21 has not gone through a `mov`, and the `sp`
    /// slot is the one store the scan allows, so the slot itself must carry
    /// the named origin for a later load to recover.
    #[test]
    fn a_direct_spill_of_the_arena_base_is_refused() {
        for (label, words, branch) in [
            (
                "str x21",
                // str x21, [sp, #16]; ldr x10, [sp, #16]; br x10
                vec![BTI_C, 0xF900_0BF5, 0xF940_0BEA, 0xD61F_0140],
                "`br x10`",
            ),
            (
                "str x18",
                // str x18, [sp, #16]; ldr x11, [sp, #16]; br x11
                vec![BTI_C, 0xF900_0BF2, 0xF940_0BEB, 0xD61F_0160],
                "`br x11`",
            ),
            (
                "stur x21 through a moved sp",
                // stur x21, [sp, #16]; mov x9, sp; ldr x10, [x9, #16]; br x10
                vec![BTI_C, 0xF801_03F5, 0x9100_03E9, 0xF940_092A, 0xD61F_0140],
                "`br x10`",
            ),
        ] {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect_err("a direct spill does not launder the arena base");
            assert!(refused.contains(branch), "{label}: {refused}");
            assert!(refused.contains("copied from"), "{label}: {refused}");
        }
    }

    /// The slot table is keyed by the offset it was written at, so a reload
    /// from a *different* slot is not attributed the value stored in another
    /// one: `mov x5, x21; str x5, [sp, #16]; ldr x9, [sp, #8]; br x9`.
    #[test]
    fn a_reload_from_another_slot_is_not_attributed() {
        let words = vec![BTI_C, 0xAA15_03E5, 0xF900_0BE5, 0xF940_07E9, 0xD61F_0120];
        let doc = avce(
            "aarch64",
            vec![AvceFn {
                name: "main".to_string(),
                body: padded_body(&words),
                relocs: Vec::new(),
            }],
            vec![],
        );
        verify_cell(&cell(&doc), &VerifyOptions::default())
            .expect("a load from a slot nothing was stored in has no provenance");
    }

    /// `sp` is the base every slot is named against, so a word that moves it
    /// by a known amount shifts every tracked offset with it instead of
    /// dropping the slot: the spill is still at its new `sp`-relative offset.
    #[test]
    fn a_moved_stack_pointer_ends_the_tracked_slots() {
        let refused_cases = [
            (
                "add sp shifts the spill",
                // mov x5, x21; str x5, [sp, #16]; add sp, sp, #16;
                // ldr x9, [sp]; br x9
                vec![
                    BTI_C,
                    0xAA15_03E5,
                    0xF900_0BE5,
                    0x9100_43FF,
                    0xF940_03E9,
                    0xD61F_0120,
                ],
            ),
            (
                "sub sp shifts the spill",
                // mov x5, x21; str x5, [sp, #16]; sub sp, sp, #16;
                // ldr x9, [sp, #32]; br x9
                vec![
                    BTI_C,
                    0xAA15_03E5,
                    0xF900_0BE5,
                    0xD100_43FF,
                    0xF940_13E9,
                    0xD61F_0120,
                ],
            ),
            (
                "pre-index load shifts the spill",
                // str x21, [sp]; ldr x0, [sp, #8]!; ldur x9, [sp, #-8]; br x9
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0xF840_8FE0,
                    0xF85F_83E9,
                    0xD61F_0120,
                ],
            ),
            (
                "post-index narrow store shifts the spill",
                // mov x5, x21; str x5, [sp, #16]; str w0, [sp], #16;
                // ldr x9, [sp]; br x9
                vec![
                    BTI_C,
                    0xAA15_03E5,
                    0xF900_0BE5,
                    0xB801_07E0,
                    0xF940_03E9,
                    0xD61F_0120,
                ],
            ),
            (
                "post-index pair load shifts the spill",
                // mov x5, x21; str x5, [sp, #16]; ldp x9, x10, [sp], #16;
                // ldr x11, [sp]; br x11
                vec![
                    BTI_C,
                    0xAA15_03E5,
                    0xF900_0BE5,
                    0xA8C1_2BE9,
                    0xF940_03EB,
                    0xD61F_0160,
                ],
            ),
            (
                "post-index single load shifts the spill",
                // mov x5, x21; str x5, [sp, #16]; ldr x0, [sp], #16;
                // ldr x9, [sp]; br x9
                vec![
                    BTI_C,
                    0xAA15_03E5,
                    0xF900_0BE5,
                    0xF841_07E0,
                    0xF940_03E9,
                    0xD61F_0120,
                ],
            ),
            (
                "pre-index vector load shifts the spill",
                // mov x5, x21; str x5, [sp, #16]; ldr q0, [sp, #32]!;
                // ldur x9, [sp, #-16]; br x9
                vec![
                    BTI_C,
                    0xAA15_03E5,
                    0xF900_0BE5,
                    0x3CC2_0FE0,
                    0xF85F_03E9,
                    0xD61F_0120,
                ],
            ),
            (
                "pre-index vector store shifts the spill",
                // mov x5, x21; str x5, [sp, #32]; str q0, [sp, #16]!;
                // ldr x9, [sp, #16]; br x9
                vec![
                    BTI_C,
                    0xAA15_03E5,
                    0xF900_13E5,
                    0x3C81_0FE0,
                    0xF940_0BE9,
                    0xD61F_0120,
                ],
            ),
        ];
        for (label, words) in refused_cases {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = match verify_cell(&cell(&doc), &VerifyOptions::default()) {
                Ok(_) => panic!("{label}: a moved sp must shift the tracked slot"),
                Err(error) => error,
            };
            assert!(refused.contains("`br x9`") || refused.contains("`br x11`"), "{label}: {refused}");
            assert!(refused.contains("copied from x21"), "{label}: {refused}");
        }

        let admitted_cases = [
            (
                "load from the new sp offset that does not name the spill",
                // mov x5, x21; str x5, [sp, #16]; add sp, sp, #16;
                // ldr x9, [sp, #16]; br x9
                vec![
                    BTI_C,
                    0xAA15_03E5,
                    0xF900_0BE5,
                    0x9100_43FF,
                    0xF940_0BE9,
                    0xD61F_0120,
                ],
            ),
            (
                "moved sp without a spill",
                // add sp, sp, #16; ldr x9, [sp]; br x9
                vec![BTI_C, 0x9100_43FF, 0xF940_03E9, 0xD61F_0120],
            ),
        ];
        for (label, words) in admitted_cases {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            verify_cell(&cell(&doc), &VerifyOptions::default())
                .unwrap_or_else(|error| panic!("{label}: {error}"));
        }
    }

    /// A store through a base other than `sp` could name the same bytes by an
    /// address the pass cannot follow, so it ends every tracked slot: the
    /// spilled copy followed by an unrelated store and a reload through `sp` is
    /// admitted. The unrelated store carries no provenance, so the store rule
    /// above does not refuse it — what ends the slot is that it could have
    /// written those bytes.
    #[test]
    fn a_store_through_another_base_ends_the_tracked_slots() {
        // mov x5, x21; str x5, [sp, #16]; str x0, [x0]; ldr x9, [sp, #16]; br x9
        let words = vec![
            BTI_C,
            0xAA15_03E5,
            0xF900_0BE5,
            0xF900_0000,
            0xF940_0BE9,
            0xD61F_0120,
        ];
        let doc = avce(
            "aarch64",
            vec![AvceFn {
                name: "main".to_string(),
                body: padded_body(&words),
                relocs: Vec::new(),
            }],
            vec![],
        );
        verify_cell(&cell(&doc), &VerifyOptions::default())
            .expect("an unattributable store clears what the pass knew");
    }

    /// A store through a frame-derived base or a store pair names the slots
    /// it writes: it ends those slots and leaves the other tracked slots
    /// alive, instead of clearing the whole table.
    #[test]
    fn a_store_through_a_frame_base_touches_only_its_slot() {
        let refused_cases = [
            (
                "str through a moved sp",
                // mov x5, x21; str x5, [sp, #24]; mov x9, sp; str x0, [x9];
                // ldr x10, [sp, #24]; br x10
                vec![
                    BTI_C,
                    0xAA15_03E5,
                    0xF900_0FE5,
                    0x9100_03E9,
                    0xF900_0120,
                    0xF940_0FEA,
                    0xD61F_0140,
                ],
            ),
            (
                "stp through sp",
                // mov x5, x21; str x5, [sp, #24]; stp x0, x1, [sp];
                // ldr x10, [sp, #24]; br x10
                vec![
                    BTI_C,
                    0xAA15_03E5,
                    0xF900_0FE5,
                    0xA900_07E0,
                    0xF940_0FEA,
                    0xD61F_0140,
                ],
            ),
            (
                "post-index store keeps the updated base",
                // mov x5, x21; str x5, [sp, #16]; mov x9, sp;
                // str x0, [x9], #16; ldr x10, [x9]; br x10
                vec![
                    BTI_C,
                    0xAA15_03E5,
                    0xF900_0BE5,
                    0x9100_03E9,
                    0xF801_0520,
                    0xF940_012A,
                    0xD61F_0140,
                ],
            ),
        ];
        for (label, words) in refused_cases {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect_err("a store must not clear an unrelated tracked slot");
            assert!(refused.contains("`br x10`"), "{label}: {refused}");
            assert!(refused.contains("copied from x21"), "{label}: {refused}");
        }

        for (label, words) in [
            (
                "str overwrites its own slot",
                // mov x5, x21; str x5, [sp, #24]; mov x9, sp;
                // str x0, [x9, #24]; ldr x10, [sp, #24]; br x10
                vec![
                    BTI_C,
                    0xAA15_03E5,
                    0xF900_0FE5,
                    0x9100_03E9,
                    0xF900_0D20,
                    0xF940_0FEA,
                    0xD61F_0140,
                ],
            ),
            (
                "stp overwrites both of its slots",
                // mov x5, x21; str x5, [sp, #24]; stp x0, x1, [sp, #16];
                // ldr x10, [sp, #24]; br x10
                vec![
                    BTI_C,
                    0xAA15_03E5,
                    0xF900_0FE5,
                    0xA901_07E0,
                    0xF940_0FEA,
                    0xD61F_0140,
                ],
            ),
        ] {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            verify_cell(&cell(&doc), &VerifyOptions::default()).expect(label);
        }
    }

    /// A register that holds `sp` names the same stack slot as `sp` itself,
    /// so moving the stack pointer into another register does not launder a
    /// spilled copy of the arena base.
    #[test]
    fn a_copy_of_the_stack_pointer_does_not_launder_a_spill() {
        // mov x5, x21; str x5, [sp, #16]; mov x9, sp; ldr x10, [x9, #16]; br x10
        let words = vec![
            BTI_C,
            0xAA15_03E5,
            0xF900_0BE5,
            0x9100_03E9,
            0xF940_092A,
            0xD61F_0140,
        ];
        let doc = avce(
            "aarch64",
            vec![AvceFn {
                name: "main".to_string(),
                body: padded_body(&words),
                relocs: Vec::new(),
            }],
            vec![],
        );
        let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
            .expect_err("a moved stack pointer must still name the spilled slot");
        assert!(refused.contains("`br x10`"), "{refused}");
        assert!(refused.contains("copied from x21"), "{refused}");
    }

    /// The frame-derived base carries an offset too: `add x9, sp, #16` names
    /// the slot at 16 when the load has a zero offset, and `sub` names a
    /// negative one. Both reload the spilled arena base and are refused.
    #[test]
    fn an_offset_copy_of_the_stack_pointer_names_the_spilled_slot() {
        for words in [
            // mov x5, x21; str x5, [sp, #16]; add x9, sp, #16; ldr x10, [x9]; br x10
            vec![
                BTI_C,
                0xAA15_03E5,
                0xF900_0BE5,
                0x9100_43E9,
                0xF940_012A,
                0xD61F_0140,
            ],
            // mov x5, x21; str x5, [sp, #16]; sub x9, sp, #16; ldr x10, [x9, #32]; br x10
            vec![
                BTI_C,
                0xAA15_03E5,
                0xF900_0BE5,
                0xD100_43E9,
                0xF940_112A,
                0xD61F_0140,
            ],
        ] {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect_err("an offset stack base must name the spilled slot");
            assert!(refused.contains("copied from x21"), "{refused}");
        }
    }

    /// A 64-bit `ldp` pair load reads two adjacent 8-byte slots, so it can read
    /// back a value spilled with a single `str` — in either half.
    #[test]
    fn a_pair_load_reads_the_spilled_slot_back() {
        for words in [
            // mov x5, x21; str x5, [sp, #16]; ldp x9, x10, [sp, #16]; br x9
            vec![BTI_C, 0xAA15_03E5, 0xF900_0BE5, 0xA941_2BE9, 0xD61F_0120],
            // mov x5, x21; str x5, [sp, #24]; ldp x9, x10, [sp, #16]; br x10
            vec![BTI_C, 0xAA15_03E5, 0xF900_0FE5, 0xA941_2BE9, 0xD61F_0140],
        ] {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect_err("a pair load must read the spilled slot it overlaps");
            assert!(refused.contains("copied from x21"), "{refused}");
        }
    }

    /// Pre- and post-index loads through a frame-derived base write the base
    /// back, but they still read the slot at the effective address: the
    /// post-index form reads before the update and the pre-index form after
    /// it. Both single and pair loads are followed.
    #[test]
    fn indexed_loads_through_a_frame_base_name_the_spilled_slot() {
        for words in [
            // mov x5, x21; str x5, [sp, #16]; mov x9, sp; ldr x10, [x9, #16]!; br x10
            vec![
                BTI_C,
                0xAA15_03E5,
                0xF900_0BE5,
                0x9100_03E9,
                0xF841_0D2A,
                0xD61F_0140,
            ],
            // mov x5, x21; str x5, [sp, #16]; add x9, sp, #16; ldr x10, [x9], #8; br x10
            vec![
                BTI_C,
                0xAA15_03E5,
                0xF900_0BE5,
                0x9100_43E9,
                0xF840_852A,
                0xD61F_0140,
            ],
            // mov x5, x21; str x5, [sp, #16]; ldp x9, x10, [sp, #16]!; br x9
            vec![
                BTI_C,
                0xAA15_03E5,
                0xF900_0BE5,
                0xA9C1_2BE9,
                0xD61F_0120,
            ],
            // mov x5, x21; str x5, [sp, #16]; add x9, sp, #16;
            // ldp x10, x11, [x9], #16; br x10
            vec![
                BTI_C,
                0xAA15_03E5,
                0xF900_0BE5,
                0x9100_43E9,
                0xA8C1_2D2A,
                0xD61F_0140,
            ],
        ] {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect_err("an indexed frame load must name the spilled slot");
            assert!(refused.contains("copied from x21"), "{refused}");
        }
    }

    /// A register offset of `xzr` is the zero offset whatever the option or
    /// shift: the form reads the same tracked slot as the immediate zero
    /// offset, both through `sp` and through a frame-derived base.
    #[test]
    fn a_zero_register_offset_load_names_the_spilled_slot() {
        for words in [
            // mov x5, x21; str x5, [sp]; ldr x10, [sp, xzr]; br x10
            vec![
                BTI_C,
                0xAA15_03E5,
                0xF900_03E5,
                0xF87F_6BEA,
                0xD61F_0140,
            ],
            // str x21, [sp, xzr]; ldr x10, [sp]; br x10
            vec![BTI_C, 0xF83F_6BF5, 0xF940_03EA, 0xD61F_0140],
            // mov x5, x21; str x5, [sp, #16]; add x9, sp, #16;
            // ldr x10, [x9, xzr]; br x10
            vec![
                BTI_C,
                0xAA15_03E5,
                0xF900_0BE5,
                0x9100_43E9,
                0xF87F_692A,
                0xD61F_0140,
            ],
        ] {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect_err("a zero register offset must name the spilled slot");
            assert!(refused.contains("`br x10`"), "{refused}");
            assert!(refused.contains("copied from x21"), "{refused}");
        }

        // The same zero offset does not attribute a different spilled slot.
        // mov x5, x21; str x5, [sp, #16]; ldr x10, [sp, xzr]; br x10
        let other_slot = vec![
            BTI_C,
            0xAA15_03E5,
            0xF900_0BE5,
            0xF87F_6BEA,
            0xD61F_0140,
        ];
        let doc = avce(
            "aarch64",
            vec![AvceFn {
                name: "main".to_string(),
                body: padded_body(&other_slot),
                relocs: Vec::new(),
            }],
            vec![],
        );
        verify_cell(&cell(&doc), &VerifyOptions::default())
            .expect("a zero offset reads slot zero, not a different slot");
    }

    /// A 64-bit exclusive, ordered or acquire load has no offset: it reads
    /// the tracked slot at the base itself. When that base is `sp` or a
    /// frame-derived copy of it, the loaded value keeps the provenance the
    /// slot holds instead of laundering a spilled x18/x21 into a branch.
    #[test]
    fn an_exclusive_or_ordered_load_reads_the_spilled_slot() {
        let refused_cases = [
            (
                "ldxr from sp",
                // mov x5, x21; str x5, [sp]; ldxr x10, [sp]; br x10
                vec![BTI_C, 0xAA15_03E5, 0xF900_03E5, 0xC85F_7FEA, 0xD61F_0140],
                "`br x10`",
            ),
            (
                "ldaxr from sp",
                // mov x5, x21; str x5, [sp]; ldaxr x10, [sp]; br x10
                vec![BTI_C, 0xAA15_03E5, 0xF900_03E5, 0xC85F_FFEA, 0xD61F_0140],
                "`br x10`",
            ),
            (
                "ldar from sp",
                // mov x5, x21; str x5, [sp]; ldar x10, [sp]; br x10
                vec![BTI_C, 0xAA15_03E5, 0xF900_03E5, 0xC8DF_FFEA, 0xD61F_0140],
                "`br x10`",
            ),
            (
                "ldlar from sp",
                // mov x5, x21; str x5, [sp]; ldlar x10, [sp]; br x10
                vec![BTI_C, 0xAA15_03E5, 0xF900_03E5, 0xC8DF_7FEA, 0xD61F_0140],
                "`br x10`",
            ),
            (
                "ldapr from sp",
                // mov x5, x21; str x5, [sp]; ldapr x10, [sp]; br x10
                vec![BTI_C, 0xAA15_03E5, 0xF900_03E5, 0xF8BF_C3EA, 0xD61F_0140],
                "`br x10`",
            ),
            (
                "ldxr through a moved sp",
                // mov x5, x21; str x5, [sp, #16]; add x9, sp, #16;
                // ldxr x10, [x9]; br x10
                vec![
                    BTI_C,
                    0xAA15_03E5,
                    0xF900_0BE5,
                    0x9100_43E9,
                    0xC85F_7D2A,
                    0xD61F_0140,
                ],
                "`br x10`",
            ),
            (
                "ldapr through a moved sp",
                // mov x5, x21; str x5, [sp, #16]; add x9, sp, #16;
                // ldapr x10, [x9]; br x10
                vec![
                    BTI_C,
                    0xAA15_03E5,
                    0xF900_0BE5,
                    0x9100_43E9,
                    0xF8BF_C12A,
                    0xD61F_0140,
                ],
                "`br x10`",
            ),
            (
                "ldxp first register",
                // mov x5, x21; str x5, [sp]; ldxp x10, x11, [sp]; br x10
                vec![BTI_C, 0xAA15_03E5, 0xF900_03E5, 0xC87F_2FEA, 0xD61F_0140],
                "`br x10`",
            ),
            (
                "ldxp second register",
                // mov x5, x21; str x5, [sp, #8]; ldxp x10, x11, [sp]; br x11
                vec![BTI_C, 0xAA15_03E5, 0xF900_07E5, 0xC87F_2FEA, 0xD61F_0160],
                "`br x11`",
            ),
            (
                "ldaxp first register",
                // mov x5, x21; str x5, [sp]; ldaxp x10, x11, [sp]; br x10
                vec![BTI_C, 0xAA15_03E5, 0xF900_03E5, 0xC87F_AFEA, 0xD61F_0140],
                "`br x10`",
            ),
        ];
        for (label, words, branch) in refused_cases {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect_err("an exclusive or ordered load must name the spilled slot");
            assert!(refused.contains(branch), "{label}: {refused}");
            assert!(refused.contains("copied from x21"), "{label}: {refused}");
        }

        let admitted_cases = [
            (
                "ldxr from a different slot",
                // mov x5, x21; str x5, [sp, #16]; ldxr x10, [sp]; br x10
                vec![BTI_C, 0xAA15_03E5, 0xF900_0BE5, 0xC85F_7FEA, 0xD61F_0140],
            ),
            (
                "32-bit ldxr",
                // mov x5, x21; str x5, [sp]; ldxr w10, [sp]; br x10
                vec![BTI_C, 0xAA15_03E5, 0xF900_03E5, 0x885F_7FEA, 0xD61F_0140],
            ),
            (
                "ldxp second register from an empty slot",
                // mov x5, x21; str x5, [sp]; ldxp x10, x11, [sp]; br x11
                vec![BTI_C, 0xAA15_03E5, 0xF900_03E5, 0xC87F_2FEA, 0xD61F_0160],
            ),
            (
                "ldxp first register from an empty slot",
                // mov x5, x21; str x5, [sp, #8]; ldxp x10, x11, [sp]; br x10
                vec![BTI_C, 0xAA15_03E5, 0xF900_07E5, 0xC87F_2FEA, 0xD61F_0140],
            ),
        ];
        for (label, words) in admitted_cases {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            verify_cell(&cell(&doc), &VerifyOptions::default())
                .unwrap_or_else(|error| panic!("{label}: {error}"));
        }
    }

    /// The 64-bit unprivileged acquire load `ldapur` reads `[base, #simm9]`
    /// with no write-back, so through `sp` or a frame-derived base it must
    /// attribute the tracked slot instead of hiding a spilled x18/x21.
    #[test]
    fn an_unprivileged_acquire_load_reads_the_spilled_slot() {
        let refused_cases = [
            (
                "ldapur from sp",
                // str x21, [sp]; ldapur x10, [sp]; br x10
                vec![BTI_C, 0xF900_03F5, 0xD940_03EA, 0xD61F_0140],
            ),
            (
                "ldapur with offset from sp",
                // str x21, [sp, #8]; ldapur x10, [sp, #8]; br x10
                vec![BTI_C, 0xF900_07F5, 0xD940_83EA, 0xD61F_0140],
            ),
            (
                "ldapur through a frame base",
                // str x21, [sp, #16]; add x9, sp, #16; ldapur x10, [x9];
                // br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0x9100_43E9,
                    0xD940_012A,
                    0xD61F_0140,
                ],
            ),
            (
                "ldapur with a negative offset through a frame base",
                // str x21, [sp]; add x9, sp, #8; ldapur x10, [x9, #-8];
                // br x10
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0x9100_23E9,
                    0xD95F_812A,
                    0xD61F_0140,
                ],
            ),
        ];
        for (label, words) in refused_cases {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect_err("an unprivileged acquire load must name the spilled slot");
            assert!(refused.contains("`br x10`"), "{label}: {refused}");
            assert!(refused.contains("copied from x21"), "{label}: {refused}");
        }

        let admitted_cases = [
            (
                "32-bit ldapur",
                // str x21, [sp]; ldapur w10, [sp]; br x10
                vec![BTI_C, 0xF900_03F5, 0x9940_03EA, 0xD61F_0140],
            ),
            (
                "signed-byte ldapur",
                // str x21, [sp]; ldapursb x10, [sp]; br x10
                vec![BTI_C, 0xF900_03F5, 0x1980_03EA, 0xD61F_0140],
            ),
            (
                "ldapur from a different slot",
                // str x21, [sp, #16]; ldapur x10, [sp]; br x10
                vec![BTI_C, 0xF900_0BF5, 0xD940_03EA, 0xD61F_0140],
            ),
        ];
        for (label, words) in admitted_cases {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            verify_cell(&cell(&doc), &VerifyOptions::default())
                .unwrap_or_else(|error| panic!("{label}: {error}"));
        }
    }

    /// The 64-bit ordered and acquire pair loads (`ldiapp`/`ldapp`/`ldap`)
    /// read two consecutive slots from the base. Through `sp` or a
    /// frame-derived base they must attribute both tracked slots instead of
    /// hiding a spilled x18/x21.
    #[test]
    fn an_ordered_pair_load_reads_the_spilled_slot() {
        let refused_cases = [
            (
                "ldiapp first register",
                // str x21, [sp]; ldiapp x10, x11, [sp]; br x10
                vec![BTI_C, 0xF900_03F5, 0xD94B_1BEA, 0xD61F_0140],
            ),
            (
                "ldiapp second register",
                // str x21, [sp, #8]; ldiapp x10, x11, [sp], #16; br x11
                vec![BTI_C, 0xF900_07F5, 0xD94B_0BEA, 0xD61F_0160],
            ),
            (
                "ldiapp through a frame base",
                // str x21, [sp, #16]; add x9, sp, #16;
                // ldiapp x10, x11, [x9]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0x9100_43E9,
                    0xD94B_192A,
                    0xD61F_0140,
                ],
            ),
            (
                "ldapp from sp",
                // str x21, [sp]; ldapp x10, x11, [sp]; br x10
                vec![BTI_C, 0xF900_03F5, 0xD94B_7BEA, 0xD61F_0140],
            ),
        ];
        for (label, words) in refused_cases {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect_err("an ordered pair load must name the spilled slot");
            assert!(refused.contains("copied from x21"), "{label}: {refused}");
        }

        let admitted_cases = [
            (
                "32-bit ldiapp",
                // str x21, [sp]; ldiapp w10, w11, [sp], #8; br x10
                vec![BTI_C, 0xF900_03F5, 0x994B_0BEA, 0xD61F_0140],
            ),
            (
                "ldiapp from a different slot",
                // str x21, [sp, #16]; ldiapp x10, x11, [sp], #16; br x10
                vec![BTI_C, 0xF900_0BF5, 0xD94B_0BEA, 0xD61F_0140],
            ),
        ];
        for (label, words) in admitted_cases {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            verify_cell(&cell(&doc), &VerifyOptions::default())
                .unwrap_or_else(|error| panic!("{label}: {error}"));
        }
    }

    /// The ordered pair stores (`stilp`/`stlp`) clear only the bytes they
    /// store. A spill just outside that range must still refuse a later
    /// branch through it, while a store that covers the spill clears it.
    #[test]
    fn a_pair_store_clears_only_its_own_slot() {
        let refused_cases = [
            (
                "stilp below the spill",
                // str x21, [sp, #16]; stilp x0, x1, [sp];
                // ldr x10, [sp, #16]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0xD901_1BE0,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "stlp below the spill",
                // str x21, [sp, #16]; stlp x0, x1, [sp];
                // ldr x10, [sp, #16]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0xD901_5BE0,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "stilp through a frame base below the spill",
                // str x21, [sp, #16]; add x9, sp, #16;
                // stilp x0, x1, [x9, #-16]!; ldr x10, [sp, #16]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0x9100_43E9,
                    0xD901_0920,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "32-bit stilp below the spill",
                // str x21, [sp, #16]; stilp w0, w1, [sp];
                // ldr x10, [sp, #16]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0x9901_1BE0,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
        ];
        for (label, words) in refused_cases {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect_err("an ordered pair store must not clear an unrelated tracked slot");
            assert!(refused.contains("`br x10`"), "{label}: {refused}");
            assert!(refused.contains("copied from x21"), "{label}: {refused}");
        }

        let admitted_cases = [
            (
                "stilp overwrites the spill",
                // str x21, [sp]; stilp x0, x1, [sp];
                // ldr x10, [sp]; br x10
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0xD901_1BE0,
                    0xF940_03EA,
                    0xD61F_0140,
                ],
            ),
            (
                "stlp overwrites the spill",
                // str x21, [sp]; stlp x0, x1, [sp];
                // ldr x10, [sp]; br x10
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0xD901_5BE0,
                    0xF940_03EA,
                    0xD61F_0140,
                ],
            ),
            (
                "stilp through a frame base overwrites the spill",
                // str x21, [sp, #16]; add x9, sp, #32;
                // stilp x0, x1, [x9, #-16]!; ldr x10, [sp, #16]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0x9100_83E9,
                    0xD901_0920,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "32-bit stilp overwrites the spill",
                // str x21, [sp]; stilp w0, w1, [sp];
                // ldr x10, [sp]; br x10
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0x9901_1BE0,
                    0xF940_03EA,
                    0xD61F_0140,
                ],
            ),
        ];
        for (label, words) in admitted_cases {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            verify_cell(&cell(&doc), &VerifyOptions::default())
                .unwrap_or_else(|error| panic!("{label}: {error}"));
        }
    }

    /// A frame-derived base whose offset becomes unknown still cannot launder
    /// a tracked slot through a later load, and an unknown-base store keeps
    /// the frame offsets of the other registers.
    #[test]
    fn an_unknown_frame_offset_still_names_the_spilled_slot() {
        let refused_cases = [
            (
                "register post-index structure load then vector load",
                // str x21, [sp]; add x9, sp, #16;
                // ld1 {v0.16b}, [x9], x10; ldr q0, [x9]; mov x10, v0.d[0];
                // br x10
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0x9100_43E9,
                    0x4CCA_7120,
                    0x3DC0_0120,
                    0x4E08_3C0A,
                    0xD61F_0140,
                ],
            ),
            (
                "register post-index structure load then scalar load",
                // str x21, [sp]; add x9, sp, #16;
                // ld1 {v0.16b}, [x9], x10; ldr x11, [x9]; br x11
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0x9100_43E9,
                    0x4CCA_7120,
                    0xF940_012B,
                    0xD61F_0160,
                ],
            ),
            (
                "unknown-base store keeps the frame for a vector load",
                // add x9, sp, #16; str x0, [x0]; str x21, [sp, #16];
                // ldr q0, [x9]; mov x10, v0.d[0]; br x10
                vec![
                    BTI_C,
                    0x9100_43E9,
                    0xF900_0000,
                    0xF900_0BF5,
                    0x3DC0_0120,
                    0x4E08_3C0A,
                    0xD61F_0140,
                ],
            ),
            (
                "unknown-base store keeps the frame for a scalar load",
                // add x9, sp, #16; str x0, [x0]; str x21, [sp, #16];
                // ldr x11, [x9]; br x11
                vec![
                    BTI_C,
                    0x9100_43E9,
                    0xF900_0000,
                    0xF900_0BF5,
                    0xF940_012B,
                    0xD61F_0160,
                ],
            ),
            (
                "extended-register add from sp then vector load",
                // str x21, [sp]; add x9, sp, x10; ldr q0, [x9];
                // mov x10, v0.d[0]; br x10
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0x8B2A_63E9,
                    0x3DC0_0120,
                    0x4E08_3C0A,
                    0xD61F_0140,
                ],
            ),
            (
                "extended-register sub from sp then scalar load",
                // str x21, [sp]; sub x9, sp, x10; ldr x12, [x9]; br x12
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0xCB2A_63E9,
                    0xF940_012C,
                    0xD61F_0180,
                ],
            ),
            (
                "shifted-register add with a frame base then scalar load",
                // str x21, [sp]; add x11, sp, #16; add x9, x10, x11;
                // ldr x12, [x9]; br x12
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0x9100_43EB,
                    0x8B0B_0149,
                    0xF940_012C,
                    0xD61F_0180,
                ],
            ),
        ];
        for (label, words) in refused_cases {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect_err("an unknown frame offset must still name the spilled slot");
            assert!(
                refused.contains("copied from x21"),
                "{label}: {refused}"
            );
        }

        let admitted_cases = [
            (
                "register post-index structure load without a spill",
                // add x9, sp, #16; ld1 {v0.16b}, [x9], x10; ret
                vec![BTI_C, 0x9100_43E9, 0x4CCA_7120, 0xD65F_03C0],
            ),
            (
                "affine base after the spill was cleared",
                // str x21, [sp]; add x9, sp, #16;
                // ld1 {v0.16b}, [x9], x10; str x0, [sp]; ldr q0, [x9];
                // ret
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0x9100_43E9,
                    0x4CCA_7120,
                    0xF900_03E0,
                    0x3DC0_0120,
                    0xD65F_03C0,
                ],
            ),
            (
                "register add of two untracked registers",
                // str x21, [sp]; add x9, x3, x4; ldr x12, [x9]; br x12
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0x8B04_0069,
                    0xF940_012C,
                    0xD61F_0180,
                ],
            ),
        ];
        for (label, words) in admitted_cases {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            verify_cell(&cell(&doc), &VerifyOptions::default())
                .unwrap_or_else(|error| panic!("{label}: {error}"));
        }
    }

    /// The 64-byte block load `ld64b` reads eight consecutive slots from
    /// its base. Through `sp` or a frame-derived base it must attribute every
    /// destination slot instead of hiding a spilled x18/x21.
    #[test]
    fn a_block_load_reads_the_spilled_slot() {
        let refused_cases = [
            (
                "ld64b first register",
                // str x21, [sp]; ld64b x10, [sp]; br x10
                vec![BTI_C, 0xF900_03F5, 0xF83F_D3EA, 0xD61F_0140],
            ),
            (
                "ld64b second register",
                // str x21, [sp, #8]; ld64b x10, [sp]; br x11
                vec![BTI_C, 0xF900_07F5, 0xF83F_D3EA, 0xD61F_0160],
            ),
            (
                "ld64b eighth register",
                // str x21, [sp, #56]; ld64b x10, [sp]; br x17
                vec![BTI_C, 0xF900_1FF5, 0xF83F_D3EA, 0xD61F_0220],
            ),
            (
                "ld64b through a frame base",
                // str x21, [sp, #16]; add x9, sp, #16;
                // ld64b x10, [x9]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0x9100_43E9,
                    0xF83F_D12A,
                    0xD61F_0140,
                ],
            ),
        ];
        for (label, words) in refused_cases {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect_err("a block load must name the spilled slot");
            assert!(refused.contains("copied from x21"), "{label}: {refused}");
        }

        let admitted_cases = [(
            "ld64b from a different slot",
            // str x21, [sp, #64]; ld64b x10, [sp]; br x10
            vec![BTI_C, 0xF900_23F5, 0xF83F_D3EA, 0xD61F_0140],
        )];
        for (label, words) in admitted_cases {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            verify_cell(&cell(&doc), &VerifyOptions::default())
                .unwrap_or_else(|error| panic!("{label}: {error}"));
        }
    }


    /// A narrower store through `sp` or a frame-derived base clears only the
    /// tracked slots its byte range covers. An unrelated spill survives, while
    /// a store that overlaps the spill still clears it.
    #[test]
    fn a_narrow_store_clears_only_its_own_slot() {
        let refused_cases = [
            (
                "32-bit str below the spill",
                // str x21, [sp, #16]; str w0, [sp]; ldr x10, [sp, #16];
                // br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0xB900_03E0,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "stur beside the spill",
                // str x21, [sp, #16]; stur w0, [sp, #8]; ldr x10, [sp, #16];
                // br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0xB800_83E0,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "32-bit pair store below the spill",
                // str x21, [sp, #16]; stp w0, w1, [sp]; ldr x10, [sp, #16];
                // br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0x2900_07E0,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "64-bit non-temporal pair store below the spill",
                // str x21, [sp, #16]; stnp x0, x1, [sp]; ldr x10, [sp, #16];
                // br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0xA800_07E0,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "32-bit str through a frame base beside the spill",
                // str x21, [sp, #16]; add x9, sp, #16; str w0, [x9, #8];
                // ldr x10, [x9]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0x9100_43E9,
                    0xB900_0920,
                    0xF940_012A,
                    0xD61F_0140,
                ],
            ),
        ];
        for (label, words) in refused_cases {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect_err("an unrelated narrow store must keep the spill");
            assert!(refused.contains("copied from x21"), "{label}: {refused}");
        }

        let admitted_cases = [
            (
                "32-bit str over the spill clears it",
                // str x21, [sp, #16]; str w0, [sp, #16]; ldr x10, [sp, #16];
                // br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0xB900_13E0,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "32-bit pair store over the spill clears it",
                // str x21, [sp, #16]; stp w0, w1, [sp, #16];
                // ldr x10, [sp, #16]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0x2902_07E0,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
        ];
        for (label, words) in admitted_cases {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            verify_cell(&cell(&doc), &VerifyOptions::default())
                .unwrap_or_else(|error| panic!("{label}: {error}"));
        }
    }

    /// A memory-tag store writes only the tag memory, so it does not change
    /// the value in a tracked slot and must leave the spill attributed. The
    /// zeroing forms (`stzg`/`stz2g`/`stzgm`) do zero the data and still drop
    /// the slot, and a write-back form moves its base.
    #[test]
    fn a_tag_store_leaves_the_tracked_slot() {
        let refused_cases = [
            (
                "stg through sp",
                // str x21, [sp, #16]; stg x0, [sp]; ldr x10, [sp, #16];
                // br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0xD920_0BE0,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "st2g through sp",
                // str x21, [sp, #16]; st2g x0, [sp]; ldr x10, [sp, #16];
                // br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0xD9A0_0BE0,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "stgm through sp",
                // str x21, [sp, #16]; stgm x0, [sp]; ldr x10, [sp, #16];
                // br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0xD9A0_03E0,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "stg through a frame base",
                // str x21, [sp, #16]; add x9, sp, #16; stg x0, [x9];
                // ldr x10, [x9]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0x9100_43E9,
                    0xD920_0920,
                    0xF940_012A,
                    0xD61F_0140,
                ],
            ),
            (
                "st2g through a frame base",
                // str x21, [sp, #16]; add x9, sp, #16; st2g x0, [x9];
                // ldr x10, [x9]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0x9100_43E9,
                    0xD9A0_0920,
                    0xF940_012A,
                    0xD61F_0140,
                ],
            ),
            (
                "stzg below the spill",
                // str x21, [sp, #16]; stzg x0, [sp]; ldr x10, [sp, #16];
                // br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0xD960_0BE0,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "stz2g below the spill",
                // str x21, [sp, #32]; stz2g x0, [sp]; ldr x10, [sp, #32];
                // br x10
                vec![
                    BTI_C,
                    0xF900_13F5,
                    0xD9E0_0BE0,
                    0xF940_13EA,
                    0xD61F_0140,
                ],
            ),
        ];
        for (label, words) in refused_cases {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect_err("a tag store must leave the tracked slot");
            assert!(refused.contains("copied from x21"), "{label}: {refused}");
        }

        let admitted_cases = [
            (
                "stzg zeros the tracked slot",
                // str x21, [sp]; stzg x0, [sp]; ldr x10, [sp]; br x10
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0xD960_0BE0,
                    0xF940_03EA,
                    0xD61F_0140,
                ],
            ),
            (
                "stzg with offset zeros the tracked slot",
                // str x21, [sp, #16]; stzg x0, [sp, #16]; ldr x10, [sp, #16];
                // br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0xD960_1BE0,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "stzg pre-index zeros the tracked slot",
                // str x21, [sp, #16]; add x9, sp, #32;
                // stzg x0, [x9, #-16]!; ldr x10, [sp, #16]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0x9100_83E9,
                    0xD97F_FD20,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "stz2g zeros the tracked slot",
                // str x21, [sp]; stz2g x0, [sp]; ldr x10, [sp]; br x10
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0xD9E0_0BE0,
                    0xF940_03EA,
                    0xD61F_0140,
                ],
            ),
            (
                "stzgm zeros the tracked slot",
                // str x21, [sp]; stzgm x0, [sp]; ldr x10, [sp]; br x10
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0xD920_03E0,
                    0xF940_03EA,
                    0xD61F_0140,
                ],
            ),
            (
                "stg post-index through sp moves sp",
                // str x21, [sp, #16]; stg x0, [sp], #16; ldr x10, [sp, #16];
                // br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0xD920_17E0,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "stg post-index through a frame base moves the base",
                // str x21, [sp, #16]; add x9, sp, #16; stg x0, [x9], #16;
                // ldr x10, [x9]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0x9100_43E9,
                    0xD920_1520,
                    0xF940_012A,
                    0xD61F_0140,
                ],
            ),
        ];
        for (label, words) in admitted_cases {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            verify_cell(&cell(&doc), &VerifyOptions::default())
                .unwrap_or_else(|error| panic!("{label}: {error}"));
        }
    }

    /// Single-register atomic, exclusive, ordered and unprivileged stores
    /// clear only the tracked slots their byte range covers. A spill just
    /// outside the range must still refuse a later branch through it.
    #[test]
    fn a_single_atomic_store_clears_only_its_own_slot() {
        let refused_cases = [
            (
                "stlur below the spill",
                // str x21, [sp, #16]; stlur x0, [sp]; ldr x10, [sp, #16];
                // br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0xD900_03E0,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "stlur ending at the spill",
                // str x21, [sp, #16]; stlur x0, [sp, #8];
                // ldr x10, [sp, #16]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0xD900_83E0,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "stlr below the spill",
                // str x21, [sp, #16]; stlr x0, [sp]; ldr x10, [sp, #16];
                // br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0xC89F_FFE0,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "stxr below the spill",
                // str x21, [sp, #16]; stxr w2, x0, [sp];
                // ldr x10, [sp, #16]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0xC802_7FE0,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "stxp below the spill",
                // str x21, [sp, #16]; stxp w2, x0, x1, [sp];
                // ldr x10, [sp, #16]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0xC822_07E0,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "cas below the spill",
                // str x21, [sp, #16]; cas x0, x1, [sp];
                // ldr x10, [sp, #16]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0xC8A0_7FE1,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "32-bit cas below the spill",
                // str x21, [sp, #16]; cas w0, w1, [sp];
                // ldr x10, [sp, #16]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0x88A0_7FE1,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "casp ending at the spill",
                // str x21, [sp, #16]; casp x0, x1, x2, x3, [sp];
                // ldr x10, [sp, #16]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0x4820_7FE2,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "32-bit casp below the spill",
                // str x21, [sp, #16]; casp w0, w1, w2, w3, [sp];
                // ldr x10, [sp, #16]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0x0820_7FE2,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "ldadd below the spill",
                // str x21, [sp, #16]; ldadd x10, x11, [sp];
                // ldr x10, [sp, #16]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0xF82A_03EB,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "32-bit ldadd below the spill",
                // str x21, [sp, #16]; ldadd w10, w11, [sp];
                // ldr x10, [sp, #16]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0xB82A_03EB,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "stadd below the spill",
                // str x21, [sp, #16]; stadd x11, [sp];
                // ldr x10, [sp, #16]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0xF82B_03FF,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "st64b ending at the spill",
                // str x21, [sp, #64]; st64b x0, [sp];
                // ldr x10, [sp, #64]; br x10
                vec![
                    BTI_C,
                    0xF900_23F5,
                    0xF83F_93E0,
                    0xF940_23EA,
                    0xD61F_0140,
                ],
            ),
        ];
        for (label, words) in refused_cases {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect_err("an atomic store must not clear an unrelated tracked slot");
            assert!(refused.contains("`br x10`"), "{label}: {refused}");
            assert!(refused.contains("copied from x21"), "{label}: {refused}");
        }

        let admitted_cases = [
            (
                "stlur overwrites the spill",
                // str x21, [sp, #16]; stlur x0, [sp, #16];
                // ldr x10, [sp, #16]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0xD901_03E0,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "stlur through a frame base overwrites the spill",
                // str x21, [sp, #16]; add x9, sp, #32;
                // stlur x0, [x9, #-16]; ldr x10, [sp, #16]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0x9100_83E9,
                    0xD91F_0120,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "stlr through a frame base overwrites the spill",
                // str x21, [sp, #16]; add x9, sp, #16; stlr x0, [x9];
                // ldr x10, [sp, #16]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0x9100_43E9,
                    0xC89F_FD20,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "stxr through a frame base overwrites the spill",
                // str x21, [sp, #16]; add x9, sp, #16; stxr w2, x0, [x9];
                // ldr x10, [sp, #16]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0x9100_43E9,
                    0xC802_7D20,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "stxp through a frame base overwrites the spill",
                // str x21, [sp, #16]; add x9, sp, #16;
                // stxp w2, x0, x1, [x9]; ldr x10, [sp, #16]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0x9100_43E9,
                    0xC822_0520,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "cas through a frame base overwrites the spill",
                // str x21, [sp, #16]; add x9, sp, #16; cas x0, x1, [x9];
                // ldr x10, [sp, #16]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0x9100_43E9,
                    0xC8A0_7D21,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "casp overwrites the spill",
                // str x21, [sp]; casp x0, x1, x2, x3, [sp];
                // ldr x10, [sp]; br x10
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0x4820_7FE2,
                    0xF940_03EA,
                    0xD61F_0140,
                ],
            ),
            (
                "32-bit casp overwrites the spill",
                // str x21, [sp]; casp w0, w1, w2, w3, [sp];
                // ldr x10, [sp]; br x10
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0x0820_7FE2,
                    0xF940_03EA,
                    0xD61F_0140,
                ],
            ),
            (
                "ldadd overwrites the spill",
                // str x21, [sp]; ldadd x10, x11, [sp];
                // ldr x10, [sp]; br x10
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0xF82A_03EB,
                    0xF940_03EA,
                    0xD61F_0140,
                ],
            ),
            (
                "32-bit ldadd overwrites the spill",
                // str x21, [sp]; ldadd w10, w11, [sp];
                // ldr x10, [sp]; br x10
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0xB82A_03EB,
                    0xF940_03EA,
                    0xD61F_0140,
                ],
            ),
            (
                "stadd overwrites the spill",
                // str x21, [sp]; stadd x11, [sp];
                // ldr x10, [sp]; br x10
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0xF82B_03FF,
                    0xF940_03EA,
                    0xD61F_0140,
                ],
            ),
            (
                "st64b overwrites the spill",
                // str x21, [sp, #16]; st64b x0, [sp];
                // ldr x10, [sp, #16]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0xF83F_93E0,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
        ];
        for (label, words) in admitted_cases {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            verify_cell(&cell(&doc), &VerifyOptions::default())
                .unwrap_or_else(|error| panic!("{label}: {error}"));
        }
    }

    /// A 32-bit copy truncates and zero-extends its source, so it does not
    /// carry the source's 64-bit `sp`-relative frame slot. A later load through
    /// the truncated copy must not be attributed to the tracked slot, while
    /// the copy still keeps the named-register provenance that refuses a store
    /// or branch and does not clear the tracked slots.
    #[test]
    fn a_truncating_copy_keeps_the_tracked_slot() {
        let refused_cases = [
            (
                "32-bit mov of the arena base keeps its provenance",
                // str x21, [sp]; mov w5, w21; br x5
                vec![BTI_C, 0xF900_03F5, 0x2A15_03E5, 0xD61F_00A0],
            ),
            (
                "32-bit mov of the arena base does not clear the spill",
                // str x21, [sp]; mov w5, w21; ldr x10, [sp]; br x10
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0x2A15_03E5,
                    0xF940_03EA,
                    0xD61F_0140,
                ],
            ),
            (
                "32-bit add of an unrelated register does not clear the spill",
                // str x21, [sp, #16]; add w0, w0, #0; ldr x10, [sp, #16];
                // br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0x1100_0000,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
        ];
        for (label, words) in refused_cases {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect_err("a truncating copy must not launder provenance");
            assert!(refused.contains("copied from x21"), "{label}: {refused}");
        }

        let frame_copies = [
            ("32-bit add immediate", 0x1100_0129u32),
            ("32-bit mov", 0x2A09_03E9),
            ("32-bit add shifted", 0x0B1F_0129),
            ("32-bit lsr bitfield", 0x5300_7D29),
            ("32-bit lsl variable shift", 0x1ADF_2129),
            ("32-bit csel", 0x1A89_0129),
            ("32-bit csel always-true", 0x1A89_E129),
            ("32-bit ror", 0x1389_0129),
            ("32-bit extr", 0x1389_0289),
            ("32-bit madd", 0x1B1F_2429),
            ("32-bit add extended", 0x0B3F_6129),
        ];
        for (label, copy) in frame_copies {
            // str x21, [sp, #16]; add x9, sp, #16; <32-bit copy to w9>;
            // ldr x10, [x9]; br x10
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&[
                        BTI_C,
                        0xF900_0BF5,
                        0x9100_43E9,
                        copy,
                        0xF940_012A,
                        0xD61F_0140,
                    ]),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            verify_cell(&cell(&doc), &VerifyOptions::default())
                .unwrap_or_else(|error| panic!("{label}: {error}"));
        }
    }

    /// A 32-bit pair load truncates the values it reads, so it is not
    /// attributed, but a non-write-back form does not move its base. It must
    /// leave the tracked slots and a frame-derived base intact for a later
    /// full-width reload.
    #[test]
    fn a_truncating_pair_load_keeps_the_tracked_slot() {
        let refused_cases = [
            (
                "ldp w through sp",
                // str x21, [sp]; ldp w10, w11, [sp]; ldr x10, [sp]; br x10
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0x2940_2FEA,
                    0xF940_03EA,
                    0xD61F_0140,
                ],
            ),
            (
                "ldpsw through sp",
                // str x21, [sp]; ldpsw x10, x11, [sp]; ldr x10, [sp];
                // br x10
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0x6940_2FEA,
                    0xF940_03EA,
                    0xD61F_0140,
                ],
            ),
            (
                "ldnp w through sp",
                // str x21, [sp]; ldnp w10, w11, [sp]; ldr x10, [sp]; br x10
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0x2840_2FEA,
                    0xF940_03EA,
                    0xD61F_0140,
                ],
            ),
            (
                "ldp w through a frame base",
                // str x21, [sp, #16]; add x9, sp, #16;
                // ldp w10, w11, [x9]; ldr x10, [x9]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0x9100_43E9,
                    0x2940_2D2A,
                    0xF940_012A,
                    0xD61F_0140,
                ],
            ),
        ];
        for (label, words) in refused_cases {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect_err("a truncating pair load must keep the tracked slot");
            assert!(refused.contains("copied from x21"), "{label}: {refused}");
        }

        let admitted_cases = [(
            "32-bit ldp result is not attributed",
            // str x21, [sp]; ldp w10, w11, [sp]; br x10
            vec![BTI_C, 0xF900_03F5, 0x2940_2FEA, 0xD61F_0140],
        )];
        for (label, words) in admitted_cases {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            verify_cell(&cell(&doc), &VerifyOptions::default())
                .unwrap_or_else(|error| panic!("{label}: {error}"));
        }
    }

    /// An instruction whose destination is the zero register writes no state,
    /// and writing `sp` with its own value does not move the base. Neither may
    /// drop a tracked spill and let a later load branch through it.
    #[test]
    fn a_zero_destination_or_identity_sp_write_leaves_the_spilled_slot() {
        let refused_cases = [
            (
                "orr xzr",
                // str x21, [sp]; orr xzr, x0, x0; ldr x10, [sp]; br x10
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0xAA00_001F,
                    0xF940_03EA,
                    0xD61F_0140,
                ],
            ),
            (
                "mov xzr",
                // str x21, [sp]; mov xzr, x0; ldr x10, [sp]; br x10
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0xAA00_03FF,
                    0xF940_03EA,
                    0xD61F_0140,
                ],
            ),
            (
                "add xzr shifted",
                // str x21, [sp]; add xzr, x0, x1; ldr x10, [sp]; br x10
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0x8B01_001F,
                    0xF940_03EA,
                    0xD61F_0140,
                ],
            ),
            (
                "adds xzr immediate",
                // str x21, [sp]; adds xzr, sp, #8; ldr x10, [sp]; br x10
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0xB100_23FF,
                    0xF940_03EA,
                    0xD61F_0140,
                ],
            ),
            (
                "lsl xzr",
                // str x21, [sp]; lsl xzr, x0, xzr; ldr x10, [sp]; br x10
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0x9ADF_201F,
                    0xF940_03EA,
                    0xD61F_0140,
                ],
            ),
            (
                "csel xzr",
                // str x21, [sp]; csel xzr, x0, x0, eq; ldr x10, [sp]; br x10
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0x9A80_001F,
                    0xF940_03EA,
                    0xD61F_0140,
                ],
            ),
            (
                "ror xzr",
                // str x21, [sp]; ror xzr, x0, #0; ldr x10, [sp]; br x10
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0x93C0_001F,
                    0xF940_03EA,
                    0xD61F_0140,
                ],
            ),
            (
                "lsr xzr",
                // str x21, [sp]; lsr xzr, x0, #0; ldr x10, [sp]; br x10
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0xD340_FC1F,
                    0xF940_03EA,
                    0xD61F_0140,
                ],
            ),
            (
                "add sp, sp, xzr",
                // str x21, [sp]; add sp, sp, xzr; ldr x10, [sp]; br x10
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0x8B3F_63FF,
                    0xF940_03EA,
                    0xD61F_0140,
                ],
            ),
            (
                "mov sp, sp",
                // str x21, [sp]; mov sp, sp; ldr x10, [sp]; br x10
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0x9100_03FF,
                    0xF940_03EA,
                    0xD61F_0140,
                ],
            ),
            (
                "unrelated write keeps the spill",
                // str x21, [sp]; mov x0, #1; ldr x10, [sp]; br x10
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0xD280_0020,
                    0xF940_03EA,
                    0xD61F_0140,
                ],
            ),
        ];
        for (label, words) in refused_cases {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect_err("a zero destination must leave the spilled slot tracked");
            assert!(refused.contains("copied from x21"), "{label}: {refused}");
        }

        let admitted_cases = [(
            "write to xzr with a different slot",
            // str x21, [sp, #16]; orr xzr, x0, x0; ldr x10, [sp]; br x10
            vec![
                BTI_C,
                0xF900_0BF5,
                0xAA00_001F,
                0xF940_03EA,
                0xD61F_0140,
            ],
        )];
        for (label, words) in admitted_cases {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            verify_cell(&cell(&doc), &VerifyOptions::default())
                .unwrap_or_else(|error| panic!("{label}: {error}"));
        }
    }

    /// A copy into `sp` still carries the source's provenance: writing `sp`
    /// drops the `sp`-relative slots, but it does not launder a copy of the
    /// arena base. Copying the new `sp` back into a general register and
    /// branching through it is refused, in the immediate, extended-register
    /// and 32-bit spellings, including a copy that went through another
    /// register first. Identity writes (`mov sp, sp`) and a plain copy of the
    /// untouched stack pointer stay admitted.
    #[test]
    fn a_copy_into_the_stack_pointer_keeps_the_provenance() {
        let refused_cases = [
            (
                "mov sp, x21",
                // mov sp, x21; mov x0, sp; br x0
                vec![BTI_C, 0x9100_02BF, 0x9100_03E0, 0xD61F_0000],
            ),
            (
                "copy of x21 into sp",
                // mov x5, x21; mov sp, x5; add x0, sp, #0; br x0
                vec![
                    BTI_C,
                    0xAA15_03E5,
                    0x9100_00BF,
                    0x9100_03E0,
                    0xD61F_0000,
                ],
            ),
            (
                "extended-register identity into sp",
                // add sp, x21, xzr; add x0, sp, xzr; br x0
                vec![BTI_C, 0x8B3F_62BF, 0x8B3F_63E0, 0xD61F_0000],
            ),
            (
                "sub sp, x21, #0",
                // sub sp, x21, #0; mov x0, sp; br x0
                vec![BTI_C, 0xD100_02BF, 0x9100_03E0, 0xD61F_0000],
            ),
            (
                "32-bit copy into wsp",
                // mov wsp, w21; mov w0, wsp; br x0
                vec![BTI_C, 0x1100_02BF, 0x1100_03E0, 0xD61F_0000],
            ),
        ];
        for (label, words) in refused_cases {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect_err("a copy through sp must keep the provenance");
            assert!(refused.contains("`br x0`"), "{label}: {refused}");
            assert!(refused.contains("copied from x21"), "{label}: {refused}");
        }

        let admitted_cases = [
            (
                "identity sp write then plain copy",
                // mov sp, sp; mov x0, sp; br x0
                vec![BTI_C, 0x9100_03FF, 0x9100_03E0, 0xD61F_0000],
            ),
            (
                "overwritten destination",
                // mov sp, x21; mov x0, sp; mov x0, x1; br x0
                vec![BTI_C, 0x9100_02BF, 0x9100_03E0, 0xAA01_03E0, 0xD61F_0000],
            ),
        ];
        for (label, words) in admitted_cases {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            verify_cell(&cell(&doc), &VerifyOptions::default())
                .unwrap_or_else(|error| panic!("{label}: {error}"));
        }
    }

    /// A pre- or post-index writeback with a zero offset does not move the
    /// base register, so a tracked spill and a copied base's provenance must
    /// stay live across it. Only a nonzero writeback changes the base.
    #[test]
    fn a_zero_writeback_keeps_the_tracked_slot() {
        let refused_cases = [
            (
                "pre-index load with zero writeback",
                // str x21, [sp]; ldr x10, [sp, #0]!; ldr x11, [sp]; br x11
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0xF840_0FEA,
                    0xF940_03EB,
                    0xD61F_0160,
                ],
            ),
            (
                "pre-index load with zero writeback through a copied base",
                // mov x5, x21; ldr x0, [x5, #0]!; br x5
                vec![BTI_C, 0xAA15_03E5, 0xF840_0CA0, 0xD61F_00A0],
            ),
            (
                "pre-index store with zero writeback",
                // str x21, [sp, #16]; str x0, [sp, #0]!;
                // ldr x10, [sp, #16]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0xF800_0FE0,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "post-index store with zero writeback",
                // str x21, [sp, #16]; str x0, [sp], #0;
                // ldr x10, [sp, #16]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0xF800_07E0,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "post-index load with zero writeback",
                // str x21, [sp, #16]; ldr x10, [sp], #0;
                // ldr x11, [sp, #16]; br x11
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0xF840_07EA,
                    0xF940_0BEB,
                    0xD61F_0160,
                ],
            ),
            (
                "post-index pair load with zero writeback",
                // str x21, [sp, #16]; ldp x10, x11, [sp], #0;
                // ldr x12, [sp, #16]; br x12
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0xA8C0_2FEA,
                    0xF940_0BEC,
                    0xD61F_0180,
                ],
            ),
            (
                "post-index pair store with zero writeback",
                // str x21, [sp, #16]; stp x0, x1, [sp], #0;
                // ldr x10, [sp, #16]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0xA880_07E0,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "scalar vector post-index store with zero writeback",
                // str x21, [sp, #16]; str q0, [sp], #0;
                // ldr x10, [sp, #16]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0x3C80_07E0,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "vector pair post-index store with zero writeback",
                // str x21, [sp, #32]; stp q0, q1, [sp], #0;
                // ldr x10, [sp, #32]; br x10
                vec![
                    BTI_C,
                    0xF900_13F5,
                    0xAC80_07E0,
                    0xF940_13EA,
                    0xD61F_0140,
                ],
            ),
        ];
        for (label, words) in refused_cases {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect_err("a zero writeback must keep the tracked slot");
            assert!(refused.contains("copied from x21"), "{label}: {refused}");
        }

        let admitted_cases = [
            (
                "zero writeback does not attribute an unrelated slot",
                // str x21, [sp, #16]; ldr x10, [sp], #0; br x10
                vec![BTI_C, 0xF900_0BF5, 0xF840_07EA, 0xD61F_0140],
            ),
            (
                "zero writeback store still overwrites its own slot",
                // str x21, [sp]; str x0, [sp], #0; ldr x10, [sp]; br x10
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0xF800_07E0,
                    0xF940_03EA,
                    0xD61F_0140,
                ],
            ),
            (
                "pre-index load with zero writeback from an empty slot",
                // str x21, [sp, #16]; ldr x10, [sp, #0]!; br x10
                vec![BTI_C, 0xF900_0BF5, 0xF840_0FEA, 0xD61F_0140],
            ),
        ];
        for (label, words) in admitted_cases {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            verify_cell(&cell(&doc), &VerifyOptions::default())
                .unwrap_or_else(|error| panic!("{label}: {error}"));
        }
    }

    /// The 64-bit unprivileged `ldtr` and non-temporal `ldnp` loads read a
    /// pointer through `sp` or a frame-derived base without being attributed
    /// before. A tracked spill must reach their destination registers instead
    /// of being laundered into a branch.
    #[test]
    fn an_unprivileged_or_non_temporal_load_reads_the_spilled_slot() {
        let refused_cases = [
            (
                "ldtr from sp",
                // str x21, [sp]; ldtr x10, [sp]; br x10
                vec![BTI_C, 0xF900_03F5, 0xF840_0BEA, 0xD61F_0140],
            ),
            (
                "ldtr with a positive offset",
                // str x21, [sp, #8]; ldtr x10, [sp, #8]; br x10
                vec![BTI_C, 0xF900_07F5, 0xF840_8BEA, 0xD61F_0140],
            ),
            (
                "ldtr with a negative offset through a frame base",
                // str x21, [sp, #8]; add x9, sp, #16;
                // ldtr x10, [x9, #-8]; br x10
                vec![
                    BTI_C,
                    0xF900_07F5,
                    0x9100_43E9,
                    0xF85F_892A,
                    0xD61F_0140,
                ],
            ),
            (
                "ldtr into xzr leaves the spill for a later load",
                // str x21, [sp]; ldtr xzr, [sp]; ldtr x10, [sp]; br x10
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0xF840_0BFF,
                    0xF840_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "ldnp first register",
                // str x21, [sp, #16]; ldnp x10, x11, [sp, #16]; br x10
                vec![BTI_C, 0xF900_0BF5, 0xA841_2FEA, 0xD61F_0140],
            ),
            (
                "ldnp second register",
                // str x21, [sp, #24]; ldnp x10, x11, [sp, #16]; br x11
                vec![BTI_C, 0xF900_0FF5, 0xA841_2FEA, 0xD61F_0160],
            ),
            (
                "ldnp with a negative offset through a frame base",
                // str x21, [sp, #8]; add x9, sp, #24;
                // ldnp x10, x11, [x9, #-16]; br x10
                vec![
                    BTI_C,
                    0xF900_07F5,
                    0x9100_63E9,
                    0xA87F_2D2A,
                    0xD61F_0140,
                ],
            ),
        ];
        for (label, words) in refused_cases {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect_err("ldtr and ldnp must name the spilled slot");
            assert!(refused.contains("copied from x21"), "{label}: {refused}");
        }

        let admitted_cases = [
            (
                "32-bit ldtr",
                // str x21, [sp]; ldtr w10, [sp]; br x10
                vec![BTI_C, 0xF900_03F5, 0xB840_0BEA, 0xD61F_0140],
            ),
            (
                "ldtr from a different slot",
                // str x21, [sp, #16]; ldtr x10, [sp]; br x10
                vec![BTI_C, 0xF900_0BF5, 0xF840_0BEA, 0xD61F_0140],
            ),
            (
                "ldnp from a different slot",
                // str x21, [sp, #32]; ldnp x10, x11, [sp, #16]; br x10
                vec![BTI_C, 0xF900_13F5, 0xA841_2FEA, 0xD61F_0140],
            ),
        ];
        for (label, words) in admitted_cases {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            verify_cell(&cell(&doc), &VerifyOptions::default())
                .unwrap_or_else(|error| panic!("{label}: {error}"));
        }
    }

    /// The authenticated loads (`ldraa`/`ldrab`) read a pointer through a
    /// signed 8-byte-scaled offset, and their pre-index form moves the base. A
    /// tracked spill must reach the destination (and the moved base) instead of
    /// being laundered into a branch.
    #[test]
    fn an_authenticated_load_reads_the_spilled_slot() {
        let refused_cases = [
            (
                "ldraa from sp",
                // str x21, [sp]; ldraa x10, [sp]; br x10
                vec![BTI_C, 0xF900_03F5, 0xF820_07EA, 0xD61F_0140],
            ),
            (
                "ldraa with a positive offset",
                // str x21, [sp, #8]; ldraa x10, [sp, #8]; br x10
                vec![BTI_C, 0xF900_07F5, 0xF820_17EA, 0xD61F_0140],
            ),
            (
                "ldrab from sp",
                // str x21, [sp]; ldrab x10, [sp]; br x10
                vec![BTI_C, 0xF900_03F5, 0xF8A0_07EA, 0xD61F_0140],
            ),
            (
                "ldraa with a negative offset through a frame base",
                // str x21, [sp, #8]; add x9, sp, #16;
                // ldraa x10, [x9, #-8]; br x10
                vec![
                    BTI_C,
                    0xF900_07F5,
                    0x9100_43E9,
                    0xF87F_F52A,
                    0xD61F_0140,
                ],
            ),
            (
                "ldraa pre-index through a frame base",
                // str x21, [sp, #8]; add x9, sp, #16;
                // ldraa x10, [x9, #-8]!; br x10
                vec![
                    BTI_C,
                    0xF900_07F5,
                    0x9100_43E9,
                    0xF87F_FD2A,
                    0xD61F_0140,
                ],
            ),
        ];
        for (label, words) in refused_cases {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect_err("an authenticated load must name the spilled slot");
            assert!(refused.contains("copied from x21"), "{label}: {refused}");
        }

        let admitted_cases = [
            (
                "ldraa from a different slot",
                // str x21, [sp, #16]; ldraa x10, [sp, #8]; br x10
                vec![BTI_C, 0xF900_0BF5, 0xF820_17EA, 0xD61F_0140],
            ),
            (
                "ldraa into xzr leaves the spill in memory",
                // str x21, [sp]; ldraa xzr, [sp]; ldraa x10, [sp, #16];
                // br x10
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0xF820_07FF,
                    0xF820_17EA,
                    0xD61F_0140,
                ],
            ),
        ];
        for (label, words) in admitted_cases {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            verify_cell(&cell(&doc), &VerifyOptions::default())
                .unwrap_or_else(|error| panic!("{label}: {error}"));
        }
    }

    /// The 64-bit atomic read-modify-write and compare-and-swap forms also
    /// read the old memory value into a general register. A tracked slot holding
    /// a spilled x18/x21 must therefore attribute that slot to the destination,
    /// not launder it into a branch.
    #[test]
    fn an_atomic_load_reads_the_spilled_slot() {
        let refused_cases = [
            (
                "ldadd from sp",
                // str x21, [sp]; ldadd x10, x11, [sp]; br x11
                vec![BTI_C, 0xF900_03F5, 0xF82A_03EB, 0xD61F_0160],
                "`br x11`",
            ),
            (
                "swp from sp",
                // str x21, [sp]; swp x10, x11, [sp]; br x11
                vec![BTI_C, 0xF900_03F5, 0xF82A_83EB, 0xD61F_0160],
                "`br x11`",
            ),
            (
                "cas from sp",
                // str x21, [sp]; cas x0, x11, [sp]; br x0
                vec![BTI_C, 0xF900_03F5, 0xC8A0_7FEB, 0xD61F_0000],
                "`br x0`",
            ),
            (
                "casal from sp",
                // str x21, [sp]; casal x0, x11, [sp]; br x0
                vec![BTI_C, 0xF900_03F5, 0xC8E0_FFEB, 0xD61F_0000],
                "`br x0`",
            ),
            (
                "casp first register",
                // str x21, [sp]; casp x0, x1, x10, x11, [sp]; br x0
                vec![BTI_C, 0xF900_03F5, 0x4820_7FEA, 0xD61F_0000],
                "`br x0`",
            ),
            (
                "casp second register",
                // str x21, [sp, #8]; casp x0, x1, x10, x11, [sp]; br x1
                vec![BTI_C, 0xF900_07F5, 0x4820_7FEA, 0xD61F_0020],
                "`br x1`",
            ),
            (
                "ldadd through a frame base",
                // str x21, [sp, #16]; add x9, sp, #16; ldadd x10, x11, [x9];
                // br x11
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0x9100_43E9,
                    0xF82A_012B,
                    0xD61F_0160,
                ],
                "`br x11`",
            ),
            (
                "ldtadd through a moved sp",
                // str x21, [sp]; mov x1, sp; ldtadd x0, x10, [x1]; br x10
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0x9100_03E1,
                    0x5920_042A,
                    0xD61F_0140,
                ],
                "`br x10`",
            ),
            (
                "swpt through a moved sp",
                // str x21, [sp]; mov x1, sp; swpt x0, x10, [x1]; br x10
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0x9100_03E1,
                    0x5920_842A,
                    0xD61F_0140,
                ],
                "`br x10`",
            ),
        ];
        for (label, words, branch) in refused_cases {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect_err("an atomic load must name the spilled slot");
            assert!(refused.contains(branch), "{label}: {refused}");
            assert!(refused.contains("copied from x21"), "{label}: {refused}");
        }

        let admitted_cases = [
            (
                "ldadd from a different slot",
                // str x21, [sp, #16]; ldadd x10, x11, [sp]; br x11
                vec![BTI_C, 0xF900_0BF5, 0xF82A_03EB, 0xD61F_0160],
            ),
            (
                "32-bit ldadd",
                // str x21, [sp]; ldadd w10, w11, [sp]; br x11
                vec![BTI_C, 0xF900_03F5, 0xB82A_03EB, 0xD61F_0160],
            ),
            (
                "store-only stadd",
                // str x21, [sp]; stadd x11, [sp]; br x11
                vec![BTI_C, 0xF900_03F5, 0xF82B_03FF, 0xD61F_0160],
            ),
            (
                "store-only sttadd",
                // str x21, [sp]; mov x1, sp; sttadd x0, [x1]; br x0
                vec![BTI_C, 0xF900_03F5, 0x9100_03E1, 0x5920_043F, 0xD61F_0000],
            ),
            (
                "casp second register from an empty slot",
                // str x21, [sp]; casp x0, x1, x10, x11, [sp]; br x1
                vec![BTI_C, 0xF900_03F5, 0x4820_7FEA, 0xD61F_0020],
            ),
        ];
        for (label, words) in admitted_cases {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            verify_cell(&cell(&doc), &VerifyOptions::default())
                .unwrap_or_else(|error| panic!("{label}: {error}"));
        }
    }

    /// A SIMD/FP load of a tracked slot would put the spilled address into
    /// a vector register this pass does not follow, and a later `mov`/`fmov`
    /// back into a general register could branch through it. Refuse the load
    /// where the tracked slot overlaps. A SIMD store through a frame-derived
    /// base overwrites only the slots its byte range covers, so an unrelated
    /// spill stays attributed across it.
    #[test]
    fn a_vector_load_of_the_spilled_slot_is_refused() {
        let refused_loads = [
            (
                "q load from sp",
                // mov x5, x21; str x5, [sp, #16]; ldr q0, [sp, #16];
                // mov x10, v0.d[0]; br x10
                vec![
                    BTI_C,
                    0xAA15_03E5,
                    0xF900_0BE5,
                    0x3DC0_07E0,
                    0x4E08_3C0A,
                    0xD61F_0140,
                ],
            ),
            (
                "d load from sp",
                // str x21, [sp, #16]; ldr d0, [sp, #16]; fmov x10, d0;
                // br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0xFD40_0BE0,
                    0x9E66_000A,
                    0xD61F_0140,
                ],
            ),
            (
                "q load through a frame base",
                // mov x5, x21; str x5, [sp, #16]; add x9, sp, #16;
                // ldr q0, [x9]; mov x10, v0.d[0]; br x10
                vec![
                    BTI_C,
                    0xAA15_03E5,
                    0xF900_0BE5,
                    0x9100_43E9,
                    0x3DC0_0120,
                    0x4E08_3C0A,
                    0xD61F_0140,
                ],
            ),
            (
                "unscaled q load",
                // mov x5, x21; str x5, [sp, #16]; ldur q0, [sp, #16];
                // mov x10, v0.d[0]; br x10
                vec![
                    BTI_C,
                    0xAA15_03E5,
                    0xF900_0BE5,
                    0x3CC1_03E0,
                    0x4E08_3C0A,
                    0xD61F_0140,
                ],
            ),
            (
                "pre-index q load",
                // mov x5, x21; str x5, [sp, #16]; ldr q0, [sp, #16]!;
                // mov x10, v0.d[0]; br x10
                vec![
                    BTI_C,
                    0xAA15_03E5,
                    0xF900_0BE5,
                    0x3CC1_0FE0,
                    0x4E08_3C0A,
                    0xD61F_0140,
                ],
            ),
            (
                "zero-register-offset q load",
                // str x21, [sp]; ldr q0, [sp, xzr]; mov x10, v0.d[0];
                // br x10
                vec![
                    BTI_C,
                    0xF900_03F5,
                    0x3CFF_6BE0,
                    0x4E08_3C0A,
                    0xD61F_0140,
                ],
            ),
            (
                "pair q load",
                // mov x5, x21; str x5, [sp, #16]; ldp q0, q1, [sp, #16];
                // mov x10, v0.d[0]; br x10
                vec![
                    BTI_C,
                    0xAA15_03E5,
                    0xF900_0BE5,
                    0xAD40_87E0,
                    0x4E08_3C0A,
                    0xD61F_0140,
                ],
            ),
            (
                "unaligned d load overlapping the slot",
                // mov x5, x21; str x5, [sp, #16]; ldur d0, [sp, #12];
                // fmov x10, d0; br x10
                vec![
                    BTI_C,
                    0xAA15_03E5,
                    0xF900_0BE5,
                    0xFC40_C3E0,
                    0x9E66_000A,
                    0xD61F_0140,
                ],
            ),
            (
                "ldapur q load",
                // str x21, [sp, #16]; ldapur q0, [sp, #16];
                // mov x10, v0.d[0]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0x1DC1_0BE0,
                    0x4E08_3C0A,
                    0xD61F_0140,
                ],
            ),
        ];
        for (label, words) in refused_loads {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = match verify_cell(&cell(&doc), &VerifyOptions::default()) {
                Ok(_) => panic!("{label}: a vector load must not read the spilled slot into a vector register"),
                Err(refused) => refused,
            };
            assert!(
                refused.contains("vector load") && refused.contains("copied from x21"),
                "{label}: {refused}"
            );
        }

        let kept_spill = [
            (
                "q store to another slot keeps the spill",
                // mov x5, x21; str x5, [sp, #16]; str q0, [sp, #32];
                // ldr x10, [sp, #16]; br x10
                vec![
                    BTI_C,
                    0xAA15_03E5,
                    0xF900_0BE5,
                    0x3D80_0BE0,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "d store through a frame base keeps the spill",
                // mov x5, x21; str x5, [sp, #24]; add x9, sp, #16;
                // str d0, [x9]; ldr x10, [sp, #24]; br x10
                vec![
                    BTI_C,
                    0xAA15_03E5,
                    0xF900_0FE5,
                    0x9100_43E9,
                    0xFD00_0120,
                    0xF940_0FEA,
                    0xD61F_0140,
                ],
            ),
        ];
        for (label, words) in kept_spill {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = match verify_cell(&cell(&doc), &VerifyOptions::default()) {
                Ok(_) => panic!("{label}: a SIMD store must not clear an unrelated tracked slot"),
                Err(refused) => refused,
            };
            assert!(refused.contains("`br x10`"), "{label}: {refused}");
            assert!(refused.contains("copied from x21"), "{label}: {refused}");
        }

        let admitted = [
            (
                "q load from another slot",
                // mov x5, x21; str x5, [sp, #16]; ldr q0, [sp, #32];
                // mov x10, v0.d[0]; br x10
                vec![
                    BTI_C,
                    0xAA15_03E5,
                    0xF900_0BE5,
                    0x3DC0_0BE0,
                    0x4E08_3C0A,
                    0xD61F_0140,
                ],
            ),
            (
                "pair q load from another slot",
                // mov x5, x21; str x5, [sp, #16]; ldp q0, q1, [sp, #64];
                // mov x10, v0.d[0]; br x10
                vec![
                    BTI_C,
                    0xAA15_03E5,
                    0xF900_0BE5,
                    0xAD42_07E0,
                    0x4E08_3C0A,
                    0xD61F_0140,
                ],
            ),
            (
                "q store overwrites its own slot",
                // mov x5, x21; str x5, [sp, #16]; str q0, [sp, #16];
                // ldr x10, [sp, #16]; br x10
                vec![
                    BTI_C,
                    0xAA15_03E5,
                    0xF900_0BE5,
                    0x3D80_07E0,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
        ];
        for (label, words) in admitted {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            verify_cell(&cell(&doc), &VerifyOptions::default())
                .unwrap_or_else(|error| panic!("{label}: {error}"));
        }
    }

    /// Advanced SIMD structure loads read a base register like the scalar
    /// vector forms, so a load of a tracked slot must be refused: the pass
    /// does not follow vector registers, and a later `mov`/`fmov` back into a
    /// general register could branch through the spilled address. A structure
    /// store through a frame-derived base still clears only the slots its byte
    /// range covers, and a register-offset post-index drops the base's frame
    /// offset because the update amount is not followed.
    #[test]
    fn a_structure_load_of_the_spilled_slot_is_refused() {
        let refused_loads = [
            (
                "multiple-structure q load from sp",
                // str x21, [sp]; ld1 {v0.16b}, [sp]; mov x10, v0.d[0]; br x10
                vec![BTI_C, 0xF900_03F5, 0x4C40_73E0, 0x4E08_3C0A, 0xD61F_0140],
            ),
            (
                "multiple-structure q load through a frame base",
                // str x21, [sp, #16]; add x9, sp, #16; ld1 {v0.16b}, [x9];
                // mov x10, v0.d[0]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0x9100_43E9,
                    0x4C40_7120,
                    0x4E08_3C0A,
                    0xD61F_0140,
                ],
            ),
            (
                "unaligned structure load overlapping the slot",
                // str x21, [sp, #16]; add x9, sp, #12; ld1 {v0.16b}, [x9];
                // mov x10, v0.d[0]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0x9100_33E9,
                    0x4C40_7120,
                    0x4E08_3C0A,
                    0xD61F_0140,
                ],
            ),
            (
                "replicate load from sp",
                // str x21, [sp]; ld1r {v0.16b}, [sp]; mov x10, v0.d[0]; br x10
                vec![BTI_C, 0xF900_03F5, 0x4D40_C3E0, 0x4E08_3C0A, 0xD61F_0140],
            ),
            (
                "single-lane double load from sp",
                // str x21, [sp]; ld1 {v0.d}[0], [sp]; fmov x10, d0; br x10
                vec![BTI_C, 0xF900_03F5, 0x0D40_87E0, 0x9E66_000A, 0xD61F_0140],
            ),
            (
                "single-lane two-structure byte load from sp",
                // str x21, [sp]; ld2 {v0.b, v1.b}[0], [sp]; mov x10, v0.d[0];
                // br x10
                vec![BTI_C, 0xF900_03F5, 0x0D60_03E0, 0x4E08_3C0A, 0xD61F_0140],
            ),
            (
                "ordered single-lane load from sp",
                // str x21, [sp]; ldap1 {v0.d}[0], [sp]; fmov x10, d0; br x10
                vec![BTI_C, 0xF900_03F5, 0x0D41_87E0, 0x9E66_000A, 0xD61F_0140],
            ),
            (
                "immediate post-index structure load from sp",
                // str x21, [sp]; ld1 {v0.16b}, [sp], #16;
                // mov x10, v0.d[0]; br x10
                vec![BTI_C, 0xF900_03F5, 0x4CDF_73E0, 0x4E08_3C0A, 0xD61F_0140],
            ),
            (
                "immediate post-index structure load through a frame base",
                // str x21, [sp, #16]; add x9, sp, #16;
                // ld1 {v0.16b}, [x9], #16; mov x10, v0.d[0]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0x9100_43E9,
                    0x4CDF_7120,
                    0x4E08_3C0A,
                    0xD61F_0140,
                ],
            ),
            (
                "register post-index structure load through a frame base",
                // str x21, [sp, #16]; add x9, sp, #16;
                // ld1 {v0.16b}, [x9], x10; mov x10, v0.d[0]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0x9100_43E9,
                    0x4CCA_7120,
                    0x4E08_3C0A,
                    0xD61F_0140,
                ],
            ),
        ];
        for (label, words) in refused_loads {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = match verify_cell(&cell(&doc), &VerifyOptions::default()) {
                Ok(_) => panic!("{label}: a structure load must not read the spilled slot into a vector register"),
                Err(refused) => refused,
            };
            assert!(
                refused.contains("vector load") && refused.contains("copied from x21"),
                "{label}: {refused}"
            );
        }

        let kept_spill = [
            (
                "structure store to another slot keeps the spill",
                // str x21, [sp, #32]; add x9, sp, #16;
                // st1 {v0.16b}, [x9]; ldr x10, [sp, #32]; br x10
                vec![
                    BTI_C,
                    0xF900_13F5,
                    0x9100_43E9,
                    0x4C00_7120,
                    0xF940_13EA,
                    0xD61F_0140,
                ],
            ),
            (
                "single-lane store to another slot keeps the spill",
                // str x21, [sp, #32]; add x9, sp, #16;
                // st1 {v0.d}[0], [x9]; ldr x10, [sp, #32]; br x10
                vec![
                    BTI_C,
                    0xF900_13F5,
                    0x9100_43E9,
                    0x0D00_8520,
                    0xF940_13EA,
                    0xD61F_0140,
                ],
            ),
        ];
        for (label, words) in kept_spill {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = match verify_cell(&cell(&doc), &VerifyOptions::default()) {
                Ok(_) => panic!("{label}: a structure store must not clear an unrelated tracked slot"),
                Err(refused) => refused,
            };
            assert!(refused.contains("`br x10`"), "{label}: {refused}");
            assert!(refused.contains("copied from x21"), "{label}: {refused}");
        }

        let admitted = [
            (
                "multiple-structure q load from another slot",
                // str x21, [sp, #16]; ld1 {v0.16b}, [sp]; mov x10, v0.d[0];
                // br x10
                vec![BTI_C, 0xF900_0BF5, 0x4C40_73E0, 0x4E08_3C0A, 0xD61F_0140],
            ),
            (
                "replicate load from another slot",
                // str x21, [sp, #16]; ld1r {v0.16b}, [sp]; mov x10, v0.d[0];
                // br x10
                vec![BTI_C, 0xF900_0BF5, 0x4D40_C3E0, 0x4E08_3C0A, 0xD61F_0140],
            ),
            (
                "structure store overwrites its own slot",
                // str x21, [sp, #16]; add x9, sp, #16;
                // st1 {v0.16b}, [x9]; ldr x10, [sp, #16]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0x9100_43E9,
                    0x4C00_7120,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
            (
                "single-lane store overwrites its own slot",
                // str x21, [sp, #16]; add x9, sp, #16;
                // st1 {v0.d}[0], [x9]; ldr x10, [sp, #16]; br x10
                vec![
                    BTI_C,
                    0xF900_0BF5,
                    0x9100_43E9,
                    0x0D00_8520,
                    0xF940_0BEA,
                    0xD61F_0140,
                ],
            ),
        ];
        for (label, words) in admitted {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            verify_cell(&cell(&doc), &VerifyOptions::default())
                .unwrap_or_else(|error| panic!("{label}: {error}"));
        }
    }

    /// The post-index write-back updates the derived offset for the next
    /// load: the post-index load itself reads the old address, while the
    /// following load through the updated base reads the spilled slot.
    #[test]
    fn an_indexed_base_update_names_the_next_slot() {
        // mov x5, x21; str x5, [sp, #16]; mov x9, sp; ldr x10, [x9], #16;
        // ldr x11, [x9]; br x11
        let updated = vec![
            BTI_C,
            0xAA15_03E5,
            0xF900_0BE5,
            0x9100_03E9,
            0xF841_052A,
            0xF940_012B,
            0xD61F_0160,
        ];
        let doc = avce(
            "aarch64",
            vec![AvceFn {
                name: "main".to_string(),
                body: padded_body(&updated),
                relocs: Vec::new(),
            }],
            vec![],
        );
        let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
            .expect_err("the updated base must name the spilled slot");
        assert!(refused.contains("`br x11`"), "{refused}");
        assert!(refused.contains("copied from x21"), "{refused}");

        // The same post-index load by itself reads the old base (offset 0),
        // which holds no provenance; the write-back does not retroactively
        // attribute what the load read.
        let old_address = vec![
            BTI_C,
            0xAA15_03E5,
            0xF900_0BE5,
            0x9100_03E9,
            0xF841_052A,
            0xD61F_0140,
        ];
        let doc = avce(
            "aarch64",
            vec![AvceFn {
                name: "main".to_string(),
                body: padded_body(&old_address),
                relocs: Vec::new(),
            }],
            vec![],
        );
        verify_cell(&cell(&doc), &VerifyOptions::default())
            .expect("a post-index load reads the old base, not the updated one");
    }

    /// The frame-derived base names only the slot it points at: a load from a
    /// different offset is still unattributed, and an ordinary store through a
    /// derived base still drops every tracked slot.
    #[test]
    fn a_frame_base_does_not_attribute_another_slot() {
        // mov x5, x21; str x5, [sp, #16]; add x9, sp, #16; ldr x10, [x9, #8]; br x10
        let other = vec![
            BTI_C,
            0xAA15_03E5,
            0xF900_0BE5,
            0x9100_43E9,
            0xF940_052A,
            0xD61F_0140,
        ];
        // mov x5, x21; str x5, [sp, #16]; mov x9, sp; str x0, [x9, #16];
        // ldr x10, [sp, #16]; br x10
        let clobbered = vec![
            BTI_C,
            0xAA15_03E5,
            0xF900_0BE5,
            0x9100_03E9,
            0xF900_0920,
            0xF940_0BEA,
            0xD61F_0140,
        ];
        for words in [other, clobbered] {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect("a different slot or a clobbering store has no provenance");
        }
    }

    /// The value of x18/x21 may leave the registers only through the
    /// `sp`-relative slot the pass follows: any other store puts it where a
    /// later load could read it back into a register the branch check cannot
    /// attribute, so the store itself is refused — the register or its copy,
    /// in every store form the decode names.
    #[test]
    fn a_store_of_the_arena_base_outside_the_sp_slot_is_refused() {
        for words in [
            // mov x5, x21; str x5, [x0]
            vec![BTI_C, 0xAA15_03E5, 0xF900_0005],
            // mov x5, x21; stur x5, [x0, #-8]
            vec![BTI_C, 0xAA15_03E5, 0xF81F_8005],
            // mov x5, x21; str x5, [x0, #8]!
            vec![BTI_C, 0xAA15_03E5, 0xF800_8C05],
            // mov x5, x21; stp x5, x0, [x0]
            vec![BTI_C, 0xAA15_03E5, 0xA900_0005],
            // mov x5, x21; stp x5, x0, [sp] — the pair is not a slot the pass
            // follows, so it is refused rather than attributed.
            vec![BTI_C, 0xAA15_03E5, 0xA900_03E5],
            // str x21, [x0] — the register itself, not only a copy of it.
            vec![BTI_C, 0xF900_0015],
            // The narrowed stores write the same register's value, so they are
            // refused too: strb w5, [x0]; strh w5, [x0]; sturb w5, [x0];
            // sturh w5, [x0].
            vec![BTI_C, 0xAA15_03E5, 0x3900_0005],
            vec![BTI_C, 0xAA15_03E5, 0x7900_0005],
            vec![BTI_C, 0xAA15_03E5, 0x3800_0005],
            vec![BTI_C, 0xAA15_03E5, 0x7800_0005],
            // A 32-bit store, a narrowed register-offset store and a 32-bit
            // pair: str w5, [x0]; strb w5, [x0, x1]; stp w5, w0, [x0].
            vec![BTI_C, 0xAA15_03E5, 0xB900_0005],
            vec![BTI_C, 0xAA15_03E5, 0x3821_6805],
            vec![BTI_C, 0xAA15_03E5, 0x2900_0005],
            // A narrowed store through `sp` is not the slot the pass follows:
            // `effect` does not model it, so it is refused like any other.
            vec![BTI_C, 0xAA15_03E5, 0x3900_03E5],
            // The exclusive and ordered stores read the same register:
            // stxr w16, x5, [x0]; stlxr w16, x5, [x0]; stlr x5, [x0];
            // stllr x5, [x0]; sttr x5, [x0]; sttrb w5, [x0].
            vec![BTI_C, 0xAA15_03E5, 0xC810_7C05],
            vec![BTI_C, 0xAA15_03E5, 0xC810_FC05],
            vec![BTI_C, 0xAA15_03E5, 0xC89F_FC05],
            vec![BTI_C, 0xAA15_03E5, 0xC89F_7C05],
            vec![BTI_C, 0xAA15_03E5, 0xF800_0805],
            vec![BTI_C, 0xAA15_03E5, 0x3800_0805],
            // The exclusive pair stores two registers, and the atomic
            // read-modify-write stores take their operand from Rs (or Rt for
            // `cas`/`casp`): stxp w6, x5, x7, [x0]; stlxp w6, x5, x7, [x0];
            // swp x5, x7, [x0]; swpb w5, w7, [x0]; stadd x5, [x0];
            // ldadd x5, x7, [x0]; stset x5, [x0]; cas x0, x5, [x0];
            // casa x0, x5, [x0]; casp x0, x1, x4, x5, [x0]; the
            // unprivileged atomics `ldtadd x5, x0, [x1]`, `swpt x5, x0, [x1]`
            // and `sttadd x5, [x1]` take their stored value from Rs too.
            vec![BTI_C, 0xAA15_03E5, 0x5925_0420],
            vec![BTI_C, 0xAA15_03E5, 0x5925_8420],
            vec![BTI_C, 0xAA15_03E5, 0x5925_043F],
            // The memory-set forms store Rs (their third operand):
            // mov x5, x21; setp [x0]!, x1!, x5; setgp [x0]!, x1!, x5.
            vec![BTI_C, 0xAA15_03E5, 0x19C5_0420],
            vec![BTI_C, 0xAA15_03E5, 0x1DC5_0420],
            // The ordered and acquire/release pair stores write both source
            // registers: mov x5, x21; stilp x5, x0, [x0]; stilp x0, x5,
            // [x0]; stlp x5, x0, [x0]; stlp x0, x5, [x0].
            vec![BTI_C, 0xAA15_03E5, 0xD900_1805],
            vec![BTI_C, 0xAA15_03E5, 0xD905_1800],
            vec![BTI_C, 0xAA15_03E5, 0xD900_5805],
            vec![BTI_C, 0xAA15_03E5, 0xD905_5800],
            vec![BTI_C, 0xAA15_03E5, 0xC826_1C05],
            vec![BTI_C, 0xAA15_03E5, 0xC826_9C05],
            vec![BTI_C, 0xAA15_03E5, 0xF825_8007],
            vec![BTI_C, 0xAA15_03E5, 0x3825_8007],
            vec![BTI_C, 0xAA15_03E5, 0xF825_001F],
            vec![BTI_C, 0xAA15_03E5, 0xF825_0007],
            vec![BTI_C, 0xAA15_03E5, 0xF825_301F],
            vec![BTI_C, 0xAA15_03E5, 0xC8A0_7C05],
            vec![BTI_C, 0xAA15_03E5, 0xC8E0_7C05],
            vec![BTI_C, 0xAA15_03E5, 0x4820_7C04],
            // The unprivileged release stores read Rt from bits 4:0:
            // mov x5, x21; stlur x5, [x0, #8]; stlurb w5, [x0, #1];
            // stlurh w5, [x0, #2].
            vec![BTI_C, 0xAA15_03E5, 0xD900_8005],
            vec![BTI_C, 0xAA15_03E5, 0x1900_1005],
            vec![BTI_C, 0xAA15_03E5, 0x5900_2005],
            // The 64-byte stores write the eight registers from Rt: st64b
            // x16, [x0] stores x16..x23 (x21 included); st64bv x8, x0, [x0]
            // and st64bv0 x8, x0, [x0] store x0..x7 (the moved x5 included),
            // and the status register x8 is not a source.
            vec![BTI_C, 0xAA15_03E5, 0xF83F_9010],
            vec![BTI_C, 0xAA15_03E5, 0xF828_B000],
            vec![BTI_C, 0xAA15_03E5, 0xF828_A000],
            // The memory-tag store pair `stgp` stores its two general
            // registers and sets the tag, so the pair mask reads it too:
            // mov x5, x21; stgp x5, x6, [x0].
            vec![BTI_C, 0xAA15_03E5, 0x6900_1805],
        ] {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect_err("a store may not put the arena base where a load can branch to it");
            assert!(refused.contains("contains a store of x"), "{refused}");
        }
    }

    /// The same store of an ordinary value is admitted: the rule is a bound on
    /// one address, not a ban on stores.
    #[test]
    fn a_store_of_an_ordinary_value_is_admitted() {
        // str x0, [x5]; mov x9, x0; str x9, [x5]; strb w0, [x5];
        // strh w9, [x5]; str w0, [x5]; stxp w6, x0, x9, [x5];
        // swp x0, x9, [x5]; cas x9, x0, [x5]; casp x0, x1, x2, x3, [x5];
        // stlur x0, [x5, #8]; st64b x0, [x5]; st64bv x8, x0, [x5];
        // stgp x0, x9, [x5]; ldtadd x9, x5, [x0]; swpt x9, x0, [x5]
        let words = vec![
            BTI_C,
            0xF900_00A0,
            0xAA00_03E9,
            0xF900_00A9,
            0x3900_00A0,
            0x7900_00A9,
            0xB900_00A0,
            0xC826_24A0,
            0xF820_80A9,
            0xC8A9_7CA0,
            0x4820_7CA2,
            0xD900_80A0,
            0xF83F_90A0,
            0xF828_B0A0,
            0x6900_24A0,
            0x5929_0405,
            0x5929_84A0,
            0x1901_0440,
            0x19C2_0420,
            0xD901_1840,
            0xD901_5840,
            0x1D80_0840,
            0x1D65_03C0,
        ];
        let doc = avce(
            "aarch64",
            vec![AvceFn {
                name: "main".to_string(),
                body: padded_body(&words),
                relocs: Vec::new(),
            }],
            vec![],
        );
        verify_cell(&cell(&doc), &VerifyOptions::default())
            .expect("a store of a value with no provenance is not this rule's concern");
    }

    /// The SIMD/FP unprivileged acquire/release forms write vector registers
    /// and no general register, so a copy in x5 survives them: a branch through
    /// x5 is still refused, including when the vector field is also 5.
    #[test]
    fn a_vector_unprivileged_load_and_store_keep_a_copy() {
        for word in [
            0x1DC0_0840u32, // ldapur q0, [x2]
            0x1DC0_0845,    // ldapur q5, [x2]: SIMD q5 is not GPR x5
            0x1D80_0840,    // stlur q0, [x2]
            0x1D80_0845,    // stlur q5, [x2]
            0xDD40_0840,    // ldapur d0, [x2]
            0xDD00_0840,    // stlur d0, [x2]
            0x9D40_0840,    // ldapur s0, [x2]
            0x9D00_0840,    // stlur s0, [x2]
            0x5D40_0840,    // ldapur h0, [x2]
            0x5D00_0840,    // stlur h0, [x2]
        ] {
            let words = vec![BTI_C, 0xAA15_03E5, word, 0xD61F_00A0];
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect_err("a vector unprivileged load or store keeps a copy of x21");
            assert!(
                refused.contains("`br x5`") && refused.contains("copied from x21"),
                "{word:#010x}: {refused}"
            );
        }
    }

    /// The load twins of the exclusive, ordered and 64-byte stores name their
    /// bits 4:0 as a destination, so they are not read as stores: a register
    /// whose old value was a copy of x21 is overwritten by the load, not stored.
    #[test]
    fn an_exclusive_load_is_not_read_as_a_store() {
        for load in [
            // mov x5, x21; ldxr x5, [x0]
            0xC85F_7C05u32,
            // mov x5, x21; ldaxr x5, [x0]
            0xC85F_FC05,
            // mov x5, x21; ldar x5, [x0]
            0xC8DF_FC05,
            // mov x5, x21; ldlar x5, [x0]
            0xC8DF_7C05,
            // mov x5, x21; ldxp x5, x7, [x0]
            0xC87F_1C05,
            // mov x5, x21; ldaxp x5, x7, [x0]
            0xC87F_9C05,
            // mov x5, x21; ldapur x5, [x0, #8]
            0xD940_8005,
            // mov x5, x21; ld64b x0, [x0]
            0xF83F_D000,
        ] {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&[BTI_C, 0xAA15_03E5, load, 0xD65F_03C0]),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect("a load overwrites the register, so it is not a store of it");
        }
    }

    /// A move into a SIMD/FP register is the other place the value of x18/x21
    /// can leave the registers the pass follows: a vector register is not
    /// modelled, so a later SIMD store could write the address to memory
    /// untracked. The forms are refused at the move itself — `fmov` (scalar
    /// and top half), `ins (general)`, `dup (general)` and the SVE scalar
    /// `dup`/`insr`, of the register itself or a copy of it. Each encoding is
    /// assembled with `aarch64-linux-gnu-as` and read back with `objdump`.
    #[test]
    fn a_vector_copy_of_the_arena_base_is_refused() {
        let moves = [
            0x9E67_02A0u32, // fmov d0, x21
            0x1E27_02A0,    // fmov s0, w21
            0x9EAF_02A0,    // fmov v0.d[1], x21
            0x4E18_1EA0,    // mov v0.d[1], x21 (ins general)
            0x4E0C_1EA0,    // mov v0.s[1], w21
            0x4E08_0EA0,    // dup v0.2d, x21
            0x4E04_0EA0,    // dup v0.4s, w21
            0x0E01_0EA0,    // dup v0.8b, w21
            0x05E0_3AA0,    // mov z0.d, x21 (SVE dup scalar)
            0x05E4_3AA0,    // insr z0.d, x21 (SVE)
        ];
        for word in moves {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&[BTI_C, word, 0xD65F_03C0]),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect_err("a vector register may not receive the arena base");
            assert!(
                refused.contains("into a vector register") && refused.contains("x21"),
                "{word:#010x}: {refused}"
            );
        }
        // The same move through a `mov` copy of x21 names the copy's offset.
        let doc = avce(
            "aarch64",
            vec![AvceFn {
                name: "main".to_string(),
                body: padded_body(&[BTI_C, 0xAA15_03E5, 0x9E67_00A0, 0xFD00_0000]),
                relocs: Vec::new(),
            }],
            vec![],
        );
        let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
            .expect_err("a copy of the arena base may not reach a vector register");
        assert!(refused.contains("`fmov` of x5"), "{refused}");
        assert!(refused.contains("copied from x21"), "{refused}");
    }

    /// A move of an ordinary value into a vector register stays admitted: the
    /// rule is a bound on the two named registers, not a ban on SIMD code.
    #[test]
    fn a_vector_copy_of_an_ordinary_value_is_admitted() {
        let words = vec![
            BTI_C,
            0x9E67_0000, // fmov d0, x0
            0x4E08_0CA0, // dup v0.2d, x5
            0x05E0_38A0, // mov z0.d, x5
            0x3D80_0000, // str q0, [x0]
            0xD65F_03C0, // ret
        ];
        let doc = avce(
            "aarch64",
            vec![AvceFn {
                name: "main".to_string(),
                body: padded_body(&words),
                relocs: Vec::new(),
            }],
            vec![],
        );
        verify_cell(&cell(&doc), &VerifyOptions::default())
            .expect("a vector move of a value with no provenance is not this rule's concern");
    }

    /// A move into ZT0 is the ZT0 counterpart of a move into a vector
    /// register: `movt zt0[...], Xt` puts a general register into state this
    /// pass does not follow, and a later `movt Xt, zt0[...]` can put it back
    /// into a general register. Both a named register and a copy of one are
    /// refused; an ordinary transfer and the `zt0` <- vector direction stay
    /// admitted.
    #[test]
    fn a_zt0_copy_of_the_arena_base_is_refused() {
        for word in [
            0xC04E_03F5u32, // movt zt0[0], x21
            0xC04E_13F5,    // movt zt0[8], x21
            0xC04E_03F2,    // movt zt0[0], x18
        ] {
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&[BTI_C, word, 0xD65F_03C0]),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect_err("ZT0 may not receive the arena base");
            assert!(
                refused.contains("into ZT0") && refused.contains("holds an address"),
                "{word:#010x}: {refused}"
            );
        }
        // The same move through a `mov` copy of x21 names the copy's offset.
        let doc = avce(
            "aarch64",
            vec![AvceFn {
                name: "main".to_string(),
                body: padded_body(&[BTI_C, 0xAA15_03E5, 0xC04E_13E5, 0xC04C_13E6, 0xD61F_00C0]),
                relocs: Vec::new(),
            }],
            vec![],
        );
        let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
            .expect_err("a copy of the arena base may not reach ZT0");
        assert!(refused.contains("`movt` of x5"), "{refused}");
        assert!(refused.contains("copied from x21"), "{refused}");
    }

    /// A move of an ordinary value into ZT0 stays admitted: the rule is a
    /// bound on the two named registers and their copies, not a ban on SME.
    #[test]
    fn a_zt0_copy_of_an_ordinary_value_is_admitted() {
        let words = vec![
            BTI_C,
            0xC04E_03EC, // movt zt0[0], x12
            0xC04E_13EC, // movt zt0[8], x12
            0xC04C_03E5, // movt x5, zt0[0]
            0xD65F_03C0, // ret
        ];
        let doc = avce(
            "aarch64",
            vec![AvceFn {
                name: "main".to_string(),
                body: padded_body(&words),
                relocs: Vec::new(),
            }],
            vec![],
        );
        verify_cell(&cell(&doc), &VerifyOptions::default())
            .expect("a ZT0 transfer of a value with no provenance is not this rule's concern");
    }

    /// A word the pass does not decode still ends a `mov` chain: a load's
    /// result is not something the scan can attribute, so the branch after it
    /// is admitted. The plan's “Not claimed” records the gap this leaves.
    #[test]
    fn a_copy_chain_ends_at_an_undecoded_word() {
        // `mov x5, x21`; the permanently undefined word `0x0000_0000`; `br
        // x5`: the word is not decoded, so the whole state is dropped and the
        // branch is admitted. The scalar, SIMD/FP and SVE forms the pass
        // decodes are covered by `a_copy_survives_an_unrelated_load_or_store`.
        let words = vec![BTI_C, 0xAA15_03E5, 0x0000_0000, 0xD61F_00A0];
        let doc = avce(
            "aarch64",
            vec![AvceFn {
                name: "main".to_string(),
                body: padded_body(&words),
                relocs: Vec::new(),
            }],
            vec![],
        );
        verify_cell(&cell(&doc), &VerifyOptions::default())
            .expect("an undecoded word is not a proof about what the register holds");
    }

    /// An ordinary load or store that writes another register no longer ends
    /// a copy: the pass decodes the plain load/store forms far enough to name
    /// the general registers they write, so an unrelated load, a store, a
    /// write-back form, a pair load, a prefetch, a memory-tag store, an
    /// exclusive/ordered load or store, an atomic read-modify-write or a
    /// compare-and-swap, an unprivileged atomic read-modify-write form, a
    /// memory copy or memory set (FEAT_MOPS), an ordered or acquire/release
    /// pair form (FEAT_LRCPC3 `ldiapp`/`stilp`, FEAT_LSCP `ldap`/`ldapp`/
    /// `stlp`), a
    /// data-processing (1 source) form, a min/max immediate (CSSC) form or a
    /// checked pointer add/subtract (`addpt`/`subpt`) between `mov x5, x21`
    /// and `br x5` does not launder the copy. A load that writes the copy itself, or a write-back,
    /// exclusive
    /// status or atomic destination that overwrites the copy's register, still
    /// ends it.
    #[test]
    fn a_copy_survives_an_unrelated_load_or_store() {
        for word in [
            0xF940_0006u32, // ldr x6, [x0]
            0xB940_0006,    // ldr w6, [x0]
            0x3940_0006,    // ldrb w6, [x0]
            0xB980_0006,    // ldrsw x6, [x0]
            0xF840_8406,    // ldr x6, [x0], #8 (post-index)
            0xF840_8C06,    // ldr x6, [x0, #8]! (pre-index)
            0xF861_6806,    // ldr x6, [x0, x1]
            0x5800_01A6,    // ldr x6, <literal>
            0xA940_1C06,    // ldp x6, x7, [x0]
            0xF980_0000,    // prfm pldl1keep, [x0]
            0xF880_8000,    // prfum pldl1keep, [x0, #8]
            0xF8A1_6800,    // prfm pldl1keep, [x0, x1]
            0xD800_0000,    // prfm pldl1keep, <literal>
            0xD920_0020,    // stzgm x0, [x1]
            0xD9A0_0020,    // stgm x0, [x1]
            0xD920_0820,    // stg x0, [x1]
            0xD960_0820,    // stzg x0, [x1]
            0xD9A0_0820,    // st2g x0, [x1]
            0xD9E0_0820,    // stz2g x0, [x1]
            0xD920_1420,    // stg x0, [x1], #16 (post-index writes x1)
            0xD9E0_2C20,    // stz2g x0, [x1, #32]! (pre-index writes x1)
            0xD920_0805,    // stg x5, [x0]: reads x5 as the tag, writes no register
            0xD960_0006,    // ldg x6, [x0]
            0xD9E0_0006,    // ldgm x6, [x0]
            0x9AC1_0006,    // subp x6, x0, x1
            0xBAC1_0006,    // subps x6, x0, x1
            0x9AC1_001F,    // subp xzr, x0, x1 (writes no general register)
            0xBAC1_001F,    // cmpp x0, x1 (writes flags only)
            0x9AC1_1006,    // irg x6, x0, x1
            0x9AC1_101F,    // irg sp, x0, x1 (writes sp, not a copy)
            0x9AC1_1406,    // gmi x6, x0, x1
            0x9AC1_141F,    // gmi xzr, x0, x1 (writes no general register)
            0x9A02_2026,    // addpt x6, x1, x2
            0xDA02_2026,    // subpt x6, x1, x2
            0x9A02_3C26,    // addpt x6, x1, x2, lsl #7
            0xDA02_2C26,    // subpt x6, x1, x2, lsl #3
            0x9A02_203F,    // addpt sp, x1, x2 (writes sp, not x5)
            0x38C0_3C06,    // ldrsb w6, [x0, #3]! (writes x6 and x0)
            0x38C0_3406,    // ldrsb w6, [x0], #3 (writes x6 and x0)
            0x38DF_D006,    // ldursb w6, [x0, #-3]
            0x38E2_6806,    // ldrsb w6, [x0, x2]
            0x38C0_3806,    // ldtrsb w6, [x0, #3]
            0x78A2_7806,    // ldrsh x6, [x0, x2, lsl #1]
            0xB880_3406,    // ldrsw x6, [x0], #3 (writes x6 and x0)
            0xB880_3806,    // ldtrsw x6, [x0, #3]
            0x3880_3C06,    // ldrsb x6, [x0, #3]! (writes x6 and x0)
            0x789F_D006,    // ldursh x6, [x0, #-3]
            0xF87F_E406,    // ldraa x6, [x0, #-16] (negative offset, bit 22 set)
            0xF8FF_E406,    // ldrab x6, [x0, #-16] (negative offset, bit 22 set)
            0xD940_8006,    // ldapur x6, [x0, #8]
            0x9940_8006,    // ldapur w6, [x0, #8]
            0x1940_1006,    // ldapurb w6, [x0, #1]
            0x5940_2006,    // ldapurh w6, [x0, #2]
            0x1980_1006,    // ldapursb x6, [x0, #1]
            0x5980_2006,    // ldapursh x6, [x0, #2]
            0x9980_4006,    // ldapursw x6, [x0, #4]
            0x19C0_1006,    // ldapursb w6, [x0, #1]
            0x59C0_2006,    // ldapursh w6, [x0, #2]
            0xD900_8020,    // stlur x0, [x1, #8]
            0x9900_8020,    // stlur w0, [x1, #8]
            0x1900_1020,    // stlurb w0, [x1, #1]
            0x5900_2020,    // stlurh w0, [x1, #2]
            0xF83F_9028,    // st64b x8, [x1]
            0xF826_B028,    // st64bv x6, x8, [x1]: status writes x6
            0xF826_A028,    // st64bv0 x6, x8, [x1]: status writes x6
            0xF83F_D006,    // ld64b x6, [x0]
            0x3DC0_0000,    // ldr q0, [x0]
            0x3D80_0020,    // str q0, [x1]
            0xFD40_0000,    // ldr d0, [x0]
            0xFD00_0020,    // str d0, [x1]
            0x3CC0_8000,    // ldur q0, [x0, #8]
            0x3C80_8020,    // stur q0, [x1, #8]
            0x3CE1_6800,    // ldr q0, [x0, x1]
            0x3CA2_6820,    // str q0, [x1, x2]
            0x3CC1_0400,    // ldr q0, [x0], #16 (post-index writes x0)
            0x3C81_0C20,    // str q0, [x1, #16]! (pre-index writes x1)
            0x7C41_0C03,    // ldr h3, [x0, #16]! (pre-index writes x0)
            0x3C15_943A,    // str b26, [x1], #-167 (post-index writes x1)
            0x4C40_7000,    // ld1 {v0.16b}, [x0]
            0x4C00_7020,    // st1 {v0.16b}, [x1]
            0x4CDF_7020,    // ld1 {v0.16b}, [x1], #16 (post-index writes x1)
            0x4C9F_7020,    // st1 {v0.16b}, [x1], #16 (post-index writes x1)
            0x0D40_0000,    // ld1 {v0.b}[0], [x0]
            0x0D00_0020,    // st1 {v0.b}[0], [x1]
            0x0DDF_0020,    // ld1 {v0.b}[0], [x1], #1 (post-index writes x1)
            0x0D9F_0020,    // st1 {v0.b}[0], [x1], #1 (post-index writes x1)
            0x4DC1_C020,    // ld1r {v0.16b}, [x1], x1 (post-index writes x1)
            0x9C00_01A0,    // ldr q0, <literal>
            0xAD40_0400,    // ldp q0, q1, [x0]
            0xAD00_0420,    // stp q0, q1, [x1]
            0x8580_4000,    // ldr z0, [x0]
            0xE580_4020,    // str z0, [x1]
            0xA400_A000,    // ld1b {z0.b}, p0/z, [x0]
            0xE400_E020,    // st1b {z0.b}, p0, [x1]
            0xA540_A000,    // ld1w {z0.s}, p0/z, [x0]
            0xE5E0_E020,    // st1d {z0.d}, p0, [x1]
            0xE001_0000,    // ld1b {za0h.b[w12, 0]}, p0/z, [x0, x1]
            0xE041_0000,    // ld1h {za0h.h[w12, 0]}, p0/z, [x0, x1, lsl #1]
            0xE081_0000,    // ld1w {za0h.s[w12, 0]}, p0/z, [x0, x1, lsl #2]
            0xE0C1_0000,    // ld1d {za0h.d[w12, 0]}, p0/z, [x0, x1, lsl #3]
            0xE021_0000,    // st1b {za0h.b[w12, 0]}, p0, [x0, x1]
            0xE061_0000,    // st1h {za0h.h[w12, 0]}, p0, [x0, x1, lsl #1]
            0xE0A1_0000,    // st1w {za0h.s[w12, 0]}, p0, [x0, x1, lsl #2]
            0xE0E1_0000,    // st1d {za0h.d[w12, 0]}, p0, [x0, x1, lsl #3]
            0xE1D8_F16A,    // ld1q {za10v.q[w15, 0]}, p4/z, [x11, x24, lsl #4]
            0xE1E4_B06C,    // st1q {za12v.q[w13, 0]}, p4, [x3, x4, lsl #4]
            0xE100_614C,    // ldr za[w15, 12], [x10, #12, mul vl]
            0xE120_0121,    // str za[w12, 1], [x9, #1, mul vl]
            0x8081_1220,    // fmopa za0.s, p4/m, p0/m, z17.s, z1.s
            0xA081_2000,    // smopa za0.s, p0/m, p1/m, z0.b, z1.b
            0xA081_2008,    // smopa za0.s, p0/m, p1/m, z0.h, z1.h
            0xA1A1_2000,    // umopa za0.s, p0/m, p1/m, z0.b, z1.b
            0xA0A1_2000,    // sumopa za0.s, p0/m, p1/m, z0.b, z1.b
            0xA081_2010,    // smops za0.s, p0/m, p1/m, z0.b, z1.b
            0xA040_E000,    // ld1d {z0.d-z3.d}, pn8/z, [x0]
            0xA060_E000,    // st1d {z0.d-z3.d}, pn8, [x0]
            0xA040_E001,    // ldnt1d {z0.d-z3.d}, pn8/z, [x0]
            0xA060_E001,    // stnt1d {z0.d-z3.d}, pn8, [x0]
            0xA140_6000,    // ld1d {z0.d, z8.d}, pn8/z, [x0]
            0xC082_01E2,    // mov z2.s, p0/m, za3h.s[w12, 3]
            0xC04E_13EC,    // movt zt0[8], x12 (writes ZT0, not x5)
            0xC04F_03E4,    // movt zt0[0, mul vl], z4 (writes ZT0, not x5)
            0xC04C_63EE,    // movt x14, zt0[48] (writes x14, not x5)
            0xA410_A000,    // ldnf1b {z0.b}, p0/z, [x0]
            0xA41F_6000,    // ldff1b {z0.b}, p0/z, [x0]
            0x8501_4000,    // ld1w {z0.s}, p0/z, [x0, z1.s, uxtw]
            0xC581_4000,    // ld1d {z0.d}, p0/z, [x0, z1.d, uxtw]
            0xA420_E000,    // ld2b {z0.b-z1.b}, p0/z, [x0]
            0xE430_E020,    // st2b {z0.b-z1.b}, p0, [x1]
            0xA400_E000,    // ldnt1b {z0.b}, p0/z, [x0]
            0xE410_E020,    // stnt1b {z0.b}, p0, [x1]
            0x85C0_0000,    // prfb pldl1keep, p0, [x0]
            0x4EA1_8400,    // add v0.4s, v0.4s, v1.4s
            0x1E62_2820,    // fadd d0, d1, d2
            0x0E04_3C26,    // mov w6, v1.s[0] (umov writes w6)
            0x4E08_3C26,    // mov x6, v1.d[0] (umov writes x6)
            0x0E01_2C26,    // smov w6, v1.b[0]
            0x1E26_0026,    // fmov w6, s1
            0x9E78_0026,    // fcvtzs x6, d1
            0x9E58_E026,    // fcvtzs x6, d1, #8
            0x9A02_0026,    // adc x6, x1, x2
            0xDA02_0026,    // sbc x6, x1, x2
            0xFA41_0000,    // ccmp x0, x1, #0, eq
            0xBA02_04C0,    // rmif x6, #4, #0
            0x3A00_08CD,    // setf8 w6
            0x3A00_48CD,    // setf16 w6
            0x9181_0806,    // addg x6, x0, #16, #2 (writes x6, not x5)
            0xD181_0806,    // subg x6, x0, #16, #2 (writes x6, not x5)
            0xD503_251F,    // chkfeat x16 (writes x16, not x5)
            0xD50B_7726,    // gcspopm x6 (writes x6)
            0xD50B_7766,    // gcsss2 x6 (writes x6)
            0xD50B_7706,    // gcspushm x6 (stores to the guarded stack)
            0xD50B_7746,    // gcsss1 x6 (stores to the guarded stack)
            0xF820_0406,    // ldraa x6, [x0] (writes x6, not x5)
            0xF8A0_1426,    // ldrab x6, [x1, #8] (writes x6, not x5)
            0xF8BF_C006,    // ldapr x6, [x0] (writes x6, not x5)
            0x38BF_C006,    // ldaprb w6, [x0] (writes w6, not x5)
            0x78BF_C006,    // ldaprh w6, [x0] (writes w6, not x5)
            0xD420_0000,    // brk #0 (writes no GPR)
            0xD440_0000,    // hlt #0 (writes no GPR)
            0xD4A0_0003,    // dcps3 (writes no GPR)
            0xF401_0020,    // cbgt x0, x1, +4 (writes no GPR)
            0xF500_0020,    // cbgt x0, #0, +4
            0x75D7_8020,    // cbeq w0, #47, +4
            0x7401_8020,    // cbbgt w0, w1, +4
            0x7401_C020,    // cbhgt w0, w1, +4
            0xDAC0_0026,    // rbit x6, x1 (writes x6, not x5)
            0xDAC0_0426,    // rev16 x6, x1
            0xDAC0_0826,    // rev32 x6, x1
            0xDAC0_0C26,    // rev x6, x1
            0x5AC0_0826,    // rev w6, w1
            0xDAC0_1026,    // clz x6, x1
            0x5AC0_1426,    // cls w6, w1
            0xDAC1_0026,    // pacia x6, x1
            0xDAC1_1426,    // autib x6, x1
            0xDAC1_23E6,    // paciza x6
            0xDAC1_3FE6,    // autdzb x6
            0xDAC1_43E6,    // xpaci x6
            0xDAC1_47E6,    // xpacd x6
            0xDAC0_003F,    // rbit xzr, x1 (writes no GPR)
            0x91C0_0426,    // smax x6, x1, #1 (writes x6, not x5)
            0x11CB_FC26,    // smin w6, w1, #-1
            0x91C4_0426,    // umax x6, x1, #1
            0x11CC_0426,    // umin w6, w1, #1
            0x91C0_043F,    // smax xzr, x1, #1 (writes no GPR)
            0x0421_0000,    // add z0.b, z0.b, z1.b
            0x25A1_1400,    // whilelt p0.s, x0, x1
            0x04E1_4C00,    // index z0.d, x0, x1
            0x05A1_C000,    // sel z0.s, p0, z0.s, z1.s
            0x0420_E3E6,    // cntb x6
            0x0460_E3E6,    // cnth x6
            0x04A2_E086,    // cntw x6, vl4, mul #3
            0x04E4_E046,    // cntd x6, vl2, mul #5
            0x0430_E3E6,    // incb x6
            0x0430_E7E6,    // decb x6
            0x04F0_E3E6,    // incd x6
            0x0421_F906,    // sqdecb x6, w6, vl8, mul #2
            0x043C_F44E,    // uqincb x14, vl2, mul #13
            0x04A4_FEE0,    // uqdecw w0, #23, mul #5
            0x252C_8806,    // incp x6, p0.b
            0x252D_8806,    // decp x6, p0.b
            0x2528_8C06,    // sqincp x6, p0.b
            0x252A_8C06,    // sqdecp x6, p0.b
            0x2529_8C06,    // uqincp x6, p0.b
            0x252B_8C06,    // uqdecp x6, p0.b
            0x2520_8026,    // cntp x6, p0, p1.b
            0x2521_8026,    // firstp x6, p0, p1.b
            0x2522_8026,    // lastp x6, p0, p1.b
            0x05E0_A026,    // lasta x6, p0, z1.d
            0x05E1_A026,    // lastb x6, p0, z1.d
            0x05F0_A026,    // clasta x6, p0, x6, z1.d
            0x05F1_A026,    // clastb x6, p0, x6, z1.d
            0x0427_5026,    // addvl x6, x7, #1
            0x0431_5C4E,    // addsvl x14, x17, #-30
            0x0467_5046,    // addpl x6, x7, #2
            0x0460_5D32,    // addspl x18, x0, #-23
            0x04BF_5086,    // rdvl x6, #4
            0x04BF_58C0,    // rdsvl x0, #6
            0x25E7_20C0,    // ctermeq x6, x7
            0x25E7_20D0,    // ctermne x6, x7
            0xC85F_7C06,    // ldxr x6, [x0]
            0x885F_7C06,    // ldxr w6, [x0]
            0xC85F_FC06,    // ldaxr x6, [x0]
            0xC8DF_FC06,    // ldar x6, [x0]
            0x88DF_FC06,    // ldar w6, [x0]
            0xC8DF_7C06,    // ldlar x6, [x0]
            0xC87F_1C06,    // ldxp x6, x7, [x0]
            0xC87F_9C06,    // ldaxp x6, x7, [x0]
            0xC806_7C20,    // stxr w6, x0, [x1]: writes status x6
            0xC806_FC20,    // stlxr w6, x0, [x1]
            0xC826_1C20,    // stxp w6, x0, x7, [x1]
            0xC826_9C20,    // stlxp w6, x0, x7, [x1]
            0xC89F_FC20,    // stlr x0, [x1]
            0xC89F_7C20,    // stllr x0, [x1]
            0xF820_0026,    // ldadd x0, x6, [x1]
            0xF820_8026,    // swp x0, x6, [x1]
            0xF826_003F,    // stadd x6, [x1]
            0xF820_3026,    // ldset x0, x6, [x1]
            0xF820_5026,    // ldsmin x0, x6, [x1]
            0xF820_6026,    // ldumax x0, x6, [x1]
            0xC8A0_7C26,    // cas x0, x6, [x1]
            0xC8E0_FC26,    // casal x0, x6, [x1]
            0x08A0_7C26,    // casb w0, w6, [x1]
            0x48A0_7C26,    // cash w0, w6, [x1]
            0x4820_7C46,    // casp x0, x1, x6, x7, [x2]
            0x5920_0426,    // ldtadd x0, x6, [x1]
            0x5920_1426,    // ldtclr x0, x6, [x1]
            0x5920_3426,    // ldtset x0, x6, [x1]
            0x5920_8426,    // swpt x0, x6, [x1]
            0x1920_0426,    // ldtadd w0, w6, [x1]
            0x59A0_0426,    // ldtadda x0, x6, [x1]
            0x5960_0426,    // ldtaddl x0, x6, [x1]
            0x5920_043F,    // sttadd x0, [x1] (writes no GPR)
            0x1901_0440,    // cpyfp [x0]!, [x1]!, x2!
            0x1941_0440,    // cpyfm [x0]!, [x1]!, x2!
            0x1981_0440,    // cpyfe [x0]!, [x1]!, x2!
            0x1D01_0440,    // cpyp [x0]!, [x1]!, x2!
            0x1901_1440,    // cpyfpwt [x0]!, [x1]!, x2!
            0x1901_07E0,    // cpyfp [x0]!, [x1]!, xzr! (writes no xzr)
            0x19C2_0420,    // setp [x0]!, x1!, x2
            0x19C2_8420,    // sete [x0]!, x1!, x2
            0x1DC2_0420,    // setgp [x0]!, x1!, x2
            0x19DF_0420,    // setp [x0]!, x1!, xzr (source is xzr)
            0xD941_0840,    // ldiapp x0, x1, [x2], #16 (writes x0, x1, x2)
            0xD941_1840,    // ldiapp x0, x1, [x2] (no writeback)
            0x9941_1840,    // ldiapp w0, w1, [x2] (32-bit no writeback)
            0xD941_5840,    // ldap x0, x1, [x2]
            0xD941_7840,    // ldapp x0, x1, [x2]
            0xD901_1840,    // stilp x0, x1, [x2]
            0xD901_5840,    // stlp x0, x1, [x2]
            0xF900_0020,    // str x0, [x1]
            0xB900_0020,    // str w0, [x1]
            0xF800_8420,    // str x0, [x1], #8
            0xA900_0440,    // stp x0, x1, [x2]
        ] {
            let words = vec![BTI_C, 0xAA15_03E5, word, 0xD61F_00A0];
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = match verify_cell(&cell(&doc), &VerifyOptions::default()) {
                Ok(_) => panic!("{word:#010x}: an unrelated load or store must not launder a copy"),
                Err(refused) => refused,
            };
            assert!(
                refused.contains("`br x5`") && refused.contains("copied from x21"),
                "{word:#010x}: {refused}"
            );
        }
        for word in [
            0x9181_0805u32, // addg x5, x0, #16, #2: writes the copy's register
            0xD181_0805,    // subg x5, x0, #16, #2: writes the copy's register
            0x9AC1_0005,    // subp x5, x0, x1: writes the copy's register
            0xBAC1_0005,    // subps x5, x0, x1: writes the copy's register
            0x9AC1_1005,    // irg x5, x0, x1: writes the copy's register
            0x9AC1_1405,    // gmi x5, x0, x1: writes the copy's register
            0x9A02_2025,    // addpt x5, x1, x2: writes the copy's register
            0xDA02_2025,    // subpt x5, x1, x2: writes the copy's register
            0x38C0_3C05,    // ldrsb w5, [x0, #3]!: writes the copy's register
            0x38C0_34A6,    // ldrsb w6, [x5], #3: write-back overwrites x5
            0xB880_3805,    // ldtrsw x5, [x0, #3]: writes the copy's register
            0x78A2_7805,    // ldrsh x5, [x0, x2, lsl #1]: writes the copy's register
            0x38DF_D005,    // ldursb w5, [x0, #-3]: writes the copy's register
            0xB8A1_6805,    // ldrsw x5, [x0, x1]: writes the copy's register
            0xF87F_E405,    // ldraa x5, [x0, #-16]: writes the copy's register
            0xF8FF_ECA6,    // ldrab x6, [x5, #-16]!: write-back overwrites x5
            0xF940_0005,    // ldr x5, [x0]: writes the copy's register
            0xF840_84A6,    // ldr x6, [x5], #8: write-back overwrites x5
            0xF840_8CA6,    // ldr x6, [x5, #8]! (pre-index overwrites x5)
            0xD920_14A0,    // stg x0, [x5], #16: post-index overwrites x5
            0xD9E0_2CA0,    // stz2g x0, [x5, #32]! (pre-index overwrites x5)
            0xD960_0005,    // ldg x5, [x0]: writes the copy's register
            0xD9E0_0005,    // ldgm x5, [x0]: writes the copy's register
            0xD940_8005,    // ldapur x5, [x0, #8]: writes the copy's register
            0x9980_4005,    // ldapursw x5, [x0, #4]: writes the copy's register
            0x19C0_1005,    // ldapursb w5, [x0, #1]: writes the copy's register
            0x59C0_2005,    // ldapursh w5, [x0, #2]: writes the copy's register
            0xF825_B028,    // st64bv x5, x8, [x1]: status writes the copy's register
            0xF825_A028,    // st64bv0 x5, x8, [x1]: status writes the copy's register
            0xF83F_D005,    // ld64b x5, [x0]: writes the copy's register
            0xF8BF_C005,    // ldapr x5, [x0]: writes the copy's register
            0x38BF_C005,    // ldaprb w5, [x0]: writes the copy's register
            0x78BF_C005,    // ldaprh w5, [x0]: writes the copy's register
            0xC805_7C20,    // stxr w5, x0, [x1]: status register writes x5
            0xC825_1C20,    // stxp w5, x0, x7, [x1]: status register writes x5
            0xC85F_7C05,    // ldxr x5, [x0]: writes the copy's register
            0xC87F_1C05,    // ldxp x5, x7, [x0]: writes the copy's register
            0xF8E0_0025,    // ldaddal x0, x5, [x1]: Rt writes x5
            0xF820_8025,    // swp x0, x5, [x1]: Rt writes x5
            0xC8A5_7C26,    // cas x5, x6, [x1]: Ws writes x5
            0x4824_7C46,    // casp x4, x5, x6, x7, [x2]: Ws pair writes x5
            0x5920_0425,    // ldtadd x0, x5, [x1]: Rt writes x5
            0x5920_8425,    // swpt x0, x5, [x1]: Rt writes x5
            0x1901_0445,    // cpyfp [x5]!, [x1]!, x2!: Xd writes x5
            0x1901_04A0,    // cpyfp [x0]!, [x1]!, x5!: Xn writes x5
            0x1945_0440,    // cpyfm [x0]!, [x5]!, x2!: Xs writes x5
            0x19C2_0425,    // setp [x5]!, x1!, x2: Xd writes x5
            0x19C2_04A0,    // setp [x0]!, x5!, x2: Xn writes x5
            0xD941_0845,    // ldiapp x5, x1, [x2], #16: Rt writes x5
            0xD945_0840,    // ldiapp x0, x5, [x2], #16: Rt2 writes x5
            0xD941_08A0,    // ldiapp x0, x1, [x5], #16: write-back base writes x5
            0xD941_5845,    // ldap x5, x1, [x2]: Rt writes x5
            0xD945_5840,    // ldap x0, x5, [x2]: Rt2 writes x5
            0xD941_7845,    // ldapp x5, x1, [x2]: Rt writes x5
            0xD945_7840,    // ldapp x0, x5, [x2]: Rt2 writes x5
            0xD901_08A0,    // stilp x0, x1, [x5, #-16]!: write-back base writes x5
            0xDAC0_0025,    // rbit x5, x1: writes the copy's register
            0x5AC0_0825,    // rev w5, w1: writes the copy's register
            0xDAC1_0025,    // pacia x5, x1: writes the copy's register
            0xDAC1_43E5,    // xpaci x5: writes the copy's register
            0x91C0_0425,    // smax x5, x1, #1: writes the copy's register
            0x11CC_0425,    // umin w5, w1, #1: writes the copy's register
            0x3CC1_04A0,    // ldr q0, [x5], #16: write-back overwrites x5
            0x3C81_04A0,    // str q0, [x5], #16: write-back overwrites x5
            0x3CC1_0CA0,    // ldr q0, [x5, #16]!: write-back overwrites x5
            0x3C81_0CA0,    // str q0, [x5, #16]!: write-back overwrites x5
            0x4CDF_70A0,    // ld1 {v0.16b}, [x5], #16: post-index overwrites x5
            0x4C9F_70A0,    // st1 {v0.16b}, [x5], #16: post-index overwrites x5
            0x0DDF_00A0,    // ld1 {v0.b}[0], [x5], #1: post-index overwrites x5
            0x0D9F_00A0,    // st1 {v0.b}[0], [x5], #1: post-index overwrites x5
            0x4DC1_C0A0,    // ld1r {v0.16b}, [x5], x1: post-index overwrites x5
            0xACC1_04A0,    // ldp q0, q1, [x5], #32: base counted as written
            0xAD81_04A0,    // stp q0, q1, [x5, #32]!: base counted as written
            0x0420_E3E5,    // cntb x5: writes the copy's register
            0x0430_E3E5,    // incb x5
            0x0430_E7E5,    // decb x5
            0x0421_F105,    // sqincb x5, w5, vl8, mul #2
            0x0421_F905,    // sqdecb x5, w5, vl8, mul #2
            0x0420_F405,    // uqincb w5, pow2
            0x0420_FC05,    // uqdecb w5, pow2
            0x252C_8805,    // incp x5, p0.b
            0x252D_8805,    // decp x5, p0.b
            0x2520_8025,    // cntp x5, p0, p1.b
            0x2521_8025,    // firstp x5, p0, p1.b
            0x2522_8025,    // lastp x5, p0, p1.b
            0x05E0_A025,    // lasta x5, p0, z1.d
            0x05E1_A025,    // lastb x5, p0, z1.d
            0x05F0_A025,    // clasta x5, p0, x5, z1.d
            0x05F1_A025,    // clastb x5, p0, x5, z1.d
            0x0427_5025,    // addvl x5, x7, #1
            0x0467_5025,    // addpl x5, x7, #1
            0x04BF_5085,    // rdvl x5, #4
            0x04BF_58C5,    // rdsvl x5, #6
            0x0E04_3C25,    // mov w5, v1.s[0]: writes the copy's register
            0x4E08_3C25,    // mov x5, v1.d[0]: writes the copy's register
            0x0E01_2C25,    // smov w5, v1.b[0]
            0x1E26_0025,    // fmov w5, s1
            0x9E78_0025,    // fcvtzs x5, d1
            0x9E58_E025,    // fcvtzs x5, d1, #8
            0x9A02_0025,    // adc x5, x1, x2
            0xDA02_0025,    // sbc x5, x1, x2
            0xD50B_7725,    // gcspopm x5: writes the copy's register
            0xD50B_7765,    // gcsss2 x5: writes the copy's register
            0xF820_0405,    // ldraa x5, [x0]: writes the copy's register
            0xF8A0_1CA6,    // ldrab x6, [x5, #8]!: write-back overwrites x5
            0xC04C_23E5,    // movt x5, zt0[16]: writes the copy's register
        ] {
            let words = vec![BTI_C, 0xAA15_03E5, word, 0xD61F_00A0];
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect("a word that overwrites the copied register ends the copy");
        }
    }

    /// The SVE address arithmetic with a zero immediate is an identity copy of
    /// its source register, so it cannot launder a copy; a nonzero immediate
    /// writes a new value and ends the copy.
    #[test]
    fn an_sve_address_add_with_zero_immediate_copies() {
        for (word, branch, through) in [
            (0x0425_5006u32, 0xD61F_00C0u32, "`br x6`"), // addvl x6, x5, #0; br x6
            (0x0465_5006, 0xD61F_00C0, "`br x6`"),       // addpl x6, x5, #0; br x6
            (0x0435_5005, 0xD61F_00A0, "`br x5`"),       // addvl x5, x21, #0; br x5
        ] {
            // A copy of x21 may be carried through the zero-add identifier
            // into another register, and the branch through it is refused.
            let words = vec![BTI_C, 0xAA15_03E5, word, branch];
            let doc = avce(
                "aarch64",
                vec![AvceFn {
                    name: "main".to_string(),
                    body: padded_body(&words),
                    relocs: Vec::new(),
                }],
                vec![],
            );
            let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
                .expect_err("a zero-immediate SVE address add is a copy");
            assert!(
                refused.contains(through) && refused.contains("copied from x21"),
                "{word:#010x}: {refused}"
            );
        }
        // A nonzero immediate changes the value, so the copy ends.
        let words = vec![BTI_C, 0xAA15_03E5, 0x0427_5025, 0xD61F_00A0];
        let doc = avce(
            "aarch64",
            vec![AvceFn {
                name: "main".to_string(),
                body: padded_body(&words),
                relocs: Vec::new(),
            }],
            vec![],
        );
        verify_cell(&cell(&doc), &VerifyOptions::default())
            .expect("a nonzero immediate writes a new address and ends the copy");
        // `rdvl` writes a constant, so a branch through its destination is
        // admitted even though the copy in x5 is still live.
        let words = vec![BTI_C, 0xAA15_03E5, 0x04BF_5086, 0xD61F_00C0];
        let doc = avce(
            "aarch64",
            vec![AvceFn {
                name: "main".to_string(),
                body: padded_body(&words),
                relocs: Vec::new(),
            }],
            vec![],
        );
        verify_cell(&cell(&doc), &VerifyOptions::default())
            .expect("rdvl writes a constant and does not copy its source");
    }

    /// The pass follows a copy across a branch target, because provenance is a
    /// dataflow over the control-flow graph now rather than a straight-line
    /// table: a `b` to the `br` carries the state, and a join keeps only what
    /// every path agrees on (`merge`), so an overwrite on one arm drops it.
    /// `cbz x0, +8` is `0xb4000040`.
    #[test]
    fn a_copy_chain_survives_a_branch_target() {
        // `mov x5, x21`; `b +4`; `br x5`: one path into the branch, and it
        // carries the copy, so the laundered branch is still refused.
        let words = vec![BTI_C, 0xAA15_03E5, 0x1400_0001, 0xD61F_00A0];
        let doc = avce(
            "aarch64",
            vec![AvceFn {
                name: "main".to_string(),
                body: padded_body(&words),
                relocs: Vec::new(),
            }],
            vec![],
        );
        let refused = verify_cell(&cell(&doc), &VerifyOptions::default())
            .expect_err("a copy that crosses a branch target is still a copy");
        assert!(refused.contains("`br x5`"), "{refused}");
        assert!(refused.contains("copied from x21"), "{refused}");

        // `mov x5, x21`; `cbz x0, +8`; `mov x5, x0`; `br x5`: the two arms
        // disagree about x5 at the join, so nothing is proven and the branch
        // is admitted — the merge is an intersection, not a union.
        let words = vec![BTI_C, 0xAA15_03E5, 0xB400_0040, 0xAA00_03E5, 0xD61F_00A0];
        let doc = avce(
            "aarch64",
            vec![AvceFn {
                name: "main".to_string(),
                body: padded_body(&words),
                relocs: Vec::new(),
            }],
            vec![],
        );
        verify_cell(&cell(&doc), &VerifyOptions::default())
            .expect("a join keeps only what every path proves");
    }

    /// A cell laid out by hand: `build_cell` will not place a reloc past the
    /// laid-out text or a supervisor call outside a body, so fixtures for both
    /// cases are written here, signed the same way the builder signs. `text`
    /// is a full 4 KiB section and `main` covers its first 16 bytes.
    fn raw_cell(text: &[u8], relocs: &[(u64, &str)]) -> Vec<u8> {
        use ml_dsa::{KeyInit, MlDsa65, SignatureEncoding, Signer, SigningKey};
        assert_eq!(text.len(), 4096, "the fixture's text section is one page");
        let caps = br#"{"capabilities":[]}"#;
        let mut b: Vec<u8> = Vec::new();
        b.extend_from_slice(b"AVMC");
        b.extend_from_slice(&crate::cell_builder::AVMC_VERSION.to_le_bytes());
        b.extend_from_slice(&2u16.to_le_bytes()); // aarch64
        b.extend_from_slice(&[1u8; 32]);
        b.extend_from_slice(&(caps.len() as u32).to_le_bytes());
        b.extend_from_slice(caps);
        b.extend_from_slice(&(text.len() as u32).to_le_bytes());
        b.extend_from_slice(text);
        b.extend_from_slice(&(text.len() as u32).to_le_bytes()); // data_start: no data
                                                                 // One symdef covering 0..16 of the text.
        b.extend_from_slice(&1u32.to_le_bytes());
        b.extend_from_slice(&4u32.to_le_bytes());
        b.extend_from_slice(b"main");
        b.extend_from_slice(&0u64.to_le_bytes());
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes()); // no imports
        b.extend_from_slice(&(relocs.len() as u32).to_le_bytes());
        for (offset, symbol) in relocs {
            b.extend_from_slice(&offset.to_le_bytes());
            b.extend_from_slice(&0i64.to_le_bytes());
            for s in ["abs64", symbol] {
                b.extend_from_slice(&(s.len() as u32).to_le_bytes());
                b.extend_from_slice(s.as_bytes());
            }
        }
        let key = SigningKey::<MlDsa65>::new_from_slice(&SEED).expect("32-byte seed");
        b.extend_from_slice(key.sign(&b).to_bytes().as_slice());
        b
    }

    /// The text section with a valid padded entry (`bti c; ret`) in 0..8 and
    /// zeros everywhere else.
    fn entry_text() -> Vec<u8> {
        let mut text = vec![0u8; 4096];
        text[..4].copy_from_slice(&BTI_C.to_le_bytes());
        text[4..8].copy_from_slice(&0xD65F03C0u32.to_le_bytes());
        text
    }

    fn cell_with_reloc_at(offset: u64, symbol: &str) -> Vec<u8> {
        raw_cell(&entry_text(), &[(offset, symbol)])
    }

    #[test]
    fn a_direct_branch_that_leaves_the_text_is_refused() {
        // `b`/`bl` imm26 and `b.cond` imm19, encoded here rather than
        // assembled: the same opcode with a small immediate is admitted, and a
        // target outside the 4 KiB section is refused.
        for (word, name, outside) in [
            (0x1400_0010u32, "`b`", false),      // b +64: inside, in the padding
            (0x15FF_FFFF, "`b`", true),          // b +0x7fffffc: past it
            (0x17FF_FFFE, "`b`", true),          // b -8 from offset 4: before it
            (0x9400_0010, "`bl`", false),        // bl +64: inside
            (0x97FF_FFFE, "`bl`", true),         // bl -8 from offset 4: before it
            (0x5400_0210u32, "`b.cond`", false), // b.eq +64: inside
            (0x547F_FFE0, "`b.cond`", true),     // b.eq +0xffffc: past it
            (0xF401_0200, "compare-and-branch", false), // cbgt x0, x1, +64: inside
            (0xF401_2000, "compare-and-branch", true), // cbgt x0, x1, -1024 from offset 4
            (0x75D7_A000, "compare-and-branch", true), // cbeq w0, #47, -1024 from offset 4
            (0x7401_A000, "compare-and-branch", true), // cbbgt w0, w1, -1024 from offset 4
            (0x7401_E000, "compare-and-branch", true), // cbhgt w0, w1, -1024 from offset 4
        ] {
            let mut text = entry_text();
            text[4..8].copy_from_slice(&word.to_le_bytes());
            let verdict = verify_cell(&raw_cell(&text, &[]), &VerifyOptions::default());
            match (outside, verdict) {
                (false, Ok(_)) => {}
                (true, Err(error)) => {
                    assert!(error.starts_with(LFI_VERIFY), "{error}");
                    assert!(error.contains(name), "{error}");
                    assert!(error.contains("outside this cell's text"), "{error}");
                }
                (outside, verdict) => {
                    panic!("{word:#010x}: outside={outside}, verdict={verdict:?}")
                }
            }
        }
    }

    /// L4 helper reachability: a body can branch past its recorded range into
    /// the text between bodies (a branch whose target is still in this cell is
    /// admitted), so a supervisor call parked in that text must be refused too
    /// — the whole section is scanned, not just the symdefs.
    #[test]
    fn a_supervisor_call_outside_every_body_is_still_refused() {
        for (word, name) in [(0xD400_0001u32, "svc"), (0xD53B_E040, "mrs")] {
            let mut text = entry_text();
            text[256..260].copy_from_slice(&word.to_le_bytes());
            let refused = verify_cell(&raw_cell(&text, &[]), &VerifyOptions::default())
                .expect_err("padding is reachable text too");
            assert!(refused.contains(name), "{refused}");
            assert!(
                refused.contains("text outside every function body"),
                "the refusal names where the word was: {refused}"
            );
        }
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

    /// Data is not code. A cell may carry a string literal whose bytes would
    /// read as `svc` or a branch if the scan did not stop at `data_start`;
    /// the data symbol is reported as data, not as an entry, and no landing
    /// pad is required of it.
    #[test]
    fn a_data_region_is_not_scanned_or_pad_checked_as_code() {
        let mut body = padded_body(&[BTI_C, 0xD65F03C0]);
        body.truncate(8);
        let doc = AvceDoc {
            arch: "aarch64".into(),
            functions: vec![AvceFn {
                name: "main".into(),
                body,
                relocs: vec![AvceReloc {
                    offset: 4,
                    addend: 0,
                    kind: "Arm64AdrPrelPgHi21".into(),
                    symbol: ".rodata".into(),
                }],
            }],
            data: vec![crate::cell_builder::AvceData {
                name: ".rodata".into(),
                // `svc #0` followed by `b +0`: both forbidden in code.
                bytes: [0xD400_0001u32, 0x1400_0000]
                    .iter()
                    .flat_map(|w| w.to_le_bytes())
                    .collect(),
                relocs: vec![],
            }],
            imports: vec![],
        };
        let report = verify_cell(&cell(&doc), &VerifyOptions::default())
            .expect("data bytes are not instructions");
        assert_eq!(report.functions, 1, "only `main` is an entry");
        assert_eq!(report.data, 1, "the string literal is data");
        assert!(report.bti, "the one entry carries its landing pad");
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
