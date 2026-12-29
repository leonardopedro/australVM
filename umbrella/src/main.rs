//! `umbrella` — PLAN_valen §5 P3.
//!
//! A host project that lives OUTSIDE australVM and drives the whole
//! extern-rust pipeline end to end by consuming australVM as (a) a
//! library and (b) a front-end subprocess:
//!
//! 1. **cargo** builds an arbitrary crate (`modules/rscrate`) to a
//!    cdylib — the `--message-format=json` stream yields the artifact
//!    path, so no target-layout assumption is baked in;
//! 2. **explicit provider admission** maps that artifact `RTLD_LOCAL` and
//!    resolves each declared export from its own `dlsym` handle, then registers
//!    those exact addresses in the bridge before the JIT initializes. A
//!    preloaded same-named export cannot win the registered JIT import.
//!    Registration is not authorization: the manifest gate still decides every
//!    call by name;
//! 3. the stock **`austral` binary** (`compile ... --use-cps-jit
//!    --emit-cps-only --target-type=tc --emit-cps=...`) lowers the module to
//!    CPS without initializing the bridge or invoking the crate just built;
//!    australVM never learns about that crate at this stage, and no
//!    `--allow-all` grant is needed because nothing is compiled or run;
//! 4. the **bridge, linked as a plain path dependency**, loads the
//!    manifest grant list (or an explicit DenyAll), compiles the CPS
//!    with the gate live, and the entry function execates in-process.
//!
//! Denied run (no `--manifest`): step 4 fails with UK-4001 and exits 1
//! before any execution. Granted run: `RESULT <n>` where n is the demo
//! crate's FNV-1a over the buffer the Austral module handed across.

use std::ffi::{c_void, CStr};
use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;

use austral_cranelift_bridge::{
    auth, compile_entry_i64, compile_to_function_named, cranelift_clear_error,
    cranelift_last_error, execute_function, JIT_PANIC,
};
use avm_manifest::cell_builder::{build_cell, parse_avce, AvceDoc, BuildCell};
use umbrella::{
    cache, cargo, cli, elf, frontend, interface, layout, policy, process, project, provider, trust,
    worker,
};

/// U03's JSON event mode: stdout carries one typed event per line and human
/// diagnostics stay on stderr. Set once, before any stage.
static JSON_MODE: OnceLock<bool> = OnceLock::new();

fn json_mode() -> bool {
    *JSON_MODE.get().unwrap_or(&false)
}

fn event(value: serde_json::Value) {
    if json_mode() {
        println!("{value}");
    }
}

fn hex_of(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// A safe file stem for a per-module cell: the manifest's module name keeps
/// its alphanumeric characters and dots/underscores/dashes; anything else
/// (path separators, spaces) becomes `_`, and an empty or dot-only name falls
/// back to `module`.
fn cell_file_slug(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' || ch == '.' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() || out.chars().all(|c| c == '.') {
        out.push_str("module");
    }
    out
}

/// Locate the `cps2cell` helper the way an installed prefix or a checkout has
/// it: an explicit flag, `AVM_CPS2CELL`, beside this binary, then `PATH`.
fn resolve_cps2cell(explicit: Option<&std::path::Path>) -> Result<PathBuf, String> {
    if let Some(path) = explicit {
        return Ok(path.to_path_buf());
    }
    if let Some(path) = std::env::var_os("AVM_CPS2CELL") {
        if !path.is_empty() {
            return Ok(PathBuf::from(path));
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let candidate = dir.join("cps2cell");
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            let candidate = dir.join("cps2cell");
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }
    Err("cannot find `cps2cell`: pass --cps2cell <path>, set AVM_CPS2CELL, \
         or put it beside umbrella or on PATH"
        .to_string())
}

/// Decode 64 hex digits into a 32-byte key seed.
fn decode_hex32(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, pair) in text.as_bytes().chunks_exact(2).enumerate() {
        let hi = (pair[0] as char).to_digit(16)?;
        let lo = (pair[1] as char).to_digit(16)?;
        out[i] = ((hi << 4) | lo) as u8;
    }
    Some(out)
}

fn die(msg: impl std::fmt::Display) -> ! {
    die_with_code(msg, 1)
}

fn die_with_code(msg: impl std::fmt::Display, code: i32) -> ! {
    let text = msg.to_string();
    event(serde_json::json!({
        "event": "error",
        "message": text,
    }));
    eprintln!("umbrella: {text}");
    std::process::exit(code);
}

/// Read a C string out of the bridge's last-error slot, if any.
fn take_bridge_error() -> String {
    let err = cranelift_last_error();
    if err.is_null() {
        "unknown bridge error".to_string()
    } else {
        unsafe { CStr::from_ptr(err) }
            .to_string_lossy()
            .into_owned()
    }
}

/// UR17: run the compiled entry and refuse a JIT panic instead of printing the
/// sentinel as a result. `execute_function` reports a panic as [`JIT_PANIC`]
/// (`i64::MIN`) with an explanation on the last-error channel; a genuine
/// `i64::MIN` domain value leaves that channel clear, so clearing it first keeps
/// the two distinguishable. Both execution sites go through here.
fn run_entry_checked(f: *const c_void) -> Result<i64, String> {
    cranelift_clear_error();
    let result = execute_function(f);
    if result == JIT_PANIC && !cranelift_last_error().is_null() {
        return Err(take_bridge_error());
    }
    Ok(result)
}

fn run_entry(f: *const c_void) -> i64 {
    match run_entry_checked(f) {
        Ok(result) => result,
        Err(e) => die(format!("JIT-compiled entry failed: {e}")),
    }
}

/// Report one completed run: the result line (or JSON event) plus the
/// `--expect` check. Every execution site ends here, so the shape of a
/// successful run cannot differ between in-process and supervised execution.
fn report_result(result: i64, expect: Option<i64>) {
    if json_mode() {
        event(serde_json::json!({"event": "done", "result": result}));
    } else {
        println!("RESULT {result}");
    }
    if let Some(want) = expect {
        if result != want {
            die(format!("expected {want}, got {result}"));
        }
        eprintln!("umbrella: matches --expect {want}");
    }
}

/// U23: the worker ships beside `umbrella`, so a supervised run never searches
/// `PATH` for a program that might be a different build of the runtime.
fn worker_program() -> PathBuf {
    let mut path = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("umbrella"));
    path.set_file_name("umbrella_worker");
    path
}

/// U23: run `entry` in a supervised worker process and return its Int64.
///
/// The generation is written to a scratch file and handed over by path, so the
/// worker compiles the same bytes this process would have; the call is bounded
/// by `deadline`, and the error text already says whether the worker had
/// entered the generation (an effect may have been applied) or not.
fn run_supervised(
    cps: &[u8],
    entry: &str,
    deadline: std::time::Duration,
    memory_bytes: Option<u64>,
    manifest: Option<&PathBuf>,
    project: Option<&PathBuf>,
    provider: Option<&PathBuf>,
    provider_sha256: Option<&str>,
    adapter: Option<&(PathBuf, Vec<String>)>,
) -> Result<i64, String> {
    let program = worker_program();
    if !program.exists() {
        return Err(format!(
            "--supervised needs the worker binary at {}; build it with \
             `cargo build --bin umbrella_worker`",
            program.display()
        ));
    }
    let dir = std::env::temp_dir().join(format!("umbrella-supervised-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("supervised scratch {}: {e}", dir.display()))?;
    let cps_path = dir.join("entry.cps");
    std::fs::write(&cps_path, cps)
        .map_err(|e| format!("write {}: {e}", cps_path.display()))?;
    // The instance identity is per call: a reply is attributed to this request,
    // never to a worker another request started.
    let instance = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(1);
    let mut args = vec![
        std::ffi::OsString::from("--cps"),
        cps_path.as_os_str().to_owned(),
        std::ffi::OsString::from("--entry"),
        std::ffi::OsString::from(entry),
    ];
    // The grants travel with the generation: the worker decides every gated call
    // in its own process, so it needs the same document the driver preflighted.
    if let Some(manifest) = manifest {
        args.push(std::ffi::OsString::from("--manifest"));
        args.push(manifest.as_os_str().to_owned());
    }
    // The document travels with the generation: the worker rebuilds its own
    // authority and capability set from it, so the supervised process runs under
    // the project rather than under less authority than the driver preflighted.
    if let Some(project) = project {
        args.push(std::ffi::OsString::from("--project"));
        args.push(project.as_os_str().to_owned());
    }
    // The admitted provider. The worker maps it locally and binds the exports the
    // document's grants declare, so the binding cannot come from the pin list.
    if let Some(path) = provider {
        args.push(std::ffi::OsString::from("--provider"));
        args.push(path.as_os_str().to_owned());
    }
    // The adapter crate is built here and mapped there; its exports travel with
    // it so the worker binds the generation's imports to exact addresses rather
    // than to whichever mapped library global scope resolves first.
    let mut adapter_sha256 = Vec::new();
    if let Some((path, exports)) = adapter {
        args.push(std::ffi::OsString::from("--adapter"));
        args.push(path.as_os_str().to_owned());
        if !exports.is_empty() {
            args.push(std::ffi::OsString::from("--adapter-exports"));
            args.push(std::ffi::OsString::from(exports.join(",")));
        }
        adapter_sha256.push(trust::sha256_file(path)?);
    }
    // U26 defense-in-depth for the legacy native worker: the operator can ask
    // the worker to re-exec under `sandbox.rs` (same opt-in env convention as
    // L7's `AUSTRALVM_CPS_WORKER_OS_SANDBOX=1`). The flag stays with the worker
    // process so the driver itself keeps its own address space.
    if std::env::var_os("AUSTRALVM_UMBRELLA_WORKER_OS_SANDBOX")
        .is_some_and(|value| value == std::ffi::OsStr::new("1"))
    {
        args.push(std::ffi::OsString::from("--os-sandbox"));
    }
    // U23: the identity the driver admitted is part of the request. The worker
    // compares it with the generation it loaded (entry, CPS digest, provider
    // digest, adapter digests) and refuses a mismatch before entering native
    // code, so the parent never runs bytes it did not admit.
    let identity = worker::generation_identity(
        entry,
        &worker::cps_fingerprint(cps),
        provider_sha256,
        &adapter_sha256,
    );
    eprintln!("umbrella: worker generation identity {identity}");
    let request = worker::invoke_if_request(&identity);
    let limits = worker::Limits {
        address_space_bytes: memory_bytes,
    };
    let reply = worker::call_bounded(&program, instance, &args, &request, deadline, limits);
    let _ = std::fs::remove_dir_all(&dir);
    let frame = reply.map_err(|e| e.to_string())?;
    let text = String::from_utf8(frame.payload)
        .map_err(|_| "the worker replied with bytes that are not UTF-8".to_string())?;
    text.parse::<i64>()
        .map_err(|_| format!("the worker replied `{text}` instead of an Int64"))
}

/// Fill CLI defaults that depend on the checkout layout. Parsing itself is
/// `umbrella::cli`'s job (U03); this only supplies what the grammar leaves
/// optional.
fn with_defaults(cli: umbrella::cli::Cli) -> umbrella::cli::Cli {
    let here = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("umbrella"));
    let mut cli = cli;
    if cli.austral.is_none() {
        // U25: an installed prefix must not depend on where umbrella was
        // compiled. The front-end is resolved from the running executable
        // first (`<prefix>/bin/austral`), and only then from the checkout's
        // compile-time path.
        cli.austral = Some(layout::front_end(
            None,
            std::env::var_os("AUSTRAL_BIN").as_deref(),
            &exe,
            &here,
            |path| path.is_file(),
        ));
    }
    if cli.crate_dir.is_none() {
        // U25: the default provider follows the project document (or the
        // installed prefix's `share/umbrella/rscrate`) before the checkout.
        let project_dir = cli.project.as_ref().map(|project| {
            project
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or_else(|| std::path::Path::new("."))
                .to_path_buf()
        });
        cli.crate_dir = Some(layout::crate_dir(
            None,
            project_dir.as_deref(),
            &exe,
            &here,
            |path| path.is_dir(),
        ));
    }
    // A relative `--cratedir` means "relative to this process", the way cargo
    // reads it, but `cargo metadata` reports absolute manifest paths and the
    // selected package is compared against this directory. An uncanonicalized
    // path would never match and the run would report that cargo names no
    // package there, so the directory is resolved once, before the build and
    // the cache key that carries it.
    if let Some(dir) = cli.crate_dir.take() {
        cli.crate_dir = Some(std::fs::canonicalize(&dir).unwrap_or(dir));
    }
    // U18: a project document makes its own directory the cache home, so a
    // checkout warms the same artifact across runs without a flag. `--cache-dir`
    // still wins, and a run with no project document keeps the cache off.
    if cli.cache_dir.is_none() {
        if let Some(project) = &cli.project {
            let base = project
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| std::path::Path::new("."));
            cli.cache_dir = Some(base.join(".umbrella-cache"));
        }
    }
    cli
}

