//! The `.avm` cell builder (spec §3.4, task 3.2): parse the bridge's
//! `AVCE` container, serialize the relocatable `.avm` layout, verify it.
//!
//! Layout exactly as the spec's offset table:
//!
//! ```text
//! Offset    Size      Field
//! 0x00      4 bytes   Magic 0x41564D43 ('AVMC', little-endian numeric)
//! 0x04      2 bytes   Version 0x0001
//! 0x06      2 bytes   Target architecture (1 = x86_64, 2 = aarch64)
//! 0x08     32 bytes   Derivation input hash (BLAKE3)
//! 0x28      4 bytes   Capability table length N
//! 0x2C      N bytes   Cedar capability table (JSON)
//! 0x2C+N    4 bytes   Text-section length M (page-aligned to 0x1000)
//! …         M bytes   Machine code: function bodies concatenated, then the
//!                     data region, zero-padded to the page boundary
//! …         4 bytes   Data-region start D (version 3 only; offsets < D are
//!                     code, offsets >= D are data or padding)
//! …         K bytes   "Constant pool & relocation table":
//!                       u32 symdef_count, each { name, u64 text_off, u32 len }
//!                       u32 import_count,  each { name }
//!                       u32 reloc_count,   each { u64 off, i64 addend,
//!                                                  kind, symbol }
//! …      3309 bytes   ML-DSA-65 signature over every preceding byte
//! ```
//!
//! Version 2 replaces the 64-byte Ed25519 trailer with ML-DSA-65 (FIPS 204).
//! Version 3 adds the `data_start` field above: a cell may carry read-only
//! data (a string literal, a constant table) alongside the function bodies,
//! because a flat image without a data region could not describe an object
//! that holds one. `data_start` is the boundary the verifier needs: nothing
//! at or after it is treated as an instruction. Version-1 cells still *parse*
//! (their 64-byte trailer is recognised) so old bytes can be inspected, but
//! [`CellView::verify_signature`] refuses them: this build has no Ed25519
//! verifier and does not pretend an unchecked signature holds.
//!
//! `AVCE` version 3 adds per-data relocations (a pointer table); version 2
//! carries data without them, and version 1 has no data at all.
//!
//! The spec names the K region but leaves its internals to the
//! implementation; the grammar above is this implementation's design,
//! recorded in PLAN_avm_pkg.md §4. Function entries are symbol *names*
//! (symdefs), matching invariant 5: cells link by name at load time.
//!
//! Relocation offsets are cell-text-relative: an `AVCE` reloc offset is
//! relative to its own function's body, and `build_cell` shifts it by the
//! function's text offset while laying the bodies out.

use ml_dsa::{
    KeyInit, MlDsa65, Signature, SignatureEncoding, Signer, SigningKey, Verifier, VerifyingKey,
};
use std::fmt;

pub const AVMC_MAGIC: [u8; 4] = [0x41, 0x56, 0x4D, 0x43]; // read as LE u32 = 0x41564D43
pub const AVMC_VERSION: u16 = 3;
/// The previous ML-DSA-65 layout (no data region). Still parsed, because
/// cells built before version 3 remain valid images to execute.
pub const AVMC_VERSION_V2: u16 = 2;
pub const PAGE: usize = 4096;
/// ML-DSA-65 signature trailer (FIPS 204), current format.
pub const SIG_LEN: usize = 3309;
/// The retired Ed25519 trailer length, still recognised when parsing v1 cells.
pub const LEGACY_SIG_LEN: usize = 64;
/// Encoded ML-DSA-65 verifying key length (FIPS 204).
pub const ML_DSA_65_VERIFYING_KEY_LEN: usize = 1952;

pub const ARCH_X86_64: u16 = 1;
pub const ARCH_AARCH64: u16 = 2;

/// Everything that can go wrong parsing, building, or linking a cell.
#[derive(Debug)]
pub enum CellError {
    Parse(String),
    Arch(String),
    Sig(String),
    Link(String),
    Io(std::io::Error),
}

impl fmt::Display for CellError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CellError::Parse(m) => write!(f, "cell parse: {m}"),
            CellError::Arch(m) => write!(f, "cell arch: {m}"),
            CellError::Sig(m) => write!(f, "cell signature: {m}"),
            CellError::Link(m) => write!(f, "cell link: {m}"),
            CellError::Io(e) => write!(f, "cell i/o: {e}"),
        }
    }
}

