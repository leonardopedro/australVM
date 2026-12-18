//! Target-profile ELF audit (`PLAN_avm_pkg.md` §11.4, Sprint 10 Task 10.1).
//!
//! A package installed under a prefix has to be loadable by the target it was
//! built for, and the failures are silent on the host that produced it: a
//! binary linked against glibc's loader runs fine here and is refused by
//! Android's, an `RPATH` that points at the build tree works until the tree
//! moves, and an arm64 image built for 4 KiB pages is refused on a device
//! that runs 16 KiB pages. This module states those rules once so `avm-pkg
//! install` can refuse a package instead of shipping one that cannot start.
//!
//! It is a *reader*: no `unsafe`, no mmap, no execution. The audit returns the
//! facts it read (entry, interpreter, page alignment, rpath/runpath) so a
//! report can name what was accepted, not just that nothing failed. Nothing
//! here decides whether a *cell* is trusted — that is the Cedar gate in
//! `loader.rs` — it answers only "is this file shaped like something the
//! target loader will start".
//!
//! The checks are the ones `../termux-app`'s installer already makes on the
//! binary it stages into `$PREFIX/bin` (a `/system/bin/linker*` interpreter
//! and a non-zero entry point, README "Running the built assets"), plus the
//! two rules the plan adds for a prefix that may move: an interpreter the
//! profile names, and an `RPATH`/`RUNPATH` without an absolute entry (so
//! `$ORIGIN/../lib` is the only way to find a library).

use std::fmt;
use std::path::{Component, Path, PathBuf};

const ELF_MAGIC: [u8; 4] = [0x7f, b'E', b'L', b'F'];
const CLASS_32: u8 = 1;
const CLASS_64: u8 = 2;
const DATA_LE: u8 = 1;
const DATA_BE: u8 = 2;

const ET_EXEC: u16 = 2;
const ET_DYN: u16 = 3;

const PT_LOAD: u32 = 1;
const PT_DYNAMIC: u32 = 2;
const PT_INTERP: u32 = 3;

const DT_NULL: i64 = 0;
const DT_STRTAB: i64 = 5;
const DT_RPATH: i64 = 15;
const DT_RUNPATH: i64 = 29;

/// The Android application id an `android-*` profile installs under when
/// nothing names one (§3.2). Suzuri's, because an F-Droid catalog is keyed on
/// a unique `applicationId` and `com.termux` belongs to upstream Termux; the
/// value is not part of any hashed byte, so a fork changes it by naming its
/// own package rather than by patching this file.
pub const ANDROID_DEFAULT_PACKAGE: &str = "app.suzuri";

/// The binary shapes a package may target (§11.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// What `make`-style recipes assume: the host's own loader, `/usr/local`.
    PosixGeneric,
    LinuxX86_64,
    LinuxAarch64,
    AndroidAarch64,
    AndroidX86_64,
}

impl Target {
    /// Parses a profile name. Anything else is a usage error, never a
    /// silent fallback to `posix-generic`: an Android build accepted as
    /// `posix-generic` would skip exactly the rules it needs.
    pub fn parse(name: &str) -> Option<Target> {
        match name {
            "posix-generic" => Some(Target::PosixGeneric),
            "linux-x86_64" => Some(Target::LinuxX86_64),
            "linux-aarch64" => Some(Target::LinuxAarch64),
            "android-aarch64" => Some(Target::AndroidAarch64),
            "android-x86_64" => Some(Target::AndroidX86_64),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Target::PosixGeneric => "posix-generic",
            Target::LinuxX86_64 => "linux-x86_64",
            Target::LinuxAarch64 => "linux-aarch64",
            Target::AndroidAarch64 => "android-aarch64",
            Target::AndroidX86_64 => "android-x86_64",
        }
    }

    /// §11.4's default prefix: what a deployment gets when it names the
    /// profile and nothing else.
    pub fn default_prefix(self) -> String {
        self.default_prefix_for(ANDROID_DEFAULT_PACKAGE)
    }

    /// The same default under a named Android application id. An Android
    /// package installs into app-private storage, so the path is derived from
    /// the package name rather than pinned to one deployment's (§3.2); every
    /// other profile ignores the argument.
    pub fn default_prefix_for(self, package: &str) -> String {
        match self {
            Target::AndroidAarch64 | Target::AndroidX86_64 => {
                format!("/data/data/{package}/files")
            }
            _ => "/usr/local".to_string(),
        }
    }

    /// What the prefix's package-slot directory is called. Each package gets
    /// one directory per slot under it. Android names it `s` because `#!` and
    /// `sun_path` are 127/108 bytes (§3.2) and the slot path is spent out of
    /// every projected shebang's budget; a host prefix keeps the readable
    /// name, and `pkg` is deliberately not `store` because `<prefix>/store`
    /// is the chunk store (`resolve_store`).
    pub fn store_dirname(self) -> &'static str {
        match self {
            Target::AndroidAarch64 | Target::AndroidX86_64 => "s",
            _ => "pkg",
        }
    }

    /// The default store root under a resolved prefix.
    pub fn store_root_for(self, prefix: &std::path::Path) -> std::path::PathBuf {
        prefix.join(self.store_dirname())
    }

    /// The interpreter a named profile requires. `posix-generic` has none:
    /// a host binary may be static, and the host loader's path is not this
    /// repository's to pin.
    pub fn required_interp(self) -> Option<&'static str> {
        match self {
            Target::PosixGeneric => None,
            Target::LinuxX86_64 => Some("/lib64/ld-linux-x86-64.so.2"),
            Target::LinuxAarch64 => Some("/lib/ld-linux-aarch64.so.1"),
            Target::AndroidAarch64 | Target::AndroidX86_64 => Some("/system/bin/linker64"),
        }
    }

    /// `p_align` every `PT_LOAD` must reach. Android's 16 KiB page builds
    /// refuse a 4 KiB-aligned image (`p_align = 0x1000`).
    pub fn required_page_align(self) -> u64 {
        match self {
            Target::AndroidAarch64 | Target::AndroidX86_64 => 0x4000,
            _ => 0,
        }
    }
}

/// The two shapes a package ships (§3.2). An executable is started by the
/// dynamic loader, so it needs an entry point and the profile's interpreter;
/// a shared library is mapped by another image, so it has neither — the one
/// rule it must satisfy is being `ET_DYN`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElfRole {
    Executable,
    SharedLibrary,
}

