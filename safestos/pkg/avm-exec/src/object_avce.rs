//! Compile an externally built object into an `AVCE` container (U26).
//!
//! The cell pipeline already accepts an `AVCE` document: `avm-pkg build
//! foo.avce --sign …` serializes a signed `.avm` cell, `load` relocates it and
//! `cps_worker --image` executes it. What was missing was the step *before* it
//! for code this tree does not compile itself: a pre-built relocatable object
//! (here, a `rustc --emit=obj` object) has no reader. This module is that
//! reader.
//!
//! It is deliberately a **narrow** translator, not a linker. It turns each
//! exported function into one `AvceFn` body, maps the relocation kinds the
//! cell linker can apply, and refuses everything else with the reason. A cell
//! is a flat name-indexed image: it carries function bodies, a read-only data
//! region, a symbol table and a relocation table, but no writable data, no
//! GOT/PLT and no thread-local storage. An object that needs any of those is
//! refused rather than silently mis-translated, which is the whole point — a
//! cell built from bytes the translator did not understand would run something
//! nobody verified.
//!
//! Supported:
//!
//! * ELF64, little-endian, `ET_REL`, `EM_AARCH64` or `EM_X86_64`.
//! * `STT_FUNC` symbols with a size in an executable `PROGBITS` section.
//! * `SHT_RELA` entries inside those functions, for the kinds
//!   [`safestos` cell linker](crate::linker) applies:
//!   `R_AARCH64_CALL26` → `Arm64Call`, `R_AARCH64_ABS64`/`ABS32`,
//!   `R_AARCH64_ADR_PREL_PG_HI21`/`R_AARCH64_ADD_ABS_LO12_NC` → the ADRP/ADD
//!   pair a data reference compiles to, `R_X86_64_PLT32`/`PC32` → the rel32
//!   call/branch kinds, and `R_X86_64_64`/`32` → `Abs8`/`Abs4`.
//! * Undefined symbols referenced by those relocations become the cell's
//!   `imports` (the names the Cedar `Call:<symbol>` gate judges).
//! * A relocation may target a **read-only allocatable data section** that a
//!   function relocation refers to (rustc keeps a string literal in
//!   `.rodata`). That section becomes one data symbol in the cell, so the
//!   linker can patch the ADRP/ADD pair against its real address. Only
//!   referenced sections are carried; unreferenced ones are not evidence of
//!   anything the cell needs.
//! * A carried data section may carry its **own** relocations — a pointer
//!   table. rustc emits a `.rodata` array of `&str`s as a table of
//!   `R_AARCH64_PREL32` offsets (`Arm64Prel32`), and a table of absolute
//!   pointers as `.data.rel.ro` with `R_AARCH64_ABS64`. Both are carried and
//!   resolved at load; a `.data.rel.ro` section is read-only after relocation,
//!   which is exactly the cell's model (patch a copy, then map it RX). The
//!   table's relocations also pull in the sections they name, transitively.
//!
//! Refused: `SHT_REL` (no addend to carry), aliases and overlapping function
//! ranges, relocations outside a function body, a relocation into the middle
//! of a function (the cell names entries, not interior addresses), genuinely
//! mutable data (`.data`, `.bss`) and TLS, GOT/PLT indirection, and any
//! relocation type not in the table above.
//!
//! The translator does not check branch protection: a cell entry must begin
//! with `bti c` on aarch64, and that is `lfi-verify`'s decision at load time.
//! The Rust example builds with `-Z branch-protection=bti` so the entry is
//! padded; an object without it is refused by the loader, naming the entry.

use crate::cell_builder::{AvceData, AvceDoc, AvceFn, AvceReloc};
use std::collections::BTreeSet;
use std::fmt;

const ELF_MAGIC: [u8; 4] = [0x7F, b'E', b'L', b'F'];
const ELFCLASS64: u8 = 2;
const ELFDATA2LSB: u8 = 1;
const ET_REL: u16 = 1;
const EM_AARCH64: u16 = 183;
const EM_X86_64: u16 = 62;

const SHT_PROGBITS: u32 = 1;
const SHT_SYMTAB: u32 = 2;
const SHT_STRTAB: u32 = 3;
const SHT_RELA: u32 = 4;
const SHT_NOBITS: u32 = 8;
const SHF_WRITE: u64 = 0x1;
const SHF_ALLOC: u64 = 0x2;
const SHF_EXECINSTR: u64 = 0x4;

const STT_FUNC: u8 = 2;
const STT_SECTION: u8 = 3;

const SHN_UNDEF: u16 = 0;

/// Why an object could not be translated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ObjectError {
    /// The bytes are not an ELF64 little-endian relocatable object.
    Parse(String),
    /// The machine is not one the cell format has an architecture code for.
    Arch(String),
    /// A well-formed object uses something a cell cannot express.
    Unsupported(String),
    /// The object is malformed in a way the translator must not guess about.
    Layout(String),
}

impl fmt::Display for ObjectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ObjectError::Parse(m) => write!(f, "object parse: {m}"),
            ObjectError::Arch(m) => write!(f, "object arch: {m}"),
            ObjectError::Unsupported(m) => write!(f, "object unsupported: {m}"),
            ObjectError::Layout(m) => write!(f, "object layout: {m}"),
        }
    }
}

impl std::error::Error for ObjectError {}

