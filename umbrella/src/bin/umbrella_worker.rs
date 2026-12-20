// U23's worker process: one instance, at most one loaded native generation,
// and one frame loop.
//
// The executable half of the IPC contract in `umbrella/src/worker.rs`. It
// compiles its generation once at startup, before the first frame, so a
// request never loads native code; the handler only invokes the pointer the
// load produced. That is the containment U23 asks for: one loaded generation
// per worker, and the generation's global JIT/auth/symbol state dies with the
// process.
//
// Without `--cps`, the worker serves `status`/`echo:` only (the frame loop is
// still measured through this binary). With `--cps <file> --entry <name>`, it
// additionally serves `invoke`, which runs the entry as `fn() -> i64`.
//
// `--manifest <file>` installs the same grant document the driver read, so a
// mediated call is decided by the manifest inside the worker rather than by an
// absent engine (which denies). `--adapter <cdylib>` is repeatable and is mapped
// before the generation, because the generation's imports resolve against the
// symbols the mapping publishes.
//
// usage: umbrella_worker --instance <u64> [--os-sandbox] [--manifest <file>] \
//        [--adapter <cdylib>]… [--cps <file> --entry <name>]

use std::ffi::{c_void, CStr};
use std::io::Write;

use austral_cranelift_bridge::{
    cranelift_clear_error, cranelift_last_error, execute_function, compile_entry_i64, JIT_PANIC,
};
use umbrella::worker::{cps_fingerprint, generation_identity, serve, ENTERED_MARKER};

struct Options {
    instance: u64,
    cps: Option<String>,
    entry: Option<String>,
    /// Each mapped library and the exports to bind from it by exact address.
    /// `--adapter` pushes an entry; a following `--adapter-exports` fills it in.
    adapters: Vec<(String, Vec<String>)>,
    manifest: Option<String>,
    /// The project document the run must execute under. Loading it here rebuilds
    /// the same grants and capability set rather than trusting a summary.
    project: Option<String>,
    /// The admitted provider library. The exports to bind come from the project
    /// document's grants, not from a caller-supplied list.
    provider: Option<String>,
    /// U26: re-exec this worker under the OS sandbox profile before loading
    /// anything. The outer process only waits and propagates the child's exit.
    os_sandbox: bool,
    /// Optional hypervisor launcher: re-exec this worker through it before
    /// mapping or compiling anything (`--vm-sandbox WRAPPER`).
    vm_sandbox: Option<String>,
}

fn parse_options() -> Result<Options, String> {
    let mut args = std::env::args().skip(1);
    let mut instance = None;
    let mut cps = None;
    let mut entry = None;
    let mut adapters = Vec::new();
    let mut manifest = None;
    let mut project = None;
    let mut provider = None;
    let mut os_sandbox = false;
    let mut vm_sandbox = None;
    while let Some(arg) = args.next() {
        let mut take = |what: &str| args.next().ok_or(format!("{what} needs a value"));
        match arg.as_str() {
            "--instance" => {
                let value = take("--instance")?;
                instance = Some(
                    value
                        .parse::<u64>()
                        .map_err(|_| format!("--instance `{value}` is not a u64"))?,
                );
            }
            "--cps" => cps = Some(take("--cps")?),
            "--entry" => entry = Some(take("--entry")?),
            // Repeatable: every adapter is mapped before the generation is
            // loaded, so the initializer's scope covers the JIT's symbols.
            "--adapter" => adapters.push((take("--adapter")?, Vec::new())),
            // Applies to the preceding `--adapter`: those symbols are resolved
            // from that image and registered by address, so the JIT cannot bind
            // them to a same-named export some other mapped library publishes.
            "--adapter-exports" => {
                let value = take("--adapter-exports")?;
                let Some((_, exports)) = adapters.last_mut() else {
                    return Err("--adapter-exports needs a preceding --adapter".to_string());
                };
                let parsed: Vec<String> = value
                    .split(',')
                    .map(str::trim)
                    .map(str::to_string)
                    .collect();
                if parsed.iter().any(String::is_empty) {
                    return Err(format!("--adapter-exports `{value}` names an empty symbol"));
                }
                *exports = parsed;
            }
            "--manifest" => manifest = Some(take("--manifest")?),
            "--project" => project = Some(take("--project")?),
            "--provider" => provider = Some(take("--provider")?),
            "--os-sandbox" => os_sandbox = true,
            "--vm-sandbox" => vm_sandbox = Some(take("--vm-sandbox")?),
            other => return Err(format!("unknown argument `{other}`")),
        }
    }
    let instance = instance.ok_or_else(|| {
        "usage: umbrella_worker --instance <u64> [--os-sandbox] [--manifest <file>] \
         [--project <document> [--provider <cdylib>]] \
         [--adapter <cdylib> [--adapter-exports <a,b,…>]]… \
         [--cps <file> --entry <name>] [--vm-sandbox <launcher>]"
            .to_string()
    })?;
    match (&cps, &entry) {
        (Some(_), Some(_)) | (None, None) => {}
        _ => return Err("--cps and --entry must be given together".to_string()),
    }
    Ok(Options {
        instance,
        cps,
        entry,
        adapters,
        manifest,
        project,
        provider,
        os_sandbox,
        vm_sandbox,
    })
}