impl std::error::Error for CellError {}

impl From<std::io::Error> for CellError {
    fn from(e: std::io::Error) -> Self {
        CellError::Io(e)
    }
}

// ── AVCE container (bridge → cell builder wire format) ──────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvceReloc {
    pub offset: u64,
    pub addend: i64,
    pub kind: String,
    pub symbol: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvceFn {
    pub name: String,
    pub body: Vec<u8>,
    pub relocs: Vec<AvceReloc>,
}

/// A read-only data blob the cell carries beside its functions. The name is
/// the symbol a relocation refers to; the bytes are laid out after the code
/// and are not scanned as instructions. `relocs` are section-relative, so a
/// pointer table can hold addresses that `build_cell` shifts into the cell's
/// text space.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvceData {
    pub name: String,
    pub bytes: Vec<u8>,
    pub relocs: Vec<AvceReloc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvceDoc {
    pub arch: String,
    pub functions: Vec<AvceFn>,
    pub data: Vec<AvceData>,
    pub imports: Vec<String>,
}

/// Bounds-checked AVCE reader; every read is validated, and the parser
/// demands the cursor consume the container *exactly* (trailing bytes are
/// corruption, not slack).
struct R<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> R<'a> {
    fn new(b: &'a [u8]) -> Self {
        R { b, i: 0 }
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8], CellError> {
        let end = self
            .i
            .checked_add(n)
            .ok_or_else(|| CellError::Parse("length overflow".into()))?;
        if end > self.b.len() {
            return Err(CellError::Parse(format!(
                "needs {n} bytes at offset {}, only {} remain",
                self.i,
                self.b.len() - self.i
            )));
        }
        let s = &self.b[self.i..end];
        self.i = end;
        Ok(s)
    }
    fn u16(&mut self) -> Result<u16, CellError> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Result<u32, CellError> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> Result<u64, CellError> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn i64v(&mut self) -> Result<i64, CellError> {
        Ok(i64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn bytes_str(&mut self) -> Result<String, CellError> {
        let n = self.u32()? as usize;
        let raw = self.take(n)?;
        String::from_utf8(raw.to_vec())
            .map_err(|_| CellError::Parse("utf-8 in string field".into()))
    }
    fn done(&self) -> bool {
        self.i == self.b.len()
    }
}

/// Parse the `AVCE` container a `cps2cell` run produced.
pub fn parse_avce(bytes: &[u8]) -> Result<AvceDoc, CellError> {
    let mut r = R::new(bytes);
    let magic = r.u32()?;
    if magic != 0x4156_4345 {
        return Err(CellError::Parse(format!("bad AVCE magic {magic:#010x}")));
    }
    let version = r.u16()?;
    if !(1..=3).contains(&version) {
        return Err(CellError::Parse(format!(
            "AVCE version {version} unsupported (known: 1, 2, 3)"
        )));
    }
    let arch = r.bytes_str()?;
    let nfuncs = r.u32()? as usize;
    if nfuncs == 0 {
        return Err(CellError::Parse("container defines no functions".into()));
    }
    let mut functions = Vec::with_capacity(nfuncs.min(1 << 20));
    for _ in 0..nfuncs {
        let name = r.bytes_str()?;
        let blen = r.u32()? as usize;
        let body = r.take(blen)?.to_vec();
        if body.is_empty() {
            return Err(CellError::Parse(format!("function {name} has empty body")));
        }
        let nrel = r.u32()? as usize;
        if nrel > 1 << 20 {
            return Err(CellError::Parse("relocation count absurd".into()));
        }
        let mut relocs = Vec::with_capacity(nrel);
        for _ in 0..nrel {
            let offset = r.u64()?;
            let addend = r.i64v()?;
            let kind = r.bytes_str()?;
            let symbol = r.bytes_str()?;
            if offset as usize >= body.len() {
                return Err(CellError::Parse(format!(
                    "reloc offset {offset} outside function {name} ({} bytes)",
                    body.len()
                )));
            }
            relocs.push(AvceReloc {
                offset,
                addend,
                kind,
                symbol,
            });
        }
        functions.push(AvceFn { name, body, relocs });
    }
    // Version 2 adds the data region between the functions and the imports;
    // version 1 containers have none.
    let mut data = Vec::new();
    if version >= 2 {
        let ndata = r.u32()? as usize;
        if ndata > 1 << 20 {
            return Err(CellError::Parse("data count absurd".into()));
        }
        data = Vec::with_capacity(ndata.min(4096));
        for _ in 0..ndata {
            let name = r.bytes_str()?;
            let blen = r.u32()? as usize;
            let bytes = r.take(blen)?.to_vec();
            if bytes.is_empty() {
                return Err(CellError::Parse(format!("data symbol {name} has no bytes")));
            }
            // Version 3 adds per-data relocations (a pointer table); version 2
            // data is just bytes.
            let nrel = if version >= 3 { r.u32()? as usize } else { 0 };
            if nrel > 1 << 20 {
                return Err(CellError::Parse("data relocation count absurd".into()));
            }
            let mut relocs = Vec::with_capacity(nrel);
            for _ in 0..nrel {
                let offset = r.u64()?;
                let addend = r.i64v()?;
                let kind = r.bytes_str()?;
                let symbol = r.bytes_str()?;
                if offset as usize >= bytes.len() {
                    return Err(CellError::Parse(format!(
                        "data reloc offset {offset} outside symbol {name} ({} bytes)",
                        bytes.len()
                    )));
                }
                relocs.push(AvceReloc {
                    offset,
                    addend,
                    kind,
                    symbol,
                });
            }
            data.push(AvceData {
                name,
                bytes,
                relocs,
            });
        }
    }
    let nimports = r.u32()? as usize;
    let mut imports = Vec::with_capacity(nimports.min(1 << 20));
    for _ in 0..nimports {
        imports.push(r.bytes_str()?);
    }
    if !r.done() {
        return Err(CellError::Parse(format!(
            "{} trailing bytes after AVCE body",
            bytes.len() - r.i
        )));
    }
    Ok(AvceDoc {
        arch,
        functions,
        data,
        imports,
    })
}

// ── .avm view (parse / verify) ──────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymDef {
    pub name: String,
    pub offset: u64,
    pub len: u32,
}

