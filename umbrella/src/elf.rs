//! Artifact identity for a built provider (PLAN_umbrella_production U25,
//! item 1).
//!
//! A path and a filename are not an identity: cargo can rebuild the same
//! `librscrate.so` path from different sources, a cache entry can be replaced
//! between the build and the mapping, and a shared library carries native
//! dependencies the rest of the evidence never names. This module reads the
//! two facts that make the artifact identifiable:
//!
//! * its SHA-256, the same digest `trust::verify_library` pins; and
//! * its `DT_NEEDED` entries, read from the ELF's dynamic section *without*
//!   mapping the library (mapping runs its initializer).
//!
//! The digest alone is what a project pins; the dependency list is recorded
//! beside it so a run names the native code the artifact will pull in instead
//! of discovering it at load time. Neither is a signature: they say which
//! bytes and which native dependencies were admitted, not that the code is
//! safe to call.

use std::path::{Path, PathBuf};

use crate::trust::sha256_bytes;

/// What an artifact is: the digest of its bytes and the native libraries it
/// declares. `needed` is empty on a platform without ELF dynamic sections.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub sha256: String,
    pub needed: Vec<String>,
}

impl Identity {
    /// A one-line, JSON-free rendering for the run's stderr.
    pub fn summary(&self) -> String {
        let needed = if self.needed.is_empty() {
            "no ELF DT_NEEDED entries".to_string()
        } else {
            format!("DT_NEEDED: {}", self.needed.join(", "))
        };
        format!("sha256 {}, {needed}", self.sha256)
    }
}

/// Read an artifact's identity. On Linux the file must be an ELF image whose
/// dynamic section can be parsed: a library whose dependencies cannot be read
/// has not been identified, so this refuses rather than returning an empty
/// list. Other platforms record the digest only — they have no `DT_NEEDED`.
pub fn identity(path: &Path) -> Result<Identity, String> {
    let bytes = std::fs::read(path)
        .map_err(|e| format!("cannot read artifact {}: {e}", path.display()))?;
    identity_of(&bytes).map_err(|e| format!("cannot read the identity of {}: {e}", path.display()))
}

fn identity_of(bytes: &[u8]) -> Result<Identity, String> {
    let sha256 = sha256_bytes(bytes);
    if cfg!(target_os = "linux") {
        let needed = needed(bytes)?;
        Ok(Identity { sha256, needed })
    } else {
        Ok(Identity {
            sha256,
            needed: Vec::new(),
        })
    }
}

/// A pinned copy held open, so the loader maps the bytes that were verified
/// rather than whatever the path names when it is opened.
///
/// The copy is opened once and its digest read through *that* descriptor; the
/// loader is then handed `/proc/self/fd/<n>` (`policy::dlopen_held`), so a
/// writer able to rename another file over the pinned path maps nothing of
/// ours. Renaming still cannot change what this descriptor refers to: it holds
/// an inode, not a name.
#[derive(Debug)]
pub struct PinnedImage {
    path: PathBuf,
    file: std::fs::File,
    /// The digest of the bytes read through this descriptor. Recorded at open
    /// so a consumer can name the exact image it holds without re-reading the
    /// path, which may already point at a different file.
    sha256: String,
}

impl PinnedImage {
    /// Open `path` and read its digest through the descriptor that is kept.
    ///
    /// `expected` is the identity the project pinned; `None` is an unpinned
    /// path (a project document's provider), where the descriptor still fixes
    /// *which* bytes are mapped even though nothing says which were
    /// approved.
    pub fn open(path: &Path, expected: Option<&Identity>) -> Result<Self, String> {
        let mut file = std::fs::File::open(path)
            .map_err(|e| format!("cannot open artifact {}: {e}", path.display()))?;
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut file, &mut bytes)
            .map_err(|e| format!("cannot read artifact {}: {e}", path.display()))?;
        let identity = identity_of(&bytes)
            .map_err(|e| format!("cannot read the identity of {}: {e}", path.display()))?;
        if let Some(expected) = expected {
            if identity.sha256 != expected.sha256 {
                return Err(format!(
                    "{} is not the admitted artifact (pinned sha256 {}, on disk {}); \
                     refusing to map it",
                    path.display(),
                    expected.sha256,
                    identity.sha256
                ));
            }
        }
        Ok(Self {
            path: path.to_path_buf(),
            file,
            sha256: identity.sha256,
        })
    }

    /// The name this image was opened from, for `DT_NEEDED` and reports.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The sha256 of the bytes this descriptor holds.
    pub fn sha256(&self) -> &str {
        &self.sha256
    }

    /// The descriptor the mapping goes through. Only Unix has one; other
    /// platforms map by path and say so in `policy::dlopen_held`.
    #[cfg(unix)]
    pub fn descriptor(&self) -> std::os::unix::io::RawFd {
        use std::os::unix::io::AsRawFd;
        self.file.as_raw_fd()
    }

    /// Whether the path still names the inode this image holds.
    ///
    /// A consumer that has only the *path* (the generated adapter crate, whose
    /// `DT_NEEDED` records it) resolves by name. Comparing device and inode is
    /// exact and cheap: if they differ, a rename put another file there and
    /// that consumer is about to bind something other than the admitted image.
    ///
    /// Unix only; platforms without inode identity return `true` and are
    /// documented as unable to answer.
    pub fn names_held_image(&self) -> Result<bool, String> {
        let on_disk = std::fs::metadata(&self.path).map_err(|e| {
            format!(
                "cannot stat the pinned path {}: {e}",
                self.path.display()
            )
        })?;
        let held = self
            .file
            .metadata()
            .map_err(|e| format!("cannot stat the held image: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            Ok(on_disk.dev() == held.dev() && on_disk.ino() == held.ino())
        }
        #[cfg(not(unix))]
        {
            let _ = (on_disk, held);
            Ok(true)
        }
    }

    /// Require that the path still names the held image, or refuse and say
    /// when the check ran. A consumer given only the path follows the name,
    /// so this is the check that makes a replacement a refusal instead of a
    /// silent binding to something never admitted.
    pub fn require_names_held_image(&self, when: &str) -> Result<(), String> {
        if self.names_held_image()? {
            return Ok(());
        }
        Err(format!(
            "the admitted provider {} no longer names the image that was admitted {when}; \
             a rename replaced it, and a consumer resolving that name would bind a library \
             this run never identified",
            self.path.display()
        ))
    }
}

