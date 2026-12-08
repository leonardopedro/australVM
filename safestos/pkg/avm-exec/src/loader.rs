//! Cell loader: gate a cell's own calls, then hand the linked image to an
//! executor that the runner spawns.
//!
//! The build path (§4.13) gates *builder* processes: a cell that may not be
//! built is refused with `EPERM` before the compiler exists. This is the
//! other half — the cell that will actually run. A `.avm` cell carries its
//! own Cedar capability table and the list of symbols it calls (its
//! `imports`, which the JIT resolves at load). Loading it therefore has two
//! separate questions to answer:
//!
//! 1. `Execute` — may this cell run at all?
//! 2. `Call:<symbol>` — may it call each symbol it declares, one request per
//!    symbol? A cell that may run but calls `uk_net_connect` without the
//!    grant for it is refused *at that call*, and the refusal names the
//!    symbol.
//!
//! Both are decided against the cell's **own** table and the policy set the
//! loader was given, before any relocation is applied and before any
//! process exists — the same "deny is the default" the runner enforces, and
//! the reason a refusal is a real `EPERM` rather than a warning.
//!
//! What "run" means here, stated plainly: this crate does not jump into
//! machine code (spec §6.3 — no `unsafe`). The linked image is rendered to
//! JSON, written to an anonymous `memfd`, and handed to the *executor* the
//! caller names as an inherited descriptor (`--image /dev/fd/<n>`) when
//! [`Runner::run`] spawns it in the granted namespaces with a scrubbed
//! environment. Nothing is staged on disk: the image exists only as that
//! descriptor, which the loader owns and drops once the child exits, so a
//! path cannot be read by anything else and a crash cannot leave a copy
//! behind. The process that maps and executes the image is sandboxed, and
//! the call gate above is what makes a forbidden call impossible to reach.

use crate::cell_builder::{CellError, CellView, ARCH_AARCH64};
use crate::linker::{link_cells, LinkedImage, Provider};
use crate::runner::{Runner, RunnerError, Sandbox};
use std::collections::BTreeMap;
use std::ffi::{CString, OsString};
use std::io::{Seek, SeekFrom, Write};
use std::os::fd::AsRawFd;
use std::path::Path;