fn repeated(args: &[String], name: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == format!("--{name}") && i + 1 < args.len() {
            out.push(args[i + 1].clone());
            i += 2;
        } else {
            i += 1;
        }
    }
    out
}

fn optional(args: &[String], name: &str) -> Option<String> {
    repeated(args, name).into_iter().next()
}

fn push_dir(list: &mut Vec<std::path::PathBuf>, path: std::path::PathBuf) {
    let resolved = std::fs::canonicalize(&path).unwrap_or(path);
    if !list.contains(&resolved) {
        list.push(resolved);
    }
}

fn rights_may_write(rights: &str) -> Result<bool, String> {
    use austral_cranelift_bridge::capstd_mod::caps::FsRights;
    let parsed = FsRights::parse(rights).map_err(|e| format!("capability rights {rights:?}: {e}"))?;
    Ok(parsed.contains(FsRights::WRITE)
        || parsed.contains(FsRights::CREATE)
        || parsed.contains(FsRights::DELETE)
        || parsed.contains(FsRights::RENAME))
}

/// Build the defense-in-depth OS profile from the same arguments the worker
/// will use. The project document's capability roots become the only writable
/// directories that are not runtime files; network authority keeps the host
/// namespace only when the document actually grants an endpoint list.
fn os_sandbox_profile(
    args: &[String],
) -> Result<austral_cranelift_bridge::sandbox::SandboxProfile, String> {
    let mut writable = Vec::new();
    let mut readable = Vec::new();
    for dir in [
        "/lib",
        "/lib64",
        "/usr/lib",
        "/usr/lib64",
        "/bin",
        "/usr/bin",
        "/sbin",
        "/usr/sbin",
        "/etc",
        "/nix/store",
        "/run/current-system",
        "/proc",
        "/dev",
    ] {
        push_dir(&mut readable, std::path::PathBuf::from(dir));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Ok(real) = std::fs::canonicalize(&exe) {
            if let Some(parent) = real.parent() {
                push_dir(&mut readable, parent.to_path_buf());
            }
        }
    }
    for name in ["cps", "manifest", "provider", "adapter"] {
        for value in repeated(args, name) {
            let path = std::path::Path::new(&value);
            if let Some(parent) = path.parent() {
                if !parent.as_os_str().is_empty() {
                    push_dir(&mut readable, parent.to_path_buf());
                }
            }
        }
    }
    let mut share_network = false;
    if let Some(path) = optional(args, "project") {
        let path = std::path::Path::new(&path);
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                push_dir(&mut readable, parent.to_path_buf());
            }
        }
        let doc = umbrella::project::load(path)?;
        let project_dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("."));
        if let Some(caps) = &doc.capabilities {
            let state_dir = if caps.state_dir.is_absolute() {
                caps.state_dir.clone()
            } else {
                project_dir.join(&caps.state_dir)
            };
            let _ = std::fs::create_dir_all(&state_dir);
            let state_rights = caps.state_rights()?;
            let state_writes = state_rights.contains(
                austral_cranelift_bridge::capstd_mod::caps::FsRights::WRITE,
            ) || state_rights.contains(
                austral_cranelift_bridge::capstd_mod::caps::FsRights::CREATE,
            ) || state_rights.contains(
                austral_cranelift_bridge::capstd_mod::caps::FsRights::DELETE,
            ) || state_rights.contains(
                austral_cranelift_bridge::capstd_mod::caps::FsRights::RENAME,
            );
            if state_writes {
                push_dir(&mut writable, state_dir.clone());
            } else {
                push_dir(&mut readable, state_dir.clone());
            }
            for root in &caps.roots {
                let root_path = state_dir.join(&root.path);
                let _ = std::fs::create_dir_all(&root_path);
                if rights_may_write(&root.rights)? {
                    push_dir(&mut writable, root_path);
                } else {
                    push_dir(&mut readable, root_path);
                }
            }
            if let Some(net) = &caps.network {
                share_network = true;
                for file in [&net.ca, &net.client_cert, &net.client_key]
                    .into_iter()
                    .flatten()
                {
                    let file = if file.is_absolute() {
                        file.clone()
                    } else {
                        project_dir.join(file)
                    };
                    if let Some(parent) = file.parent() {
                        push_dir(&mut readable, parent.to_path_buf());
                    }
                }
            }
        }
    }
    Ok(austral_cranelift_bridge::sandbox::SandboxProfile {
        writable_dirs: writable,
        readable_dirs: readable,
        memory_max_bytes: None,
        share_network,
    })
}