/// Copy `source` into `dir` under its own digest and make the copy read-only,
/// returning it held open so the loader maps the verified bytes.
///
/// This closes the window between reading an identity and mapping the bytes:
/// the path the loader opens is our own content-addressed copy, created in a
/// directory this process owns, rather than the build or cache path a second
/// writer could replace in between. The name *is* the digest, so a second call
/// with the same bytes reuses the copy; a target of that name holding different
/// bytes is a refusal, never an overwrite.
pub fn stage_pinned(
    source: &Path,
    dir: &Path,
    expected: &Identity,
) -> Result<PinnedImage, String> {
    let mut file = std::fs::File::open(source)
        .map_err(|e| format!("cannot open artifact {}: {e}", source.display()))?;
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut file, &mut bytes)
        .map_err(|e| format!("cannot read artifact {}: {e}", source.display()))?;
    let identity = identity_of(&bytes)
        .map_err(|e| format!("cannot read the identity of {}: {e}", source.display()))?;
    if identity.sha256 != expected.sha256 {
        return Err(format!(
            "{} changed between identification (sha256 {}) and staging (sha256 {}); \
             refusing to map bytes other than the ones that were identified",
            source.display(),
            expected.sha256,
            identity.sha256
        ));
    }
    std::fs::create_dir_all(dir)
        .map_err(|e| format!("cannot create the pinned directory {}: {e}", dir.display()))?;
    let target = dir.join(format!("{}.so", identity.sha256));
    if target.exists() {
        let existing = std::fs::read(&target)
            .map_err(|e| format!("cannot read pinned artifact {}: {e}", target.display()))?;
        if sha256_bytes(&existing) != identity.sha256 {
            return Err(format!(
                "pinned artifact {} does not hold the bytes its name records (sha256 {}); \
                 refusing to map it",
                target.display(),
                identity.sha256
            ));
        }
        return PinnedImage::open(&target, Some(expected));
    }
    let tmp = dir.join(format!(
        ".tmp-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::write(&tmp, &bytes)
        .map_err(|e| format!("cannot write pinned artifact {}: {e}", tmp.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o444))
            .map_err(|e| format!("cannot make pinned artifact read-only: {e}"))?;
    }
    // An atomic rename onto the digest name: a concurrent run staging the same
    // bytes publishes an identical file, so whichever rename lands last is the
    // same content.
    std::fs::rename(&tmp, &target).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("cannot publish pinned artifact {}: {e}", target.display())
    })?;
    // Re-open the published copy and identify *that* descriptor: the bytes the
    // loader maps are read here, not the ones this call wrote.
    PinnedImage::open(&target, Some(expected))
}

/// The `DT_NEEDED` names of an ELF image, in dynamic-section order.
///
/// Only the header, the program headers and the two dynamic segments are read;
/// no section table is consulted, so a stripped library still answers.
pub fn needed(bytes: &[u8]) -> Result<Vec<String>, String> {
    let image = Image::parse(bytes)?;
    image.needed()
}

struct Image<'a> {
    bytes: &'a [u8],
    /// `(p_type, p_offset, p_vaddr, p_filesz)` for every program header.
    segments: Vec<(u32, u64, u64, u64)>,
}

const PT_LOAD: u32 = 1;
const PT_DYNAMIC: u32 = 2;
const DT_NULL: i64 = 0;
const DT_NEEDED: i64 = 1;
const DT_STRTAB: i64 = 5;
const DT_STRSZ: i64 = 10;

fn read_u16(bytes: &[u8], at: usize) -> Result<u16, String> {
    bytes
        .get(at..at + 2)
        .map(|s| u16::from_le_bytes([s[0], s[1]]))
        .ok_or_else(|| "ELF header is truncated".to_string())
}

fn read_u32(bytes: &[u8], at: usize) -> Result<u32, String> {
    bytes
        .get(at..at + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or_else(|| "ELF header is truncated".to_string())
}

fn read_u64(bytes: &[u8], at: usize) -> Result<u64, String> {
    bytes
        .get(at..at + 8)
        .map(|s| {
            u64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]])
        })
        .ok_or_else(|| "ELF header is truncated".to_string())
}