/// Loader failures. `Denied` is the capability refusal and it *is* an
/// `EPERM` (`as_io_error` says so), exactly like the runner's own denial.
#[derive(Debug)]
pub enum LoadError {
    Cell(CellError),
    /// The policy set or the cell's capability table would not parse.
    Cedar(String),
    /// Cedar refused `action` for this cell's table.
    Denied(String),
    Runner(RunnerError),
    Io(std::io::Error),
    /// `AVM_LFI_BTI=1` asked for branch-target identification and a cell's
    /// text has an entry without the landing pad that makes it meaningful
    /// (`LFI-4002`). Fail closed: the executor must not be handed text it
    /// would map `PROT_BTI` over a pad the compiler never wrote.
    Bti(String),
    /// PLAN_lfi.md L4: the cell failed load-time verification (`LFI-4003`) —
    /// a relocation outside every body, an entry without its pad, or a
    /// supervisor call in the text. Refused before anything is relocated.
    Verify(String),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::Cell(e) => write!(f, "{e}"),
            LoadError::Cedar(m) => write!(f, "cedar: {m}"),
            LoadError::Denied(a) => write!(f, "EPERM: capability denied for action {a:?}"),
            LoadError::Runner(e) => write!(f, "{e}"),
            LoadError::Io(e) => write!(f, "loader i/o: {e}"),
            LoadError::Bti(m) => write!(f, "{m}"),
            LoadError::Verify(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for LoadError {}

impl From<CellError> for LoadError {
    fn from(e: CellError) -> Self {
        LoadError::Cell(e)
    }
}

impl From<RunnerError> for LoadError {
    fn from(e: RunnerError) -> Self {
        LoadError::Runner(e)
    }
}

impl From<std::io::Error> for LoadError {
    fn from(e: std::io::Error) -> Self {
        LoadError::Io(e)
    }
}

/// A provider cell in a multi-cell image: its own relocated text and the
/// base it was linked for.
#[derive(Debug)]
pub struct LoadedProvider {
    pub base: u64,
    pub image: LinkedImage,
    /// The derivation the cell records (the caller checks it against the id
    /// its plan resolved when the provider is plan-derived).
    pub drv_hash: [u8; 32],
    /// The imports the cell declares, in cell order (as built).
    pub imports: Vec<String>,
    /// The calls the gate judged: sorted and de-duplicated import names.
    pub calls: Vec<String>,
}

/// A cell that passed the call gate and has been relocated.
#[derive(Debug)]
pub struct LoadedImage {
    /// The distinct symbols the cell declares calls to, sorted.
    pub calls: Vec<String>,
    /// The relocated image, as if mapped at the requested base.
    pub image: LinkedImage,
    pub base: u64,
    /// First offset of the owner's data region (version 3); equals the text
    /// length for a cell that carries no data. The renderer states it so the
    /// executor does not pad-check a data symbol as an entry.
    pub data_start: usize,
    pub drv_hash: [u8; 32],
    /// Provider cells, in the order given, each relocated against the same
    /// symbol table and gated by its own capability table.
    pub providers: Vec<LoadedProvider>,
    /// The cell's own capability table, kept so the run step judges with the
    /// same table the load step did — never a second copy read from disk.
    pub capability_table: serde_json::Value,
    /// Every declared entry of the owner *and* of each provider begins with
    /// `bti c`, so the text is safe to map `PROT_BTI` (PLAN_lfi.md L4). False
    /// for a non-AArch64 cell, where the pad does not exist and the flag has
    /// no meaning. The executor is told this is required by
    /// [`run_image`]; it is one flag for the whole image because mapping any
    /// part of it `PROT_BTI` requires every part to conform.
    pub bti: bool,
}

/// `bti c` — `0xD503245F`, little-endian.
const BTI_C: [u8; 4] = [0x5f, 0x24, 0x03, 0xd5];

/// `AVM_LFI_BTI=1`: the same opt-in the bridge reads when it puts a pad at
/// every function entry. This is the cell side of that promise — the loader
/// refuses text that would make the promise false at the mapping.
fn bti_required() -> bool {
    std::env::var("AVM_LFI_BTI").as_deref() == Ok("1")
}

/// Which declared **code** entries of `view` lack the `bti c` pad. A data
/// symbol lives at or after `data_start` and is literal bytes, not a target
/// an indirect branch can land on.
fn entries_without_bti(view: &CellView<'_>) -> Vec<String> {
    view.symdefs
        .iter()
        .filter(|s| (s.offset as usize) < view.data_start)
        .filter(|s| {
            let off = s.offset as usize;
            view.text.get(off..off + BTI_C.len()) != Some(&BTI_C[..])
        })
        .map(|s| s.name.clone())
        .collect()
}

/// Admission for the executable mapping (PLAN_lfi.md L4).
///
/// A cell whose arch is AArch64 reports whether every entry carries the pad.
/// Under the opt-in an unpadded entry is refused: marking such a page
/// `PROT_BTI` would make an indirect branch *into* it fault at the first
/// instruction, and leaving the page unmarked would make the pads decoration.
/// Either way the cell cannot be both run and enforced, so it is refused at
/// the load boundary rather than at the executor's mapping call.
fn bti_admission(view: &CellView<'_>, require_bti: bool) -> Result<bool, LoadError> {
    if view.arch != ARCH_AARCH64 {
        return Ok(false);
    }
    let missing = entries_without_bti(view);
    if require_bti && !missing.is_empty() {
        return Err(LoadError::Bti(format!(
            "LFI-4002: AVM_LFI_BTI=1 is set but {} of {} entry point(s) have no `bti c` pad \
             (first: {:?}); build the cell with AVM_LFI_BTI=1 so cps2cell emits landing pads, \
             or unset it — a PROT_BTI mapping over an unpadded entry faults at the first \
             instruction",
            missing.len(),
            view.symdefs.len(),
            missing.first(),
        )));
    }
    Ok(missing.is_empty())
}

/// Gate one cell's `Execute` and each declared call against its own table.
/// Returns the sorted, de-duplicated call list.
fn gate(view: &CellView<'_>, policy_src: &str) -> Result<Vec<String>, LoadError> {
    let sandbox =
        Sandbox::new(view.capability_table.clone(), policy_src).map_err(LoadError::Cedar)?;

    // Execute first: a cell that may not run has no calls to judge, and the
    // refusal should name the thing that was actually asked for.
    if !sandbox.check("Execute") {
        return Err(LoadError::Denied("Execute".to_string()));
    }

    let mut calls: Vec<String> = view.imports.clone();
    calls.sort();
    calls.dedup();
    for call in &calls {
        let action = format!("Call:{call}");
        if !sandbox.check(&action) {
            return Err(LoadError::Denied(action));
        }
    }
    Ok(calls)
}

/// Gate a cell's declared calls, then relocate it.
///
/// `externs` is the runtime symbol table the image is linked against — for
/// a kernel-calling cell, the addresses the JIT registered its `uk_*`
/// symbols at. An import with no reloc is still a call and is still gated.
pub fn load(
    cell_bytes: &[u8],
    policy_src: &str,
    base: u64,
    externs: &BTreeMap<String, u64>,
) -> Result<LoadedImage, LoadError> {
    load_with(cell_bytes, &[], policy_src, base, externs)
}

/// [`load`] for a multi-cell image: `providers` are `(cell bytes, base)`
/// pairs, already mapped-at-their-real-addresses in the executor's process.
///
/// Each provider is gated by *its own* capability table — a provider runs in
/// the same process, so its calls are as reachable as the owner's — and its
/// text is relocated against the shared table (a provider may call the owner
/// or the runtime). All addresses are assigned by the caller; nothing here
/// allocates or maps, so the executor can reproduce the layout exactly from
/// the rendered image.
pub fn load_with(
    cell_bytes: &[u8],
    providers: &[(&[u8], u64)],
    policy_src: &str,
    base: u64,
    externs: &BTreeMap<String, u64>,
) -> Result<LoadedImage, LoadError> {
    load_with_bti(
        cell_bytes,
        providers,
        policy_src,
        base,
        externs,
        bti_required(),
    )
}

/// [`load_with`] with the BTI requirement made explicit, so a test can
/// exercise the refusal without mutating the process environment.
pub fn load_with_bti(
    cell_bytes: &[u8],
    providers: &[(&[u8], u64)],
    policy_src: &str,
    base: u64,
    externs: &BTreeMap<String, u64>,
    require_bti: bool,
) -> Result<LoadedImage, LoadError> {
    let view = CellView::parse(cell_bytes)?;
    // The declared entry is the loader's own admission (`LFI-4002`), so it is
    // judged first: that code names the entry the cell *declared*, while
    // `LFI-4003` below covers every other function, the relocation layout and
    // the supervisor-call scan. Both precede `link_cells` and any mapping.
    let mut bti = bti_admission(&view, require_bti)?;
    // PLAN_lfi.md L4: admit the cell before anything is relocated. This is the
    // `lfi-verify` decision (`scripts/lfi-object-check` runs the same code as a
    // binary), so a cell this refuses never reaches `link_cells` or a mapping.
    crate::verify::verify_cell(cell_bytes, &crate::verify::VerifyOptions { require_bti })
        .map_err(LoadError::Verify)?;
    let calls = gate(&view, policy_src)?;

    let mut provider_views = Vec::with_capacity(providers.len());
    let mut provider_calls: Vec<Vec<String>> = Vec::with_capacity(providers.len());
    for (bytes, provider_base) in providers {
        let pview = CellView::parse(bytes)?;
        bti &= bti_admission(&pview, require_bti)?;
        crate::verify::verify_cell(bytes, &crate::verify::VerifyOptions { require_bti })
            .map_err(LoadError::Verify)?;
        provider_calls.push(gate(&pview, policy_src)?);
        provider_views.push((pview, *provider_base));
    }
    let refs: Vec<Provider<'_, '_>> = provider_views
        .iter()
        .map(|(v, b)| Provider { view: v, base: *b })
        .collect();

    let linked = link_cells(&view, base, &refs, externs)?;
    let loaded_providers = linked
        .providers
        .into_iter()
        .zip(providers.iter().map(|(_, b)| *b))
        .zip(provider_views.iter().zip(provider_calls))
        .map(|((image, base), ((view, _), calls))| LoadedProvider {
            base,
            image,
            drv_hash: view.drv_hash,
            imports: view.imports.clone(),
            calls,
        })
        .collect();

    Ok(LoadedImage {
        calls,
        image: linked.owner,
        base,
        data_start: view.data_start,
        drv_hash: view.drv_hash,
        providers: loaded_providers,
        capability_table: view.capability_table.clone(),
        bti,
    })
}

/// The image file the executor reads — the linked text plus the addresses
/// it was linked at, so the executor never has to guess either.
pub fn render_image(loaded: &LoadedImage) -> Vec<u8> {
    let hex = |b: &[u8]| -> String {
        let mut s = String::with_capacity(b.len() * 2);
        for x in b {
            s.push_str(&format!("{x:02x}"));
        }
        s
    };
    let symbols: BTreeMap<&String, String> = loaded
        .image
        .symbols
        .iter()
        .map(|(k, v)| (k, format!("{v:#x}")))
        .collect();
    let providers: Vec<serde_json::Value> = loaded
        .providers
        .iter()
        .map(|p| {
            serde_json::json!({
                "base": format!("{:#x}", p.base),
                "text": hex(&p.image.text),
            })
        })
        .collect();
    let doc = serde_json::json!({
        "drv_hash": hex(&loaded.drv_hash),
        "base": format!("{:#x}", loaded.base),
        "text": hex(&loaded.image.text),
        // Version 3: offsets below this are code and offsets at or above it
        // are data. The executor needs it to tell a declared entry from a
        // carried string literal when it checks landing pads.
        "data_start": format!("{:#x}", loaded.data_start),
        "symbols": symbols,
        "calls": loaded.calls,
        // L4: whether the executor must map this text `PROT_BTI`.
        "bti": loaded.bti,
        "providers": providers,
    });
    let mut out = serde_json::to_vec_pretty(&doc).expect("image JSON is serializable");
    out.push(b'\n');
    out
}

/// Hand the linked image to `exec` inside the runner's sandbox.
///
/// The runner is built from `loaded`'s own capability table and the same
/// policy text the load step used, and authorizes `Execute` again before
/// spawning — the check is cheap and the second read is what makes "the
/// refusal happened before the process existed" true at the spawn site, not
/// only at the entry point.
///
/// The image is written to an anonymous `memfd` and passed as an inherited
/// descriptor (`--image /dev/fd/<n>`), not staged as a file: the descriptor
/// is unlinked by construction, so the only holder is this process and the
/// child it spawns, and it disappears when both are done. The child's cwd is
/// a fresh empty directory (so `exec` must be an absolute path — the same
/// constraint the gated build has), and its environment is scrubbed except
/// for PATH/HOME/TMPDIR and the image's derivation hash.
///
/// PLAN_lfi.md L4: when the image's text carries a `bti c` pad at every
/// declared entry ([`LoadedImage::bti`]), the child also receives
/// `AVM_CELL_BTI=1` and must map the text with `PROT_BTI`. The loader cannot
/// set that protection itself — the cell mapping this crate owns is the
/// read-only *data* mapping a provider's bytes live in, and `PROT_BTI` on a
/// non-executable page enforces nothing — so the requirement travels with
/// the hand-off to the process that does map it executable.
pub fn run_image(
    exec: &Path,
    policy_src: &str,
    loaded: &LoadedImage,
    extra_args: &[OsString],
    bind_dirs: &[std::path::PathBuf],
) -> Result<std::process::Output, LoadError> {
    let sandbox =
        Sandbox::new(loaded.capability_table.clone(), policy_src).map_err(LoadError::Cedar)?;
    // The executed cell is the path a hermetic root can host: its closure is
    // the store plus the executor, not the host's `/bin`. On a host without
    // the pivot tier this is the ordinary namespace runner.
    let runner = Runner::new(sandbox).hermetic(true);
    let image = render_image(loaded);
    let drv = loaded
        .drv_hash
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    // Held until `output()` has waited for the child: closing it earlier
    // would close the descriptor the child is about to open.
    let image_file = image_memfd(&image)?;
    let mut args: Vec<OsString> = vec![
        "--image".into(),
        format!("/dev/fd/{}", image_file.as_raw_fd()).into(),
    ];
    args.extend(extra_args.iter().cloned());
    // Each directory is bound at its own path: the caller names a capability
    // root once, and the executor sees exactly that path inside the root.
    // `/` is refused because binding it would replace the pivot's isolation
    // with the host tree; every other path is the caller's explicit grant.
    let mut binds = Vec::new();
    for dir in bind_dirs {
        let canonical = std::fs::canonicalize(dir)
            .map_err(|e| LoadError::Io(std::io::Error::new(e.kind(), format!("bind {dir:?}: {e}"))))?;
        if !canonical.is_dir() {
            return Err(LoadError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("bind {dir:?} is not a directory"),
            )));
        }
        if canonical == Path::new("/") {
            return Err(LoadError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "cannot bind `/`: it would expose the whole host tree".to_string(),
            )));
        }
        binds.push((canonical.clone(), canonical));
    }
    let mut env: Vec<(String, String)> = vec![("AVM_IMAGE_DRV".to_string(), drv)];
    if loaded.bti {
        env.push(("AVM_CELL_BTI".to_string(), "1".to_string()));
    }
    let out = runner.run_with_env_and_binds("Execute", exec, &args, &[], &env, &binds)?;
    drop(image_file);
    Ok(out)
}