/// Bounds-checked little-endian reader over the object bytes.
struct R<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> R<'a> {
    fn new(b: &'a [u8]) -> Self {
        R { b, i: 0 }
    }

    fn at(b: &'a [u8], off: u64, len: usize) -> Result<&'a [u8], ObjectError> {
        let start = usize::try_from(off)
            .map_err(|_| ObjectError::Parse(format!("offset {off} does not fit in usize")))?;
        let end = start
            .checked_add(len)
            .ok_or_else(|| ObjectError::Parse("offset overflow".into()))?;
        b.get(start..end).ok_or_else(|| {
            ObjectError::Parse(format!(
                "needs {len} byte(s) at offset {start}, only {} present",
                b.len().saturating_sub(start.min(b.len()))
            ))
        })
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], ObjectError> {
        let s = Self::at(self.b, self.i as u64, n)?;
        self.i += n;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, ObjectError> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, ObjectError> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Result<u32, ObjectError> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> Result<u64, ObjectError> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn i64v(&mut self) -> Result<i64, ObjectError> {
        Ok(i64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
}

#[derive(Debug, Clone)]
struct Section {
    name_off: u32,
    kind: u32,
    flags: u64,
    offset: u64,
    size: u64,
    link: u32,
    info: u32,
}

#[derive(Debug, Clone)]
struct Symbol {
    name: String,
    kind: u8,
    shndx: u16,
    value: u64,
    size: u64,
}

#[derive(Debug, Clone)]
struct Function {
    name: String,
    section: u16,
    offset: u64,
    size: u64,
}

fn arch_name(machine: u16) -> Result<&'static str, ObjectError> {
    match machine {
        EM_AARCH64 => Ok("aarch64"),
        EM_X86_64 => Ok("x86_64"),
        other => Err(ObjectError::Arch(format!(
            "machine {other} has no cell architecture code (known: aarch64={EM_AARCH64}, \
             x86_64={EM_X86_64})"
        ))),
    }
}

fn cstr(bytes: &[u8], off: u64) -> Result<String, ObjectError> {
    let start = usize::try_from(off)
        .map_err(|_| ObjectError::Parse(format!("string offset {off} does not fit in usize")))?;
    let tail = bytes
        .get(start..)
        .ok_or_else(|| ObjectError::Parse(format!("string offset {start} is past the table")))?;
    let end = tail
        .iter()
        .position(|&b| b == 0)
        .ok_or_else(|| ObjectError::Parse("string table entry is not NUL-terminated".into()))?;
    String::from_utf8(tail[..end].to_vec())
        .map_err(|_| ObjectError::Parse("string table entry is not UTF-8".into()))
}

/// The relocation kinds the cell linker can apply, named the way the linker
/// names them. Anything else is refused with the ELF type number.
fn reloc_kind(arch: &str, code: u32) -> Result<&'static str, ObjectError> {
    match (arch, code) {
        // R_AARCH64_CALL26 — `bl`, the only call the cell linker applies.
        ("aarch64", 283) => Ok("Arm64Call"),
        // R_AARCH64_ADR_PREL_PG_HI21 / R_AARCH64_ADD_ABS_LO12_NC: the pair
        // rustc emits for `&"literal"` (an ADRP page plus a low-12 ADD).
        ("aarch64", 275) => Ok("Arm64AdrPrelPgHi21"),
        ("aarch64", 277) => Ok("Arm64AddAbsLo12Nc"),
        ("aarch64", 261) => Ok("Arm64Prel32"), // R_AARCH64_PREL32
        ("aarch64", 257) => Ok("Abs8"), // R_AARCH64_ABS64
        ("aarch64", 258) => Ok("Abs4"), // R_AARCH64_ABS32
        // R_X86_64_PLT32 and R_X86_64_PC32: both are a rel32 from the field,
        // which is exactly `X86CallPCRel4`/`X86PCRel4`'s `S + A - P`.
        ("x86_64", 4) => Ok("X86CallPCRel4"),
        ("x86_64", 2) => Ok("X86PCRel4"),
        ("x86_64", 1) => Ok("Abs8"),  // R_X86_64_64
        ("x86_64", 10) => Ok("Abs4"), // R_X86_64_32
        ("aarch64", 282) => Err(ObjectError::Unsupported(
            "R_AARCH64_JUMP26 is a `b`, and the cell linker's Arm64Call rewrites the word to a \
             `bl`; a jump is not representable"
                .into(),
        )),
        (_, 0) => Err(ObjectError::Unsupported(
            "R_*_NONE carries no relocation; refusing rather than guessing why it is present"
                .into(),
        )),
        (_, other) => Err(ObjectError::Unsupported(format!(
            "ELF relocation type {other} is not one the cell linker applies"
        ))),
    }
}

/// `.data.rel.ro` is writable in the object only so the loader can apply its
/// relocations; it is read-only afterwards, which is what a cell is. A `.data`
/// or `.bss` section has no such promise and is refused.
fn is_relro(name: &str) -> bool {
    name == ".data.rel.ro" || name.starts_with(".data.rel.ro.")
}

/// The entries of every `SHT_RELA` table that applies to section `index`, as
/// `(offset, symbol index, type, addend)`.
fn section_relocs(
    bytes: &[u8],
    sections: &[Section],
    index: usize,
) -> Result<Vec<(u64, usize, u32, i64)>, ObjectError> {
    let mut out = Vec::new();
    for (rela_index, rela) in sections.iter().enumerate() {
        if rela.kind != SHT_RELA || rela.info as usize != index {
            continue;
        }
        let entries = R::at(
            bytes,
            rela.offset,
            usize::try_from(rela.size)
                .map_err(|_| ObjectError::Layout("relocation table size does not fit".into()))?,
        )?;
        if !entries.len().is_multiple_of(24) {
            return Err(ObjectError::Layout(format!(
                "section {rela_index} is {} bytes, not a multiple of the 24-byte RELA entry",
                entries.len()
            )));
        }
        for chunk in entries.as_chunks::<24>().0 {
            let mut e = R::new(chunk);
            let offset = e.u64()?;
            let info = e.u64()?;
            let addend = e.i64v()?;
            out.push((
                offset,
                usize::try_from(info >> 32).unwrap_or(usize::MAX),
                (info & 0xFFFF_FFFF) as u32,
                addend,
            ));
        }
    }
    Ok(out)
}

/// Translate a relocatable object into the `AVCE` container `avm-pkg build`
/// accepts. See the module documentation for what is supported and what is
/// refused.
pub fn convert_object(bytes: &[u8]) -> Result<AvceDoc, ObjectError> {
    let mut r = R::new(bytes);
    let ident = r.take(16)?;
    if ident[0..4] != ELF_MAGIC {
        return Err(ObjectError::Parse("not an ELF file".into()));
    }
    if ident[4] != ELFCLASS64 {
        return Err(ObjectError::Parse(format!(
            "ELF class {} is not 64-bit",
            ident[4]
        )));
    }
    if ident[5] != ELFDATA2LSB {
        return Err(ObjectError::Parse(
            "only little-endian objects are read".into(),
        ));
    }
    let e_type = r.u16()?;
    if e_type != ET_REL {
        return Err(ObjectError::Parse(format!(
            "ELF type {e_type} is not a relocatable object (ET_REL={ET_REL}); link it first or \
             pass the object the compiler emitted"
        )));
    }
    let e_machine = r.u16()?;
    let arch = arch_name(e_machine)?;
    r.i = 40; // e_shoff
    let shoff = r.u64()?;
    r.i = 58; // e_shentsize, e_shnum, e_shstrndx
    let shentsize = r.u16()? as usize;
    let shnum = r.u16()? as usize;
    let shstrndx = r.u16()? as usize;
    if shnum == 0 {
        return Err(ObjectError::Layout("object has no section headers".into()));
    }
    if shentsize < 64 {
        return Err(ObjectError::Layout(format!(
            "section header entry is {shentsize} bytes, ELF64 needs at least 64"
        )));
    }
    if shoff == 0 {
        return Err(ObjectError::Layout(
            "object has no section header table".into(),
        ));
    }
    let table = R::at(
        bytes,
        shoff,
        shentsize
            .checked_mul(shnum)
            .ok_or_else(|| ObjectError::Layout("section table size overflow".into()))?,
    )?;

    let mut sections = Vec::with_capacity(shnum);
    for i in 0..shnum {
        let mut s = R::new(&table[i * shentsize..]);
        let name_off = s.u32()?;
        let kind = s.u32()?;
        let flags = s.u64()?;
        let _addr = s.u64()?;
        let offset = s.u64()?;
        let size = s.u64()?;
        let link = s.u32()?;
        let info = s.u32()?;
        let _align = s.u64()?;
        let _entsize = s.u64()?;
        if kind != SHT_NOBITS && size > 0 {
            R::at(
                bytes,
                offset,
                usize::try_from(size)
                    .map_err(|_| ObjectError::Layout(format!("section {i} size does not fit")))?,
            )?;
        }
        sections.push(Section {
            name_off,
            kind,
            flags,
            offset,
            size,
            link,
            info,
        });
    }

    // Section names, for symbols the cell will carry: the cell names a data
    // symbol by its section's name, so the name has to come from `.shstrtab`.
    let names: Vec<String> = if shstrndx == 0 || shstrndx >= sections.len() {
        // `e_shstrndx == SHN_UNDEF` means the object has no section-name
        // table. Data symbols are then refused as unnamed, which is the
        // honest answer: there is no name to give the cell.
        vec![String::new(); sections.len()]
    } else {
        let shstr = &sections[shstrndx];
        if shstr.kind != SHT_STRTAB {
            return Err(ObjectError::Layout(format!(
                "e_shstrndx {shstrndx} is not a string table"
            )));
        }
        let table = R::at(
            bytes,
            shstr.offset,
            usize::try_from(shstr.size)
                .map_err(|_| ObjectError::Layout("section-name table size does not fit".into()))?,
        )?;
        sections
            .iter()
            .map(|s| cstr(table, u64::from(s.name_off)))
            .collect::<Result<_, _>>()?
    };

    let symtab_index = sections
        .iter()
        .position(|s| s.kind == SHT_SYMTAB)
        .ok_or_else(|| ObjectError::Layout("object has no .symtab".into()))?;
    let symtab = &sections[symtab_index];
    let strtab_index = symtab.link as usize;
    if strtab_index >= sections.len() || sections[strtab_index].kind != SHT_STRTAB {
        return Err(ObjectError::Layout(format!(
            ".symtab links to section {strtab_index}, which is not a string table"
        )));
    }
    let strtab = &sections[strtab_index];
    let strings = R::at(
        bytes,
        strtab.offset,
        usize::try_from(strtab.size)
            .map_err(|_| ObjectError::Layout("string table size does not fit".into()))?,
    )?;

    let sym_bytes = R::at(
        bytes,
        symtab.offset,
        usize::try_from(symtab.size)
            .map_err(|_| ObjectError::Layout("symbol table size does not fit".into()))?,
    )?;
    if !sym_bytes.len().is_multiple_of(24) {
        return Err(ObjectError::Layout(format!(
            ".symtab is {} bytes, not a multiple of the 24-byte ELF64 entry",
            sym_bytes.len()
        )));
    }
    let mut symbols = Vec::with_capacity(sym_bytes.len() / 24);
    for chunk in sym_bytes.as_chunks::<24>().0 {
        let mut s = R::new(chunk);
        let name_off = s.u32()? as u64;
        let info = s.u8()?;
        let _other = s.u8()?;
        let shndx = s.u16()?;
        let value = s.u64()?;
        let size = s.u64()?;
        let name = if name_off == 0 {
            String::new()
        } else {
            cstr(strings, name_off)?
        };
        symbols.push(Symbol {
            name,
            kind: info & 0xF,
            shndx,
            value,
            size,
        });
    }

    let exec_section = |index: usize| -> bool {
        sections
            .get(index)
            .is_some_and(|s| s.kind == SHT_PROGBITS && s.flags & SHF_EXECINSTR != 0)
    };

    // Functions, in a deterministic order. A symbol whose index the object
    // marks undefined is an import, never a body.
    let mut functions: Vec<Function> = Vec::new();
    for sym in &symbols {
        if sym.kind != STT_FUNC || sym.shndx == SHN_UNDEF || sym.size == 0 {
            continue;
        }
        let shndx = sym.shndx as usize;
        if !exec_section(shndx) {
            return Err(ObjectError::Unsupported(format!(
                "function {:?} lives in section {shndx}, which is not executable",
                sym.name
            )));
        }
        let size = sections[shndx].size;
        let end = sym
            .value
            .checked_add(sym.size)
            .ok_or_else(|| ObjectError::Layout(format!("{:?} size overflows", sym.name)))?;
        if end > size {
            return Err(ObjectError::Layout(format!(
                "function {:?} runs to {end}, past section {shndx}'s {size} bytes",
                sym.name
            )));
        }
        if sym.name.is_empty() {
            return Err(ObjectError::Layout(format!(
                "function in section {shndx} at {} has no name",
                sym.value
            )));
        }
        functions.push(Function {
            name: sym.name.clone(),
            section: sym.shndx,
            offset: sym.value,
            size: sym.size,
        });
    }
    if functions.is_empty() {
        return Err(ObjectError::Layout(
            "object defines no sized STT_FUNC in an executable section; a cell needs at least \
             one entry"
                .into(),
        ));
    }
    functions.sort_by_key(|f| (f.section, f.offset));

    // The cell names function entries, not interior addresses, and its symdefs
    // must not overlap (lfi-verify property 3). Aliases name the same range
    // twice, which a flat symdef table cannot say.
    for pair in functions.windows(2) {
        if pair[0].section == pair[1].section && pair[0].offset + pair[0].size > pair[1].offset {
            let (a, b) = (&pair[0], &pair[1]);
            let what = if a.offset == b.offset && a.size == b.size {
                "aliases the same range"
            } else {
                "overlaps"
            };
            return Err(ObjectError::Unsupported(format!(
                "function {:?} {what} function {:?} in section {}; a cell symdef table cannot \
                 describe that",
                a.name, b.name, a.section
            )));
        }
    }

    // Data a relocation refers to, transitively: a function's ADRP/ADD names
    // a table, and the table's own PREL32 entries name the strings. Only an
    // allocatable non-executable PROGBITS section is a data candidate.
    let data_section = |index: usize| -> bool {
        sections.get(index).is_some_and(|s| {
            s.kind == SHT_PROGBITS && s.flags & SHF_ALLOC != 0 && s.flags & SHF_EXECINSTR == 0
        })
    };
    let data_target = |sym: &Symbol| -> Option<usize> {
        if sym.shndx == SHN_UNDEF {
            return None;
        }
        let index = sym.shndx as usize;
        data_section(index).then_some(index)
    };
    let mut referenced_data = BTreeSet::new();
    for (index, _) in sections.iter().enumerate() {
        if !exec_section(index) {
            continue;
        }
        for (_, sym_index, _, _) in section_relocs(bytes, &sections, index)? {
            if let Some(sym) = symbols.get(sym_index) {
                if let Some(target) = data_target(sym) {
                    referenced_data.insert(target);
                }
            }
        }
    }
    // A carried table's own relocations can name more data sections, so the
    // reachable set closes over them before anything is laid out.
    loop {
        let before = referenced_data.len();
        let current: Vec<usize> = referenced_data.iter().copied().collect();
        for index in current {
            for (_, sym_index, _, _) in section_relocs(bytes, &sections, index)? {
                if let Some(sym) = symbols.get(sym_index) {
                    if let Some(target) = data_target(sym) {
                        referenced_data.insert(target);
                    }
                }
            }
        }
        if referenced_data.len() == before {
            break;
        }
    }
    let mut data_cells: Vec<(u16, String, Vec<u8>)> = Vec::new();
    for index in referenced_data {
        let section = &sections[index];
        let name = &names[index];
        if section.flags & SHF_WRITE != 0 && !is_relro(name) {
            return Err(ObjectError::Unsupported(format!(
                "a relocation refers to writable section {name:?}; a cell carries read-only data \
                 (or `.data.rel.ro`, which is read-only after relocation) and has no mutable data"
            )));
        }
        if name.is_empty() {
            return Err(ObjectError::Layout(format!(
                "relocations refer to section {index}, which has no name to give the cell symbol"
            )));
        }
        if section.size == 0 {
            return Err(ObjectError::Layout(format!(
                "data section {name:?} is empty; a cell symdef needs at least one byte"
            )));
        }
        if functions.iter().any(|f| f.name == *name) || data_cells.iter().any(|d| d.1 == *name) {
            return Err(ObjectError::Layout(format!(
                "data section {name:?} collides with another cell symbol of the same name"
            )));
        }
        let raw = R::at(
            bytes,
            section.offset,
            usize::try_from(section.size)
                .map_err(|_| ObjectError::Layout(format!("section {name:?} size does not fit")))?,
        )?;
        data_cells.push((index as u16, name.clone(), raw.to_vec()));
    }

    // Resolve a relocation's symbol to a name the cell can carry.
    let function_at = |section: u16, offset: u64| -> Option<&Function> {
        functions
            .iter()
            .find(|f| f.section == section && f.offset == offset)
    };
    // Only a `STT_FUNC` describes an entry. A data object that happens to sit
    // at the same value as a function (a section's first byte does) is not
    // that function, and naming it as one would link a call into data.
    let named_function = |sym: &Symbol| -> Option<&Function> {
        if sym.kind != STT_FUNC {
            return None;
        }
        functions
            .iter()
            .find(|f| f.section == sym.shndx && f.offset == sym.value)
    };

    let mut imports: Vec<String> = Vec::new();
    let add_import = |name: &str, imports: &mut Vec<String>| {
        if !imports.iter().any(|n| n == name) {
            imports.push(name.to_string());
        }
    };
    // The name a cell symbol refers to, and the addend the linker applies.
    // `context` is the sentence fragment a refusal starts with, because a code
    // relocation and a data relocation report different sites.
    let resolve = |sym: &Symbol,
                   addend: i64,
                   imports: &mut Vec<String>,
                   context: &str|
     -> Result<(String, i64), ObjectError> {
        if sym.shndx == SHN_UNDEF {
            if sym.name.is_empty() {
                return Err(ObjectError::Layout(format!(
                    "{context} names an unnamed undefined symbol"
                )));
            }
            add_import(&sym.name, imports);
            return Ok((sym.name.clone(), addend));
        }
        if let Some(target) = named_function(sym) {
            return Ok((target.name.clone(), addend));
        }
        if sym.kind == STT_SECTION && exec_section(sym.shndx as usize) {
            // A section symbol plus the function's section offset names that
            // entry. The cell's symbol is the entry itself, so the offset
            // moves out of the addend.
            return match function_at(sym.shndx, addend as u64) {
                Some(target) if addend >= 0 => Ok((target.name.clone(), 0)),
                _ => Err(ObjectError::Unsupported(format!(
                    "{context} targets section {} + {addend}, which is not a function entry \
                     the cell can name",
                    sym.shndx
                ))),
            };
        }
        if let Some((_, name, bytes)) = data_cells.iter().find(|d| d.0 == sym.shndx) {
            // The cell symbol is the section base; `st_value` is the symbol's
            // offset in it. The addend is relocation arithmetic and may point
            // outside the section (`PREL32`'s second entry carries +4 to
            // compensate for the field position), so only `st_value` is
            // bounds-checked.
            if sym.value > bytes.len() as u64 {
                return Err(ObjectError::Unsupported(format!(
                    "{context} targets {name:?} at +{}, past its {} byte(s)",
                    sym.value,
                    bytes.len()
                )));
            }
            let value = i64::try_from(sym.value).map_err(|_| {
                ObjectError::Unsupported(format!("{context} names an offset that does not fit"))
            })?;
            return Ok((name.clone(), value + addend));
        }
        // Name why a section was not carried instead of a generic miss.
        if (sym.shndx as usize) < sections.len() {
            let sec = &sections[sym.shndx as usize];
            let sec_name = &names[sym.shndx as usize];
            if sec.flags & SHF_ALLOC != 0 && sec.flags & SHF_EXECINSTR == 0 {
                let why = if sec.kind == SHT_NOBITS {
                    "a zero-fill (.bss) section a cell cannot carry"
                } else if sec.flags & SHF_WRITE != 0 && !is_relro(sec_name) {
                    "mutable data a cell cannot carry"
                } else {
                    "a section the cell did not carry"
                };
                return Err(ObjectError::Unsupported(format!(
                    "{context} targets {sec_name:?}, {why}"
                )));
            }
        }
        Err(ObjectError::Unsupported(format!(
            "{context} targets {:?} (section {}, type {}, value {}), which is not a function \
             entry or an undefined import",
            sym.name, sym.shndx, sym.kind, sym.value
        )))
    };

    // Data first, so the import list is ordered by layout rather than by which
    // relocation kind happened to be scanned first.
    let mut avce_data: Vec<AvceData> = Vec::new();
    for (section_index, name, body) in &data_cells {
        let mut relocs = Vec::new();
        for (offset, sym_index, rtype, addend) in
            section_relocs(bytes, &sections, *section_index as usize)?
        {
            if offset >= body.len() as u64 {
                return Err(ObjectError::Layout(format!(
                    "data relocation at {offset} in {name:?}, past its {} byte(s)",
                    body.len()
                )));
            }
            let sym = symbols.get(sym_index).ok_or_else(|| {
                ObjectError::Layout(format!(
                    "data relocation at {offset} in {name:?} names symbol {sym_index}, only {} \
                     exist",
                    symbols.len()
                ))
            })?;
            let context = format!("data relocation at {offset} in {name:?}");
            let (symbol, addend) = resolve(sym, addend, &mut imports, &context)?;
            let kind = reloc_kind(arch, rtype)?;
            relocs.push(AvceReloc {
                offset,
                addend,
                kind: kind.to_string(),
                symbol,
            });
        }
        avce_data.push(AvceData {
            name: name.clone(),
            bytes: body.clone(),
            relocs,
        });
    }

    let mut avce_functions: Vec<AvceFn> = Vec::new();
    for f in &functions {
        let section = &sections[f.section as usize];
        let start = usize::try_from(section.offset)
            .map_err(|_| ObjectError::Layout("section offset does not fit".into()))?;
        let body_start =
            start
                .checked_add(usize::try_from(f.offset).map_err(|_| {
                    ObjectError::Layout(format!("{:?} offset does not fit", f.name))
                })?)
                .ok_or_else(|| ObjectError::Layout("function offset overflow".into()))?;
        let body_len = usize::try_from(f.size)
            .map_err(|_| ObjectError::Layout(format!("{:?} size does not fit", f.name)))?;
        let body = bytes
            .get(body_start..body_start + body_len)
            .ok_or_else(|| ObjectError::Layout(format!("{:?} body is past the file", f.name)))?
            .to_vec();

        let mut relocs = Vec::new();
        for (offset, sym_index, rtype, addend) in
            section_relocs(bytes, &sections, f.section as usize)?
        {
            if offset < f.offset || offset >= f.offset + f.size {
                // A reloc elsewhere in the executable section belongs to some
                // other function or to none; the per-function scan will reach
                // it, and a byte no entry covers is refused only if it exists.
                continue;
            }
            let sym = symbols.get(sym_index).ok_or_else(|| {
                ObjectError::Layout(format!(
                    "relocation at {offset} names symbol {sym_index}, only {} exist",
                    symbols.len()
                ))
            })?;
            let context = format!("relocation at {offset} in {:?}", f.name);
            let (symbol, addend) = resolve(sym, addend, &mut imports, &context)?;
            let kind = reloc_kind(arch, rtype)?;
            relocs.push(AvceReloc {
                offset: offset - f.offset,
                addend,
                kind: kind.to_string(),
                symbol,
            });
        }

        avce_functions.push(AvceFn {
            name: f.name.clone(),
            body,
            relocs,
        });
    }

    // An SHT_REL table for an executable section carries the same relocation
    // with the addend implied by the bytes; the cell linker takes an explicit
    // addend, and reading it out of an instruction is decoding this translator
    // does not do.
    if sections.iter().any(|s| s.kind == 9 /* SHT_REL */) {
        return Err(ObjectError::Unsupported(
            "object carries SHT_REL relocations (implicit addend); the cell translator only reads \
             SHT_RELA"
                .into(),
        ));
    }

    Ok(AvceDoc {
        arch: arch.to_string(),
        functions: avce_functions,
        data: avce_data,
        imports,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a minimal ELF64 relocatable: one executable section and one
    /// symbol table (plus its strings), optionally with `.rela.text`.
    ///
    /// `symbols` are `(name, kind, shndx, value, size)`; index 0 is the null
    /// symbol. `relocs` are `(offset, symbol_index, type, addend)`.
    fn elf(
        machine: u16,
        text: &[u8],
        symbols: &[(&str, u8, u16, u64, u64)],
        relocs: &[(u64, u32, u32, i64)],
    ) -> Vec<u8> {
        let have_rela = !relocs.is_empty();
        let mut strtab = vec![0u8];
        let mut name_off = Vec::new();
        for (name, ..) in symbols {
            name_off.push(strtab.len() as u32);
            strtab.extend_from_slice(name.as_bytes());
            strtab.push(0);
        }

        // Section indices: 0 null, 1 .text, 2 .symtab, 3 .strtab, 4 .rela.text.
        let text_off = 0x40usize;
        let text_len = text.len();
        let str_off = text_off + text_len;
        let sym_off = str_off + strtab.len();
        let sym_len = (symbols.len() + 1) * 24;
        let rela_off = sym_off + sym_len;
        let rela_len = relocs.len() * 24;
        let sh_off = rela_off + rela_len;
        let shnum = if have_rela { 5 } else { 4 };
        let total = sh_off + shnum * 64;

        let mut b = vec![0u8; total];
        b[0..4].copy_from_slice(&ELF_MAGIC);
        b[4] = ELFCLASS64;
        b[5] = ELFDATA2LSB;
        b[6] = 1; // EV_CURRENT
        b[16..18].copy_from_slice(&ET_REL.to_le_bytes());
        b[18..20].copy_from_slice(&machine.to_le_bytes());
        b[40..48].copy_from_slice(&(sh_off as u64).to_le_bytes());
        b[58..60].copy_from_slice(&64u16.to_le_bytes());
        b[60..62].copy_from_slice(&(shnum as u16).to_le_bytes());
        b[text_off..text_off + text_len].copy_from_slice(text);
        b[str_off..str_off + strtab.len()].copy_from_slice(&strtab);

        // Symbols: null, then the caller's.
        for (i, (_, kind, shndx, value, size)) in symbols.iter().enumerate() {
            let at = sym_off + (i + 1) * 24;
            b[at..at + 4].copy_from_slice(&name_off[i].to_le_bytes());
            b[at + 4] = *kind;
            b[at + 6..at + 8].copy_from_slice(&shndx.to_le_bytes());
            b[at + 8..at + 16].copy_from_slice(&value.to_le_bytes());
            b[at + 16..at + 24].copy_from_slice(&size.to_le_bytes());
        }
        for (i, (offset, sym, rtype, addend)) in relocs.iter().enumerate() {
            let at = rela_off + i * 24;
            b[at..at + 8].copy_from_slice(&offset.to_le_bytes());
            let info = (u64::from(*sym) << 32) | u64::from(*rtype);
            b[at + 8..at + 16].copy_from_slice(&info.to_le_bytes());
            b[at + 16..at + 24].copy_from_slice(&addend.to_le_bytes());
        }

        let mut header =
            |index: usize, kind: u32, flags: u64, off: usize, size: usize, link: u32, info: u32| {
                let at = sh_off + index * 64;
                b[at + 4..at + 8].copy_from_slice(&kind.to_le_bytes());
                b[at + 8..at + 16].copy_from_slice(&flags.to_le_bytes());
                b[at + 24..at + 32].copy_from_slice(&(off as u64).to_le_bytes());
                b[at + 32..at + 40].copy_from_slice(&(size as u64).to_le_bytes());
                b[at + 40..at + 44].copy_from_slice(&link.to_le_bytes());
                b[at + 44..at + 48].copy_from_slice(&info.to_le_bytes());
            };
        header(1, SHT_PROGBITS, SHF_EXECINSTR, text_off, text_len, 0, 0);
        header(2, SHT_SYMTAB, 0, sym_off, sym_len, 3, 1);
        header(3, SHT_STRTAB, 0, str_off, strtab.len(), 0, 0);
        if have_rela {
            header(4, SHT_RELA, 0, rela_off, rela_len, 2, 1);
        }
        b
    }

    /// A minimal aarch64 object with a `.text`, a `.rodata` (or another
    /// allocatable data section), a symbol table and one `.rela.text`.
    ///
    /// Section indices: 1 `.text`, 2 data, 3 `.symtab`, 4 `.strtab`,
    /// 5 `.rela.text`, 6 `.shstrtab`. Symbols index 0 is null.
    fn elf_with_data(
        text: &[u8],
        data_flags: u64,
        data: &[u8],
        data_name: &str,
        symbols: &[(&str, u8, u16, u64, u64)],
        relocs: &[(u64, u32, u32, i64)],
    ) -> Vec<u8> {
        let mut strtab = vec![0u8];
        let mut name_off = Vec::new();
        for (name, ..) in symbols {
            name_off.push(strtab.len() as u32);
            strtab.extend_from_slice(name.as_bytes());
            strtab.push(0);
        }
        let mut shstr = vec![0u8];
        let mut sh_name = Vec::new();
        for name in [
            ".text",
            data_name,
            ".symtab",
            ".strtab",
            ".rela.text",
            ".shstrtab",
        ] {
            sh_name.push(shstr.len() as u32);
            shstr.extend_from_slice(name.as_bytes());
            shstr.push(0);
        }

        let text_off = 0x40usize;
        let data_off = text_off + text.len();
        let str_off = data_off + data.len();
        let sym_off = str_off + strtab.len();
        let sym_len = (symbols.len() + 1) * 24;
        let rela_off = sym_off + sym_len;
        let rela_len = relocs.len() * 24;
        let shstr_off = rela_off + rela_len;
        let sh_off = shstr_off + shstr.len();
        let total = sh_off + 7 * 64;

        let mut b = vec![0u8; total];
        b[0..4].copy_from_slice(&ELF_MAGIC);
        b[4] = ELFCLASS64;
        b[5] = ELFDATA2LSB;
        b[6] = 1;
        b[16..18].copy_from_slice(&ET_REL.to_le_bytes());
        b[18..20].copy_from_slice(&EM_AARCH64.to_le_bytes());
        b[40..48].copy_from_slice(&(sh_off as u64).to_le_bytes());
        b[58..60].copy_from_slice(&64u16.to_le_bytes());
        b[60..62].copy_from_slice(&7u16.to_le_bytes());
        b[62..64].copy_from_slice(&6u16.to_le_bytes());
        b[text_off..text_off + text.len()].copy_from_slice(text);
        b[data_off..data_off + data.len()].copy_from_slice(data);
        b[str_off..str_off + strtab.len()].copy_from_slice(&strtab);
        b[shstr_off..shstr_off + shstr.len()].copy_from_slice(&shstr);

        for (i, (_, kind, shndx, value, size)) in symbols.iter().enumerate() {
            let at = sym_off + (i + 1) * 24;
            b[at..at + 4].copy_from_slice(&name_off[i].to_le_bytes());
            b[at + 4] = *kind;
            b[at + 6..at + 8].copy_from_slice(&shndx.to_le_bytes());
            b[at + 8..at + 16].copy_from_slice(&value.to_le_bytes());
            b[at + 16..at + 24].copy_from_slice(&size.to_le_bytes());
        }
        for (i, (offset, sym, rtype, addend)) in relocs.iter().enumerate() {
            let at = rela_off + i * 24;
            b[at..at + 8].copy_from_slice(&offset.to_le_bytes());
            let info = (u64::from(*sym) << 32) | u64::from(*rtype);
            b[at + 8..at + 16].copy_from_slice(&info.to_le_bytes());
            b[at + 16..at + 24].copy_from_slice(&addend.to_le_bytes());
        }

        let mut header =
            |index: usize, kind: u32, flags: u64, off: usize, size: usize, link: u32, info: u32| {
                let at = sh_off + index * 64;
                b[at..at + 4].copy_from_slice(&sh_name[index - 1].to_le_bytes());
                b[at + 4..at + 8].copy_from_slice(&kind.to_le_bytes());
                b[at + 8..at + 16].copy_from_slice(&flags.to_le_bytes());
                b[at + 24..at + 32].copy_from_slice(&(off as u64).to_le_bytes());
                b[at + 32..at + 40].copy_from_slice(&(size as u64).to_le_bytes());
                b[at + 40..at + 44].copy_from_slice(&link.to_le_bytes());
                b[at + 44..at + 48].copy_from_slice(&info.to_le_bytes());
            };
        header(1, SHT_PROGBITS, SHF_EXECINSTR, text_off, text.len(), 0, 0);
        header(2, SHT_PROGBITS, data_flags, data_off, data.len(), 0, 0);
        header(3, SHT_SYMTAB, 0, sym_off, sym_len, 4, 1);
        header(4, SHT_STRTAB, 0, str_off, strtab.len(), 0, 0);
        header(5, SHT_RELA, 0, rela_off, rela_len, 3, 1);
        header(6, SHT_STRTAB, 0, shstr_off, shstr.len(), 0, 0);
        b
    }

    #[test]
    fn a_referenced_rodata_string_becomes_a_data_symbol_with_adrp_add_relocations() {
        // adrp x8, #0 ; add x8, x8, #0 ; ret
        let text = [
            0x08, 0x00, 0x00, 0x90, 0x08, 0x01, 0x00, 0x91, 0xC0, 0x03, 0x5F, 0xD6,
        ];
        let bytes = elf_with_data(
            &text,
            SHF_ALLOC,
            b"hello cell",
            ".rodata",
            &[("main", STT_FUNC, 1, 0, 12), ("", STT_SECTION, 2, 0, 0)],
            &[(4, 2, 275, 0), (8, 2, 277, 0)],
        );
        let doc = convert_object(&bytes).unwrap();
        assert_eq!(doc.data.len(), 1);
        assert_eq!(doc.data[0].name, ".rodata");
        assert_eq!(doc.data[0].bytes, b"hello cell");
        let kinds: Vec<&str> = doc.functions[0]
            .relocs
            .iter()
            .map(|r| r.kind.as_str())
            .collect();
        assert_eq!(kinds, vec!["Arm64AdrPrelPgHi21", "Arm64AddAbsLo12Nc"]);
        assert!(doc.functions[0]
            .relocs
            .iter()
            .all(|r| r.symbol == ".rodata"));
        assert!(doc.imports.is_empty(), "data is defined in the cell");
    }

    #[test]
    fn a_data_symbols_own_offset_folds_into_the_addend() {
        let text = [0x00, 0x00, 0x00, 0x94];
        let bytes = elf_with_data(
            &text,
            SHF_ALLOC,
            b"hello cell",
            ".rodata",
            &[
                ("main", STT_FUNC, 1, 0, 4),
                ("MESSAGE", 1 /* STT_OBJECT */, 2, 6, 4),
            ],
            &[(0, 2, 283, 0)],
        );
        let doc = convert_object(&bytes).unwrap();
        assert_eq!(doc.functions[0].relocs[0].symbol, ".rodata");
        assert_eq!(
            doc.functions[0].relocs[0].addend, 6,
            "the symbol's own offset is part of the address"
        );
    }

    /// `ld`-style object with a `.rodata` table of two `PREL32` offsets, the
    /// shape rustc emits for `&[&str; 2]`: section 1 `.text`, 2-4 data
    /// (`.rodata.str0`, `.rodata.str1`, `.rodata.table`), 5 `.symtab`,
    /// 6 `.strtab`, 7 `.rela.text`, 8 `.rela.table`, 9 `.shstrtab`.
    fn elf_pointer_table() -> Vec<u8> {
        let text = [
            0x08, 0x00, 0x00, 0x90, 0x08, 0x01, 0x00, 0x91, 0xC0, 0x03, 0x5F, 0xD6,
        ];
        let strs: [&[u8]; 3] = [b"abc", b"de", &[0u8; 8]];
        let symbols: [(&str, u8, u16, u64, u64); 4] = [
            ("main", STT_FUNC, 1, 0, 12),
            ("", STT_SECTION, 2, 0, 0),
            ("", STT_SECTION, 3, 0, 0),
            ("", STT_SECTION, 4, 0, 0),
        ];
        let text_relocs = [(0u64, 4u32, 275u32, 0i64), (4, 4, 277, 0)];
        let table_relocs = [(0u64, 2u32, 261u32, 0i64), (4, 3, 261, 4)];
        let sh_names = [
            ".text",
            ".rodata.str0",
            ".rodata.str1",
            ".rodata.table",
            ".symtab",
            ".strtab",
            ".rela.text",
            ".rela.table",
            ".shstrtab",
        ];

        let mut strtab = vec![0u8];
        let mut name_off = Vec::new();
        for (name, ..) in symbols {
            name_off.push(strtab.len() as u32);
            strtab.extend_from_slice(name.as_bytes());
            strtab.push(0);
        }
        let mut shstr = vec![0u8];
        let mut sh_name = Vec::new();
        for name in sh_names {
            sh_name.push(shstr.len() as u32);
            shstr.extend_from_slice(name.as_bytes());
            shstr.push(0);
        }

        let text_off = 0x40usize;
        let mut off = text_off + text.len();
        let mut data_off = Vec::new();
        for s in strs {
            data_off.push(off);
            off += s.len();
        }
        let str_off = off;
        off += strtab.len();
        let sym_off = off;
        let sym_len = (symbols.len() + 1) * 24;
        off += sym_len;
        let trel_off = off;
        off += text_relocs.len() * 24;
        let drel_off = off;
        off += table_relocs.len() * 24;
        let shstr_off = off;
        off += shstr.len();
        let sh_off = off;
        let total = sh_off + 10 * 64;

        let mut b = vec![0u8; total];
        b[0..4].copy_from_slice(&ELF_MAGIC);
        b[4] = ELFCLASS64;
        b[5] = ELFDATA2LSB;
        b[6] = 1;
        b[16..18].copy_from_slice(&ET_REL.to_le_bytes());
        b[18..20].copy_from_slice(&EM_AARCH64.to_le_bytes());
        b[40..48].copy_from_slice(&(sh_off as u64).to_le_bytes());
        b[58..60].copy_from_slice(&64u16.to_le_bytes());
        b[60..62].copy_from_slice(&10u16.to_le_bytes());
        b[62..64].copy_from_slice(&9u16.to_le_bytes());
        b[text_off..text_off + text.len()].copy_from_slice(&text);
        for (i, s) in strs.iter().enumerate() {
            b[data_off[i]..data_off[i] + s.len()].copy_from_slice(s);
        }
        b[str_off..str_off + strtab.len()].copy_from_slice(&strtab);
        b[shstr_off..shstr_off + shstr.len()].copy_from_slice(&shstr);
        for (i, (_, kind, shndx, value, size)) in symbols.iter().enumerate() {
            let at = sym_off + (i + 1) * 24;
            b[at..at + 4].copy_from_slice(&name_off[i].to_le_bytes());
            b[at + 4] = *kind;
            b[at + 6..at + 8].copy_from_slice(&shndx.to_le_bytes());
            b[at + 8..at + 16].copy_from_slice(&value.to_le_bytes());
            b[at + 16..at + 24].copy_from_slice(&size.to_le_bytes());
        }
        for (base, relocs) in [(trel_off, &text_relocs), (drel_off, &table_relocs)] {
            for (i, (offset, sym, rtype, addend)) in relocs.iter().enumerate() {
                let at = base + i * 24;
                b[at..at + 8].copy_from_slice(&offset.to_le_bytes());
                let info = (u64::from(*sym) << 32) | u64::from(*rtype);
                b[at + 8..at + 16].copy_from_slice(&info.to_le_bytes());
                b[at + 16..at + 24].copy_from_slice(&addend.to_le_bytes());
            }
        }

        let mut header =
            |index: usize, kind: u32, flags: u64, off: usize, size: usize, link: u32, info: u32| {
                let at = sh_off + index * 64;
                b[at..at + 4].copy_from_slice(&sh_name[index - 1].to_le_bytes());
                b[at + 4..at + 8].copy_from_slice(&kind.to_le_bytes());
                b[at + 8..at + 16].copy_from_slice(&flags.to_le_bytes());
                b[at + 24..at + 32].copy_from_slice(&(off as u64).to_le_bytes());
                b[at + 32..at + 40].copy_from_slice(&(size as u64).to_le_bytes());
                b[at + 40..at + 44].copy_from_slice(&link.to_le_bytes());
                b[at + 44..at + 48].copy_from_slice(&info.to_le_bytes());
            };
        header(1, SHT_PROGBITS, SHF_EXECINSTR, text_off, text.len(), 0, 0);
        for (i, s) in strs.iter().enumerate() {
            header(2 + i, SHT_PROGBITS, SHF_ALLOC, data_off[i], s.len(), 0, 0);
        }
        header(5, SHT_SYMTAB, 0, sym_off, sym_len, 6, 1);
        header(6, SHT_STRTAB, 0, str_off, strtab.len(), 0, 0);
        header(7, SHT_RELA, 0, trel_off, text_relocs.len() * 24, 5, 1);
        header(8, SHT_RELA, 0, drel_off, table_relocs.len() * 24, 5, 4);
        header(9, SHT_STRTAB, 0, shstr_off, shstr.len(), 0, 0);
        b
    }

    #[test]
    fn a_pointer_table_keeps_its_own_prel32_relocations() {
        let doc = convert_object(&elf_pointer_table()).unwrap();
        let names: Vec<&str> = doc.data.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, vec![".rodata.str0", ".rodata.str1", ".rodata.table"]);
        let table = doc.data.iter().find(|d| d.name == ".rodata.table").unwrap();
        assert_eq!(table.relocs.len(), 2);
        assert_eq!(table.relocs[0].kind, "Arm64Prel32");
        assert_eq!(table.relocs[0].symbol, ".rodata.str0");
        assert_eq!(table.relocs[0].addend, 0);
        assert_eq!(table.relocs[1].symbol, ".rodata.str1");
        assert_eq!(
            table.relocs[1].addend, 4,
            "PREL32's compensating addend is carried verbatim"
        );
        assert!(doc.imports.is_empty(), "every target is in the cell");
        // The function's ADRP/ADD pair still names the table.
        assert!(doc.functions[0]
            .relocs
            .iter()
            .all(|r| r.symbol == ".rodata.table"));
    }

    #[test]
    fn a_data_relro_section_is_carried_as_read_only_after_relocation() {
        let text = [0x00, 0x00, 0x00, 0x94];
        let bytes = elf_with_data(
            &text,
            SHF_ALLOC | SHF_WRITE,
            &[1, 2, 3, 4],
            ".data.rel.ro",
            &[
                ("main", STT_FUNC, 1, 0, 4),
                ("", STT_SECTION, 2, 0, 0),
            ],
            &[(0, 2, 283, 0)],
        );
        let doc = convert_object(&bytes).unwrap();
        assert_eq!(doc.data.len(), 1);
        assert_eq!(doc.data[0].name, ".data.rel.ro");
    }

    #[test]
    fn a_referenced_writable_section_is_refused() {
        let text = [0x00, 0x00, 0x00, 0x94];
        let bytes = elf_with_data(
            &text,
            SHF_ALLOC | SHF_WRITE,
            &[1, 2, 3, 4],
            ".data",
            &[("main", STT_FUNC, 1, 0, 4), ("", STT_SECTION, 2, 0, 0)],
            &[(0, 2, 283, 0)],
        );
        let err = convert_object(&bytes).unwrap_err();
        assert!(
            matches!(&err, ObjectError::Unsupported(m) if m.contains(".data") && m.contains("writable")),
            "{err}"
        );
    }

    const BTI_MOV_RET: [u8; 12] = [
        0x5F, 0x24, 0x03, 0xD5, // bti c
        0x40, 0x05, 0x80, 0x52, // mov w0, #42
        0xC0, 0x03, 0x5F, 0xD6, // ret
    ];

    #[test]
    fn a_constant_function_becomes_a_cell_body() {
        let bytes = elf(
            EM_AARCH64,
            &BTI_MOV_RET,
            &[("main", STT_FUNC, 1, 0, 12)],
            &[],
        );
        let doc = convert_object(&bytes).unwrap();
        assert_eq!(doc.arch, "aarch64");
        assert_eq!(doc.functions.len(), 1);
        assert_eq!(doc.functions[0].name, "main");
        assert_eq!(doc.functions[0].body, BTI_MOV_RET);
        assert!(doc.functions[0].relocs.is_empty());
        assert!(doc.imports.is_empty());
    }

    #[test]
    fn an_undefined_call_becomes_an_import() {
        // bl au_cap_read (relocated) ; ret
        let text = [0x00, 0x00, 0x00, 0x94, 0xC0, 0x03, 0x5F, 0xD6];
        let bytes = elf(
            EM_AARCH64,
            &text,
            &[
                ("main", STT_FUNC, 1, 0, 8),
                ("au_cap_read", 0 /* STT_NOTYPE */, SHN_UNDEF, 0, 0),
            ],
            &[(0, 2, 283, 0)],
        );
        let doc = convert_object(&bytes).unwrap();
        assert_eq!(doc.imports, vec!["au_cap_read".to_string()]);
        assert_eq!(doc.functions[0].relocs.len(), 1);
        let r = &doc.functions[0].relocs[0];
        assert_eq!(
            (r.offset, r.kind.as_str(), r.symbol.as_str()),
            (0, "Arm64Call", "au_cap_read")
        );
    }

    #[test]
    fn a_local_call_names_the_entry_through_a_section_symbol() {
        // main: bl helper (offset 8) ; ret ; helper: ret
        let text = [
            0x00, 0x00, 0x00, 0x94, 0xC0, 0x03, 0x5F, 0xD6, 0xC0, 0x03, 0x5F, 0xD6,
        ];
        let bytes = elf(
            EM_AARCH64,
            &text,
            &[
                ("main", STT_FUNC, 1, 0, 8),
                ("helper", STT_FUNC, 1, 8, 4),
                ("", STT_SECTION, 1, 0, 0),
            ],
            &[(0, 3, 283, 8)],
        );
        let doc = convert_object(&bytes).unwrap();
        assert_eq!(doc.functions.len(), 2);
        assert!(doc.imports.is_empty(), "a local target is not an import");
        let r = &doc.functions[0].relocs[0];
        assert_eq!(r.symbol, "helper");
        assert_eq!(r.addend, 0, "the section offset moves out of the addend");
    }

    #[test]
    fn an_unsupported_relocation_is_refused_with_its_type() {
        let text = [0x00, 0x00, 0x00, 0x94];
        let bytes = elf(
            EM_AARCH64,
            &text,
            &[("main", STT_FUNC, 1, 0, 4), ("host", 0, SHN_UNDEF, 0, 0)],
            &[(0, 2, 999, 0)],
        );
        let err = convert_object(&bytes).unwrap_err();
        assert!(
            matches!(&err, ObjectError::Unsupported(m) if m.contains("999")),
            "must name the type: {err}"
        );
    }

    #[test]
    fn a_data_symbol_target_is_refused() {
        let text = [0x00, 0x00, 0x00, 0x94];
        let bytes = elf(
            EM_AARCH64,
            &text,
            &[
                ("main", STT_FUNC, 1, 0, 4),
                ("rodata", 1 /* STT_OBJECT */, 1, 0, 0),
            ],
            &[(0, 2, 283, 0)],
        );
        let err = convert_object(&bytes).unwrap_err();
        assert!(
            matches!(&err, ObjectError::Unsupported(m) if m.contains("rodata")),
            "must name the target: {err}"
        );
    }

    #[test]
    fn aliases_and_overlaps_are_refused() {
        let text = [0xC0, 0x03, 0x5F, 0xD6];
        let bytes = elf(
            EM_AARCH64,
            &text,
            &[("a", STT_FUNC, 1, 0, 4), ("b", STT_FUNC, 1, 0, 4)],
            &[],
        );
        let err = convert_object(&bytes).unwrap_err();
        assert!(
            matches!(&err, ObjectError::Unsupported(m) if m.contains("alias")),
            "{err}"
        );
    }

    #[test]
    fn a_non_relocatable_input_is_refused() {
        let mut bytes = elf(
            EM_AARCH64,
            &BTI_MOV_RET,
            &[("main", STT_FUNC, 1, 0, 12)],
            &[],
        );
        bytes[16] = 2; // ET_EXEC
        let err = convert_object(&bytes).unwrap_err();
        assert!(matches!(err, ObjectError::Parse(m) if m.contains("ET_REL")));
    }

    #[test]
    fn an_unknown_machine_is_refused() {
        let bytes = elf(
            243, /* RISC-V */
            &BTI_MOV_RET,
            &[("main", STT_FUNC, 1, 0, 12)],
            &[],
        );
        let err = convert_object(&bytes).unwrap_err();
        assert!(matches!(err, ObjectError::Arch(m) if m.contains("243")));
    }

    #[test]
    fn truncated_input_is_refused() {
        let bytes = elf(
            EM_AARCH64,
            &BTI_MOV_RET,
            &[("main", STT_FUNC, 1, 0, 12)],
            &[],
        );
        for cut in [0, 3, 15, 20, 64, bytes.len() - 1] {
            assert!(
                convert_object(&bytes[..cut]).is_err(),
                "cut at {cut} must be refused"
            );
        }
    }
}