/// Read an unsigned field of `width` bytes (4 for ELF32, 8 for ELF64).
fn read_word(bytes: &[u8], at: usize, width: usize) -> Result<u64, String> {
    match width {
        4 => read_u32(bytes, at).map(u64::from),
        8 => read_u64(bytes, at),
        _ => Err(format!("unsupported ELF word width {width}")),
    }
}

fn read_tag(word: &[u8]) -> Result<i64, String> {
    match word.len() {
        4 => Ok(i32::from_le_bytes([word[0], word[1], word[2], word[3]]) as i64),
        8 => Ok(i64::from_le_bytes([
            word[0], word[1], word[2], word[3], word[4], word[5], word[6], word[7],
        ])),
        _ => Err("truncated dynamic entry".to_string()),
    }
}

impl<'a> Image<'a> {
    fn parse(bytes: &'a [u8]) -> Result<Self, String> {
        if bytes.get(..4) != Some(b"\x7fELF") {
            return Err("not an ELF image".to_string());
        }
        let class = *bytes.get(4).ok_or("ELF header is truncated")?;
        if class != 1 && class != 2 {
            return Err(format!("unknown ELF class {class}"));
        }
        if bytes.get(5) != Some(&1) {
            return Err("not a little-endian ELF image".to_string());
        }
        let (phoff_at, phentsize_at, phnum_at) = match class {
            1 => (28, 42, 44),
            _ => (32, 54, 56),
        };
        let phoff = read_word(bytes, phoff_at, if class == 1 { 4 } else { 8 })? as usize;
        let phentsize = read_u16(bytes, phentsize_at)? as usize;
        let phnum = read_u16(bytes, phnum_at)? as usize;
        let mut segments = Vec::with_capacity(phnum);
        for index in 0..phnum {
            let at = phoff + index * phentsize;
            let p_type = read_u32(bytes, at)?;
            let (offset_at, vaddr_at, filesz_at) = if class == 1 {
                (4, 8, 16)
            } else {
                (8, 16, 32)
            };
            let width = if class == 1 { 4 } else { 8 };
            let p_offset = read_word(bytes, at + offset_at, width)?;
            let p_vaddr = read_word(bytes, at + vaddr_at, width)?;
            let p_filesz = read_word(bytes, at + filesz_at, width)?;
            segments.push((p_type, p_offset, p_vaddr, p_filesz));
        }
        Ok(Image { bytes, segments })
    }

    fn file_offset(&self, vaddr: u64) -> Option<u64> {
        for &(p_type, p_offset, p_vaddr, p_filesz) in &self.segments {
            if p_type == PT_LOAD && vaddr >= p_vaddr && vaddr < p_vaddr + p_filesz {
                return Some(p_offset + (vaddr - p_vaddr));
            }
        }
        None
    }

    fn dynamic(&self) -> Option<(usize, usize)> {
        self.segments
            .iter()
            .find(|(p_type, ..)| *p_type == PT_DYNAMIC)
            .map(|&(_, offset, _, filesz)| (offset as usize, filesz as usize))
    }

    fn needed(&self) -> Result<Vec<String>, String> {
        let Some((start, size)) = self.dynamic() else {
            // A static image (or one with no dynamic section) declares no
            // native dependencies; that is an answer, not a parse failure.
            return Ok(Vec::new());
        };
        let end = start
            .checked_add(size)
            .filter(|end| *end <= self.bytes.len())
            .ok_or_else(|| "dynamic section runs past the end of the file".to_string())?;
        let width = 8;
        let entry = width * 2;
        let mut strtab: Option<(u64, u64)> = None;
        let mut wanted: Vec<u64> = Vec::new();
        let mut cursor = start;
        // A no-op second pass is avoided by reading DT_STRTAB first; it is
        // always written before the entries that use it, and the loop below
        // resolves them after it has the whole table.
        while cursor + entry <= end {
            let tag = read_tag(&self.bytes[cursor..cursor + width])?;
            let value = read_word(self.bytes, cursor + width, width)?;
            cursor += entry;
            if tag == DT_NULL {
                break;
            }
            match tag {
                DT_NEEDED => wanted.push(value),
                DT_STRTAB => {
                    let (_, current) = strtab.unwrap_or((0, 0));
                    strtab = Some((value, current));
                }
                DT_STRSZ => {
                    let (current, _) = strtab.unwrap_or((0, value));
                    strtab = Some((current, value));
                }
                _ => {}
            }
        }
        if wanted.is_empty() {
            return Ok(Vec::new());
        }
        let (address, size) = strtab.ok_or_else(|| {
            "dynamic section names DT_NEEDED entries but no DT_STRTAB/DT_STRSZ".to_string()
        })?;
        let table_offset = self
            .file_offset(address)
            .ok_or_else(|| "DT_STRTAB address is not inside a loadable segment".to_string())?
            as usize;
        let table_end = table_offset
            .checked_add(size as usize)
            .filter(|end| *end <= self.bytes.len())
            .ok_or_else(|| "DT_STRTAB runs past the end of the file".to_string())?;
        let mut names = Vec::with_capacity(wanted.len());
        for offset in wanted {
            let at = table_offset + offset as usize;
            if at >= table_end {
                return Err(format!(
                    "DT_NEEDED name offset {offset} is outside DT_STRTAB"
                ));
            }
            let rest = &self.bytes[at..table_end];
            let len = rest
                .iter()
                .position(|byte| *byte == 0)
                .ok_or_else(|| "DT_NEEDED name is not NUL-terminated in DT_STRTAB".to_string())?;
            names.push(String::from_utf8_lossy(&rest[..len]).into_owned());
        }
        Ok(names)
    }
}