/// Whether a cell can be installed anywhere, or only where it was built for
/// (§3.2, gate G3). A `Pinned` cell carries `/data/data/<package>/…` strings
/// in its text, so projecting it into a different store root would leave it
/// pointing at a directory that does not exist — it is refused rather than
/// claimed relocatable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrefixMode {
    Relocatable,
    Pinned,
}

/// What the audit read, for a report that has to name the accepted shape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElfAudit {
    pub class: u8,
    pub e_type: u16,
    pub entry: u64,
    pub interp: Option<String>,
    /// The **minimum** `PT_LOAD` `p_align`, because a single 4 KiB segment is
    /// enough to have the loader refuse the image on a 16 KiB-page device.
    pub page_align: u64,
    pub rpath: Vec<String>,
    pub runpath: Vec<String>,
    pub prefix_mode: PrefixMode,
}

/// A refusal. Every variant names the field it read, so a red build says what
/// to change rather than "invalid binary".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuditError {
    /// Not an ELF at all (a CPS cell, a tarball, a script).
    NotElf,
    /// An ELF header or table that ends before it is complete.
    Truncated { what: &'static str },
    /// A well-formed ELF the audit does not model.
    Unsupported { what: String },
    /// Android's loader refuses a zero entry point.
    EntryZero,
    /// `PT_INTERP` is missing or names a loader this profile does not use.
    WrongInterp {
        expected: &'static str,
        found: Option<String>,
    },
    /// A `PT_LOAD` is less aligned than the target's page size.
    PageAlign { found: u64, required: u64 },
    /// An `RPATH`/`RUNPATH` entry is absolute, so the prefix it names cannot
    /// move (§11.3 rule 2).
    AbsolutePath { which: &'static str, entry: String },
    /// An `RPATH`/`RUNPATH` entry is relative but not anchored at `$ORIGIN`,
    /// so it resolves against the working directory instead of the image.
    PathNotOrigin { which: &'static str, entry: String },
    /// The image carries an upstream Termux prefix in its text, which an
    /// install under another application id cannot reach (gate G1).
    ContaminatedPrefix { path: String },
    /// A file named as a shared library is not `ET_DYN`.
    NotSharedLibrary,
}

impl fmt::Display for AuditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AuditError::NotElf => write!(f, "not an ELF image"),
            AuditError::Truncated { what } => write!(f, "ELF {what} ends before it is complete"),
            AuditError::Unsupported { what } => write!(f, "unsupported ELF {what}"),
            AuditError::EntryZero => write!(f, "ELF entry point is zero"),
            AuditError::WrongInterp { expected, found } => match found {
                Some(found) => write!(
                    f,
                    "ELF interpreter is `{found}`, the profile requires `{expected}`"
                ),
                None => write!(
                    f,
                    "ELF has no PT_INTERP, the profile requires `{expected}`"
                ),
            },
            AuditError::PageAlign { found, required } => write!(
                f,
                "ELF PT_LOAD p_align is 0x{found:x}, the profile requires 0x{required:x}"
            ),
            AuditError::AbsolutePath { which, entry } => {
                write!(f, "ELF {which} entry `{entry}` is absolute")
            }
            AuditError::PathNotOrigin { which, entry } => write!(
                f,
                "ELF {which} entry `{entry}` is not anchored at $ORIGIN"
            ),
            AuditError::ContaminatedPrefix { path } => write!(
                f,
                "ELF text names the upstream prefix `{path}`, which this application id cannot reach"
            ),
            AuditError::NotSharedLibrary => {
                write!(f, "file named as a shared library is not ET_DYN")
            }
        }
    }
}

impl std::error::Error for AuditError {}

/// Reads the ELF facts the profiles judge. Fails only on a file it cannot
/// parse; the profile rules are `check`'s.
pub fn audit(bytes: &[u8]) -> Result<ElfAudit, AuditError> {
    if bytes.len() < 16 || bytes[0..4] != ELF_MAGIC {
        return Err(AuditError::NotElf);
    }
    let class = bytes[4];
    let data = bytes[5];
    if class != CLASS_32 && class != CLASS_64 {
        return Err(AuditError::Unsupported {
            what: format!("class {class}"),
        });
    }
    if data != DATA_LE && data != DATA_BE {
        return Err(AuditError::Unsupported {
            what: format!("data encoding {data}"),
        });
    }
    let elf = Elf {
        bytes,
        class,
        big: data == DATA_BE,
    };
    let (entry, phoff, phentsize, phnum) = elf.header()?;
    let e_type = elf.u16_at(16)?;
    if e_type != ET_EXEC && e_type != ET_DYN {
        return Err(AuditError::Unsupported {
            what: format!("e_type {e_type} (only ET_EXEC and ET_DYN can be loaded)"),
        });
    }

    let mut interp = None;
    // The minimum, not the maximum: one under-aligned segment is what the
    // loader refuses.
    let mut page_align: Option<u64> = None;
    let mut loads: Vec<(u64, u64, u64)> = Vec::new(); // (offset, vaddr, filesz)
    let mut dynamic: Option<(u64, u64)> = None; // (offset, filesz)
    for i in 0..usize::from(phnum) {
        let base = phoff
            .checked_add((i as u64).saturating_mul(u64::from(phentsize)))
            .ok_or(AuditError::Truncated {
                what: "program header table",
            })?;
        let base = usize::try_from(base).map_err(|_| AuditError::Truncated {
            what: "program header table",
        })?;
        let p_type = elf.u32_at(base)?;
        // Both classes carry the same four numbers, at different offsets.
        let (p_offset, p_vaddr, p_filesz, p_align) = match elf.class {
            CLASS_64 => (
                elf.u64_at(base + 8)?,
                elf.u64_at(base + 16)?,
                elf.u64_at(base + 32)?,
                elf.u64_at(base + 48)?,
            ),
            _ => (
                u64::from(elf.u32_at(base + 4)?),
                u64::from(elf.u32_at(base + 8)?),
                u64::from(elf.u32_at(base + 16)?),
                u64::from(elf.u32_at(base + 28)?),
            ),
        };
        match p_type {
            PT_LOAD => {
                // `p_align` 0 and 1 both mean "no alignment constraint"; they
                // are the weakest a segment can be, so they floor the minimum
                // rather than disappearing from it.
                let align = p_align.max(1);
                page_align = Some(match page_align {
                    Some(current) => current.min(align),
                    None => align,
                });
                loads.push((p_offset, p_vaddr, p_filesz));
            }
            PT_DYNAMIC => dynamic = Some((p_offset, p_filesz)),
            PT_INTERP => {
                let start = usize::try_from(p_offset)
                    .map_err(|_| AuditError::Truncated { what: "PT_INTERP" })?;
                let len = usize::try_from(p_filesz)
                    .map_err(|_| AuditError::Truncated { what: "PT_INTERP" })?;
                let end = start
                    .checked_add(len)
                    .ok_or(AuditError::Truncated { what: "PT_INTERP" })?;
                let raw = bytes
                    .get(start..end)
                    .ok_or(AuditError::Truncated { what: "PT_INTERP" })?;
                let text = raw.split(|b| *b == 0).next().unwrap_or(&[]);
                interp = Some(String::from_utf8_lossy(text).into_owned());
            }
            _ => {}
        }
    }

    let mut rpath = Vec::new();
    let mut runpath = Vec::new();
    if let Some((offset, filesz)) = dynamic {
        let (strtab_vaddr, entries) = elf.dynamic(offset, filesz)?;
        for (tag, val) in entries {
            // Resolved only when there is a string to read: an image with
            // no RPATH/RUNPATH (or an empty string table) has nothing to
            // translate, and a static binary's table may end at EOF.
            if tag == DT_RPATH || tag == DT_RUNPATH {
                // `paths` translates the virtual address itself, so the
                // table's *address* is what it takes, not its file offset.
                let paths = elf.paths(&loads, strtab_vaddr, val)?;
                if tag == DT_RPATH {
                    rpath = paths;
                } else {
                    runpath = paths;
                }
            }
        }
    }

    Ok(ElfAudit {
        class,
        e_type,
        entry,
        interp,
        page_align: page_align.unwrap_or(0),
        rpath,
        runpath,
        prefix_mode: if find(bytes, DATA_DIR_PREFIX).is_some() {
            PrefixMode::Pinned
        } else {
            PrefixMode::Relocatable
        },
    })
}