/// A parsed `.avm` cell borrowing the underlying bytes.
#[derive(Debug, Clone)]
pub struct CellView<'a> {
    pub version: u16,
    pub arch: u16,
    pub drv_hash: [u8; 32],
    pub capability_table: serde_json::Value,
    pub text: &'a [u8],
    /// First offset of the data region. Code occupies `0..data_start`; data
    /// and the page padding after it occupy `data_start..text.len()`. For a
    /// version-2 cell (no data region) this is the whole text length.
    pub data_start: usize,
    pub symdefs: Vec<SymDef>,
    pub imports: Vec<String>,
    pub relocs: Vec<AvceReloc>,
    /// Raw trailer bytes: a 3309-byte ML-DSA-65 signature in v2, or the
    /// retired 64-byte Ed25519 one in v1.
    pub signature: Vec<u8>,
    /// All bytes covered by the signature (everything before the trailer).
    pub signed: &'a [u8],
}

fn arch_code(name: &str) -> Result<u16, CellError> {
    match name {
        "x86_64" | "x86-64" => Ok(ARCH_X86_64),
        "aarch64" | "arm64" => Ok(ARCH_AARCH64),
        other => Err(CellError::Arch(format!(
            "cannot put arch {other:?} into a cell header (known: x86_64, aarch64)"
        ))),
    }
}

fn arch_name(code: u16) -> Result<&'static str, CellError> {
    match code {
        ARCH_X86_64 => Ok("x86_64"),
        ARCH_AARCH64 => Ok("aarch64"),
        c => Err(CellError::Arch(format!("unknown arch code {c}"))),
    }
}