fn run_os_sandboxed(args: &[String]) -> Result<(), String> {
    if !austral_cranelift_bridge::sandbox::supported() {
        return Err(
            "--os-sandbox needs unprivileged user namespaces with their capabilities and Landlock, which this host refuses"
                .into(),
        );
    }
    let exe = std::env::current_exe()
        .map_err(|e| format!("--os-sandbox cannot resolve the worker path: {e}"))?;
    let mut profile = os_sandbox_profile(args)?;
    // The worker maps borrowed provider descriptors through short-lived files
    // under `std::env::temp_dir()`. Give it a private scratch directory the
    // sandbox allows writing, and remove it when the child exits.
    let scratch = std::env::temp_dir().join(format!(
        "umbrella-worker-sandbox-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch)
        .map_err(|e| format!("cannot create sandbox scratch {}: {e}", scratch.display()))?;
    push_dir(&mut profile.writable_dirs, scratch.clone());
    push_dir(&mut profile.readable_dirs, scratch.clone());
    let mut command = austral_cranelift_bridge::sandbox::sandboxed_command_with_io(&exe, &profile);
    command.args(args);
    command.env("AVM_UMBRELLA_WORKER_OS_SANDBOX_ACTIVE", "1");
    command.env("TMPDIR", &scratch);
    let status_result = command.status();
    let _ = std::fs::remove_dir_all(&scratch);
    let status = status_result
        .map_err(|e| format!("cannot start the OS-sandboxed worker: {e}"))?;
    use std::os::unix::process::ExitStatusExt;
    match status.code() {
        Some(0) => Ok(()),
        Some(code) => Err(format!("the OS-sandboxed worker exited with status {code}")),
        None => Err(format!(
            "the OS-sandboxed worker was killed by signal {}",
            status.signal().unwrap_or(0)
        )),
    }
}

/// Re-exec this worker through the operator-supplied hypervisor launcher,
/// removing the `--vm-sandbox WRAPPER` pair from the forwarded arguments and
/// marking the child as VM-confined so it does not wrap itself again. The
/// launcher receives `<WRAPPER> <worker-exe> [worker args...]` with descriptors
/// 0..2 preserved; a missing or failing launcher is an error, never an
/// unconfined fallback.
fn run_vm_sandboxed(wrapper: &str) -> Result<(), String> {
    let exe = std::env::current_exe()
        .map_err(|e| format!("--vm-sandbox cannot resolve the worker path: {e}"))?;
    let mut command = std::process::Command::new(wrapper);
    command.arg(&exe);
    let mut iter = std::env::args().skip(1);
    while let Some(arg) = iter.next() {
        if arg == "--vm-sandbox" {
            let _ = iter.next();
            continue;
        }
        command.arg(arg);
    }
    command.env("AVM_VM_SANDBOX_ACTIVE", "1");
    let status = command.status().map_err(|e| {
        format!("--vm-sandbox cannot start the hypervisor wrapper '{wrapper}': {e}")
    })?;
    use std::os::unix::process::ExitStatusExt;
    match status.code() {
        Some(0) => Ok(()),
        Some(code) => Err(format!(
            "--vm-sandbox: the wrapped worker exited with status {code}"
        )),
        None => Err(format!(
            "--vm-sandbox: the wrapped worker was killed by signal {}",
            status.signal().unwrap_or(0)
        )),
    }
}

/// Install the driver's grant document in this process, before any generation
/// is compiled. Without it the worker's engine is [`DenyAll`], so a mediated
/// call would fail here even though the driver's own preflight authorized it —
/// the manifest is the authority, not a hint from the parent.
fn load_manifest(path: &str) -> Result<austral_cranelift_bridge::auth::ManifestAuthEngine, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("reading manifest {path}: {e}"))?;
    let text = std::str::from_utf8(&bytes)
        .map_err(|e| format!("manifest {path} is not UTF-8: {e}"))?;
    // Parsed here as well as installed globally: a project document binds its own
    // instance from the same engine value the gate uses, so the two cannot drift.
    let engine = austral_cranelift_bridge::auth::ManifestAuthEngine::from_toml_str(text)
        .map_err(|e| format!("manifest auth error for {path}: {e}"))?;
    let rc = unsafe {
        austral_cranelift_bridge::auth::safestos_load_auth_manifest(bytes.as_ptr(), bytes.len())
    };
    if rc == 1 {
        Ok(engine)
    } else {
        Err(format!("the manifest loader rejected {path}"))
    }
}