/// The symbol names an artifact defines, read from the file without mapping or
/// executing it (mapping a library runs its initializer). Both an ELF image's
/// `.dynsym` and, when present, its `.symtab` are read, so a stripped library
/// still answers; an `ar` archive (the shape of an `.rlib`) is walked member by
/// member, because the runtime's objects are not linked into an image yet.
///
/// A read that cannot be attempted — the file is neither ELF nor an archive —
/// is an error, so the caller reports "not comparable" instead of "no symbols".
pub fn symbol_names(path: &Path) -> Result<Vec<String>, String> {
    let bytes = std::fs::read(path)
        .map_err(|e| format!("cannot read artifact {}: {e}", path.display()))?;
    symbol_names_of(&bytes)
        .map_err(|e| format!("cannot read the symbols of {}: {e}", path.display()))
}

fn symbol_names_of(bytes: &[u8]) -> Result<Vec<String>, String> {
    if bytes.starts_with(b"!<arch>\n") {
        let mut names = Vec::new();
        for member in ar_members(bytes)? {
            if member.starts_with(b"\x7fELF") {
                names.extend(elf_symbol_names(member)?);
            }
        }
        Ok(names)
    } else if bytes.starts_with(b"\x7fELF") {
        elf_symbol_names(bytes)
    } else {
        Err("not an ELF image or ar archive".to_string())
    }
}

/// The name prefix of the versioned scalar ABI marker the adapter runtime
/// exports (`au_scalar_abi_v1`). The number after it *is* the version, so a
/// file can be classified without mapping or calling it.
pub const SCALAR_ABI_SYMBOL_PREFIX: &str = "au_scalar_abi_v";

/// Every scalar ABI version an artifact's own symbol tables name. Empty for a
/// readable artifact that predates the marker; an error when the file is
/// neither an ELF image nor an archive ("not comparable").
pub fn scalar_abi_versions(path: &Path) -> Result<Vec<u32>, String> {
    let names = symbol_names(path)?;
    let mut versions: Vec<u32> = names
        .iter()
        .filter_map(|name| name.strip_prefix(SCALAR_ABI_SYMBOL_PREFIX))
        .filter_map(|version| version.parse::<u32>().ok())
        .collect();
    versions.sort_unstable();
    versions.dedup();
    Ok(versions)
}

/// What an on-disk artifact's marker says about a handshake with `expected`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OnDiskAbi {
    /// The artifact names exactly `expected`.
    Agrees,
    /// A readable artifact with no marker: it predates the marker, so its
    /// version cannot be read and must not be guessed.
    Unversioned,
    /// The artifact names version(s) other than `expected`.
    Mismatch(Vec<u32>),
    /// The file is neither an ELF image nor an archive, so there is nothing to
    /// compare.
    NotComparable(String),
}

/// Classify an artifact's on-disk marker against the version this binary
/// writes, without mapping or executing it.
pub fn on_disk_abi(path: &Path, expected: u32) -> OnDiskAbi {
    match scalar_abi_versions(path) {
        Err(reason) => OnDiskAbi::NotComparable(reason),
        Ok(versions) if versions.is_empty() => OnDiskAbi::Unversioned,
        Ok(versions) if versions.iter().all(|version| *version == expected) => OnDiskAbi::Agrees,
        Ok(versions) => OnDiskAbi::Mismatch(versions),
    }
}

/// Refuse a *provable* ABI mismatch before the artifact is linked or run.
/// `what` names the piece in the message and `rebuild` the command that fixes
/// it. An unversioned or unreadable artifact is not a mismatch — the handshake
/// cannot be compared — so it is returned for the caller and reported by
/// `umbrella doctor`, never read as agreement.
pub fn require_scalar_abi(
    path: &Path,
    what: &str,
    expected: u32,
    rebuild: &str,
) -> Result<OnDiskAbi, String> {
    let verdict = on_disk_abi(path, expected);
    if let OnDiskAbi::Mismatch(versions) = &verdict {
        return Err(format!(
            "{what} {} exports scalar ABI {} but this binary writes {expected}; refusing \
             before it is loaded — rebuild: {rebuild}",
            path.display(),
            versions
                .iter()
                .map(|version| version.to_string())
                .collect::<Vec<_>>()
                .join("/")
        ));
    }
    Ok(verdict)
}