/// Render the provider wrappers a compiler-emitted descriptor document asks
/// for. The document is the text `austral compile --emit-adapters` writes, so
/// this path never needs the front-end, cargo or the JIT: it parses the same
/// blocks the build path parses and writes the same combined `mod wN { … }`
/// crate source `adapters::build_at` renders.
/// The three adapter kinds one descriptor document can name, kept alive so
/// `GeneratedAdapter` can borrow them.
struct DescriptorDocument {
    scalars: Vec<interface::Adapter>,
    buffers: Vec<interface::BufferAdapter>,
    handles: Vec<interface::HandleAdapter>,
    texts: Vec<interface::TextAdapter>,
}

impl DescriptorDocument {
    fn adapters(&self) -> Vec<interface::GeneratedAdapter<'_>> {
        self.scalars
            .iter()
            .map(interface::GeneratedAdapter::Scalar)
            .chain(self.buffers.iter().map(interface::GeneratedAdapter::Buffer))
            .chain(self.handles.iter().map(interface::GeneratedAdapter::Handle))
            .chain(self.texts.iter().map(interface::GeneratedAdapter::Text))
            .collect()
    }
}

/// Parse the text `austral compile --emit-adapters` writes with the same
/// parsers the build path uses. A document that names no adapter is refused
/// here, because both outputs would otherwise be silently empty.
fn read_descriptor_document(document: &std::path::Path) -> Result<DescriptorDocument, String> {
    let text = std::fs::read_to_string(document).map_err(|e| {
        format!(
            "cannot read descriptor document {}: {e}",
            document.display()
        )
    })?;
    let parsed = DescriptorDocument {
        scalars: interface::Adapter::parse_descriptors(&text)?,
        buffers: interface::BufferAdapter::parse_descriptors(&text)?,
        handles: interface::HandleAdapter::parse_descriptors(&text)?,
        texts: interface::TextAdapter::parse_descriptors(&text)?,
    };
    if parsed.adapters().is_empty() {
        return Err(format!(
            "{} contains no adapter blocks (`abi scalar`, `abi buffer`, `abi handle` or `abi text`)",
            document.display()
        ));
    }
    Ok(parsed)
}

fn render_wrapper_document(
    document: &std::path::Path,
    dir: &std::path::Path,
) -> Result<(usize, PathBuf), String> {
    let parsed = read_descriptor_document(document)?;
    let adapters = parsed.adapters();
    let mut source = String::new();
    for (index, adapter) in adapters.iter().enumerate() {
        let wrapper = adapter
            .render()
            .map_err(|e| format!("render {}: {e}", adapter.symbol()))?;
        source.push_str(&format!("mod w{index} {{\n{wrapper}\n}}\n"));
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    let file = dir.join("wrappers.rs");
    std::fs::write(&file, source).map_err(|e| format!("write {}: {e}", file.display()))?;
    Ok((adapters.len(), file))
}

/// Compile the document's wrappers into a loadable cdylib linked against
/// `provider`. This is the same `adapters::build_at` a module run uses, with the
/// first generation, so the artifact the JIT would resolve is the artifact a
/// user gets from the document alone.
fn build_wrapper_document(
    document: &std::path::Path,
    dir: &std::path::Path,
    provider: &std::path::Path,
) -> Result<(usize, PathBuf, Vec<String>), String> {
    let parsed = read_descriptor_document(document)?;
    let adapters = parsed.adapters();
    let built = umbrella::adapters::build_at(&adapters, dir, 1, Some(provider))?;
    Ok((adapters.len(), built.path, built.exports))
}

/// U30: a provider pin without a cache must live for the whole process (the
/// JIT may use the mapping to the end) but must not outlive it. `retain()`
/// alone leaked one directory per run — measured by
/// `scripts/umbrella-budget`'s soak, three runs / three
/// `umbrella-provider-pin-*` directories. The guards are held here and dropped
/// by `atexit`, so the directory exists exactly as long as the process does.
static PINNED_PROVIDER_SCRATCH: std::sync::Mutex<Vec<umbrella::staging::Staging>> =
    std::sync::Mutex::new(Vec::new());

fn retain_provider_scratch(stage: umbrella::staging::Staging) {
    use std::sync::Once;
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        libc::atexit(clear_provider_scratch);
    });
    match PINNED_PROVIDER_SCRATCH.lock() {
        Ok(mut dirs) => dirs.push(stage),
        Err(poisoned) => poisoned.into_inner().push(stage),
    }
}

extern "C" fn clear_provider_scratch() {
    let mut dirs = match PINNED_PROVIDER_SCRATCH.lock() {
        Ok(mut dirs) => std::mem::take(&mut *dirs),
        Err(poisoned) => std::mem::take(&mut *poisoned.into_inner()),
    };
    dirs.clear();
}

/// Copy the identified provider into an immutable, content-addressed location
/// and return the path to map. With a cache root the copy lives under
/// `<cache>/providers/`, so its path is stable across runs; without one it goes
/// into a private staging directory retained for the rest of the process.
fn pin_provider(
    provider: &std::path::Path,
    identity: &elf::Identity,
    cache_root: Option<&std::path::Path>,
) -> Result<elf::PinnedImage, String> {
    match cache_root {
        Some(root) => elf::stage_pinned(provider, &root.join("providers"), identity),
        None => {
            let stage = umbrella::staging::Staging::create("provider-pin")
                .map_err(|e| format!("cannot stage the pinned provider: {e}"))?;
            let pinned = elf::stage_pinned(provider, stage.path(), identity)?;
            // Retain the directory for the whole process; `atexit` removes it.
            retain_provider_scratch(stage);
            Ok(pinned)
        }
    }
}