/// The image as an anonymous, inheritable `memfd` positioned at its start.
///
/// `MemfdFlags::empty()` on purpose: `CLOEXEC` would close the descriptor at
/// the child's `exec`, which is exactly the hand-off this makes. rustix's
/// `memfd_create` is a safe wrapper, so no `unsafe` enters this crate.
fn image_memfd(bytes: &[u8]) -> Result<std::fs::File, LoadError> {
    let name = CString::new("avm-cell-image").expect("a literal with no NUL");
    let fd = rustix::fs::memfd_create(&name, rustix::fs::MemfdFlags::empty())
        .map_err(|e| LoadError::Io(std::io::Error::from(e)))?;
    let mut file = std::fs::File::from(fd);
    file.write_all(bytes)?;
    // The child opens `/dev/fd/<n>`, which shares this file description and
    // therefore its offset; without the rewind it would read at the end.
    file.seek(SeekFrom::Start(0))?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cell_builder::{build_cell, AvceDoc, AvceFn, AvceReloc, BuildCell};

    fn cell(imports: &[&str], relocs: Vec<AvceReloc>) -> Vec<u8> {
        let doc = AvceDoc {
            arch: "x86_64".into(),
            data: vec![],
            functions: vec![AvceFn {
                name: "run".into(),
                // `mov eax, 7; ret` and padding, so a reloc at offset 1 has a
                // full 8-byte slot to write into.
                body: vec![0xB8, 0x07, 0x00, 0x00, 0x00, 0xC3, 0x90, 0x90, 0x90],
                relocs,
            }],
            imports: imports.iter().map(|s| s.to_string()).collect(),
        };
        let caps = serde_json::json!([
            { "uid": { "type": "ExecCap", "id": "exec" }, "attrs": {}, "parents": [] }
        ]);
        build_cell(&BuildCell {
            drv_hash: [0x11u8; 32],
            capability_table: &caps,
            avce: &doc,
            signing_seed: &[5u8; 32],
        })
        .unwrap()
    }

    fn externs(pairs: &[(&str, u64)]) -> BTreeMap<String, u64> {
        pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect()
    }

    /// An AArch64 cell whose single entry is `body`.
    fn aarch64_cell(name: &str, body: Vec<u8>) -> Vec<u8> {
        let doc = AvceDoc {
            arch: "aarch64".into(),
            data: vec![],
            functions: vec![AvceFn {
                name: name.into(),
                body,
                relocs: vec![],
            }],
            imports: vec![],
        };
        let caps = serde_json::json!([
            { "uid": { "type": "ExecCap", "id": "exec" }, "attrs": {}, "parents": [] }
        ]);
        build_cell(&BuildCell {
            drv_hash: [0x11u8; 32],
            capability_table: &caps,
            avce: &doc,
            signing_seed: &[5u8; 32],
        })
        .unwrap()
    }

    /// L4: the loader cannot mark anything itself — its own mapping of a cell
    /// is read-only data. What it can do is refuse to hand an executor text
    /// that would make `PROT_BTI` a trap, and tell the executor when the text
    /// conforms. A padded entry is accepted and marked.
    #[test]
    fn an_aarch64_cell_with_landing_pads_is_marked_for_bti() {
        // `bti c` then `mov w0, #7; ret`.
        let mut body = BTI_C.to_vec();
        body.extend_from_slice(&[0xE0, 0x00, 0x80, 0x52, 0xC0, 0x03, 0x5F, 0xD6]);
        let bytes = aarch64_cell("run", body);
        let policy = "permit(principal, action, resource);";
        let loaded = load_with_bti(&bytes, &[], policy, 0, &externs(&[]), true)
            .expect("every entry carries a pad");
        assert!(
            loaded.bti,
            "the image must be marked for a PROT_BTI mapping"
        );
        assert_eq!(
            loaded.bti,
            load(&bytes, policy, 0, &externs(&[])).unwrap().bti
        );
    }

    /// And an unpadded entry is a refusal, not a silently unprotected page.
    /// The same cell is admitted when the opt-in is off — BTI is then not
    /// claimed, and the flag says so.
    #[test]
    fn an_unpadded_aarch64_entry_is_refused_under_the_opt_in() {
        // `mov w0, #7; ret` and nothing else: no landing pad.
        let bytes = aarch64_cell("run", vec![0xE0, 0x00, 0x80, 0x52, 0xC0, 0x03, 0x5F, 0xD6]);
        let policy = "permit(principal, action, resource);";
        let err = load_with_bti(&bytes, &[], policy, 0, &externs(&[]), true)
            .expect_err("an unpadded entry must be refused when BTI is required");
        assert!(
            matches!(&err, LoadError::Bti(m) if m.starts_with("LFI-4002: ") && m.contains("\"run\"")),
            "want LFI-4002 naming the entry, got: {err}"
        );
        let loaded = load_with_bti(&bytes, &[], policy, 0, &externs(&[]), false)
            .expect("without the opt-in the cell still loads");
        assert!(!loaded.bti, "and it is not marked as BTI-compatible");
    }

    /// BTI is an AArch64 property: an x86_64 cell is neither refused nor
    /// marked, whatever the opt-in says.
    #[test]
    fn a_non_aarch64_cell_is_neither_refused_nor_marked() {
        let bytes = cell(&[], vec![]);
        let policy = "permit(principal, action, resource);";
        let loaded = load_with_bti(&bytes, &[], policy, 0, &externs(&[]), true)
            .expect("the pad does not exist on x86_64");
        assert!(!loaded.bti);
    }

    /// The first question: a cell that may not run is refused before its
    /// calls are even looked at, and the refusal is an EPERM naming Execute.
    #[test]
    fn a_cell_that_may_not_run_is_refused_with_eperm() {
        let bytes = cell(&["uk_version"], vec![]);
        let err = load(
            &bytes,
            "forbid(principal, action, resource);",
            0,
            &externs(&[]),
        )
        .expect_err("a forbid-all policy must refuse the load");
        assert_eq!(
            err.to_string(),
            "EPERM: capability denied for action \"Execute\""
        );
        let io = match err {
            LoadError::Denied(_) => std::io::Error::from(std::io::ErrorKind::PermissionDenied),
            other => panic!("want Denied, got {other:?}"),
        };
        assert_eq!(io.kind(), std::io::ErrorKind::PermissionDenied);
    }

    /// The second question, per call: running is permitted, one symbol is
    /// not, and the refusal names that symbol rather than the cell.
    #[test]
    fn a_denied_call_is_refused_by_name() {
        let bytes = cell(&["uk_version", "uk_net_connect"], vec![]);
        let policy = "permit(principal, action, resource);\n\
                      forbid(principal, action == Action::\"Call:uk_net_connect\", resource);";
        let err = load(&bytes, policy, 0, &externs(&[])).expect_err("the call must be refused");
        assert_eq!(
            err.to_string(),
            "EPERM: capability denied for action \"Call:uk_net_connect\""
        );
    }

    /// Permitted calls are judged individually — allowing one symbol is not
    /// allowing the rest — and the image links against the runtime table.
    #[test]
    fn permitted_calls_are_gated_one_by_one_and_linked() {
        let bytes = cell(
            &["uk_version"],
            vec![AvceReloc {
                offset: 1,
                addend: 0,
                kind: "Abs8".into(),
                symbol: "uk_version".into(),
            }],
        );
        let only_version = "permit(principal, action, resource);\n\
                            forbid(principal, action == Action::\"Call:uk_net_connect\", resource);";
        let loaded = load(
            &bytes,
            only_version,
            0x1000,
            &externs(&[("uk_version", 0xdead_0000)]),
        )
        .expect("Execute and Call:uk_version are permitted");
        assert_eq!(loaded.calls, vec!["uk_version".to_string()]);
        assert_eq!(loaded.base, 0x1000);
        // The Abs8 site now carries the runtime address, little-endian.
        assert_eq!(
            &loaded.image.text[1..9],
            &0xdead_0000u64.to_le_bytes(),
            "the import resolved to the JIT's registered address"
        );

        // With no runtime entry the same load is a hard link error — never a
        // silent zero, and never a "close enough" refusal.
        let err = load(&bytes, only_version, 0, &externs(&[])).expect_err("unresolved import");
        match err {
            LoadError::Cell(CellError::Link(m)) => {
                assert!(m.contains("unresolved symbol"), "got: {m}");
                assert!(m.contains("uk_version"), "got: {m}");
            }
            other => panic!("want a link error, got {other:?}"),
        }
    }

    /// A provider cell supplies an import the owner's own text calls, and
    /// both images reach the executor in the rendered document.
    #[test]
    fn a_provider_cell_resolves_an_import_and_is_rendered() {
        let owner = cell(
            &["give"],
            vec![AvceReloc {
                offset: 1,
                addend: 0,
                kind: "Abs8".into(),
                symbol: "give".into(),
            }],
        );
        // Provider: `mov eax, 7; ret` under the imported name. It also
        // declares a call back into the owner (`run`) — the report must show
        // that import and where it resolved.
        let provider_doc = AvceDoc {
            arch: "x86_64".into(),
            data: vec![],
            functions: vec![AvceFn {
                name: "give".into(),
                body: vec![0xB8, 0x07, 0x00, 0x00, 0x00, 0xC3],
                relocs: vec![],
            }],
            imports: vec!["run".into()],
        };
        let provider = build_cell(&BuildCell {
            drv_hash: [0x22u8; 32],
            capability_table: &serde_json::json!([]),
            avce: &provider_doc,
            signing_seed: &[7u8; 32],
        })
        .unwrap();

        let loaded = load_with(
            &owner,
            &[(&provider, 0x2000)],
            "permit(principal, action, resource);",
            0x1000,
            &externs(&[]),
        )
        .expect("the provider defines the import");
        assert_eq!(&loaded.image.text[1..9], &0x2000u64.to_le_bytes());
        assert_eq!(loaded.providers.len(), 1);
        assert_eq!(loaded.providers[0].base, 0x2000);
        assert_eq!(loaded.providers[0].image.text.len(), 6);
        assert_eq!(loaded.providers[0].imports, vec!["run".to_string()]);
        assert_eq!(loaded.providers[0].calls, vec!["run".to_string()]);
        assert_eq!(
            loaded.providers[0].image.symbols.get("run"),
            Some(&0x1000),
            "the provider's callback resolved to the owner's definition"
        );

        let doc = String::from_utf8(render_image(&loaded)).unwrap();
        assert!(doc.contains("\"providers\""), "{doc}");
        assert!(doc.contains("\"base\": \"0x2000\""), "{doc}");
        // The provider's own text is in the document, not just its symbols.
        assert!(doc.contains("b807000000c3"), "{doc}");

        // Without the provider the same load is a hard link error.
        let err = load(
            &owner,
            "permit(principal, action, resource);",
            0x1000,
            &externs(&[]),
        )
        .expect_err("give is unresolved without its provider");
        assert!(err.to_string().contains("give"), "{err}");
    }

    /// A provider is gated by its own table and call list: it runs in the
    /// same process, so a denied call there is refused by name too.
    #[test]
    fn a_provider_call_is_gated_by_its_own_table() {
        let owner = cell(&[], vec![]);
        let provider = cell(&["uk_net_connect"], vec![]);
        let policy = "permit(principal, action, resource);\n\
                      forbid(principal, action == Action::\"Call:uk_net_connect\", resource);";
        let err = load_with(
            &owner,
            &[(&provider, 0x2000)],
            policy,
            0x1000,
            &externs(&[]),
        )
        .expect_err("the provider's call must be refused");
        assert_eq!(
            err.to_string(),
            "EPERM: capability denied for action \"Call:uk_net_connect\""
        );
    }

    /// L4 helper reachability: an owner links a helper, so the helper's text is
    /// as reachable as the owner's. The loader admits every provider through
    /// the same `verify_cell` scan before `link_cells`, so a clean owner cannot
    /// smuggle a syscall in by importing it from a helper cell.
    #[test]
    fn a_provider_with_a_supervisor_call_is_refused_before_linking() {
        let owner = cell(&["give"], vec![]);
        // `svc #0` as the helper's only word — no landing pad, so the
        // supervisor-call scan is the refusal under test (BTI off).
        let provider = aarch64_cell("give", 0xD400_0001u32.to_le_bytes().to_vec());
        let err = load_with_bti(
            &owner,
            &[(&provider, 0x2000)],
            "permit(principal, action, resource);",
            0x1000,
            &externs(&[]),
            false,
        )
        .expect_err("a linked helper may not carry a syscall");
        assert!(
            matches!(&err, LoadError::Verify(m) if m.contains("svc")),
            "want LFI-4003 naming `svc`, got: {err}"
        );
        // The same owner and provider without the syscall link, so the refusal
        // above is the helper's text and not the pair.
        // `mov w0, #7; ret`.
        let clean = aarch64_cell("give", vec![0xE0, 0x00, 0x80, 0x52, 0xC0, 0x03, 0x5F, 0xD6]);
        load_with_bti(
            &owner,
            &[(&clean, 0x2000)],
            "permit(principal, action, resource);",
            0x1000,
            &externs(&[]),
            false,
        )
        .expect("the same link without the syscall is admitted");
    }

    /// The image reaches the executor through the runner as a descriptor:
    /// `--image /dev/fd/<n>`, no file on disk, cwd in the staging dir,
    /// scrubbed environment, derivation hash supplied.
    #[test]
    fn the_executor_sees_the_image_through_the_runner() {
        let bytes = cell(&[], vec![]);
        let policy = "permit(principal, action, resource);";
        let loaded = load(&bytes, policy, 0, &externs(&[])).expect("no calls to refuse");
        assert!(loaded.calls.is_empty());

        let dir = tempfile::tempdir().unwrap();
        let exec = dir.path().join("executor.sh");
        // Builtins only: a hermetic root has no `grep`/`cat` to call.
        std::fs::write(
            &exec,
            "#!/bin/sh\n\
             echo \"argv=$*\"\n\
             echo \"drv=$AVM_IMAGE_DRV\"\n\
             echo \"host_env=${HOME:-none}\"\n\
             if [ -e cell.json ]; then echo staged-cell-json; fi\n\
             while IFS= read -r line; do echo \"$line\"; done < \"$2\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&exec, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();

        let out = run_image(&exec, policy, &loaded, &[], &[]).expect("the executor runs");
        assert!(out.status.success(), "executor failed: {out:?}");
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            stdout.contains("argv=--image /dev/fd/"),
            "the image is handed over as an inherited descriptor: {stdout}"
        );
        assert!(
            !stdout.contains("staged-cell-json"),
            "no image file may be staged in the child's cwd: {stdout}"
        );
        assert!(
            stdout.contains(&format!("drv={}", "11".repeat(32))),
            "the derivation hash reaches the child: {stdout}"
        );
        assert!(
            stdout.contains(&format!("\"drv_hash\": \"{}\"", "11".repeat(32))),
            "the descriptor the loader handed over is the image: {stdout}"
        );
        // HOME is the staging dir, not the host's — the env was scrubbed.
        assert!(
            !stdout.contains("host_env=/home"),
            "host env leaked: {stdout}"
        );
    }
}