/// `/data/data/` — the app-private root every Android installation lives
/// under, and therefore the marker that distinguishes a relocatable cell from
/// one whose text names a store root (§3.2).
const DATA_DIR_PREFIX: &[u8] = b"/data/data/";
/// Upstream Termux's own root. A package built from its recipes keeps this in
/// `.rodata` and in generated configs, and another application id cannot read
/// it, so it is a refusal rather than a note (gate G1).
const TERMUX_ROOT: &[u8] = b"/data/data/com.termux";
/// The same root as a path, for deciding whether an install prefix lives
/// under it.
const TERMUX_ROOT_TEXT: &str = "/data/data/com.termux";

/// The first occurrence of `needle` in `haystack`.
fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// The printable token beginning at `at`, for an error that quotes the path it
/// found instead of only its offset. Stops at the first byte a text path cannot
/// contain (NUL, a quote, a colon separator, whitespace, or a non-ASCII byte),
/// so a string in `.rodata` reads back as the path and not as its neighbours.
fn token_at(bytes: &[u8], at: usize) -> String {
    let stop = |b: &u8| {
        *b < 0x20 || *b == 0x7f || *b >= 0x80 || matches!(*b, b'"' | b'\'' | b':' | b' ' | b'\\')
    };
    let end = bytes[at..]
        .iter()
        .position(stop)
        .map(|n| at + n)
        .unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[at..end.min(at + 200)]).into_owned()
}

/// Refuse an image whose text names the upstream Termux prefix, unless that
/// prefix is the one the image is installed at: the rule exists because
/// another application id cannot read that directory, and an installation
/// under it sees exactly the paths its own text names.
fn scan_contamination(
    bytes: &[u8],
    install_prefix: Option<&Path>,
) -> Result<(), AuditError> {
    let Some(at) = find(bytes, TERMUX_ROOT) else {
        return Ok(());
    };
    if let Some(prefix) = install_prefix {
        if let Some(root) = app_private_root(prefix) {
            if root == Path::new(TERMUX_ROOT_TEXT) {
                return Ok(());
            }
        }
    }
    Err(AuditError::ContaminatedPrefix {
        path: token_at(bytes, at),
    })
}

/// `/data/data/<application id>` — the root one Android app owns, or `None`
/// when the prefix is not app-private storage.
pub fn app_private_root(prefix: &Path) -> Option<PathBuf> {
    let mut parts = prefix.components();
    match (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) {
        (
            Some(Component::RootDir),
            Some(Component::Normal(first)),
            Some(Component::Normal(second)),
            Some(Component::Normal(application_id)),
        ) if first == "data" && second == "data" => {
            Some(PathBuf::from("/data/data").join(application_id))
        }
        _ => None,
    }
}

/// The role an image really has, from the facts it carries: something with an
/// interpreter or an entry point is started, everything else `ET_DYN` is
/// mapped. `check` keeps its executable-only meaning so a caller that *means*
/// "start this" cannot be satisfied by a library.
pub fn role_of(facts: &ElfAudit) -> ElfRole {
    if facts.interp.is_some() || facts.entry != 0 {
        ElfRole::Executable
    } else {
        ElfRole::SharedLibrary
    }
}

/// `audit` plus the profile's rules: the entry point is non-zero, the
/// interpreter is the one the profile names (when it names one), every
/// `PT_LOAD` reaches the profile's page alignment, and no `RPATH`/`RUNPATH`
/// entry is absolute.
pub fn check(bytes: &[u8], target: Target) -> Result<ElfAudit, AuditError> {
    check_role(bytes, target, ElfRole::Executable)
}

/// `audit` plus the rules for the role the file actually has, so installing a
/// `.so` is judged as a library and installing a program as a program.
pub fn check_auto(bytes: &[u8], target: Target) -> Result<ElfAudit, AuditError> {
    let facts = audit(bytes)?;
    let role = role_of(&facts);
    judge(bytes, facts, target, role, None)
}