/// Split an `ar` archive into its members. Only the 60-byte header's size field
/// is read: a member's name does not decide whether it is an object file, its
/// bytes do.
fn ar_members(bytes: &[u8]) -> Result<Vec<&[u8]>, String> {
    const MAGIC: &[u8] = b"!<arch>\n";
    let mut members = Vec::new();
    let mut cursor = MAGIC.len();
    while cursor < bytes.len() {
        let header = bytes
            .get(cursor..cursor + 60)
            .ok_or_else(|| "ar member header is truncated".to_string())?;
        let raw_size = std::str::from_utf8(&header[48..58])
            .map_err(|_| "ar member size is not text".to_string())?;
        let size: usize = raw_size
            .trim()
            .parse()
            .map_err(|_| format!("ar member size {raw_size:?} is not a number"))?;
        let start = cursor + 60;
        let end = start
            .checked_add(size)
            .ok_or_else(|| "ar member size overflows".to_string())?;
        members.push(
            bytes
                .get(start..end)
                .ok_or_else(|| "ar member runs past the end of the file".to_string())?,
        );
        // Members are padded to an even offset; an unpadded last member simply
        // ends the walk.
        cursor = end + (size & 1);
    }
    Ok(members)
}

/// Every defined symbol name in an ELF image's symbol tables, in table order.
/// A symbol is skipped when its name offset is empty and when it is undefined
/// (`SHN_UNDEF`), because an import is not a name the image answers to.
fn elf_symbol_names(bytes: &[u8]) -> Result<Vec<String>, String> {
    if bytes.get(..4) != Some(b"\x7fELF") {
        return Err("not an ELF image".to_string());
    }
    let class = *bytes.get(4).ok_or("ELF header is truncated")?;
    if class != 1 && class != 2 {
        return Err(format!("unknown ELF class {class}"));
    }
    if bytes.get(5) != Some(&1) {
        return Err("not a little-endian ELF image".to_string());
    }
    let word = if class == 1 { 4 } else { 8 };
    let (shoff_at, shentsize_at, shnum_at) = if class == 1 { (32, 46, 48) } else { (40, 58, 60) };
    let shoff = read_word(bytes, shoff_at, word)? as usize;
    let shentsize = read_u16(bytes, shentsize_at)? as usize;
    let shnum = read_u16(bytes, shnum_at)? as usize;
    if shnum == 0 {
        return Ok(Vec::new());
    }
    // Field offsets inside a section header, by class.
    let (sh_type_at, sh_offset_at, sh_size_at, sh_link_at, sh_entsize_at) = if class == 1 {
        (4, 16, 20, 24, 36)
    } else {
        (4, 24, 32, 40, 56)
    };
    let sym_entry_size = if class == 1 { 16 } else { 24 };
    let shndx_at = if class == 1 { 14 } else { 6 };

    struct Section {
        kind: u32,
        offset: usize,
        size: usize,
        link: usize,
        entsize: usize,
    }
    let mut sections = Vec::with_capacity(shnum);
    for index in 0..shnum {
        let at = shoff + index * shentsize;
        let kind = read_u32(bytes, at + sh_type_at)?;
        let offset = read_word(bytes, at + sh_offset_at, word)? as usize;
        let size = read_word(bytes, at + sh_size_at, word)? as usize;
        let link = read_u32(bytes, at + sh_link_at)? as usize;
        let entsize = read_word(bytes, at + sh_entsize_at, word)? as usize;
        sections.push(Section {
            kind,
            offset,
            size,
            link,
            entsize,
        });
    }

    const SHT_SYMTAB: u32 = 2;
    const SHT_DYNSYM: u32 = 11;
    let mut names = Vec::new();
    for table in &sections {
        if table.kind != SHT_SYMTAB && table.kind != SHT_DYNSYM {
            continue;
        }
        let strings = sections.get(table.link).ok_or_else(|| {
            format!(
                "a symbol table links string table {} which does not exist",
                table.link
            )
        })?;
        let strtab = bytes
            .get(strings.offset..strings.offset + strings.size)
            .ok_or_else(|| "a symbol string table runs past the end of the file".to_string())?;
        let entry = if table.entsize == 0 {
            sym_entry_size
        } else {
            table.entsize
        };
        let symtab = bytes
            .get(table.offset..table.offset + table.size)
            .ok_or_else(|| "a symbol table runs past the end of the file".to_string())?;
        let mut cursor = 0;
        while cursor + entry <= symtab.len() {
            let name_at = read_u32(symtab, cursor)? as usize;
            let shndx = read_u16(symtab, cursor + shndx_at)?;
            cursor += entry;
            if name_at == 0 || shndx == 0 {
                continue;
            }
            if name_at >= strtab.len() {
                return Err(format!(
                    "symbol name offset {name_at} is outside its string table"
                ));
            }
            let rest = &strtab[name_at..];
            let len = rest
                .iter()
                .position(|byte| *byte == 0)
                .ok_or_else(|| "a symbol name is not NUL-terminated".to_string())?;
            names.push(String::from_utf8_lossy(&rest[..len]).into_owned());
        }
    }
    Ok(names)
}

/// A synthetic ELF64 image carrying exactly the given defined symbols, for the
/// tests that need a readable symbol table without a compiler.
#[cfg(test)]
pub(crate) mod fixture {
    fn put(bytes: &mut [u8], at: usize, value: u64, width: usize) {
        let raw = value.to_le_bytes();
        bytes[at..at + width].copy_from_slice(&raw[..width]);
    }