impl<'a> CellView<'a> {
    /// Full structural parse: header, capability table, text, K region,
    /// signature trailer — consumed exactly, checked at every step.
    pub fn parse(bytes: &'a [u8]) -> Result<Self, CellError> {
        if bytes.len() < 0x2C + LEGACY_SIG_LEN + 4 {
            return Err(CellError::Parse("cell far too short".into()));
        }
        let mut r = R::new(bytes);
        let magic = r.take(4)?;
        if magic != AVMC_MAGIC {
            return Err(CellError::Parse(format!("bad AVMC magic {magic:?}")));
        }
        let version = r.u16()?;
        let sig_len = match version {
            AVMC_VERSION | AVMC_VERSION_V2 => SIG_LEN,
            1 => LEGACY_SIG_LEN,
            other => {
                return Err(CellError::Parse(format!(
                    "version {other} unsupported (known: 1, {AVMC_VERSION_V2}, {AVMC_VERSION})"
                )))
            }
        };
        if bytes.len() < 0x2C + sig_len + 4 {
            return Err(CellError::Parse(format!(
                "cell far too short for a {sig_len}-byte signature trailer"
            )));
        }
        let arch = r.u16()?;
        arch_name(arch)?; // unknown arch codes are a hard error
        let drv_hash: [u8; 32] = r.take(32)?.try_into().unwrap();
        let cap_len = r.u32()? as usize;
        if cap_len > 16 * 1024 * 1024 {
            return Err(CellError::Parse("capability table > 16 MiB".into()));
        }
        let cap_bytes = r.take(cap_len)?;
        let capability_table: serde_json::Value = serde_json::from_slice(cap_bytes)
            .map_err(|e| CellError::Parse(format!("capability table is not valid JSON: {e}")))?;
        let m = r.u32()? as usize;
        if m == 0 || !m.is_multiple_of(PAGE) {
            return Err(CellError::Parse(format!(
                "text length {m} must be a positive page multiple"
            )));
        }
        if m > 1 << 30 {
            return Err(CellError::Parse("text > 1 GiB".into()));
        }
        let text = r.take(m)?;
        // Version 3 states where the data region begins. Version 2 has none,
        // so the whole text is code (plus the zero padding after it).
        let data_start = if version >= 3 { r.u32()? as usize } else { m };
        if data_start > m {
            return Err(CellError::Parse(format!(
                "data region starts at {data_start}, past the {m}-byte text"
            )));
        }

        // K region: everything up to the version's signature trailer.
        let k_end = bytes.len() - sig_len;
        if r.i > k_end {
            return Err(CellError::Parse("cell truncated before signature".into()));
        }
        let nsym = r.u32()? as usize;
        if nsym > 1 << 20 {
            return Err(CellError::Parse("symdef count absurd".into()));
        }
        let mut symdefs = Vec::with_capacity(nsym.min(4096));
        for _ in 0..nsym {
            let name = r.bytes_str()?;
            let offset = r.u64()?;
            let len = r.u32()?;
            if offset
                .checked_add(u64::from(len))
                .is_none_or(|e| e > m as u64)
            {
                return Err(CellError::Parse(format!(
                    "symdef {name} runs past the text section"
                )));
            }
            symdefs.push(SymDef { name, offset, len });
        }
        let nimp = r.u32()? as usize;
        if nimp > 1 << 20 {
            return Err(CellError::Parse("import count absurd".into()));
        }
        let mut imports = Vec::with_capacity(nimp.min(4096));
        for _ in 0..nimp {
            imports.push(r.bytes_str()?);
        }
        let nrel = r.u32()? as usize;
        if nrel > 1 << 20 {
            return Err(CellError::Parse("reloc count absurd".into()));
        }
        let mut relocs = Vec::with_capacity(nrel.min(4096));
        for _ in 0..nrel {
            let offset = r.u64()?;
            let addend = r.i64v()?;
            let kind = r.bytes_str()?;
            let symbol = r.bytes_str()?;
            if offset as usize >= m {
                return Err(CellError::Parse(format!(
                    "reloc offset {offset} outside text ({m} bytes)"
                )));
            }
            relocs.push(AvceReloc {
                offset,
                addend,
                kind,
                symbol,
            });
        }
        if r.i != k_end {
            return Err(CellError::Parse(format!(
                "K region did not end at the signature: cursor {} vs {k_end}",
                r.i
            )));
        }
        let signed = &bytes[..k_end];
        let signature = bytes[k_end..].to_vec();
        Ok(CellView {
            version,
            arch,
            drv_hash,
            capability_table,
            text,
            data_start,
            symdefs,
            imports,
            relocs,
            signature,
            signed,
        })
    }