/// The same rules, judged against the prefix the image is *installed at*.
///
/// Two rules depend on where the bytes will live, not only on what they say:
/// an absolute `RPATH`/`RUNPATH` is a refusal because the prefix it names
/// cannot move, and a Termux text path is a refusal because another
/// application id cannot read it. Both are about a *different* prefix than
/// the one the package lands in, so a package that names its own install
/// prefix is judged by what it will actually see. Anything outside that
/// prefix is still refused.
pub fn check_auto_in(
    bytes: &[u8],
    target: Target,
    install_prefix: &Path,
) -> Result<ElfAudit, AuditError> {
    let facts = audit(bytes)?;
    let role = role_of(&facts);
    judge(bytes, facts, target, role, Some(install_prefix))
}

/// `audit` plus the profile's rules for a known role.
pub fn check_role(bytes: &[u8], target: Target, role: ElfRole) -> Result<ElfAudit, AuditError> {
    let facts = audit(bytes)?;
    judge(bytes, facts, target, role, None)
}

fn judge(
    bytes: &[u8],
    facts: ElfAudit,
    target: Target,
    role: ElfRole,
    install_prefix: Option<&Path>,
) -> Result<ElfAudit, AuditError> {
    scan_contamination(bytes, install_prefix)?;
    // Both Android profiles name the 64-bit loader, so a 32-bit image is not
    // a near miss: it needs its own profile (§11.4's 32-bit variants, which
    // this enum does not carry yet) rather than the 64-bit loader's rules.
    if matches!(target, Target::AndroidAarch64 | Target::AndroidX86_64) && facts.class != CLASS_64 {
        return Err(AuditError::Unsupported {
            what: format!("ELF class {} under {}", facts.class, target.name()),
        });
    }
    match role {
        ElfRole::Executable => {
            if facts.entry == 0 {
                return Err(AuditError::EntryZero);
            }
            if let Some(expected) = target.required_interp() {
                if facts.interp.as_deref() != Some(expected) {
                    return Err(AuditError::WrongInterp {
                        expected,
                        found: facts.interp.clone(),
                    });
                }
            }
        }
        // A shared library has no entry point and no `PT_INTERP`; the loader
        // that maps it is the *executable's*. Requiring either would refuse
        // every Android `.so` (`ET_DYN`, `e_entry == 0`), which is what the
        // audit used to do.
        ElfRole::SharedLibrary => {
            if facts.e_type != ET_DYN {
                return Err(AuditError::NotSharedLibrary);
            }
        }
    }
    let required = target.required_page_align();
    if required != 0 && facts.page_align < required {
        return Err(AuditError::PageAlign {
            found: facts.page_align,
            required,
        });
    }
    for (which, list) in [("RPATH", &facts.rpath), ("RUNPATH", &facts.runpath)] {
        for entry in list {
            if entry.starts_with('/') {
                // An absolute entry that lies inside the prefix the package
                // is installed at resolves there, so it is as reachable as a
                // relative one; an entry outside it names a directory this
                // installation does not own.
                let inside_prefix = install_prefix
                    .is_some_and(|prefix| Path::new(entry.as_str()).starts_with(prefix));
                if !inside_prefix {
                    return Err(AuditError::AbsolutePath {
                        which,
                        entry: entry.clone(),
                    });
                }
                continue;
            }
            // A relative entry that is not anchored at `$ORIGIN` resolves
            // against the working directory, so it finds the build tree or
            // nothing. Only the image's own directory is a location the
            // package controls.
            if entry != "$ORIGIN" && !entry.starts_with("$ORIGIN/") {
                return Err(AuditError::PathNotOrigin {
                    which,
                    entry: entry.clone(),
                });
            }
        }
    }
    Ok(facts)
}

struct Elf<'a> {
    bytes: &'a [u8],
    class: u8,
    big: bool,
}

impl Elf<'_> {
    fn header(&self) -> Result<(u64, u64, u16, u16), AuditError> {
        match self.class {
            CLASS_64 => Ok((
                self.u64_at(24)?,
                self.u64_at(32)?,
                self.u16_at(54)?,
                self.u16_at(56)?,
            )),
            _ => Ok((
                u64::from(self.u32_at(24)?),
                u64::from(self.u32_at(28)?),
                self.u16_at(42)?,
                self.u16_at(44)?,
            )),
        }
    }

    fn u16_at(&self, at: usize) -> Result<u16, AuditError> {
        let raw = self.slice(at, 2, "header")?;
        Ok(if self.big {
            u16::from_be_bytes([raw[0], raw[1]])
        } else {
            u16::from_le_bytes([raw[0], raw[1]])
        })
    }

    fn u32_at(&self, at: usize) -> Result<u32, AuditError> {
        let raw = self.slice(at, 4, "header")?;
        let arr = [raw[0], raw[1], raw[2], raw[3]];
        Ok(if self.big {
            u32::from_be_bytes(arr)
        } else {
            u32::from_le_bytes(arr)
        })
    }

    fn u64_at(&self, at: usize) -> Result<u64, AuditError> {
        let raw = self.slice(at, 8, "header")?;
        let arr = [
            raw[0], raw[1], raw[2], raw[3], raw[4], raw[5], raw[6], raw[7],
        ];
        Ok(if self.big {
            u64::from_be_bytes(arr)
        } else {
            u64::from_le_bytes(arr)
        })
    }

    fn slice(&self, at: usize, len: usize, what: &'static str) -> Result<&[u8], AuditError> {
        let end = at.checked_add(len).ok_or(AuditError::Truncated { what })?;
        self.bytes
            .get(at..end)
            .ok_or(AuditError::Truncated { what })
    }

    /// `(DT_STRTAB value, entries)` from the dynamic segment.
    fn dynamic(&self, offset: u64, filesz: u64) -> Result<(u64, Vec<(i64, u64)>), AuditError> {
        let start =
            usize::try_from(offset).map_err(|_| AuditError::Truncated { what: "PT_DYNAMIC" })?;
        let len =
            usize::try_from(filesz).map_err(|_| AuditError::Truncated { what: "PT_DYNAMIC" })?;
        let end = start
            .checked_add(len)
            .ok_or(AuditError::Truncated { what: "PT_DYNAMIC" })?;
        let raw = self
            .bytes
            .get(start..end)
            .ok_or(AuditError::Truncated { what: "PT_DYNAMIC" })?;
        let entry_len = if self.class == CLASS_64 { 16 } else { 8 };
        // Entries are addressed from the segment, and the ELF's own byte
        // order is the one that counts (a cross-endian image parses the same
        // way it would on its target).
        let word = |at: usize, width: usize| -> u64 {
            let mut v = 0u64;
            for k in 0..width {
                let b = raw[at + k];
                if self.big {
                    v = (v << 8) | u64::from(b);
                } else {
                    v |= u64::from(b) << (8 * k);
                }
            }
            v
        };
        let mut out = Vec::new();
        let mut strtab = None;
        let mut i = 0;
        while i + entry_len <= raw.len() {
            let (tag, val) = if self.class == CLASS_64 {
                (word(i, 8) as i64, word(i + 8, 8))
            } else {
                (i64::from(word(i, 4) as u32 as i32), word(i + 4, 4))
            };
            if tag == DT_NULL {
                break;
            }
            if tag == DT_STRTAB {
                strtab = Some(val);
            }
            out.push((tag, val));
            i += entry_len;
        }
        let strtab = strtab.ok_or(AuditError::Unsupported {
            what: "dynamic segment without DT_STRTAB".to_string(),
        })?;
        Ok((strtab, out))
    }

    /// A dynamic string is addressed by virtual address; the load segments
    /// are what maps one to a file offset.
    fn vaddr_to_offset(&self, loads: &[(u64, u64, u64)], vaddr: u64) -> Result<u64, AuditError> {
        for (offset, seg_vaddr, filesz) in loads {
            if vaddr >= *seg_vaddr && vaddr < seg_vaddr.saturating_add(*filesz) {
                return Ok(offset + (vaddr - seg_vaddr));
            }
        }
        Err(AuditError::Unsupported {
            what: format!("address 0x{vaddr:x} is not inside a PT_LOAD"),
        })
    }

    /// Reads a NUL-terminated, colon-separated path list at `offset`.
    fn paths(
        &self,
        loads: &[(u64, u64, u64)],
        strtab: u64,
        at: u64,
    ) -> Result<Vec<String>, AuditError> {
        let offset = self.vaddr_to_offset(loads, strtab.saturating_add(at))?;
        let start = usize::try_from(offset).map_err(|_| AuditError::Truncated {
            what: "dynamic string table",
        })?;
        let tail = self.bytes.get(start..).ok_or(AuditError::Truncated {
            what: "dynamic string table",
        })?;
        let text = tail.split(|b| *b == 0).next().unwrap_or(&[]);
        let text = String::from_utf8_lossy(text).into_owned();
        if text.is_empty() {
            return Ok(Vec::new());
        }
        Ok(text.split(':').map(str::to_string).collect())
    }
}