    /// Header (64) + three section headers (64 each), then the string and
    /// symbol tables. Section 1 is `.symtab` and links section 2, `.strtab`.
    pub(crate) fn elf_with_symbols(names: &[&str]) -> Vec<u8> {
        let shoff = 64usize;
        let data_at = shoff + 3 * 64;
        let mut strtab = vec![0u8];
        let mut name_offsets = Vec::new();
        for name in names {
            name_offsets.push(strtab.len() as u32);
            strtab.extend_from_slice(name.as_bytes());
            strtab.push(0);
        }
        let symtab_at = data_at + strtab.len();
        let symtab_len = 24 * (names.len() + 1);
        let total = symtab_at + symtab_len;
        let mut bytes = vec![0u8; total];
        bytes[..4].copy_from_slice(b"\x7fELF");
        bytes[4] = 2; // ELF64
        bytes[5] = 1; // little-endian
        bytes[6] = 1; // version
        put(&mut bytes, 16, 3, 2); // e_type = ET_DYN
        put(&mut bytes, 18, 62, 2); // e_machine = x86-64
        put(&mut bytes, 20, 1, 4); // e_version
        put(&mut bytes, 40, shoff as u64, 8); // e_shoff
        put(&mut bytes, 52, 64, 2); // e_ehsize
        put(&mut bytes, 58, 64, 2); // e_shentsize
        put(&mut bytes, 60, 3, 2); // e_shnum

        bytes[data_at..data_at + strtab.len()].copy_from_slice(&strtab);
        // Section 1: .symtab (type 2), offset/size of the table, link to 2.
        let section = shoff + 64;
        put(&mut bytes, section + 4, 2, 4);
        put(&mut bytes, section + 24, symtab_at as u64, 8);
        put(&mut bytes, section + 32, symtab_len as u64, 8);
        put(&mut bytes, section + 40, 2, 4);
        put(&mut bytes, section + 44, 1, 4);
        put(&mut bytes, section + 48, 8, 8);
        put(&mut bytes, section + 56, 24, 8);
        // Section 2: .strtab (type 3).
        let section = shoff + 128;
        put(&mut bytes, section + 4, 3, 4);
        put(&mut bytes, section + 24, data_at as u64, 8);
        put(&mut bytes, section + 32, strtab.len() as u64, 8);
        put(&mut bytes, section + 48, 1, 8);

        for (index, offset) in name_offsets.iter().enumerate() {
            let entry = symtab_at + 24 * (index + 1);
            put(&mut bytes, entry, u64::from(*offset), 4); // st_name
            put(&mut bytes, entry + 4, 0x12, 1); // STB_GLOBAL | STT_FUNC
            put(&mut bytes, entry + 6, 1, 2); // st_shndx = a real section
        }
        bytes
    }

    /// Wrap an object file the way an `ar` archive holds it, with a leading
    /// symbol-table member that is not an object (the shape an `.rlib` has).
    pub(crate) fn ar_with(object: &[u8]) -> Vec<u8> {
        let mut archive = b"!<arch>\n".to_vec();
        let mut member = |name: &str, data: &[u8]| {
            let mut header = [b' '; 60];
            header[..name.len()].copy_from_slice(name.as_bytes());
            header[48..58].copy_from_slice(format!("{:<10}", data.len()).as_bytes());
            header[58] = b'`';
            header[59] = b'\n';
            archive.extend_from_slice(&header);
            archive.extend_from_slice(data);
            if data.len() % 2 == 1 {
                archive.push(b'\n');
            }
        };
        member("/               ", b"\0\0\0\0");
        member("libdemo.o/      ", object);
        archive
    }
}