    pub fn arch_str(&self) -> Result<&'static str, CellError> {
        arch_name(self.arch)
    }

    pub fn symdef(&self, name: &str) -> Option<&SymDef> {
        self.symdefs.iter().find(|s| s.name == name)
    }

    /// Real code length (furthest symdef end); falls back to the page-
    /// padded text length for the degenerate no-symdef cell.
    pub fn code_len(&self) -> usize {
        self.symdefs
            .iter()
            .map(|s| (s.offset + u64::from(s.len)) as usize)
            .max()
            .unwrap_or(self.text.len())
    }

    /// Verify the trailing ML-DSA-65 signature against a builder key.
    /// Fail-closed: an unsigned, mis-signed or legacy-Ed25519 cell is refused.
    /// Verify against any key in `keys`: the v2 cell trailer carries the
    /// signature but not the signer's public key, so "trusted signers" is a
    /// list to try rather than an identity to compare. All malformed-key
    /// cases are still errors; only a *valid* signature from a listed key
    /// counts as trusted.
    pub fn verify_signature_any(&self, keys: &[Vec<u8>]) -> Result<(), CellError> {
        if keys.is_empty() {
            return Err(CellError::Sig(
                "no trusted signer keys configured".to_string(),
            ));
        }
        let mut last = None;
        for k in keys {
            match self.verify_signature(k) {
                Ok(()) => return Ok(()),
                Err(e) => last = Some(e),
            }
        }
        Err(last.expect("keys is non-empty"))
    }

    pub fn verify_signature(&self, verifying_key: &[u8]) -> Result<(), CellError> {
        if self.version < AVMC_VERSION_V2 {
            return Err(CellError::Sig(format!(
                "cell version {} carries a legacy Ed25519 signature; this build verifies \
                 ML-DSA-65 only, so rebuild the cell as version {AVMC_VERSION_V2} or later",
                self.version
            )));
        }
        let vk = VerifyingKey::<MlDsa65>::new_from_slice(verifying_key)
            .map_err(|e| CellError::Sig(format!("bad verifying key: {e}")))?;
        let sig = Signature::<MlDsa65>::try_from(self.signature.as_slice())
            .map_err(|e| CellError::Sig(format!("bad signature encoding: {e}")))?;
        vk.verify(self.signed, &sig)
            .map_err(|e| CellError::Sig(format!("signature check failed: {e}")))
    }
}

// ── build ───────────────────────────────────────────────────────────

/// Everything needed to serialize one `.avm` cell.
pub struct BuildCell<'a> {
    pub drv_hash: [u8; 32],
    /// Cedar capability table: must serialize to a JSON array or object.
    pub capability_table: &'a serde_json::Value,
    pub avce: &'a AvceDoc,
    /// Builder's ML-DSA-65 seed; the 3309-byte signature goes last.
    pub signing_seed: &'a [u8; 32],
}

fn put_str(b: &mut Vec<u8>, s: &str) {
    b.extend_from_slice(&(s.len() as u32).to_le_bytes());
    b.extend_from_slice(s.as_bytes());
}