/// Map an adapter cdylib into the worker before it loads its generation.
///
/// `RTLD_NOW|RTLD_GLOBAL` is the driver's no-document mapping, so the JIT's
/// global resolver sees the same symbols it would in-process. The handles are
/// held for the process's life: the loaded generation calls into them.
fn load_adapters(
    adapters: &[(String, Vec<String>)],
) -> Result<(Vec<std::ptr::NonNull<c_void>>, Vec<String>), String> {
    let mut handles = Vec::with_capacity(adapters.len());
    let mut digests = Vec::with_capacity(adapters.len());
    for (path, exports) in adapters {
        let handle = umbrella::policy::dlopen(std::path::Path::new(path))
            .map_err(|e| format!("mapping adapter {path}: {e}"))?;
        // Registration, not just mapping: an export another mapped library also
        // publishes must not answer this generation's import instead.
        if !exports.is_empty() {
            umbrella::adapters::register_exports(handle.as_ptr(), path, exports)?;
        }
        // The digest is part of the generation identity, so a swapped adapter
        // is a different identity and an `invoke-if` for the old one refuses.
        let digest = umbrella::trust::sha256_file(std::path::Path::new(path))
            .map_err(|e| format!("hashing adapter {path}: {e}"))?;
        digests.push(digest);
        handles.push(handle);
    }
    Ok((handles, digests))
}

/// Compile the generation once. `null` means the load failed and its reason is
/// on the bridge's error channel, which the caller prints before exiting. The
/// digest is the bridge's own sha256 of the bytes it compiled, so the parent can
/// confirm which generation this worker is running without hashing the file
/// itself (the identity is what makes a swap a *new process*, not a reload).
fn load_generation(cps_path: &str, entry: &str) -> Result<(*const c_void, String), String> {
    let bytes = std::fs::read(cps_path).map_err(|e| format!("read {cps_path}: {e}"))?;
    let ptr = compile_entry_i64(bytes.as_ptr(), bytes.len(), entry.as_ptr(), entry.len(), 0);
    if ptr.is_null() {
        let reason = unsafe { CStr::from_ptr(cranelift_last_error()) }
            .to_string_lossy()
            .into_owned();
        return Err(format!("loading {cps_path}: {reason}"));
    }
    Ok((ptr, cps_fingerprint(&bytes)))
}

/// UR17's rule, in the worker: a panic sentinel carrying an error message is a
/// failure, a genuine `i64::MIN` domain result is not. The slot is cleared
/// first so the two stay distinguishable.
fn execute(pointer: *const c_void) -> Result<i64, String> {
    // The parent's before/after-effect boundary: written and flushed before
    // any native code runs, so a call that faults after this line may have
    // applied an effect. stderr is unbuffered here by construction (one line
    // followed by a flush), because a fault would otherwise discard it.
    {
        let mut stderr = std::io::stderr().lock();
        let _ = stderr.write_all(ENTERED_MARKER.as_bytes());
        let _ = stderr.write_all(b"\n");
        let _ = stderr.flush();
    }
    cranelift_clear_error();
    let result = execute_function(pointer);
    if result == JIT_PANIC && !cranelift_last_error().is_null() {
        let reason = unsafe { CStr::from_ptr(cranelift_last_error()) }
            .to_string_lossy()
            .into_owned();
        return Err(reason);
    }
    Ok(result)
}