/// 1. cargo build the crate and hand back its cdylib path.
///
/// U05: the artifact is identified, not guessed. `cargo metadata --no-deps`
/// names the package and cdylib target at the crate directory, and only that
/// exact `(package, target)` may match in the build stream — a dependency's
/// cdylib or a proc-macro (also a `.so`) can no longer win by appearing first.
/// 1. The provider build, through the run's cache when one is enabled. A hit
/// skips cargo entirely; a miss builds and stores a copy, and the *copy* is
/// what the rest of the run maps and links so one path is shared by the
/// provider, the adapter crate and the trust checks.
fn provider_build_cached(
    request: &cargo::BuildRequest,
    cache: Option<(&std::path::Path, &str)>,
) -> Result<(PathBuf, elf::Identity, bool), String> {
    let Some((root, key)) = cache else {
        let (path, identity) = cargo_build(request)?;
        return Ok((path, identity, false));
    };
    match cache::load_provider(root, key) {
        Ok(Some(path)) => {
            // The copy is what this run maps, so its identity is read from the
            // copy rather than from the build that first produced it.
            let identity = elf::identity(&path)?;
            return Ok((path, identity, true));
        }
        Ok(None) => {}
        Err(reason) => {
            eprintln!("umbrella: provider cache entry refused: {reason}");
            cache::invalidate_provider(root, key)?;
        }
    }
    let (built, identity) = cargo_build(request)?;
    let cached = cache::store_provider(root, key, &built)?;
    // The copy is what later runs map, so the bytes that were identified must
    // be the bytes that were stored (a swap between the two is refused, not
    // recorded under the earlier digest).
    let stored = elf::identity(&cached)?;
    if stored != identity {
        let _ = cache::invalidate_provider(root, key);
        return Err(format!(
            "provider cache refused: {} was stored with sha256 {} but the built artifact was \
             {}; the copy is not the artifact that was identified",
            cached.display(),
            stored.sha256,
            identity.sha256
        ));
    }
    Ok((cached, identity, false))
}