/// Serialize the §3.4 layout. Page-aligns the concatenated text, shifts
/// each `AVCE` reloc to a cell-text offset, and signs every preceding
/// byte with the builder key.
pub fn build_cell(spec: &BuildCell<'_>) -> Result<Vec<u8>, CellError> {
    if spec.avce.functions.is_empty() {
        return Err(CellError::Parse("no functions to put in the cell".into()));
    }
    let arch = arch_code(&spec.avce.arch)?;
    let cap_bytes = serde_json::to_vec(spec.capability_table)
        .map_err(|e| CellError::Parse(format!("capability table not serializable: {e}")))?;
    if cap_bytes.len() > 16 * 1024 * 1024 {
        return Err(CellError::Parse("capability table > 16 MiB".into()));
    }

    // Layout the text: bodies concatenated, offsets tracked for symdefs
    // and for shifting function-relative relocs to cell-relative.
    let mut text: Vec<u8> = Vec::new();
    let mut symdefs: Vec<SymDef> = Vec::new();
    let mut relocs: Vec<AvceReloc> = Vec::new();
    for f in &spec.avce.functions {
        let off = text.len();
        text.extend_from_slice(&f.body);
        symdefs.push(SymDef {
            name: f.name.clone(),
            offset: off as u64,
            len: f.body.len() as u32,
        });
        for r in &f.relocs {
            let shifted = r.offset + off as u64;
            if shifted as usize >= text.len() {
                return Err(CellError::Parse(format!(
                    "reloc offset {shifted} outside laid-out text"
                )));
            }
            relocs.push(AvceReloc {
                offset: shifted,
                addend: r.addend,
                kind: r.kind.clone(),
                symbol: r.symbol.clone(),
            });
        }
    }
    // The data region begins where the function bodies end: a reloc in code
    // can name a data symbol, and nothing at or after this offset is scanned
    // as an instruction.
    let data_start = text.len();
    for d in &spec.avce.data {
        if d.bytes.is_empty() {
            return Err(CellError::Parse(format!(
                "data symbol {:?} has no bytes",
                d.name
            )));
        }
        if symdefs.iter().any(|s| s.name == d.name) {
            return Err(CellError::Parse(format!(
                "data symbol {:?} collides with a function entry of the same name",
                d.name
            )));
        }
        let off = text.len();
        text.extend_from_slice(&d.bytes);
        symdefs.push(SymDef {
            name: d.name.clone(),
            offset: off as u64,
            len: d.bytes.len() as u32,
        });
        // A data relocation is section-relative for the same reason a function
        // relocation is body-relative: `AVCE` describes the compiler's unit,
        // and the cell names text addresses.
        for r in &d.relocs {
            if r.offset as usize >= d.bytes.len() {
                return Err(CellError::Parse(format!(
                    "data reloc offset {} outside symbol {:?} ({} bytes)",
                    r.offset,
                    d.name,
                    d.bytes.len()
                )));
            }
            let shifted = r.offset + off as u64;
            if shifted as usize >= text.len() {
                return Err(CellError::Parse(format!(
                    "data reloc offset {shifted} outside laid-out text"
                )));
            }
            relocs.push(AvceReloc {
                offset: shifted,
                addend: r.addend,
                kind: r.kind.clone(),
                symbol: r.symbol.clone(),
            });
        }
    }

    let real = text.len();
    let m = real
        .checked_add(PAGE - 1)
        .map(|v| v / PAGE * PAGE)
        .ok_or_else(|| CellError::Parse("text length overflow".into()))?;
    if m == 0 {
        return Err(CellError::Parse("empty text".into()));
    }
    text.resize(m, 0);

    let mut b: Vec<u8> = Vec::with_capacity(m + cap_bytes.len() + 4096);
    b.extend_from_slice(&AVMC_MAGIC);
    b.extend_from_slice(&AVMC_VERSION.to_le_bytes());
    b.extend_from_slice(&arch.to_le_bytes());
    b.extend_from_slice(&spec.drv_hash);
    b.extend_from_slice(&(cap_bytes.len() as u32).to_le_bytes());
    b.extend_from_slice(&cap_bytes);
    b.extend_from_slice(&(m as u32).to_le_bytes());
    b.extend_from_slice(&text);
    b.extend_from_slice(&(data_start as u32).to_le_bytes());

    // K region.
    b.extend_from_slice(&(symdefs.len() as u32).to_le_bytes());
    for s in &symdefs {
        put_str(&mut b, &s.name);
        b.extend_from_slice(&s.offset.to_le_bytes());
        b.extend_from_slice(&s.len.to_le_bytes());
    }
    b.extend_from_slice(&(spec.avce.imports.len() as u32).to_le_bytes());
    for name in &spec.avce.imports {
        put_str(&mut b, name);
    }
    b.extend_from_slice(&(relocs.len() as u32).to_le_bytes());
    for r in &relocs {
        b.extend_from_slice(&r.offset.to_le_bytes());
        b.extend_from_slice(&r.addend.to_le_bytes());
        put_str(&mut b, &r.kind);
        put_str(&mut b, &r.symbol);
    }

    // Signature trailer: ML-DSA-65 over everything written so far.
    let key = SigningKey::<MlDsa65>::new_from_slice(spec.signing_seed)
        .expect("ML-DSA-65 seeds are 32 bytes");
    let sig = key.sign(&b).to_bytes();
    b.extend_from_slice(sig.as_slice());
    Ok(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ml_dsa::{KeyExport, Keypair};

    pub fn avce_x86_single() -> AvceDoc {
        // `mov eax, 7; ret`
        AvceDoc {
            arch: "x86_64".into(),
            functions: vec![AvceFn {
                name: "run".into(),
                body: vec![0xB8, 0x07, 0x00, 0x00, 0x00, 0xC3],
                relocs: vec![],
            }],
            data: vec![],
            imports: vec![],
        }
    }

    fn signing(seed: &[u8; 32]) -> SigningKey<MlDsa65> {
        SigningKey::<MlDsa65>::new_from_slice(seed).expect("32-byte seed")
    }

    fn verifying(seed: &[u8; 32]) -> Vec<u8> {
        signing(seed).verifying_key().to_bytes().as_slice().to_vec()
    }

    fn cap_table() -> serde_json::Value {
        // Cedar entities-JSON shape — the runner parses exactly this.
        serde_json::json!([
            { "uid": { "type": "NetworkCap", "id": "net-1" }, "attrs": {}, "parents": [] },
            { "uid": { "type": "ExecCap", "id": "exec-1" }, "attrs": {}, "parents": [] }
        ])
    }

    #[test]
    fn avce_roundtrip_and_bounds() {
        let doc = avce_x86_single();
        // Encode (mirror of capture.rs encode_avce) then parse.
        let mut b = Vec::new();
        b.extend_from_slice(&0x4156_4345u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        put_str(&mut b, &doc.arch);
        b.extend_from_slice(&(doc.functions.len() as u32).to_le_bytes());
        for f in &doc.functions {
            put_str(&mut b, &f.name);
            b.extend_from_slice(&(f.body.len() as u32).to_le_bytes());
            b.extend_from_slice(&f.body);
            b.extend_from_slice(&(f.relocs.len() as u32).to_le_bytes());
            for r in &f.relocs {
                b.extend_from_slice(&r.offset.to_le_bytes());
                b.extend_from_slice(&r.addend.to_le_bytes());
                put_str(&mut b, &r.kind);
                put_str(&mut b, &r.symbol);
            }
        }
        b.extend_from_slice(&(doc.imports.len() as u32).to_le_bytes());
        let parsed = parse_avce(&b).unwrap();
        assert_eq!(&parsed, &doc, "byte-exact round trip");

        // Truncation and trailing garbage are both hard errors.
        for cut in [0, 3, 12, 27, b.len() - 1] {
            assert!(parse_avce(&b[..cut]).is_err(), "cut at {cut} must fail");
        }
        let mut longer = b.clone();
        longer.push(0);
        assert!(parse_avce(&longer).is_err(), "trailing byte must fail");
    }

    #[test]
    fn build_and_verify_cell_layout() {
        let doc = avce_x86_single();
        let seed = [7u8; 32];
        let drv = [9u8; 32];
        let cell = build_cell(&BuildCell {
            drv_hash: drv,
            capability_table: &cap_table(),
            avce: &doc,
            signing_seed: &seed,
        })
        .unwrap();

        // Exact spec offsets: magic, version, arch.
        assert_eq!(&cell[0..4], &AVMC_MAGIC, "0x00 magic");
        assert_eq!(
            u16::from_le_bytes(cell[4..6].try_into().unwrap()),
            AVMC_VERSION,
            "0x04 version"
        );
        assert_eq!(
            u16::from_le_bytes(cell[6..8].try_into().unwrap()),
            ARCH_X86_64,
            "0x06 arch"
        );
        assert_eq!(&cell[8..40], &drv, "0x08 drv hash");
        let cap_len = u32::from_le_bytes(cell[40..44].try_into().unwrap()) as usize;
        assert_eq!(
            &cell[44..44 + cap_len],
            serde_json::to_vec(&cap_table()).unwrap().as_slice(),
            "0x2C capability table"
        );
        let m_off = 44 + cap_len;
        let m = u32::from_le_bytes(cell[m_off..m_off + 4].try_into().unwrap()) as usize;
        assert_eq!(m % PAGE, 0, "text page-aligned");
        assert!(m >= 6, "text holds the body");
        let text_start = m_off + 4;
        assert_eq!(
            &cell[text_start..text_start + 6],
            &[0xB8, 0x07, 0x00, 0x00, 0x00, 0xC3],
            "body at text start"
        );
        assert_eq!(
            cell[text_start + 6..text_start + m],
            vec![0u8; m - 6],
            "pad to page is zero"
        );
        assert!(
            cell.len() >= text_start + m + SIG_LEN,
            "cell holds text and the ML-DSA-65 signature trailer"
        );

        let view = CellView::parse(&cell).unwrap();
        assert_eq!(view.drv_hash, drv);
        assert_eq!(view.arch_str().unwrap(), "x86_64");
        assert_eq!(view.capability_table, cap_table());
        assert_eq!(view.code_len(), 6);
        assert_eq!(view.symdef("run").unwrap().offset, 0);
        view.verify_signature(&verifying(&seed)).unwrap();

        // Tampering anywhere in the signed range must fail verification.
        let mut bad = cell.clone();
        bad[40] ^= 1; // flip a capability-length byte
                      // (structure may now fail to parse — either outcome is a refusal)
        match CellView::parse(&bad) {
            Err(_) => {}
            Ok(v) => assert!(
                v.verify_signature(&verifying(&seed)).is_err(),
                "tampered cell must not verify"
            ),
        }
        // Wrong key must fail.
        let other = verifying(&[8u8; 32]);
        assert!(view.verify_signature(&other).is_err(), "wrong key refused");

        // Truncated / corrupted structures are refused by the parser.
        for cut in [10, 41, 45, cell.len() - 65] {
            assert!(
                CellView::parse(&cell[..cut]).is_err(),
                "cut {cut} must fail"
            );
        }
    }

    /// Version 3 carries a data region after the code: `data_start` names the
    /// boundary, the symdef table contains the data symbol, and the bytes ride
    /// in the text so one mapping holds both.
    #[test]
    fn a_data_region_is_carried_after_the_code_and_located_by_data_start() {
        let doc = AvceDoc {
            arch: "x86_64".into(),
            functions: vec![AvceFn {
                name: "run".into(),
                body: vec![0xB8, 0x07, 0x00, 0x00, 0x00, 0xC3],
                relocs: vec![],
            }],
            data: vec![AvceData {
                name: ".rodata.msg".into(),
                bytes: b"hello cell".to_vec(),
                relocs: vec![AvceReloc {
                    offset: 0,
                    addend: 0,
                    kind: "Arm64Prel32".into(),
                    symbol: "run".into(),
                }],
            }],
            imports: vec![],
        };
        let seed = [4u8; 32];
        let cell = build_cell(&BuildCell {
            drv_hash: [2u8; 32],
            capability_table: &serde_json::json!([]),
            avce: &doc,
            signing_seed: &seed,
        })
        .unwrap();
        let view = CellView::parse(&cell).unwrap();
        assert_eq!(view.version, AVMC_VERSION);
        assert_eq!(view.data_start, 6, "data begins after the one body");
        assert_eq!(
            &view.text[view.data_start..view.data_start + 10],
            b"hello cell"
        );
        assert_eq!(view.symdef("run").unwrap().offset, 0);
        assert_eq!(view.symdef(".rodata.msg").unwrap().offset, 6);
        assert_eq!(view.code_len(), 16, "code plus data, no page padding");
        // The data reloc is shifted from symbol-relative (0) to text-relative
        // (6), exactly like a function body's relocations.
        assert_eq!(view.relocs.len(), 1);
        assert_eq!(view.relocs[0].offset, 6);
        assert_eq!(view.relocs[0].kind, "Arm64Prel32");
        view.verify_signature(&verifying(&seed)).unwrap();

        // A data symbol with the same name as a function cannot describe two
        // ranges under one name.
        let collision = AvceDoc {
            data: vec![AvceData {
                name: "run".into(),
                bytes: vec![1, 2, 3, 4],
                relocs: vec![],
            }],
            ..doc
        };
        assert!(build_cell(&BuildCell {
            drv_hash: [2u8; 32],
            capability_table: &serde_json::json!([]),
            avce: &collision,
            signing_seed: &seed,
        })
        .is_err());
    }

    #[test]
    fn parse_rejects_unknown_arch() {
        let doc = avce_x86_single();
        let seed = [1u8; 32];
        let mut cell = build_cell(&BuildCell {
            drv_hash: [0u8; 32],
            capability_table: &serde_json::json!([]),
            avce: &doc,
            signing_seed: &seed,
        })
        .unwrap();
        // Corrupt arch to a bogus code and re-sign (so only arch is wrong).
        cell[6] = 0x09;
        cell[7] = 0x00;
        let sig_off = cell.len() - SIG_LEN;
        let sig = {
            let key = signing(&seed);
            key.sign(&cell[..sig_off]).to_bytes()
        };
        cell[sig_off..].copy_from_slice(sig.as_slice());
        let err = CellView::parse(&cell).unwrap_err();
        assert!(
            matches!(err, CellError::Arch(_)),
            "unknown arch refused: {err}"
        );
    }
}