fn main() {
    let options = match parse_options() {
        Ok(options) => options,
        Err(e) => {
            eprintln!("umbrella_worker: {e}");
            std::process::exit(2);
        }
    };
    // Confinement before anything else: a worker asked to run in a VM must
    // re-exec through the launcher before it maps or compiles any native code.
    if let Some(wrapper) = &options.vm_sandbox {
        if std::env::var("AVM_VM_SANDBOX_ACTIVE").ok().as_deref() != Some("1") {
            if let Err(e) = run_vm_sandboxed(wrapper) {
                eprintln!("umbrella_worker: {e}");
                std::process::exit(1);
            }
            return;
        }
    }
    let sandbox_active = std::env::var_os("AVM_UMBRELLA_WORKER_OS_SANDBOX_ACTIVE").is_some();
    if options.os_sandbox && !sandbox_active {
        let args: Vec<String> = std::env::args().skip(1).collect();
        if let Err(e) = run_os_sandboxed(&args) {
            eprintln!("umbrella_worker: {e}");
            std::process::exit(1);
        }
        return;
    }
    if options.os_sandbox {
        eprintln!("umbrella_worker: sandbox=os");
    }
    // Authority first: a manifest that cannot be installed is a failure before
    // anything is mapped or compiled.
    let manifest_engine = match &options.manifest {
        Some(path) => match load_manifest(path) {
            Ok(engine) => Some(engine),
            Err(e) => {
                eprintln!("umbrella_worker: {e}");
                std::process::exit(1);
            }
        },
        None => None,
    };
    // The project's instance and capability set are built here, before anything
    // native is mapped, from the same document the driver preflighted. The
    // caller scope is held for the process's life, so every gated call is
    // attributed to this instance.
    let mut _project_scope = None;
    let mut project_doc = None;
    if let Some(path) = &options.project {
        let doc = match umbrella::project::load(std::path::Path::new(path)) {
            Ok(doc) => doc,
            Err(e) => {
                eprintln!("umbrella_worker: {e}");
                std::process::exit(1);
            }
        };
        let policy = match &manifest_engine {
            Some(engine) => engine.clone(),
            None => match umbrella::project::auth_engine(&doc) {
                Ok(engine) => engine,
                Err(e) => {
                    eprintln!("umbrella_worker: project grants: {e}");
                    std::process::exit(1);
                }
            },
        };
        let (context, scope) = umbrella::project::bind_instance(&doc, policy);
        if let Some(caps) = &doc.capabilities {
            let project_dir = std::path::Path::new(path)
                .parent()
                .unwrap_or_else(|| std::path::Path::new("."));
            match umbrella::project::install_capabilities(
                &doc.module.name,
                caps,
                project_dir,
                context.instance,
            ) {
                Ok(report) => eprintln!("{report}"),
                Err(e) => {
                    eprintln!("umbrella_worker: {e}");
                    std::process::exit(1);
                }
            }
        }
        _project_scope = Some(scope);
        project_doc = Some(doc);
    }
    // The provider is admitted by name: mapped locally and exactly the exports
    // the document's grants declare. A document that grants no provider call
    // maps the library without binding a name, so a trusted pin list never
    // becomes the binding source.
    let mut provider_sha = None;
    let _provider = match (&options.provider, &project_doc) {
        (Some(path), Some(doc)) => {
            let library = std::path::PathBuf::from(path);
            let available = match umbrella::trust::exports(&library) {
                Ok(exports) => exports,
                Err(e) => {
                    eprintln!("umbrella_worker: {e}");
                    std::process::exit(1);
                }
            };
            let declared = umbrella::project::declared_provider_abi(doc, &available);
            // Open the image the worker is handed once and map *that*
            // descriptor: the driver's pin ends at the path it passes, so this
            // process must not re-open the name between checking it and using
            // it.
            let image = match umbrella::elf::PinnedImage::open(&library, None) {
                Ok(image) => image,
                Err(e) => {
                    eprintln!("umbrella_worker: {e}");
                    std::process::exit(1);
                }
            };
            provider_sha = Some(image.sha256().to_string());
            let loaded = if declared.is_empty() {
                umbrella::provider::ProviderSet::map_only_pinned(vec![image])
            } else {
                umbrella::provider::ProviderSet::load_pinned(vec![image], &declared)
            };
            match loaded {
                Ok(set) => {
                    eprintln!(
                        "umbrella_worker: admitted provider {path} with {} declared export(s) \
                         (mapped through {} held descriptor(s))",
                        set.exports().len(),
                        set.descriptors()
                    );
                    Some(set)
                }
                Err(e) => {
                    eprintln!("umbrella_worker: {e}");
                    std::process::exit(1);
                }
            }
        }
        (Some(_), None) => {
            eprintln!(
                "umbrella_worker: --provider needs --project, whose grants declare the ABI \
                 to bind"
            );
            std::process::exit(1);
        }
        (None, _) => None,
    };
    // Adapters next: an initializer that blocks must hang before a generation
    // exists, so the parent reads the failure as "no effect yet".
    let (_adapters, adapter_shas) = match load_adapters(&options.adapters) {
        Ok(loaded) => loaded,
        Err(e) => {
            eprintln!("umbrella_worker: {e}");
            std::process::exit(1);
        }
    };
    let generation = match (&options.cps, &options.entry) {
        (Some(cps), Some(entry)) => match load_generation(cps, entry) {
            Ok((pointer, digest)) => Some((pointer, digest)),
            Err(e) => {
                eprintln!("umbrella_worker: {e}");
                std::process::exit(1);
            }
        },
        _ => None,
    };
    // The full identity of what this worker runs: entry, CPS digest, provider
    // digest and every adapter's digest. `generation` reports it and `invoke-if`
    // compares it, so a caller decides whether to run from what was loaded.
    let identity: Option<String> = match (&generation, &options.entry) {
        (Some((_, digest)), Some(entry)) => Some(generation_identity(
            entry,
            digest,
            provider_sha.as_deref(),
            &adapter_shas,
        )),
        _ => None,
    };

    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let handler = |payload: &[u8]| -> Result<Vec<u8>, String> {
        match payload {
            b"status" => Ok(b"ok".to_vec()),
            b"invoke" => match &generation {
                Some((pointer, _)) => Ok(execute(*pointer)?.to_string().into_bytes()),
                None => Err("no generation loaded (start with --cps and --entry)".to_string()),
            },
            // The identity of what this worker runs: a caller compares it
            // against the artifact it asked for, which is how a swap is
            // observed (a different process, a different digest).
            b"generation" => Ok(identity
                .as_deref()
                .map(str::as_bytes)
                .unwrap_or(b"none")
                .to_vec()),
            // Run only when the caller's admitted identity is exactly what this
            // worker loaded. A mismatch refuses before `execute`, so the
            // entered-generation marker stays absent.
            rest if rest.starts_with(b"invoke-if ") => {
                let requested = &rest[b"invoke-if ".len()..];
                match (&generation, &identity) {
                    (Some((pointer, _)), Some(loaded)) => {
                        if requested == loaded.as_bytes() {
                            Ok(execute(*pointer)?.to_string().into_bytes())
                        } else {
                            Err(format!(
                                "generation identity mismatch: requested `{}`, loaded `{}`",
                                String::from_utf8_lossy(requested),
                                loaded
                            ))
                        }
                    }
                    _ => Err("no generation loaded (start with --cps and --entry)".to_string()),
                }
            }
            rest => match rest.strip_prefix(b"echo:") {
                Some(rest) => Ok(rest.to_vec()),
                None => Err(
                    "worker serves `status`, `invoke`, `generation`, `invoke-if <identity>` \
                     and `echo:<bytes>`"
                        .to_string(),
                ),
            },
        }
    };
    if let Err(e) = serve(stdin.lock(), stdout.lock(), options.instance, handler) {
        eprintln!("umbrella_worker: {e}");
        std::process::exit(1);
    }
    // A clean EOF is the parent's shutdown: exit 0 so supervision can tell it
    // from a protocol or native failure.
    let _ = stdout.lock().flush();
}