// ── tests: synthetic images, one per rule ────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds the smallest ELF the audit will read: an optional `PT_INTERP`,
    /// one `PT_LOAD` covering the data (so `DT_STRTAB` is addressable), and a
    /// `PT_DYNAMIC` carrying `RPATH`/`RUNPATH` when asked. No section
    /// headers: the audit never reads them, and a hand-built image keeps the
    /// test about the rule rather than about a compiler's output.
    struct Image {
        class: u8,
        big: bool,
        entry: u64,
        interp: Option<&'static str>,
        rpath: Option<&'static str>,
        runpath: Option<&'static str>,
        load_align: u64,
        /// A second `PT_LOAD`, for the rule about the *minimum* alignment.
        second_load_align: Option<u64>,
        e_type: u16,
        /// Bytes appended after the string table, standing in for the text and
        /// `.rodata` an image carries (the audit scans the whole file).
        tail: &'static [u8],
    }

    impl Default for Image {
        fn default() -> Self {
            Image {
                class: CLASS_64,
                big: false,
                entry: 0x401000,
                interp: None,
                rpath: None,
                runpath: None,
                load_align: 0x1000,
                second_load_align: None,
                e_type: ET_DYN,
                tail: b"",
            }
        }
    }

    impl Image {
        fn build(&self) -> Vec<u8> {
            let (ehdr_len, phdr_len, dyn_len, word) = if self.class == CLASS_64 {
                (64usize, 56usize, 16usize, 8usize)
            } else {
                (52usize, 32usize, 8usize, 4usize)
            };
            // LOAD + INTERP? + LOAD? + DYNAMIC
            let phnum = 1
                + usize::from(self.interp.is_some())
                + usize::from(self.second_load_align.is_some())
                + 1;
            let mut phoff = ehdr_len;
            if phoff % word != 0 {
                phoff += word - phoff % word;
            }
            let mut data = phoff + phnum * phdr_len;
            if data % 8 != 0 {
                data += 8 - data % 8;
            }
            let base_vaddr = 0x400000u64;

            let mut out = vec![0u8; data];
            // ── payload: interp, dynamic entries, string table ──
            let interp_off = data;
            if let Some(text) = self.interp {
                out.extend_from_slice(text.as_bytes());
                out.push(0);
            }
            let dyn_off = out.len();
            // A real linker's string table begins with the empty string, and
            // that byte also keeps the table inside file bounds.
            let mut strings = String::from("\0");
            // One entry per string plus DT_STRTAB and DT_NULL.
            let entries =
                2 + usize::from(self.rpath.is_some()) + usize::from(self.runpath.is_some());
            let strtab_off = dyn_off + entries * dyn_len;
            let mut dyn_bytes = Vec::new();
            let push = |dyn_bytes: &mut Vec<u8>, tag: i64, val: u64| {
                if self.big {
                    dyn_bytes.extend_from_slice(&tag.to_be_bytes());
                    dyn_bytes.extend_from_slice(&val.to_be_bytes());
                } else {
                    dyn_bytes.extend_from_slice(&tag.to_le_bytes());
                    dyn_bytes.extend_from_slice(&val.to_le_bytes());
                }
            };
            if self.class == CLASS_64 {
                push(&mut dyn_bytes, DT_STRTAB, base_vaddr + strtab_off as u64);
                if let Some(path) = self.rpath {
                    push(&mut dyn_bytes, DT_RPATH, strings.len() as u64);
                    strings.push_str(path);
                    strings.push('\0');
                }
                if let Some(path) = self.runpath {
                    push(&mut dyn_bytes, DT_RUNPATH, strings.len() as u64);
                    strings.push_str(path);
                    strings.push('\0');
                }
                push(&mut dyn_bytes, DT_NULL, 0);
            } else {
                // 32-bit: tag is 4 bytes, value 4 bytes.
                let push32 = |dyn_bytes: &mut Vec<u8>, tag: i32, val: u32| {
                    if self.big {
                        dyn_bytes.extend_from_slice(&tag.to_be_bytes());
                        dyn_bytes.extend_from_slice(&val.to_be_bytes());
                    } else {
                        dyn_bytes.extend_from_slice(&tag.to_le_bytes());
                        dyn_bytes.extend_from_slice(&val.to_le_bytes());
                    }
                };
                push32(
                    &mut dyn_bytes,
                    DT_STRTAB as i32,
                    (base_vaddr + strtab_off as u64) as u32,
                );
                if let Some(path) = self.rpath {
                    push32(&mut dyn_bytes, DT_RPATH as i32, strings.len() as u32);
                    strings.push_str(path);
                    strings.push('\0');
                }
                if let Some(path) = self.runpath {
                    push32(&mut dyn_bytes, DT_RUNPATH as i32, strings.len() as u32);
                    strings.push_str(path);
                    strings.push('\0');
                }
                push32(&mut dyn_bytes, DT_NULL as i32, 0);
            }
            out.extend_from_slice(&dyn_bytes);
            let strtab_off = out.len();
            out.extend_from_slice(strings.as_bytes());
            // The string table must be inside the LOAD; its offset is not
            // known before the dynamic entries, so patch DT_STRTAB there.
            let strtab_addr = base_vaddr + strtab_off as u64;
            patch_strtab(
                &mut out,
                dyn_off,
                dyn_len,
                self.class,
                self.big,
                strtab_addr,
            );
            let data_len = out.len() - data;

            // ── ehdr ──
            out[0..4].copy_from_slice(&ELF_MAGIC);
            out[4] = self.class;
            out[5] = if self.big { DATA_BE } else { DATA_LE };
            out[6] = 1;
            let put16 = |out: &mut Vec<u8>, at: usize, v: u16| {
                let b = if self.big {
                    v.to_be_bytes()
                } else {
                    v.to_le_bytes()
                };
                out[at..at + 2].copy_from_slice(&b);
            };
            let put32 = |out: &mut Vec<u8>, at: usize, v: u32| {
                let b = if self.big {
                    v.to_be_bytes()
                } else {
                    v.to_le_bytes()
                };
                out[at..at + 4].copy_from_slice(&b);
            };
            let put64 = |out: &mut Vec<u8>, at: usize, v: u64| {
                let b = if self.big {
                    v.to_be_bytes()
                } else {
                    v.to_le_bytes()
                };
                out[at..at + 8].copy_from_slice(&b);
            };
            if self.class == CLASS_64 {
                put16(&mut out, 16, self.e_type);
                put64(&mut out, 24, self.entry);
                put64(&mut out, 32, phoff as u64);
                put16(&mut out, 52, ehdr_len as u16);
                put16(&mut out, 54, phdr_len as u16);
                put16(&mut out, 56, phnum as u16);
            } else {
                put16(&mut out, 16, self.e_type);
                put32(&mut out, 24, self.entry as u32);
                put32(&mut out, 28, phoff as u32);
                put16(&mut out, 40, ehdr_len as u16);
                put16(&mut out, 42, phdr_len as u16);
                put16(&mut out, 44, phnum as u16);
            }

            // ── phdrs ──
            let mut ph = phoff;
            let write_phdr = |out: &mut Vec<u8>,
                              ph: usize,
                              p_type: u32,
                              offset: u64,
                              vaddr: u64,
                              filesz: u64,
                              align: u64| {
                if self.class == CLASS_64 {
                    put32(out, ph, p_type);
                    put64(out, ph + 8, offset);
                    put64(out, ph + 16, vaddr);
                    put64(out, ph + 32, filesz);
                    put64(out, ph + 48, align);
                } else {
                    put32(out, ph, p_type);
                    put32(out, ph + 4, offset as u32);
                    put32(out, ph + 8, vaddr as u32);
                    put32(out, ph + 16, filesz as u32);
                    put32(out, ph + 28, align as u32);
                }
            };
            // LOAD covers the whole data region.
            write_phdr(
                &mut out,
                ph,
                PT_LOAD,
                data as u64,
                base_vaddr + data as u64,
                data_len as u64,
                self.load_align,
            );
            ph += phdr_len;
            if let Some(text) = self.interp {
                write_phdr(
                    &mut out,
                    ph,
                    PT_INTERP,
                    interp_off as u64,
                    base_vaddr + interp_off as u64,
                    text.len() as u64 + 1,
                    1,
                );
                ph += phdr_len;
            }
            if let Some(align) = self.second_load_align {
                write_phdr(
                    &mut out,
                    ph,
                    PT_LOAD,
                    data as u64,
                    base_vaddr + data as u64,
                    data_len as u64,
                    align,
                );
                ph += phdr_len;
            }
            write_phdr(
                &mut out,
                ph,
                PT_DYNAMIC,
                dyn_off as u64,
                base_vaddr + dyn_off as u64,
                dyn_len as u64 * entries as u64,
                word as u64,
            );
            if !self.tail.is_empty() {
                out.extend_from_slice(self.tail);
            }
            out
        }
    }

    /// `DT_STRTAB` is written before the string table's offset is known, so
    /// the first entry is patched once it is.
    fn patch_strtab(
        out: &mut [u8],
        dyn_off: usize,
        dyn_len: usize,
        class: u8,
        big: bool,
        addr: u64,
    ) {
        if class == CLASS_64 {
            let b = if big {
                addr.to_be_bytes()
            } else {
                addr.to_le_bytes()
            };
            out[dyn_off + 8..dyn_off + 16].copy_from_slice(&b);
        } else {
            let b = if big {
                (addr as u32).to_be_bytes()
            } else {
                (addr as u32).to_le_bytes()
            };
            out[dyn_off + 4..dyn_off + 8].copy_from_slice(&b);
            let _ = dyn_len;
        }
    }

    #[test]
    fn posix_generic_accepts_a_host_image_without_an_interp_rule() {
        let facts = check(&Image::default().build(), Target::PosixGeneric).unwrap();
        assert_eq!(facts.entry, 0x401000);
        assert_eq!(facts.interp, None);
        assert!(facts.rpath.is_empty() && facts.runpath.is_empty());
    }

    #[test]
    fn a_zero_entry_point_is_refused() {
        let image = Image {
            entry: 0,
            ..Default::default()
        };
        let error = check(&image.build(), Target::PosixGeneric).unwrap_err();
        assert_eq!(error, AuditError::EntryZero);
        assert!(error.to_string().contains("entry point is zero"));
    }

    #[test]
    fn android_requires_linker64_and_accepts_it() {
        let host_loader = Image {
            interp: Some("/lib64/ld-linux-x86-64.so.2"),
            load_align: 0x4000,
            ..Default::default()
        };
        let error = check(&host_loader.build(), Target::AndroidAarch64).unwrap_err();
        assert_eq!(
            error,
            AuditError::WrongInterp {
                expected: "/system/bin/linker64",
                found: Some("/lib64/ld-linux-x86-64.so.2".to_string()),
            }
        );
        assert!(error.to_string().contains("/system/bin/linker64"));

        let android = Image {
            interp: Some("/system/bin/linker64"),
            load_align: 0x4000,
            ..Default::default()
        };
        let facts = check(&android.build(), Target::AndroidAarch64).unwrap();
        assert_eq!(facts.interp.as_deref(), Some("/system/bin/linker64"));
        assert_eq!(facts.page_align, 0x4000);
    }

    #[test]
    fn android_requires_16k_pages() {
        let image = Image {
            interp: Some("/system/bin/linker64"),
            load_align: 0x1000,
            ..Default::default()
        };
        let error = check(&image.build(), Target::AndroidAarch64).unwrap_err();
        assert_eq!(
            error,
            AuditError::PageAlign {
                found: 0x1000,
                required: 0x4000
            }
        );
        assert!(error.to_string().contains("0x4000"));
    }

    #[test]
    fn a_named_linux_profile_requires_its_loader() {
        let image = Image {
            interp: Some("/lib/ld-linux-aarch64.so.1"),
            ..Default::default()
        };
        assert!(check(&image.build(), Target::LinuxAarch64).is_ok());
        let error = check(&image.build(), Target::LinuxX86_64).unwrap_err();
        assert!(matches!(error, AuditError::WrongInterp { .. }));

        // A static image has no interp, which a named linux profile refuses.
        let static_image = Image {
            interp: None,
            ..Default::default()
        };
        let error = check(&static_image.build(), Target::LinuxAarch64).unwrap_err();
        assert_eq!(
            error,
            AuditError::WrongInterp {
                expected: "/lib/ld-linux-aarch64.so.1",
                found: None
            }
        );
    }

    #[test]
    fn an_absolute_runpath_is_refused_and_relative_is_accepted() {
        let bad = Image {
            runpath: Some("/opt/avm/lib:$ORIGIN/../lib"),
            ..Default::default()
        };
        let error = check(&bad.build(), Target::PosixGeneric).unwrap_err();
        assert_eq!(
            error,
            AuditError::AbsolutePath {
                which: "RUNPATH",
                entry: "/opt/avm/lib".to_string()
            }
        );

        let good = Image {
            runpath: Some("$ORIGIN/../lib"),
            ..Default::default()
        };
        let facts = check(&good.build(), Target::PosixGeneric).unwrap();
        assert_eq!(facts.runpath, vec!["$ORIGIN/../lib".to_string()]);
    }

    #[test]
    fn an_absolute_rpath_is_named_as_rpath() {
        let image = Image {
            rpath: Some("/usr/local/lib"),
            ..Default::default()
        };
        let error = check(&image.build(), Target::PosixGeneric).unwrap_err();
        assert_eq!(
            error,
            AuditError::AbsolutePath {
                which: "RPATH",
                entry: "/usr/local/lib".to_string()
            }
        );
    }

    #[test]
    fn a_32bit_image_is_read_and_the_android_profiles_refuse_its_class() {
        let image = Image {
            class: CLASS_32,
            interp: Some("/system/bin/linker"),
            ..Default::default()
        };
        let facts = check(&image.build(), Target::PosixGeneric).unwrap();
        assert_eq!(facts.class, CLASS_32);
        assert_eq!(facts.interp.as_deref(), Some("/system/bin/linker"));

        let error = check(&image.build(), Target::AndroidX86_64).unwrap_err();
        assert_eq!(
            error,
            AuditError::Unsupported {
                what: "ELF class 1 under android-x86_64".to_string()
            }
        );
    }

    #[test]
    fn bytes_that_are_not_an_elf_are_named_as_such() {
        assert_eq!(audit(b"not an elf").unwrap_err(), AuditError::NotElf);
        assert_eq!(audit(&[]).unwrap_err(), AuditError::NotElf);
        let mut short = vec![0u8; 16];
        short[0..4].copy_from_slice(&ELF_MAGIC);
        short[4] = CLASS_64;
        short[5] = DATA_LE;
        assert!(matches!(
            audit(&short).unwrap_err(),
            AuditError::Truncated { .. }
        ));
        let error = audit(b"AVMC\x00\x00\x00\x00 cell bytes here").unwrap_err();
        assert_eq!(error, AuditError::NotElf);
    }

    #[test]
    fn profiles_name_their_prefix_and_loader() {
        assert_eq!(
            Target::parse("android-aarch64"),
            Some(Target::AndroidAarch64)
        );
        assert_eq!(Target::parse("nope"), None);
        assert_eq!(Target::AndroidAarch64.name(), "android-aarch64");
        assert_eq!(
            Target::AndroidX86_64.default_prefix(),
            "/data/data/app.suzuri/files"
        );
        assert_eq!(
            Target::AndroidAarch64.default_prefix_for("org.example"),
            "/data/data/org.example/files"
        );
        assert_eq!(Target::AndroidAarch64.store_dirname(), "s");
        assert_eq!(Target::PosixGeneric.store_dirname(), "pkg");
        assert_eq!(
            Target::AndroidAarch64
                .store_root_for(std::path::Path::new("/data/data/app.suzuri/files")),
            std::path::PathBuf::from("/data/data/app.suzuri/files/s")
        );
        assert_eq!(Target::PosixGeneric.default_prefix(), "/usr/local");
        assert_eq!(Target::PosixGeneric.required_interp(), None);
        assert_eq!(Target::PosixGeneric.required_page_align(), 0);
    }

    #[test]
    fn the_alignment_rule_reads_the_weakest_segment() {
        // One 16 KiB segment and one 4 KiB segment: taking the maximum would
        // accept this, which is exactly the image a 16 KiB-page device
        // refuses. `page_align` is the minimum, so the second LOAD is what the
        // audit reports.
        let image = Image {
            interp: Some("/system/bin/linker64"),
            load_align: 0x4000,
            second_load_align: Some(0x1000),
            ..Default::default()
        };
        let facts = audit(&image.build()).unwrap();
        assert_eq!(facts.page_align, 0x1000);
        assert_eq!(
            check(&image.build(), Target::AndroidAarch64).unwrap_err(),
            AuditError::PageAlign {
                found: 0x1000,
                required: 0x4000
            }
        );

        // Both segments at 16 KiB passes, so the minimum is not simply
        // "refuse a second LOAD".
        let good = Image {
            interp: Some("/system/bin/linker64"),
            load_align: 0x4000,
            second_load_align: Some(0x4000),
            ..Default::default()
        };
        assert_eq!(
            check(&good.build(), Target::AndroidAarch64)
                .unwrap()
                .page_align,
            0x4000
        );
    }

    #[test]
    fn a_shared_library_is_not_an_executable_and_vice_versa() {
        // An Android `.so`: ET_DYN, entry 0, no PT_INTERP.
        let library = Image {
            entry: 0,
            load_align: 0x4000,
            ..Default::default()
        };
        let facts = audit(&library.build()).unwrap();
        assert_eq!(role_of(&facts), ElfRole::SharedLibrary);
        assert!(check_auto(&library.build(), Target::AndroidAarch64).is_ok());
        // A caller that means "start this" is still refused.
        assert_eq!(
            check(&library.build(), Target::AndroidAarch64).unwrap_err(),
            AuditError::EntryZero
        );

        // An image that is not ET_DYN cannot be a library.
        let relocatable = Image {
            entry: 0,
            e_type: ET_EXEC,
            ..Default::default()
        };
        assert_eq!(
            check_role(
                &relocatable.build(),
                Target::PosixGeneric,
                ElfRole::SharedLibrary
            )
            .unwrap_err(),
            AuditError::NotSharedLibrary
        );
    }

    #[test]
    fn a_relative_entry_that_is_not_origin_anchored_is_refused() {
        let image = Image {
            runpath: Some("$ORIGIN/../lib:lib"),
            ..Default::default()
        };
        assert_eq!(
            check(&image.build(), Target::PosixGeneric).unwrap_err(),
            AuditError::PathNotOrigin {
                which: "RUNPATH",
                entry: "lib".to_string()
            }
        );

        // Multi-entry `$ORIGIN` lists are the shape an isolated store needs.
        let isolated = Image {
            runpath: Some("$ORIGIN/../lib:$ORIGIN/../../4k7z-openssl/lib"),
            ..Default::default()
        };
        let facts = check(&isolated.build(), Target::PosixGeneric).unwrap();
        assert_eq!(facts.runpath.len(), 2);
    }

    #[test]
    fn an_upstream_termux_prefix_is_refused_and_a_pinned_root_is_tagged() {
        let contaminated = Image {
            tail: b"/data/data/com.termux/files/usr/lib/libssl.so\0",
            ..Default::default()
        };
        let error = check_auto(&contaminated.build(), Target::PosixGeneric).unwrap_err();
        assert_eq!(
            error,
            AuditError::ContaminatedPrefix {
                path: "/data/data/com.termux/files/usr/lib/libssl.so".to_string()
            }
        );
        assert!(error.to_string().contains("com.termux"));

        // A store root the package was built for is not contamination: it is
        // `Pinned`, and projection has to honour it (§3.2, gate G3).
        let pinned = Image {
            tail: b"/data/data/app.suzuri/files/s/9m1x-git/lib\0",
            ..Default::default()
        };
        let facts = check_auto(&pinned.build(), Target::PosixGeneric).unwrap();
        assert_eq!(facts.prefix_mode, PrefixMode::Pinned);

        let clean = Image::default();
        assert_eq!(
            audit(&clean.build()).unwrap().prefix_mode,
            PrefixMode::Relocatable
        );
    }

    /// The Termux text paths a repacked tree carries are reachable when the
    /// package is installed under that same application id, and they are not
    /// when it is installed under another one.
    #[test]
    fn a_termux_tree_is_judged_against_the_prefix_it_installs_at() {
        let android = Image {
            interp: Some("/system/bin/linker64"),
            load_align: 0x4000,
            tail: b"/data/data/com.termux/files/usr/lib/libssl.so\0",
            ..Default::default()
        };
        let bytes = android.build();
        assert!(matches!(
            check_auto(&bytes, Target::AndroidAarch64).unwrap_err(),
            AuditError::ContaminatedPrefix { .. }
        ));
        let facts = check_auto_in(
            &bytes,
            Target::AndroidAarch64,
            Path::new("/data/data/com.termux/files"),
        )
        .unwrap();
        assert_eq!(facts.prefix_mode, PrefixMode::Pinned);
        assert!(matches!(
            check_auto_in(
                &bytes,
                Target::AndroidAarch64,
                Path::new("/data/data/app.suzuri/files")
            )
            .unwrap_err(),
            AuditError::ContaminatedPrefix { .. }
        ));
    }

    /// An absolute runpath resolves when it names a directory inside the
    /// install prefix, and is refused when it points anywhere else.
    #[test]
    fn an_absolute_runpath_inside_the_install_prefix_is_accepted() {
        let android = Image {
            interp: Some("/system/bin/linker64"),
            load_align: 0x4000,
            runpath: Some("/opt/avm/lib"),
            ..Default::default()
        };
        let bytes = android.build();
        assert_eq!(
            check_auto(&bytes, Target::AndroidAarch64).unwrap_err(),
            AuditError::AbsolutePath {
                which: "RUNPATH",
                entry: "/opt/avm/lib".to_string(),
            }
        );
        let facts = check_auto_in(&bytes, Target::AndroidAarch64, Path::new("/opt/avm"))
            .unwrap();
        assert_eq!(facts.runpath, vec!["/opt/avm/lib"]);
        assert!(matches!(
            check_auto_in(&bytes, Target::AndroidAarch64, Path::new("/opt/other"))
                .unwrap_err(),
            AuditError::AbsolutePath { .. }
        ));
    }
}