fn cargo_build(request: &cargo::BuildRequest) -> Result<(PathBuf, elf::Identity), String> {
    let crate_dir = &request.crate_dir;
    let mut metadata_cmd = Command::new("cargo");
    metadata_cmd
        .arg("metadata")
        .arg("--no-deps")
        .arg("--format-version=1");
    if request.locked {
        metadata_cmd.arg("--locked");
    }
    if request.offline {
        metadata_cmd.arg("--offline");
    }
    metadata_cmd.current_dir(crate_dir);
    // U06b: every build child runs supervised — deadline, isolated
    // environment, bounded capture — instead of a raw `Command::output()`.
    process::isolate_env(&mut metadata_cmd);
    let metadata = process::run(metadata_cmd, std::time::Duration::from_secs(120))
        .map_err(|e| format!("spawn cargo metadata: {e}"))?;
    if metadata.exit != process::Exit::Code(0) {
        return Err(format!(
            "cargo metadata failed: {:?}\n{}",
            metadata.exit,
            String::from_utf8_lossy(&metadata.stderr)
        ));
    }
    let wanted = cargo::wanted_from_metadata_for(
        &String::from_utf8_lossy(&metadata.stdout),
        crate_dir,
        request.package.as_deref(),
    )?;
    eprintln!(
        "umbrella: cargo will build package `{}`, target `{}`, profile `{}`",
        wanted.package,
        wanted.target,
        request.profile.as_str()
    );

    let mut build_cmd = Command::new("cargo");
    build_cmd.args(cargo::build_args(&request)).current_dir(crate_dir);
    process::isolate_env(&mut build_cmd);
    let out = process::run(build_cmd, std::time::Duration::from_secs(1800))
        .map_err(|e| format!("spawn cargo: {e}"))?;
    if out.exit != process::Exit::Code(0) {
        return Err(format!(
            "cargo build failed: {:?}\n{}",
            out.exit,
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    let selected = cargo::select_shared_artifact(&String::from_utf8_lossy(&out.stdout), &wanted)?;
    // BLD05/U27: a foreign, wrong-width, wrong-endian or foreign-OS artifact is
    // refused before anything maps it, and what was checked is recorded: the
    // platform line names the artifact's own header facts, not a claim.
    if let Some(platform) = cargo::validate_host_shared_library(&selected)? {
        eprintln!(
            "umbrella: artifact {} is {} — matches this host",
            selected.display(),
            platform.describe()
        );
    }
    // U25: the selected path is not the identity. The digest and the native
    // dependency list are read from the bytes that will be mapped, so the run
    // names the artifact and its transitive native inputs instead of
    // discovering them at load time.
    let identity = elf::identity(&selected)?;
    Ok((selected, identity))
}

// 2. `provider::ProviderSet::load` maps the admitted library RTLD_LOCAL and
//    registers its declared exports. The adapter crates link that exact image,
//    so neither provider nor adapter symbols rely on global scope.

/// 3. Stock front-end as a subprocess: the CPS lowering, and nothing else.
///    U07's compile-only mode never initializes the bridge or invokes target
///    code, so the artifact is the whole product. The frontend module owns the
///    private staging, completion checks and hashes; this function only splits
///    the source list into dependency prefixes.
fn front_end(
    austral: &PathBuf,
    modules: &[PathBuf],
    liquid_required: bool,
    hardening: &frontend::Hardening,
    cache: Option<(&std::path::Path, &str)>,
) -> Result<
    (
        Vec<frontend::Artifact>,
        Vec<interface::BufferAdapter>,
        Vec<interface::HandleAdapter>,
        Vec<interface::TextAdapter>,
        Vec<interface::Adapter>,
        cache::Outcome,
    ),
    String,
> {
    // U17: one compile over the whole list. `--emit-cps-bundle` makes the
    // compiler write a single artifact holding every dependency's CPS as well as
    // the entry module's, instead of one artifact per dependency prefix (each
    // of which truncated the path). The list no longer has to be typed in
    // dependency order: the imports are read from the sources, the list is
    // refused when no order can exist (a duplicate name, a self-import, a
    // cycle) and otherwise built leaf-first. The last module built is the
    // bundle's namesake, and a client is not imported by its dependencies, so
    // the client still comes last however the arguments were ordered.
    let sources = frontend::read_module_sources(modules)?;
    frontend::check_dependency_order(&sources)?;
    let ordered: Vec<PathBuf> = frontend::dependency_order(&sources)?
        .into_iter()
        .map(|index| modules[index].clone())
        .collect();
    // U18: the artifact is content-addressed by the derived order, every source
    // file, the compiler bytes and the lowering flags, so a warm run reuses the
    // bytes without spawning the compiler. The hit is bytes, not an admission:
    // the descriptor/export pins and the JIT call gate run below either way.
    let (artifact, cache_outcome) = match cache {
        Some((root, key)) => {
            cache::compile_cached_keyed(austral, &ordered, liquid_required, hardening, root, key)?
        }
        None => cache::compile_cached(austral, &ordered, liquid_required, hardening, None)?,
    };
    let artifacts = vec![artifact];
    let text = artifacts
        .last()
        .map(|a| a.adapters.clone())
        .unwrap_or_default();
    // One document carries both block kinds: the scalar reader skips
    // `abi buffer` blocks and the buffer reader skips `abi scalar` ones, so a
    // module that calls both gets both wrappers.
    let adapters = interface::Adapter::parse_descriptors(&text)
        .map_err(|e| format!("adapter document: {e}"))?;
    let buffers = interface::BufferAdapter::parse_descriptors(&text)
        .map_err(|e| format!("adapter document: {e}"))?;
    // U13: a handle block names an owned-value type; the reader numbers its
    // registries from 1, which is the owner tag the handle words carry.
    let handles = interface::HandleAdapter::parse_descriptors(&text)
        .map_err(|e| format!("adapter document: {e}"))?;
    // U21/UR18: the module run path reads the same `abi text` blocks the
    // `--descriptor-document` path does, so a text call gets its wrapper built
    // rather than being silently dropped from the artifact's adapter set.
    let texts = interface::TextAdapter::parse_descriptors(&text)
        .map_err(|e| format!("adapter document: {e}"))?;
    Ok((artifacts, buffers, handles, texts, adapters, cache_outcome))
}

/// 3.5. Generate the wrappers the front-end asked for and load them where the
///      JIT can resolve them. Each adapter becomes one module (the generator
///      writes a file per adapter and each starts with the same `use`), all in
///      one crate. The crate is linked against the admitted provider by absolute
///      path and mapped `RTLD_LOCAL`; its exports are registered by exact
///      address, so neither provider nor adapter identity depends on global
///      scope. Every call is a new build at the next provider generation (see
///      `adapters`), which lets a provider reload build a second crate here.
fn build_adapters(
    adapters: &[interface::GeneratedAdapter<'_>],
    provider: &elf::PinnedImage,
    cache: Option<(&std::path::Path, &str)>,
    load: bool,
) -> Result<(PathBuf, Vec<String>), String> {
    // Before the build: the path the crate records in `DT_NEEDED` must be the
    // admitted copy, not a later replacement.
    provider.require_names_held_image("before the adapter crate was built")?;
    let built = umbrella::adapters::build_cached(adapters, cache, Some(provider.path()))?;
    // A supervised run hands the artifact and its export list to the worker
    // instead: mapping it here would run its initializer in the driver, which is
    // the process the worker exists to keep native code out of.
    if load {
        umbrella::adapters::load_for_jit(&built)?;
        // After the mapping: every `DT_NEEDED` name has been resolved by now,
        // so if the path moved, the adapter is bound to an image this run did
        // not admit — refuse rather than execute through it.
        provider.require_names_held_image("after the adapter crate was mapped")?;
    } else {
        provider.require_names_held_image("before the adapter path was handed to the worker")?;
    }
    Ok((built.path, built.exports))
}

/// 4a. Authorizer state: with a manifest, the bridge's manifest engine
///     (stricter-loading path shared with deploy_hosts); without one, an
///     explicit DenyAll so the denied run is deterministic regardless of
///     feature configuration.
/// The call authority a project document states. `grants` is already the
/// source `provider_exports` reads and `preflight` reports, so the engine is
/// built from that same list under the document's module name; a separate
/// manifest would be a second, possibly different grant set for one run.
fn project_auth_engine(doc: &project::Project) -> Result<auth::ManifestAuthEngine, String> {
    project::auth_engine(doc)
}

fn install_auth(manifest: Option<&PathBuf>) -> Result<Option<auth::ManifestAuthEngine>, String> {
    match manifest {
        Some(p) => {
            let bytes = std::fs::read(p).map_err(|e| format!("read {p:?}: {e}"))?;
            let text = std::str::from_utf8(&bytes)
                .map_err(|e| format!("manifest {p:?} is not UTF-8: {e}"))?;
            let policy = auth::ManifestAuthEngine::from_toml_str(text)
                .map_err(|e| format!("manifest auth error: {e}"))?;
            let rc = unsafe { auth::safestos_load_auth_manifest(bytes.as_ptr(), bytes.len()) };
            if rc == 1 {
                Ok(Some(policy))
            } else {
                Err(format!("manifest loader rejected {p:?}"))
            }
        }
        None => {
            auth::set_deny_all();
            auth::set_deployment_principal("anon".to_string());
            Ok(None)
        }
    }
}

/// 4b. Compile the CPS with the gate live; a denied extern returns null
///     and the UK-4001 message explains which grant was missing.
///
/// U04: the strict entry path. `execute_function` invokes the pointer as
/// `fn() -> i64`, so the declared contract is "zero parameters, Int64
/// return"; the bridge refuses a module whose entry declares anything else
/// instead of handing back a pointer the caller would miscall.
fn jit_compile_module(cps: &[u8]) -> Result<(), String> {
    let ptr = compile_to_function_named(cps.as_ptr(), cps.len(), std::ptr::null(), 0);
    if ptr.is_null() {
        Err(take_bridge_error())
    } else {
        Ok(())
    }
}

/// The provider exports the project declares. A pinned artifact names its ABI
/// explicitly; either way, a granted `rs_*` symbol that the library really
/// exports is added to the binding, so a preloaded same-named symbol cannot
/// win a granted JIT import. Grants naming the bridge (`uk_*`/`uz_*`) or a
/// generated adapter (`*__adapter`) are not provider exports and are left to
/// their own resolution.
fn provider_exports(
    doc: &project::Project,
    library: &std::path::Path,
) -> Result<Vec<String>, String> {
    let available = trust::exports(library)?;
    let mut declared = match &doc.trusted {
        Some(trusted) => trusted.exports.clone(),
        None => Vec::new(),
    };
    for symbol in project::declared_provider_abi(doc, &available) {
        if !declared.contains(&symbol) {
            declared.push(symbol);
        }
    }
    Ok(declared)
}

fn jit_compile(cps: &[u8], entry: &str) -> Result<*const c_void, String> {
    let ptr = compile_entry_i64(cps.as_ptr(), cps.len(), entry.as_ptr(), entry.len(), 0);
    if ptr.is_null() {
        Err(take_bridge_error())
    } else {
        Ok(ptr)
    }
}

fn main() {
    // Usage errors exit 2 and happen before any stage: no cargo, no dlopen,
    // no front-end. `--help`/`--version` exit 0 without touching the checkout.
    let parsed = match cli::parse(std::env::args_os().skip(1)) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("umbrella: {e}");
            eprintln!("{}", cli::USAGE);
            std::process::exit(2);
        }
    };
    let _ = JSON_MODE.set(parsed.cli.json);
    match parsed.action {
        cli::Action::Help => {
            println!("{}", cli::USAGE);
            return;
        }
        cli::Action::Version => {
            println!("umbrella {}", env!("CARGO_PKG_VERSION"));
            return;
        }
        cli::Action::Doctor => {
            // U25: stat the pieces a run resolves and report them. Nothing is
            // spawned — not the front-end, not cargo, not target code — so the
            // answer is available on exactly the machine whose toolchain is in
            // doubt. Required pieces decide the exit status.
            let cli = with_defaults(parsed.cli);
            let austral = cli.austral.clone().expect("default front-end path");
            let report = umbrella::doctor::diagnose(
                &austral,
                umbrella::adapters::adapter_rt_rlib(),
            );
            event(serde_json::json!({
                "event": "doctor",
                "ok": report.ok(),
                "checks": report
                    .checks
                    .iter()
                    .map(|check| serde_json::json!({
                        "name": check.name,
                        "required": check.required,
                        "ok": check.ok,
                        "detail": check.detail,
                    }))
                    .collect::<Vec<_>>(),
            }));
            for check in &report.checks {
                let verdict = if check.ok {
                    "ok     "
                } else if check.required {
                    "MISSING"
                } else {
                    "missing"
                };
                eprintln!("{verdict} {:<15} {}", check.name, check.detail);
            }
            if !report.ok() {
                std::process::exit(1);
            }
            return;
        }
        cli::Action::Run => {}
    }
    let cli = with_defaults(parsed.cli);
    // A deadline only describes a supervised run; ignoring it would let the
    // caller believe execution was bounded when it was not.
    if cli.deadline_ms.is_some() && !cli.supervised {
        eprintln!("umbrella: `--deadline-ms` requires `--supervised`");
        eprintln!("{}", cli::USAGE);
        std::process::exit(2);
    }
    if cli.worker_memory_mb.is_some() && !cli.supervised {
        eprintln!("umbrella: `--worker-memory-mb` requires `--supervised`");
        eprintln!("{}", cli::USAGE);
        std::process::exit(2);
    }
    // U25/D24: the claim binds the project's schema, profile and grants, so a
    // run that has no project document cannot describe what it would claim.
    // Refuse here, before cargo or the front-end, rather than after a build.
    if cli.emit_bundle_manifest.is_some() && cli.project.is_none() {
        eprintln!("umbrella: `--emit-bundle-manifest` requires `--project <json>`");
        eprintln!("{}", cli::USAGE);
        std::process::exit(2);
    }
    // U25: a cell is built from an admitted project run, like the D24 claim
    // payload it carries; refuse before cargo or the front-end.
    if cli.emit_cell.is_some() && cli.project.is_none() {
        eprintln!("umbrella: `--emit-cell` requires `--project <json>`");
        eprintln!("{}", cli::USAGE);
        std::process::exit(2);
    }
    if cli.emit_cells_dir.is_some() && cli.project.is_none() {
        eprintln!("umbrella: `--emit-cell-dir` requires `--project <json>`");
        eprintln!("{}", cli::USAGE);
        std::process::exit(2);
    }

    // U21 bounded start: a descriptor document on its own is enough to render
    // the provider wrappers. No cargo, no front-end, no dlopen.
    if let Some(document) = &cli.descriptor_document {
        if let Some(dir) = &cli.emit_wrappers {
            match render_wrapper_document(document, dir) {
                Ok((count, file)) => {
                    event(serde_json::json!({
                        "event": "wrappers",
                        "count": count,
                        "path": file.display().to_string(),
                    }));
                    eprintln!(
                        "umbrella: rendered {count} provider wrapper(s) from {} to {}",
                        document.display(),
                        file.display()
                    );
                    return;
                }
                Err(e) => die(e),
            }
        }
        let dir = cli
            .build_wrappers
            .as_ref()
            .expect("`--build-wrappers` is present when `--emit-wrappers` is not");
        let provider = cli
            .provider
            .as_ref()
            .expect("`--build-wrappers` requires `--provider`");
        match build_wrapper_document(document, dir, provider) {
            Ok((count, file, exports)) => {
                event(serde_json::json!({
                    "event": "wrappers_built",
                    "count": count,
                    "generation": 1,
                    "path": file.display().to_string(),
                    "exports": exports,
                }));
                eprintln!(
                    "umbrella: built {count} provider wrapper(s) from {} to {}, linked against {}",
                    document.display(),
                    file.display(),
                    provider.display()
                );
                return;
            }
            Err(e) => die(e),
        }
    }

    let austral = cli.austral.clone().expect("default front-end path");
    let default_crate_dir = cli.crate_dir.clone().expect("default crate dir");

    // 0. U02: a project document is validated and preflighted before any
    //    stage runs. A refusal here means cargo, dlopen and the front-end are
    //    never reached — the order the plan requires.
    let planned = match &cli.project {
        Some(path) => {
            let doc = match project::load(path) {
                Ok(d) => d,
                Err(e) => die(e),
            };
            let pf = match policy::preflight(&doc) {
                Ok(p) => p,
                Err(e) => die(e),
            };
            eprintln!("{}", pf.report());
            Some((doc, pf))
        }
        None => None,
    };
    let modules: Vec<PathBuf> = if cli.modules.is_empty() {
        planned
            .as_ref()
            .map(|(d, _)| d.module.sources.clone())
            .unwrap_or_default()
    } else {
        cli.modules.clone()
    };

    let build_allowed = planned
        .as_ref()
        .map(|(_, pf)| pf.build.allowed())
        .unwrap_or(true);
    let load_allowed = planned
        .as_ref()
        .map(|(_, pf)| pf.load.allowed())
        .unwrap_or(true);

    // D18: a manifest's `[verify] liquid = "required"` is a compiler input,
    // not just host metadata. It is decided before the cache key so a warm run
    // cannot answer for a different lowering mode. A manifest that cannot be
    // read is still an error *after* the build stage, which is where the run
    // reported it before the cache existed; the key uses the CLI mode until
    // then, and no front-end entry is written because the run stops first.
    let (liquid_required, liquid_error) = match cli.manifest.as_ref() {
        Some(path) => match frontend::manifest_requires_liquid(path) {
            Ok(required) => (cli.liquid_required || required, None),
            Err(e) => (cli.liquid_required, Some(e)),
        },
        None => (cli.liquid_required, None),
    };

    // U05: describe the build explicitly instead of reading it from the
    // environment or hardcoding it. The request and the recorded environment
    // are also part of the cache key, so a changed profile, feature set or
    // build-affecting variable is a different key.
    let krate = planned
        .as_ref()
        .and_then(|(d, _)| d.build.krate.clone())
        .unwrap_or_else(|| default_crate_dir.clone());
    let build_request = cargo::BuildRequest {
        crate_dir: krate.clone(),
        package: cli.cargo_package.clone(),
        target_dir: cli.target_dir.clone(),
        profile: cli.profile,
        features: cli.features.clone(),
        locked: cli.locked,
        offline: cli.offline,
    };
    let build_env = if build_allowed {
        let vars: Vec<(String, String)> = cargo::BUILD_AFFECTING_VARS
            .iter()
            .filter_map(|name| {
                std::env::var(name)
                    .ok()
                    .map(|value| (name.to_string(), value))
            })
            .collect();
        let recorded = match cargo::build_environment(
            vars.iter().map(|(n, v)| (n.as_str(), v.as_str())),
        ) {
            Ok(recorded) => recorded,
            Err(e) => die(e),
        };
        if recorded.is_empty() {
            eprintln!("umbrella: build environment: none of the build-affecting variables are set");
        } else {
            for (name, value) in &recorded {
                eprintln!("umbrella: build environment: {name}={value}");
            }
        }
        let configs = cargo::cargo_config_files(&krate);
        for config in &configs {
            eprintln!("umbrella: cargo config in effect: {}", config.display());
        }
        // PKG07: the recorded values above key the cache; in strict mode they
        // are refused outright, before cargo metadata or a build is spawned.
        if cli.deny_build_overrides {
            if let Err(e) = cargo::deny_build_overrides(&recorded, &configs) {
                die(e);
            }
            eprintln!(
                "umbrella: build policy: strict (no environment override, no cargo config in effect)"
            );
        }
        recorded
    } else {
        Vec::new()
    };

    // U18: one key for this run's derived artifacts. The provider half is only
    // part of it when a build is authorized, because only then is a provider
    // build cached; a prebuilt provider is identified by the adapter digest.
    let cache_root = cli.cache_dir.clone();
    // U25/§2.7 + U26: the hardening posture is one explicit input, shared by
    // the cache key and the compile. A project document that states a
    // `compile` block requests its switches and policy; otherwise (or with no
    // document) the unhardened posture applies, carrying only the deployment's
    // LFI audit policy forward — which can only tighten. Neither the switches
    // nor a lowering choice is ever inherited from the shell.
    let hardening = planned
        .as_ref()
        .map(|(doc, _)| doc.hardening())
        .unwrap_or_else(frontend::Hardening::none);
    let provider_inputs = if build_allowed {
        Some(cache::ProviderInputs {
            request: build_request.clone(),
            env: build_env.clone(),
            skip: cache_root.iter().cloned().collect(),
        })
    } else {
        None
    };
    let run_key = match &cache_root {
        Some(_) => match cache::key(&cache::KeyInputs {
            austral: &austral,
            modules: &modules,
            liquid_required,
            hardening: &hardening,
            provider: provider_inputs.as_ref(),
        }) {
            Ok(key) => Some(key),
            Err(e) => die(e),
        },
        None => None,
    };
    let cache_pair = match (&cache_root, &run_key) {
        (Some(root), Some(key)) => Some((root.as_path(), key.as_str())),
        _ => None,
    };

    // 1. cargo subprocess → artifact path (only when build is authorized).
    let (cdylib, artifact_identity, provider_cached) = if build_allowed {
        // D09: the build is only attempted for the pinned dependency graph and
        // feature set. A mismatch is a refusal *here*, with no cargo process
        // started — building an arbitrary crate is executing its build scripts.
        if let Some((doc, _)) = &planned {
            let mut doc = doc.clone();
            doc.requested_features = cli.features.clone();
            if let Err(e) = trust::verify_before_build(&doc, &krate) {
                die(e);
            }
        }
        match provider_build_cached(&build_request, cache_pair) {
            Ok(pair) => pair,
            Err(e) => die(e),
        }
    } else {
        match planned
            .as_ref()
            .and_then(|(d, _)| d.load.providers.first().cloned())
        {
            Some(p) => {
                eprintln!(
                    "umbrella: build not authorized; using prebuilt provider {}",
                    p.display()
                );
                // The prebuilt artifact is identified too: the identity is a
                // property of the bytes a run would map, however they arrived.
                let identity = match elf::identity(&p) {
                    Ok(identity) => identity,
                    Err(e) => die(e),
                };
                (p, identity, false)
            }
            None => die("build is not authorized and no prebuilt provider is declared"),
        }
    };
    if build_allowed {
        if provider_cached {
            eprintln!(
                "umbrella: provider cache hit; using {} ({})",
                cdylib.display(),
                artifact_identity.summary()
            );
        } else {
            eprintln!(
                "umbrella: built {} ({})",
                cdylib.display(),
                artifact_identity.summary()
            );
        }
    } else {
        eprintln!(
            "umbrella: build not authorized; using {} ({})",
            cdylib.display(),
            artifact_identity.summary()
        );
    }

    // 1b. U25: map the bytes that were identified, not whatever the path holds
    //     when the loader opens it. A content-addressed, read-only copy in a
    //     directory this process owns closes the replace window between the
    //     identity read and `dlopen`, and the adapter crate links that same
    //     pinned path, so the loader reuses this image rather than a second
    //     copy under the build path.
    let pinned_provider = match pin_provider(&cdylib, &artifact_identity, cache_root.as_deref()) {
        Ok(image) => image,
        Err(e) => die(e),
    };
    let cdylib = pinned_provider.path().to_path_buf();

    // 2. explicit provider admission → declared exports bound to the exact
    //    admitted image and registered before the JIT initializes. The identity
    //    checks run here, but the mapping itself waits for step 3's typed
    //    contract check: a tampered signature or descriptor must never cause a
    //    provider initializer to run.
    if !load_allowed {
        die(format!(
            "load is not authorized by the project; refusing to map {} \
             (any build above already ran)",
            cdylib.display()
        ));
    }
    // D09: the bytes that are about to be mapped must be the pinned artifact,
    // and it must define the pinned ABI exports. This runs after the build (the
    // digest is of what was produced) and before mapping (the initializer runs
    // on load).
    if let Some((doc, _)) = &planned {
        if let Err(e) = trust::verify_before_load(doc, &cdylib) {
            die(e);
        }
    }
    // What step 2b will map, decided here so every refusal that does not need
    // the artifact still happens before the front-end runs.
    let admission: Option<(Vec<elf::PinnedImage>, Vec<String>)> = match &planned {
        Some((doc, _)) => {
            let providers = if build_allowed {
                // A second descriptor on the same pinned copy, so the pin
                // itself stays available for the adapter checks below.
                match elf::PinnedImage::open(cdylib.as_path(), Some(&artifact_identity)) {
                    Ok(image) => vec![image],
                    Err(e) => die(e),
                }
            } else {
                let mut images = Vec::with_capacity(doc.load.providers.len());
                for path in &doc.load.providers {
                    // A project document names a path, not a digest, so there
                    // is no identity to compare: the descriptor still fixes
                    // which bytes are mapped, which is what this closes.
                    match elf::PinnedImage::open(path, None) {
                        Ok(image) => images.push(image),
                        Err(e) => die(e),
                    }
                }
                images
            };
            if providers.len() != 1 {
                die(format!(
                    "the project declares {} provider libraries; this profile pins one \
                     artifact identity per run, so a multi-provider binding needs the \
                     per-provider ABI records U10 adds",
                    providers.len()
                ));
            }
            let declared = match provider_exports(doc, providers[0].path()) {
                Ok(exports) => exports,
                Err(e) => die(e),
            };
            if declared.is_empty() {
                die(
                    "the project declares no provider exports; refusing to map a library \
                     whose granted identity cannot be named"
                        .to_string(),
                );
            }
            Some((providers, declared))
        }
        // No project document means no declared provider identity. Keep the
        // prototype's global mapping for that explicit DenyAll path; there is
        // nothing to bind by name.
        None => {
            if let Err(e) = policy::dlopen_held(&pinned_provider) {
                die(e);
            }
            eprintln!(
                "umbrella: mapped {} (RTLD_NOW|RTLD_GLOBAL; no declared exports)",
                cdylib.display()
            );
            None
        }
    };
    // U23: a supervised run maps the provider in the worker (its initializer
    // must run in the process that executes the generation), so the driver
    // neither maps it below nor forgets which contract it admitted.
    // Only the library path travels: the worker derives the ABI to bind from the
    // document's grants, so the trusted pin list is not a second source of truth.
    let supervised_provider = if cli.supervised {
        admission
            .as_ref()
            .map(|(images, _)| images[0].path().to_path_buf())
    } else {
        None
    };
    // The provider digest the driver admitted travels with the path: the
    // worker's generation identity names it, and `invoke-if` refuses if the
    // bytes the worker mapped hash differently.
    let supervised_provider_sha = supervised_provider
        .as_ref()
        .map(|_| artifact_identity.sha256.clone());

    // A denied call is a separate decision: build and load already ran, and
    // the report above says so instead of claiming containment.
    if let Some((_, pf)) = &planned {
        if !pf.call.allowed() {
            eprintln!("umbrella: {}", pf.call.reason());
            // U06b/UR18: a runtime call denial is an operational failure (1);
            // exit 2 is reserved for usage errors, before any tool runs.
            die_with_code("call is not authorized; refusing to invoke the entry", 1);
        }
    }

    if let Some(e) = liquid_error {
        die(e);
    }

    // 3. front-end subprocess → a checked compile-only artifact and the
    //    adapter descriptors. The staged outputs are gone by the time this
    //    returns; only the verified bytes and hash remain.
    let (artifacts, buffers, handles, texts, scalars, cache_outcome) =
        match front_end(&austral, &modules, liquid_required, &hardening, cache_pair) {
            Ok(b) => b,
            Err(e) => die(e),
        };
    match &cache_outcome {
        cache::Outcome::Disabled => {}
        cache::Outcome::Hit(key) => {
            eprintln!("umbrella: front-end cache hit ({key}); the compiler did not run")
        }
        cache::Outcome::Miss(key) => {
            eprintln!("umbrella: front-end cache miss ({key}); stored the artifact")
        }
        cache::Outcome::Invalid(_, reason) => {
            eprintln!("umbrella: front-end cache entry refused: {reason}")
        }
    }
    let cps_bytes: usize = artifacts.iter().map(|a| a.cps.len()).sum();
    let functions: usize = artifacts.iter().map(|a| a.functions).sum();
    let cps_sha256 = frontend::digest(&artifacts);
    let module_names: Vec<&str> = artifacts
        .iter()
        .flat_map(|a| a.module_names.iter().map(String::as_str))
        .collect();
    let mut exports_by_name = std::collections::BTreeMap::new();
    for export in artifacts.iter().flat_map(|a| a.exports.iter()) {
        exports_by_name.insert(export.name.clone(), export);
    }
    let typed_exports: Vec<frontend::Export> = exports_by_name
        .values()
        .map(|export| (*export).clone())
        .collect();
    let exports: Vec<serde_json::Value> = typed_exports
        .iter()
        .map(|export| {
            serde_json::json!({
                "name": export.name,
                "params": export.params,
                "returns": export.returns,
            })
        })
        .collect();
    // The descriptor document is the contract the compiler emitted, so the
    // event carries both the digest a project can pin and each block's
    // canonical text. U10 checks the pin before any wrapper is generated.
    let descriptor_document = artifacts
        .last()
        .map(|a| a.adapters.clone())
        .unwrap_or_default();
    let descriptors: Vec<serde_json::Value> = scalars
        .iter()
        .map(|a| {
            serde_json::json!({
                "kind": "scalar",
                "abi_version": a.abi_version,
                "symbol": a.symbol,
                "descriptor": a.descriptor_text(),
            })
        })
        .chain(buffers.iter().map(|a| {
            serde_json::json!({
                "kind": "buffer",
                "abi_version": a.abi_version,
                "symbol": a.symbol,
                "descriptor": a.descriptor_text(),
            })
        }))
        .chain(handles.iter().map(|a| {
            serde_json::json!({
                "kind": "handle",
                "abi_version": a.abi_version,
                "symbol": a.symbol,
                "descriptor": a.descriptor_text(),
            })
        }))
        .chain(texts.iter().map(|a| {
            serde_json::json!({
                "kind": "text",
                "abi_version": a.abi_version,
                "symbol": a.symbol,
                "descriptor": a.canonical_text(),
            })
        }))
        .collect();
    let descriptors_sha256 = trust::sha256_bytes(descriptor_document.as_bytes());
    if let Some((doc, _)) = &planned {
        if let Err(e) = trust::verify_artifact(doc, &typed_exports, descriptor_document.as_bytes())
        {
            die(e);
        }
    }

    // U10: the pins this admitted artifact implies, written where a caller can
    // paste them into the project document. Emitted only after the check above,
    // so the record describes bytes that passed their trust gate.
    if let Some(path) = &cli.emit_trust_record {
        let record = trust::trust_record(&typed_exports, descriptor_document.as_bytes());
        let text = match serde_json::to_string_pretty(&record) {
            Ok(text) => text,
            Err(e) => die(format!("cannot render the trust record: {e}")),
        };
        if let Err(e) = std::fs::write(path, format!("{text}\n")) {
            die(format!(
                "cannot write the trust record {}: {e}",
                path.display()
            ));
        }
        eprintln!(
            "umbrella: wrote trust record for {} export(s) to {}",
            typed_exports.len(),
            path.display()
        );
    }

    // U25/D24: the canonical claim identity of the admitted bundle. It names
    // the modules' source digests, the CPS and provider identities, the feature
    // set, the grants and the export signatures, and lists the D24 fields this
    // run does not measure instead of omitting them. `avm-manifest` is the one
    // ML-DSA-65 layer, so this document is the payload an `.avm` cell carries;
    // umbrella does not sign it and says so in its `signing` object.
    if let Some(path) = &cli.emit_bundle_manifest {
        let Some((doc, _)) = &planned else {
            die(format!(
                "--emit-bundle-manifest needs a project document: the schema, profile \
                 and grants it records are part of the claim {} would pin",
                path.display()
            ));
        };
        // PKG03: record each source relative to the project document's
        // directory, so two builds of the same tree in two roots emit the same
        // claim identity instead of embedding the absolute path it was read
        // from.
        let project_path = cli
            .project
            .as_ref()
            .expect("`--emit-bundle-manifest` requires `--project`");
        let mut sources: Vec<(String, String)> = Vec::new();
        for artifact in &artifacts {
            for module in &artifact.modules {
                let digest = match trust::sha256_file(module) {
                    Ok(digest) => digest,
                    Err(e) => die(format!("cannot identify a bundle source: {e}")),
                };
                sources.push((trust::source_identity(project_path, module), digest));
            }
        }
        let grants: Vec<String> = doc.grants.iter().map(|g| g.symbol.clone()).collect();
        let facts = trust::BundleFacts {
            schema: doc.schema,
            profile: doc.profile.as_str(),
            module: &doc.module.name,
            sources: &sources,
            features: &cli.features,
            grants: &grants,
            cps_sha256: &cps_sha256,
            cps_bytes,
            provider_sha256: &artifact_identity.sha256,
            provider_needed: &artifact_identity.needed,
            scalar_abi: austral_cranelift_bridge::adapters::SCALAR_ABI_VERSION,
            descriptor_sha256: &descriptors_sha256,
            exports: &typed_exports,
        };
        let bytes = match trust::bundle_bytes(&facts) {
            Ok(bytes) => bytes,
            Err(e) => die(e),
        };
        if let Err(e) = std::fs::write(path, &bytes) {
            die(format!(
                "cannot write the bundle manifest {}: {e}",
                path.display()
            ));
        }
        if let Some(claim_path) = &cli.claim_out {
            let seed_hex = cli.claim_seed.as_deref().expect("validated by the parser");
            let seed = decode_hex32(seed_hex)
                .unwrap_or_else(|| die("`--claim-seed` is not 64 hex digits"));
            let key = avm_manifest::claim::signing_key_from_seed(&seed)
                .unwrap_or_else(|e| die(format!("bad `--claim-seed`: {e}")));
            let epoch = cli.claim_epoch.expect("validated by the parser");
            let issued = cli.claim_issued_unix.unwrap_or_else(|| {
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0)
            });
            let frame = avm_manifest::claim::sign_claim(&bytes, epoch, issued, &key);
            if let Err(e) = std::fs::write(claim_path, &frame) {
                die(format!(
                    "cannot write claim envelope {}: {e}",
                    claim_path.display()
                ));
            }
            let pubkey = avm_manifest::claim::verifying_key_bytes(&key)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>();
            eprintln!(
                "umbrella: wrote claim envelope {} (ML-DSA-65 pubkey {pubkey}, epoch {epoch}, \
                 issued {issued}, payload sha256 {})",
                claim_path.display(),
                trust::sha256_bytes(&bytes)
            );
        }
        eprintln!(
            "umbrella: wrote bundle manifest {} (sha256 {})",
            path.display(),
            trust::sha256_bytes(&bytes)
        );
    }

    // U25: umbrella builds the signed `.avm` cell itself. The front-end's CPS
    // becomes the bridge's AVCE container (`cps2cell`), then `avm-manifest`'s
    // shared cell builder lays out and signs the cell with the ML-DSA-65
    // seed. The layout and signature stay in the one shared module.
    if cli.emit_cell.is_some() || cli.emit_cells_dir.is_some() {
        let mode = if cli.emit_cell.is_some() {
            "--emit-cell"
        } else {
            "--emit-cell-dir"
        };
        let artifact = match artifacts.as_slice() {
            [only] => only,
            _ => die(format!("{mode} needs exactly one compiled CPS bundle")),
        };
        let seed_hex = cli.cell_seed.as_deref().expect("validated by the parser");
        let seed = decode_hex32(seed_hex)
            .unwrap_or_else(|| die("`--cell-seed` is not 64 hex digits"));
        // D24 artifact binding: the cell's derivation hash is the CPS bundle
        // digest recorded in the claim payload, so a deployment can bind the
        // claim to this cell's bytes. An explicit `--cell-drv` must agree.
        let drv_hex = cps_sha256.clone();
        if let Some(requested) = cli.cell_drv.as_deref() {
            if requested != drv_hex {
                die(format!(
                    "`--cell-drv {requested}` does not match the CPS bundle digest {drv_hex}: \
                     the cell's derivation hash binds it to the bundle claim"
                ));
            }
        }
        let drv = decode_hex32(&drv_hex)
            .unwrap_or_else(|| die("the CPS bundle digest is not 64 hex digits"));
        let caps: serde_json::Value = match &cli.cell_caps {
            Some(cap_path) => {
                let text = std::fs::read_to_string(cap_path).unwrap_or_else(|e| {
                    die(format!(
                        "cannot read cell capability table {}: {e}",
                        cap_path.display()
                    ))
                });
                let value: serde_json::Value = serde_json::from_str(&text)
                    .unwrap_or_else(|e| die(format!("invalid cell capability table: {e}")));
                if !(value.is_array() || value.is_object()) {
                    die("cell capability table must be a JSON array or object");
                }
                value
            }
            None => serde_json::json!([]),
        };
        let helper = resolve_cps2cell(cli.cps2cell.as_deref()).unwrap_or_else(|e| die(e));
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let work = std::env::temp_dir().join(format!(
            "umbrella-cell-{}-{nanos}",
            std::process::id()
        ));
        // EX8d: the CodeObj product is the AVCE bytes `cps2cell` emitted, not
        // the signed cell. Unchanged modules reuse their own object; only a
        // changed module (or one whose cross-module link shape changed) is
        // compiled again. A hit skips code generation only: the cell is still
        // parsed, laid out and signed below, and every host admission check
        // still runs on the result.
        struct ModuleDoc {
            name: String,
            cps: Vec<u8>,
            doc: AvceDoc,
        }
        struct Emitted {
            merged: Option<Vec<u8>>,
            split: Option<Vec<(String, Vec<u8>, [u8; 32], usize, usize, usize)>>,
            functions: usize,
            imports: usize,
            relocs: usize,
        }
        let built: Result<Emitted, String> = (|| {
            std::fs::create_dir_all(&work).map_err(|e| format!("create work dir: {e}"))?;
            let cached_or_run = |cps: &[u8], stem: &str| -> Result<Vec<u8>, String> {
                let codeobj = cache_pair
                    .and_then(|(root, _)| {
                        cache::codeobj_key(cps, &helper)
                            .ok()
                            .map(|key| (root, key))
                    });
                if let Some((root, key)) = &codeobj {
                    if let Ok(Some(bytes)) = cache::load_codeobj(root, key) {
                        return Ok(bytes);
                    }
                }
                let input = work.join(format!("{stem}.cps"));
                let output_path = work.join(format!("{stem}.avce"));
                std::fs::write(&input, cps)
                    .map_err(|e| format!("write CPS for cps2cell: {e}"))?;
                let output = Command::new(&helper)
                    .arg("--allow-all")
                    .arg(&input)
                    .arg(&output_path)
                    .output()
                    .map_err(|e| format!("cannot run cps2cell {}: {e}", helper.display()))?;
                if !output.status.success() {
                    return Err(format!(
                        "cps2cell {} failed ({}): {}",
                        helper.display(),
                        output.status,
                        String::from_utf8_lossy(&output.stderr).trim()
                    ));
                }
                let bytes = std::fs::read(&output_path)
                    .map_err(|e| format!("read AVCE produced by cps2cell: {e}"))?;
                if let Some((root, key)) = &codeobj {
                    let _ = cache::store_codeobj(root, key, &bytes);
                }
                Ok(bytes)
            };
            let mut modules: Vec<ModuleDoc> = Vec::new();
            if !artifact.module_cps.is_empty() {
                for (i, (name, chunk)) in artifact.module_cps.iter().enumerate() {
                    let bytes = cached_or_run(chunk, &format!("module{i}"))
                        .map_err(|e| format!("module {name}: {e}"))?;
                    let doc = parse_avce(&bytes)
                        .map_err(|e| format!("module {name}: {e}"))?;
                    modules.push(ModuleDoc {
                        name: name.clone(),
                        cps: chunk.clone(),
                        doc,
                    });
                }
            } else {
                let bytes = cached_or_run(&artifact.cps, "bundle")?;
                let doc = parse_avce(&bytes).map_err(|e| e.to_string())?;
                modules.push(ModuleDoc {
                    name: "bundle".to_string(),
                    cps: artifact.cps.clone(),
                    doc,
                });
            }
            let mut merged_cell: Option<Vec<u8>> = None;
            let mut functions = 0usize;
            let mut imports = 0usize;
            let mut relocs = 0usize;
            if cli.emit_cell.is_some() {
                let mut merged: Option<AvceDoc> = None;
                if !artifact.module_cps.is_empty() {
                    let arch = modules
                        .first()
                        .map(|m| m.doc.arch.clone())
                        .unwrap_or_default();
                    let mut names = std::collections::HashSet::new();
                    let mut conflict = false;
                    for m in &modules {
                        if m.doc.arch != arch {
                            conflict = true;
                        }
                        for f in &m.doc.functions {
                            if !names.insert(f.name.clone()) {
                                conflict = true;
                            }
                        }
                        for d in &m.doc.data {
                            if !names.insert(d.name.clone()) {
                                conflict = true;
                            }
                        }
                    }
                    let mut merged_imports = std::collections::BTreeSet::new();
                    for m in &modules {
                        for import in &m.doc.imports {
                            // A call to another bundle module is a local symbol
                            // in the merged cell: its relocations resolve
                            // against the merged symdefs, so it is not an
                            // external call the loader's gate should judge.
                            if !names.contains(import) {
                                merged_imports.insert(import.clone());
                            }
                        }
                    }
                    if !conflict {
                        let mut out = AvceDoc {
                            arch,
                            functions: Vec::new(),
                            data: Vec::new(),
                            imports: merged_imports.into_iter().collect(),
                        };
                        for m in &modules {
                            out.functions.extend(m.doc.functions.clone());
                            out.data.extend(m.doc.data.clone());
                        }
                        merged = Some(out);
                    }
                }
                let doc = match merged {
                    Some(doc) => doc,
                    None => {
                        let avce = cached_or_run(&artifact.cps, "bundle")?;
                        parse_avce(&avce).map_err(|e| e.to_string())?
                    }
                };
                let cell = build_cell(&BuildCell {
                    drv_hash: drv,
                    capability_table: &caps,
                    avce: &doc,
                    signing_seed: &seed,
                })
                .map_err(|e| e.to_string())?;
                functions = doc.functions.len();
                imports = doc.imports.len();
                relocs = doc.functions.iter().map(|f| f.relocs.len()).sum();
                merged_cell = Some(cell);
            }
            let mut split_cells = None;
            if cli.emit_cells_dir.is_some() {
                let mut out = Vec::with_capacity(modules.len());
                for m in &modules {
                    let module_drv = decode_hex32(&trust::sha256_bytes(&m.cps))
                        .ok_or_else(|| "module CPS digest is not 64 hex digits".to_string())?;
                    let cell = build_cell(&BuildCell {
                        drv_hash: module_drv,
                        capability_table: &caps,
                        avce: &m.doc,
                        signing_seed: &seed,
                    })
                    .map_err(|e| e.to_string())?;
                    let fns = m.doc.functions.len();
                    let imps = m.doc.imports.len();
                    let rels: usize = m.doc.functions.iter().map(|f| f.relocs.len()).sum();
                    out.push((m.name.clone(), cell, module_drv, fns, imps, rels));
                }
                split_cells = Some(out);
            }
            Ok(Emitted {
                merged: merged_cell,
                split: split_cells,
                functions,
                imports,
                relocs,
            })
        })();
        let _ = std::fs::remove_dir_all(&work);
        let emitted = built.unwrap_or_else(|e| die(format!("{mode}: {e}")));
        let key = avm_manifest::signing_key_from_seed(&seed);
        let pubkey = hex_of(&avm_manifest::verifying_key_bytes(&key));
        if let (Some(path), Some(cell)) = (&cli.emit_cell, emitted.merged) {
            if let Err(e) = std::fs::write(path, &cell) {
                die(format!("cannot write cell {}: {e}", path.display()));
            }
            eprintln!(
                "umbrella: wrote cell {} ({} bytes, {} function(s), {} import(s), \
                 {} relocation(s), drv {}, ML-DSA-65 pubkey {pubkey})",
                path.display(),
                cell.len(),
                emitted.functions,
                emitted.imports,
                emitted.relocs,
                drv_hex
            );
        }
        if let (Some(dir), Some(cells)) = (&cli.emit_cells_dir, emitted.split) {
            if let Err(e) = std::fs::create_dir_all(dir) {
                die(format!("cannot create cell directory {}: {e}", dir.display()));
            }
            let owner_index = cells.len().saturating_sub(1);
            let mut entries = Vec::with_capacity(cells.len());
            for (i, (name, bytes, module_drv, fns, imps, rels)) in cells.iter().enumerate() {
                let file = format!("{i:02}-{}.avm", cell_file_slug(name));
                let out_path = dir.join(&file);
                if let Err(e) = std::fs::write(&out_path, bytes) {
                    die(format!("cannot write cell {}: {e}", out_path.display()));
                }
                let role = if i == owner_index { "owner" } else { "provider" };
                entries.push(serde_json::json!({
                    "module": name,
                    "file": file,
                    "role": role,
                    "drv_hash": hex_of(module_drv),
                    "bytes": bytes.len(),
                    "functions": fns,
                    "imports": imps,
                    "relocs": rels,
                }));
                eprintln!(
                    "umbrella: wrote cell {} ({} bytes, {} function(s), {} import(s), \
                     {rels} relocation(s), drv {}, ML-DSA-65 pubkey {pubkey})",
                    out_path.display(),
                    bytes.len(),
                    fns,
                    imps,
                    hex_of(module_drv)
                );
            }
            let manifest = serde_json::json!({
                "schema": "umbrella.cells/1",
                "bundle_drv": drv_hex,
                "cells": entries,
            });
            let manifest_path = dir.join("cells.json");
            let mut text = serde_json::to_string_pretty(&manifest)
                .unwrap_or_else(|e| die(format!("serialize cells manifest: {e}")));
            text.push('\n');
            if let Err(e) = std::fs::write(&manifest_path, text) {
                die(format!(
                    "cannot write cell manifest {}: {e}",
                    manifest_path.display()
                ));
            }
            let owner = &cells[owner_index].0;
            eprintln!(
                "umbrella: wrote cell manifest {} ({} cell(s), owner {owner}, ML-DSA-65 pubkey {pubkey})",
                manifest_path.display(),
                cells.len()
            );
        }
    }

    // 2b. The typed contract is admitted above, so only now may the provider be
    //     mapped: its initializer must not run for a contract the project has
    //     not approved. `ProviderSet` is retained to the end of `main`: the JIT
    //     bakes the registered addresses into code, so the mapping must outlive
    //     execution.
    let mut _provider: Option<provider::ProviderSet> = None;
    if !cli.supervised {
        if let Some((providers, declared)) = admission {
            let admitted_path = providers[0].path().to_path_buf();
            match provider::ProviderSet::load_pinned(providers, &declared) {
                Ok(set) => {
                    let names: Vec<&str> = set.exports().iter().map(|(n, _)| n.as_str()).collect();
                    eprintln!(
                        "umbrella: admitted provider {} with {} declared export(s): {} \
                         (mapped through {} held descriptor(s))",
                        admitted_path.display(),
                        names.len(),
                        names.join(", "),
                        set.descriptors()
                    );
                    _provider = Some(set);
                }
                Err(e) => die(e),
            }
        }
    }
    event(serde_json::json!({
        "event": "artifact",
        // U25: the provider's identity, not just its path: the digest a
        // project can pin and the native libraries it declares.
        "provider": {
            "path": cdylib.display().to_string(),
            "sha256": artifact_identity.sha256,
            "needed": artifact_identity.needed,
        },
        "modules": artifacts.iter().map(|a| a.modules.iter().map(|p| p.display().to_string()).collect::<Vec<_>>()).collect::<Vec<_>>(),
        "module_names": module_names,
        "exports": exports,
        "adapters": descriptors,
        "adapters_sha256": descriptors_sha256,
        "functions": functions,
        "cache": cache_outcome.label(),
        "cache_key": cache_outcome.key(),
        "cps_bytes": cps_bytes,
        "cps_sha256": cps_sha256,
        "liquid": match artifacts.first().map(|a| a.liquid) {
            Some(frontend::Liquid::Required) => "required",
            _ => "optional",
        },
    }));
    eprintln!(
        "umbrella: front-end emitted {} module(s), {functions} function(s), \
         {cps_bytes} bytes of CPS (sha256 {cps_sha256})",
        artifacts.len()
    );
    let cps_binaries: Vec<Vec<u8>> = artifacts.into_iter().map(|a| a.cps).collect();

    // 3.5. The wrappers the descriptors ask for. Empty is a real answer: every
    //      call in the module was word-native and needs no mediation. Buffer
    //      adapters are rendered into the same crate as the scalar ones — the
    //      JIT resolves `<name>__adapter` whichever block produced it.
    let adapters: Vec<interface::GeneratedAdapter<'_>> = scalars
        .iter()
        .map(interface::GeneratedAdapter::Scalar)
        .chain(buffers.iter().map(interface::GeneratedAdapter::Buffer))
        .chain(handles.iter().map(interface::GeneratedAdapter::Handle))
        .chain(texts.iter().map(interface::GeneratedAdapter::Text))
        .collect();
    let mut worker_adapter: Option<(PathBuf, Vec<String>)> = None;
    if adapters.is_empty() {
        eprintln!("umbrella: the module needs no adapters");
    } else {
        let names: Vec<&str> = adapters.iter().map(|a| a.symbol()).collect();
        match build_adapters(&adapters, &pinned_provider, cache_pair, !cli.supervised) {
            Ok((path, exports)) if cli.supervised => {
                eprintln!(
                    "umbrella: built {} adapter wrapper(s) ({}) at {}; the supervised worker \
                     maps them and binds their exports by address",
                    adapters.len(),
                    names.join(", "),
                    path.display()
                );
                worker_adapter = Some((path, exports));
            }
            Ok((path, _)) => eprintln!(
                "umbrella: built and loaded {} adapter wrapper(s) ({}) from {}",
                adapters.len(),
                names.join(", "),
                path.display()
            ),
            Err(e) => die(e),
        }
    }

    // 4. in-process gate + compile + execute. U09: every run is bound to one
    //    immutable instance whose own policy snapshot is the authority; the
    //    global manifest install above remains for legacy callers and capstd.
    //    U08/U22: a project document is a policy source too, so its `grants`
    //    are the call authority rather than `deny all`. Without this a
    //    `--project` run could not execute any gated `rs_*` call even though
    //    `preflight` and `provider_exports` had already read those same grants.
    let policy = match (&planned, cli.manifest.as_ref()) {
        (Some((doc, _)), None) => match project_auth_engine(doc) {
            Ok(engine) => engine,
            Err(e) => die(format!("project grants: {e}")),
        },
        (_, manifest) => match install_auth(manifest) {
            Ok(Some(policy)) => policy,
            Ok(None) => auth::ManifestAuthEngine::new(),
            Err(e) => die(e),
        },
    };
    let module_name = planned
        .as_ref()
        .map(|(doc, _)| doc.module.name.clone())
        .or_else(|| policy.primary_principal().map(str::to_string))
        .unwrap_or_else(|| "anon".to_string());
    let node = planned
        .as_ref()
        .and_then(|(doc, _)| doc.capabilities.as_ref())
        .and_then(|caps| caps.peers.first().cloned());
    let user = planned
        .as_ref()
        .and_then(|(doc, _)| doc.identity.as_ref())
        .map(|identity| identity.user.clone());
    let instance = auth::bind_instance_with_identity(module_name, false, user, node, policy);
    let _scope = auth::enter_caller(&instance);
    // Every module but the entry one is compiled for its definitions only; the
    // entry binary is compiled last through the strict entry path. They share
    // the process-global JIT module, so cross-module calls resolve by name.
    let (entry_cps, dependencies) = match cps_binaries.split_last() {
        Some((entry, rest)) => (entry, rest),
        None => die("the front-end emitted no CPS".to_string()),
    };
    // U23: a supervised run hands the worker everything the generation needs to
    // run under this document: its grants, its provider and its capabilities.
    // U17's `--emit-cps-bundle` lowers every source module into the one CPS
    // generation, so a multi-module run is still one generation for the worker.
    if cli.supervised {
        let deadline = std::time::Duration::from_millis(cli.deadline_ms.unwrap_or(5000));
        let memory_bytes = cli
            .worker_memory_mb
            .map(|mb| mb.saturating_mul(1024 * 1024));
        let memory = match memory_bytes {
            Some(bytes) => format!(", memory {} MiB", bytes / (1024 * 1024)),
            None => String::new(),
        };
        match &planned {
            Some((doc, _)) => eprintln!(
                "umbrella: entry `{}` runs in a supervised worker for module `{}` \
                 (deadline {deadline:?}{memory})",
                cli.entry, doc.module.name
            ),
            None => eprintln!(
                "umbrella: entry `{}` runs in a supervised worker (deadline {deadline:?}{memory})",
                cli.entry
            ),
        }
        let result = match run_supervised(
            entry_cps,
            &cli.entry,
            deadline,
            memory_bytes,
            cli.manifest.as_ref(),
            cli.project.as_ref(),
            supervised_provider.as_ref(),
            supervised_provider_sha.as_deref(),
            worker_adapter.as_ref(),
        ) {
            Ok(result) => result,
            Err(e) => die(e),
        };
        report_result(result, cli.expect);
        return;
    }
    for cps in dependencies {
        if let Err(e) = jit_compile_module(cps) {
            die(e);
        }
    }
    if !dependencies.is_empty() {
        eprintln!(
            "umbrella: compiled {} dependency module(s) into the JIT",
            dependencies.len()
        );
    }
    let f = match jit_compile(entry_cps, &cli.entry) {
        Ok(p) => p,
        Err(e) => die(e),
    };
    eprintln!("umbrella: entry `{}` compiled, executing", cli.entry);
    // D09: capabilities are constructed from the document, not from the shell's
    // ambient access. A relative `state_dir` is resolved against the project
    // document's own directory, so a checkout with a different layout cannot
    // silently root the instance somewhere else.
    if let Some((doc, _)) = &planned {
        if let Some(caps) = &doc.capabilities {
            let project_dir = cli
                .project
                .as_ref()
                .and_then(|p| p.parent())
                .unwrap_or_else(|| std::path::Path::new("."));
            match project::install_capabilities(
                &doc.module.name,
                caps,
                project_dir,
                instance.instance,
            ) {
                Ok(report) => eprintln!("{report}"),
                Err(e) => die(e),
            }
            // The compiled entry runs inside this identity, so every gated
            // call and every capability verb is attributed to *this*
            // instance rather than to whatever loaded last. The caller
            // scope was entered before compilation; it is still active.
            report_result(run_entry(f), cli.expect);
            return;
        }
    }
    report_result(run_entry(f), cli.expect);
}

#[cfg(test)]
mod entry_tests {
    use super::*;

    fn entry_ptr(f: fn() -> i64) -> *const c_void {
        f as *const () as *const c_void
    }

    /// UR17: a panicking helper must become an error, never the sentinel printed
    /// as `RESULT -9223372036854775808`.
    #[test]
    fn panicking_entry_is_an_error_not_a_result() {
        fn panicky() -> i64 {
            panic!("UR17_TEST_MARKER");
        }
        let err = run_entry_checked(entry_ptr(panicky)).expect_err("a panic must not be a result");
        assert!(err.contains("panicked"), "unexpected error text: {err}");
    }

    /// A relative `--cratedir` is resolved before the build: `cargo metadata`
    /// reports absolute manifest paths, so an unresolved relative path would
    /// never match the selected package's directory.
    #[test]
    fn a_relative_crate_dir_is_resolved_before_cargo_sees_it() {
        let cwd = std::env::current_dir().expect("cwd");
        let dir = cwd.join(format!(
            "target/umbrella-cratedir-test-{}",
            std::process::id()
        ));
        let crate_dir = dir.join("provider");
        std::fs::create_dir_all(&crate_dir).expect("scratch crate dir");
        let relative = crate_dir
            .strip_prefix(&cwd)
            .expect("under cwd")
            .to_path_buf();

        let mut cli = umbrella::cli::Cli::default();
        cli.crate_dir = Some(relative);
        let resolved = with_defaults(cli).crate_dir.expect("resolved crate dir");
        assert_eq!(
            resolved,
            std::fs::canonicalize(&crate_dir).expect("canonical")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The acceptance's other half: an `i64::MIN` domain value leaves the error
    /// channel clear, so it stays distinguishable from `JIT_PANIC`.
    #[test]
    fn i64_min_domain_value_is_not_a_panic() {
        fn returns_min() -> i64 {
            i64::MIN
        }
        assert_eq!(run_entry_checked(entry_ptr(returns_min)), Ok(i64::MIN));
    }
}