/// Locate the checkout that owns an artifact, if any: the nearest ancestor
/// holding a bridge or adapter-runtime source tree (both artifacts live in the
/// same checkout). An installed prefix has no such ancestor, which is how
/// `doctor` tells "no sources to compare" from "fresh".
pub fn checkout_root(artifact: &Path) -> Option<PathBuf> {
    for ancestor in artifact.ancestors().take(8) {
        if ancestor.join("safestos/cranelift/src").is_dir()
            || ancestor.join("safestos/adapter-rt/src").is_dir()
        {
            return Some(ancestor.to_path_buf());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(bytes: &mut [u8], at: usize, value: u64, width: usize) {
        let raw = value.to_le_bytes();
        bytes[at..at + width].copy_from_slice(&raw[..width]);
    }

    /// Write `bytes` to a fresh path a reader can be pointed at.
    fn temp_artifact(name: &str, bytes: &[u8]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "umbrella-elf-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{name}.bin"));
        std::fs::write(&path, bytes).unwrap();
        path
    }

    /// A minimal ELF64 with one PT_LOAD holding the string table and a
    /// PT_DYNAMIC naming two libraries. Layout: header (64), two program
    /// headers (56 each), then `.dynstr` and `.dynamic` inside the load.
    fn image() -> Vec<u8> {
        let phoff = 64usize;
        let dynstr_at = 64 + 2 * 56; // 176
        let dynstr = b"libc.so.6\0libgcc_s.so.1\0";
        let dynamic_at = dynstr_at + dynstr.len();
        let dynamic_len = 5 * 16; // NEEDED, NEEDED, STRTAB, STRSZ, NULL
        let total = dynamic_at + dynamic_len;
        let mut bytes = vec![0u8; total];
        bytes[..4].copy_from_slice(b"\x7fELF");
        bytes[4] = 2; // ELF64
        bytes[5] = 1; // little-endian
        bytes[6] = 1; // version
        put(&mut bytes, 16, 3, 2); // e_type = ET_DYN
        put(&mut bytes, 18, 62, 2); // e_machine = x86-64
        put(&mut bytes, 20, 1, 4); // e_version
        put(&mut bytes, 32, phoff as u64, 8); // e_phoff
        put(&mut bytes, 52, 64, 2); // e_ehsize
        put(&mut bytes, 54, 56, 2); // e_phentsize
        put(&mut bytes, 56, 2, 2); // e_phnum

        // PT_LOAD: offset 0, vaddr 0, filesize = total.
        put(&mut bytes, phoff, PT_LOAD as u64, 4);
        put(&mut bytes, phoff + 8, 0, 8);
        put(&mut bytes, phoff + 16, 0, 8);
        put(&mut bytes, phoff + 32, total as u64, 8);
        put(&mut bytes, phoff + 40, total as u64, 8);

        // PT_DYNAMIC: offset/size of the dynamic array.
        let ph = phoff + 56;
        put(&mut bytes, ph, PT_DYNAMIC as u64, 4);
        put(&mut bytes, ph + 8, dynamic_at as u64, 8);
        put(&mut bytes, ph + 16, dynamic_at as u64, 8);
        put(&mut bytes, ph + 32, dynamic_len as u64, 8);
        put(&mut bytes, ph + 40, dynamic_len as u64, 8);

        bytes[dynstr_at..dynstr_at + dynstr.len()].copy_from_slice(dynstr);
        let mut at = dynamic_at;
        let mut entry = |tag: i64, value: u64| {
            bytes[at..at + 8].copy_from_slice(&tag.to_le_bytes());
            bytes[at + 8..at + 16].copy_from_slice(&value.to_le_bytes());
            at += 16;
        };
        entry(DT_NEEDED, 0);
        entry(DT_NEEDED, "libc.so.6\0".len() as u64);
        entry(DT_STRTAB, dynstr_at as u64);
        entry(DT_STRSZ, dynstr.len() as u64);
        entry(DT_NULL, 0);
        bytes
    }

    #[test]
    fn reads_the_declared_native_dependencies() {
        assert_eq!(
            needed(&image()).expect("a well-formed ELF"),
            vec!["libc.so.6".to_string(), "libgcc_s.so.1".to_string()]
        );
    }

    #[test]
    fn an_image_without_a_dynamic_section_declares_no_dependencies() {
        let mut bytes = image();
        // Turn the PT_DYNAMIC header into a PT_LOAD so no dynamic section is
        // found; the string table stays loadable.
        put(&mut bytes, 64 + 56, PT_LOAD as u64, 4);
        assert!(needed(&bytes).expect("static image").is_empty());
    }

    #[test]
    fn refuses_bytes_that_are_not_elf() {
        let err = needed(b"not an elf image at all").unwrap_err();
        assert!(err.contains("not an ELF"), "{err}");
    }

    #[test]
    fn refuses_a_truncated_image_instead_of_guessing() {
        let bytes = image();
        let err = needed(&bytes[..100]).unwrap_err();
        assert!(err.contains("truncated") || err.contains("past the end"), "{err}");
    }

    #[test]
    fn identity_records_the_digest_and_the_dependency_list() {
        let dir = std::env::temp_dir().join(format!(
            "umbrella-elf-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("libdemo.so");
        let bytes = image();
        std::fs::write(&path, &bytes).unwrap();
        let found = identity(&path).expect("identity");
        assert_eq!(found.sha256, sha256_bytes(&bytes));
        assert_eq!(found.needed, vec!["libc.so.6", "libgcc_s.so.1"]);
        assert!(found.summary().contains(&found.sha256));
        assert!(found.summary().contains("libc.so.6"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn staging_copies_the_artifact_under_its_digest_and_freezes_it() {
        let dir = std::env::temp_dir().join(format!(
            "umbrella-pin-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("libbuilt.so");
        let bytes = image();
        std::fs::write(&source, &bytes).unwrap();
        let pinned_dir = dir.join("providers");
        let identity = identity(&source).unwrap();

        let first = stage_pinned(&source, &pinned_dir, &identity).expect("stage");
        let first_path = first.path().to_path_buf();
        assert_eq!(
            first_path.file_name().unwrap().to_str().unwrap(),
            format!("{}.so", sha256_bytes(&bytes))
        );
        assert_eq!(std::fs::read(&first_path).unwrap(), bytes);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&first_path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o444, "the pinned copy is read-only");
        }
        assert_eq!(
            stage_pinned(&source, &pinned_dir, &identity).unwrap().path(),
            first.path(),
            "staging the same bytes reuses the copy"
        );

        // Bytes that do not match the identity that was read are refused: the
        // window between identification and staging is exactly where a
        // replacement would land.
        let other = Identity {
            sha256: "00".repeat(32),
            needed: identity.needed.clone(),
        };
        let err = stage_pinned(&source, &pinned_dir, &other).unwrap_err();
        assert!(err.contains("changed between identification"), "{err}");

        // A name that no longer holds its bytes is a refusal, not an overwrite.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let forged = stage_pinned(&source, &dir.join("forged"), &identity).unwrap();
            let forged = forged.path().to_path_buf();
            std::fs::set_permissions(&forged, std::fs::Permissions::from_mode(0o644)).unwrap();
            std::fs::write(&forged, b"different bytes").unwrap();
            let err = stage_pinned(&source, &dir.join("forged"), &identity).unwrap_err();
            assert!(err.contains("does not hold the bytes its name records"), "{err}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_held_image_knows_when_the_path_stops_naming_it() {
        let dir = std::env::temp_dir().join(format!(
            "umbrella-held-name-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let pinned_dir = dir.join("providers");
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("libbuilt.so");
        std::fs::write(&source, image()).unwrap();
        let identity = identity(&source).unwrap();
        let held = stage_pinned(&source, &pinned_dir, &identity).expect("stage");
        assert!(held.names_held_image().expect("stat"));

        // A rename over the pinned path is exactly what a consumer holding only
        // the name would follow. The held descriptor does not.
        let replacement = dir.join("replacement.so");
        std::fs::write(&replacement, image()).unwrap();
        std::fs::rename(&replacement, held.path()).unwrap();
        assert!(!held.names_held_image().expect("stat"));
        let err = held
            .require_names_held_image("after the adapter crate was mapped")
            .expect_err("a replaced path is refused");
        assert!(err.contains("no longer names the image that was admitted"), "{err}");
        assert!(err.contains("after the adapter crate was mapped"), "{err}");

        // A path that no longer exists is an error, not "same image".
        std::fs::remove_file(held.path()).unwrap();
        let err = held.names_held_image().expect_err("missing path");
        assert!(err.contains("cannot stat the pinned path"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_artifact_is_refused_rather_than_identified() {
        let err = identity(Path::new("/nonexistent/umbrella/libx.so")).unwrap_err();
        assert!(err.contains("cannot read artifact"), "{err}");
    }

    #[test]
    fn reads_the_defined_symbol_names_of_an_elf_image() {
        let bytes = fixture::elf_with_symbols(&["au_scalar_abi_v1", "cranelift_init"]);
        assert_eq!(
            symbol_names_of(&bytes).expect("a well-formed symbol table"),
            vec!["au_scalar_abi_v1".to_string(), "cranelift_init".to_string()]
        );
    }

    #[test]
    fn reads_symbols_through_an_ar_archive_and_skips_non_object_members() {
        let object = fixture::elf_with_symbols(&["au_scalar_abi_v2"]);
        let archive = fixture::ar_with(&object);
        assert_eq!(
            symbol_names_of(&archive).expect("an archive of one object"),
            vec!["au_scalar_abi_v2".to_string()]
        );
    }

    #[test]
    fn a_file_that_is_neither_elf_nor_archive_is_not_comparable() {
        let err = symbol_names_of(b"a staged bridge image").unwrap_err();
        assert!(err.contains("not an ELF image or ar archive"), "{err}");
    }

    #[test]
    fn the_on_disk_marker_agrees_with_the_expected_version() {
        let object = fixture::elf_with_symbols(&["au_scalar_abi_v1", "cranelift_init"]);
        let path = temp_artifact("agrees", &object);
        assert_eq!(on_disk_abi(&path, 1), OnDiskAbi::Agrees);
    }

    #[test]
    fn an_older_marker_is_a_provable_mismatch() {
        let object = fixture::ar_with(&fixture::elf_with_symbols(&["au_scalar_abi_v2"]));
        let path = temp_artifact("mismatch", &object);
        assert_eq!(on_disk_abi(&path, 1), OnDiskAbi::Mismatch(vec![2]));
        let err = require_scalar_abi(&path, "adapter runtime", 1, "make bridge").unwrap_err();
        assert!(err.contains("exports scalar ABI 2"), "{err}");
        assert!(err.contains("this binary writes 1"), "{err}");
        assert!(err.contains("refusing before it is loaded"), "{err}");
    }

    #[test]
    fn an_artifact_without_a_marker_is_unversioned_not_agreeing() {
        let object = fixture::elf_with_symbols(&["au_scalar_abi_version"]);
        let path = temp_artifact("unversioned", &object);
        assert_eq!(on_disk_abi(&path, 1), OnDiskAbi::Unversioned);
        // An artifact that predates the marker is not evidence of another ABI:
        // the load-time refusal is only for a version it can read and disagree
        // with. `umbrella doctor` is where an unversioned artifact fails.
        assert_eq!(
            require_scalar_abi(&path, "adapter runtime", 1, "make bridge"),
            Ok(OnDiskAbi::Unversioned)
        );
    }

    #[test]
    fn a_file_that_is_not_a_library_is_not_comparable_to_a_version() {
        let path = temp_artifact("script", b"#!/bin/sh\nexit 0\n");
        match on_disk_abi(&path, 1) {
            OnDiskAbi::NotComparable(reason) => {
                assert!(reason.contains("not an ELF image or ar archive"), "{reason}")
            }
            other => panic!("expected not comparable, got {other:?}"),
        }
    }

    #[test]
    fn a_truncated_symbol_table_is_refused_instead_of_guessing() {
        let mut bytes = fixture::elf_with_symbols(&["au_scalar_abi_v1"]);
        // Point the .symtab past the end of the file.
        let section = 64 + 64;
        put(&mut bytes, section + 32, 4096, 8);
        let err = symbol_names_of(&bytes).unwrap_err();
        assert!(err.contains("past the end"), "{err}");
    }
}
