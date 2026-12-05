//! The host side of the generated adapter crate: render the wrappers the
//! front-end asked for, compile them against `avm-adapter-rt`, and load them where
//! the JIT can resolve them.
//!
//! This is a *build*, not a cache: every call renders at the next provider
//! generation and writes a new artifact path, so a provider reload can call it
//! again instead of reusing the previous crate. `dlopen` keys on the file, so
//! reloading the same path would hand back the old image; a new path is what
//! makes the second build's registries — and its generation — real.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use crate::{interface, process};

/// One built adapter crate: the artifact to load and the generation its handle
/// tables were rendered at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterCrate {
    pub path: PathBuf,
    pub generation: u32,
    /// The symbols this crate exports for the JIT to call. With a local mapping
    /// they are registered explicitly, so the JIT never falls back to global
    /// scope to find an adapter.
    pub exports: Vec<String>,
    /// Symbols a later reload calls on this build to retire its retained
    /// callbacks. Empty for a crate with no instance-lifetime callbacks.
    pub retire_symbols: Vec<String>,
    /// Symbols a later reload calls on this build to drain its live handle
    /// values. Empty for a crate with no handle table.
    pub drain_symbols: Vec<String>,
}

/// The `avm-adapter-rt` rlib the generated wrappers compile against. The
/// wrappers call the same `encode`/`decode` the JIT's scalar ABI implements,
/// so it is linked rather than reimplemented — and since U10b that is the
/// *only* rlib an adapter needs, instead of the whole bridge's dependency
/// graph.
///
/// Resolution is explicit and ordered, so a deployed toolchain never depends
/// on where `cargo` happened to leave an artifact:
///
/// 1. `UMBRELLA_ADAPTER_RT_RLIB`, an absolute path an install or a test harness
///    names directly;
/// 2. the install prefix's `lib/libavm_adapter_rt.rlib` (the executable lives in
///    `bin/`, so `../lib` is the layout `make install` produces);
/// 3. a development cargo build's `deps/libavm_adapter_rt-*.rlib`. This last
///    form is the only glob, and it is pinned to the adapter runtime's name, so
///    the bridge's own rlib can never be selected by mistake.
///
/// Public as well as used by the wrapper build: `umbrella doctor` reports the
/// same path (and the same refusal) a `--build-wrappers` run would hit, without
/// compiling anything.
pub fn adapter_rt_rlib() -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os("UMBRELLA_ADAPTER_RT_RLIB") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Ok(path);
        }
        return Err(format!(
            "UMBRELLA_ADAPTER_RT_RLIB names {}, which is not a file",
            path.display()
        ));
    }
    let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    let profile = exe
        .parent()
        .ok_or_else(|| "the umbrella executable has no directory".to_string())?;
    let installed = profile
        .parent()
        .map(|prefix| prefix.join("lib").join("libavm_adapter_rt.rlib"));
    if let Some(installed) = installed {
        if installed.is_file() {
            return Ok(installed);
        }
    }
    let mut found: Vec<PathBuf> = Vec::new();
    for dir in [profile.join("deps"), profile.to_path_buf()] {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for path in entries.filter_map(|e| e.ok().map(|e| e.path())) {
            let is_rlib = path
                .file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.starts_with("libavm_adapter_rt") && n.ends_with(".rlib"))
                .unwrap_or(false);
            if is_rlib {
                found.push(path);
            }
        }
    }
    found.sort();
    found.pop().ok_or_else(|| {
        format!(
            "no avm-adapter-rt rlib under {}; set UMBRELLA_ADAPTER_RT_RLIB or build \
             umbrella so cargo stages the artifact",
            profile.display()
        )
    })
}

/// U25: the rlib is what the wrappers encode with, so an on-disk version this
/// binary cannot write is refused *before* rustc links it and long before the
/// resulting crate is mapped. An rlib that predates the versioned marker names
/// nothing to compare; `umbrella doctor` reports that as its own failure.
fn require_runtime_handshake(rlib: &Path) -> Result<(), String> {
    crate::elf::require_scalar_abi(
        rlib,
        "adapter runtime",
        interface::ADAPTER_ABI_VERSION,
        "cargo build -p avm-adapter-rt (or make bridge)",
    )?;
    Ok(())
}

/// Render `adapters` at `generation` and compile them into a new cdylib under
/// `dir`. Nothing is loaded here: the caller decides when the artifact becomes
/// visible.
/// The combined crate source: one module per adapter, all rendered at
/// `generation`. Kept separate from the build so the cache can digest exactly
/// what it stores a compiled image of.
fn render_source(
    adapters: &[interface::GeneratedAdapter<'_>],
    generation: u32,
) -> Result<String, String> {
    let mut source = String::new();
    for (index, adapter) in adapters.iter().enumerate() {
        let wrapper = adapter
            .render_at(generation)
            .map_err(|e| format!("render {}: {e}", adapter.symbol()))?;
        source.push_str(&format!("mod w{index} {{\n{wrapper}\n}}\n"));
    }
    Ok(source)
}

pub fn build_at(
    adapters: &[interface::GeneratedAdapter<'_>],
    dir: &Path,
    generation: u32,
    provider: Option<&Path>,
) -> Result<AdapterCrate, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    let source = render_source(adapters, generation)?;
    let file = dir.join(format!("adapters_{generation}.rs"));
    std::fs::write(&file, source).map_err(|e| format!("write {}: {e}", file.display()))?;
    let rlib = adapter_rt_rlib()?;
    require_runtime_handshake(&rlib)?;
    let deps = rlib.parent().unwrap_or(dir);
    let out = dir.join(format!("libumbrella_adapters_{generation}.so"));
    let mut command = Command::new("rustc");
    command
        .arg("--crate-type=cdylib")
        .arg("--edition=2021")
        .arg("--crate-name=umbrella_adapters")
        // U10b: the wrappers are a handful of scalar/handle forwarders, so the
        // cdylib is only as large as the linked rlib's sections make it. The
        // adapters themselves are optimized and their (dependency-built) debug
        // info is stripped; the exported symbols stay, because `strip=debuginfo`
        // never touches the symbol table `dlsym` reads.
        .arg("-C")
        .arg("opt-level=2")
        .arg("-C")
        .arg("strip=debuginfo")
        .arg("-L")
        .arg(format!("dependency={}", deps.display()))
        .arg("--extern")
        .arg(format!("avm_adapter_rt={}", rlib.display()));
    if let Some(provider) = provider {
        // U10: link the admitted provider by absolute path. The dynamic loader
        // records that absolute path as `DT_NEEDED`, so it reuses the image
        // already mapped by `ProviderSet` instead of searching global scope or
        // loading a second copy. The adapter can then be mapped `RTLD_LOCAL`.
        let provider = std::fs::canonicalize(provider).map_err(|e| {
            format!(
                "cannot resolve provider {} for adapter linking: {e}",
                provider.display()
            )
        })?;
        command
            .arg("-C")
            .arg(format!("link-arg={}", provider.display()));
    }
    command.arg("-o").arg(&out).arg(&file);
    // U06b: the adapter compile runs through the same supervised child path as
    // the other build tools — a deadline, an isolated environment and a
    // bounded capture — instead of an unbounded `Command::output`.
    process::isolate_env(&mut command);
    let output = process::run(command, Duration::from_secs(600))
        .map_err(|e| format!("spawn rustc: {e}"))?;
    if output.exit != process::Exit::Code(0) {
        return Err(format!(
            "rustc refused the generated wrappers:\n{}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(AdapterCrate {
        path: out,
        generation,
        exports: adapters.iter().flat_map(|a| a.exported_symbols()).collect(),
        retire_symbols: adapters.iter().flat_map(|a| a.retirement_symbols()).collect(),
        drain_symbols: adapters.iter().flat_map(|a| a.drain_symbols()).collect(),
    })
}

/// Adapter scratch directories that must outlive the build: the mapped image
/// is used for the rest of the process's life, so its directory cannot be
/// removed on the way back from `build_at`. Each is a private `Staging`
/// directory (created fresh, never reused); the vector is cleared at process
/// exit, which drops the guards and removes them. A SIGKILLed process can
/// still leak one, which is why the names remain pid-scoped and unique.
static SCRATCH: std::sync::Mutex<Vec<crate::staging::Staging>> = std::sync::Mutex::new(Vec::new());

fn register_scratch_cleanup() {
    use std::sync::Once;
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        libc::atexit(clear_scratch);
    });
}

extern "C" fn clear_scratch() {
    let mut dirs = match SCRATCH.lock() {
        Ok(dirs) => dirs,
        Err(poisoned) => poisoned.into_inner(),
    };
    dirs.clear();
}

/// Create a fresh staging directory for one adapter generation and retain it
/// until process exit. Replaces the old predictable
/// `temp_dir()/umbrella-adapters-<pid>-<gen>` path plus directory scan.
fn staged_scratch() -> Result<PathBuf, String> {
    let stage = crate::staging::Staging::create("adapters")
        .map_err(|e| format!("create adapter staging directory: {e}"))?;
    let path = stage.path().to_path_buf();
    register_scratch_cleanup();
    match SCRATCH.lock() {
        Ok(mut dirs) => dirs.push(stage),
        Err(poisoned) => poisoned.into_inner().push(stage),
    }
    Ok(path)
}

/// Build the next provider generation into a fresh directory. The generation is
/// process-wide, so the crate a reload builds refuses the handles the previous
/// one minted.
pub fn build_next(adapters: &[interface::GeneratedAdapter<'_>]) -> Result<AdapterCrate, String> {
    build_next_against(adapters, None)
}

/// Build the next generation through the run's cache when one is enabled.
///
/// The cache key is the rendered source plus the generation, the provider image
/// it links and the bridge rlib it compiles against, all under the run's key.
/// A hit maps the stored image and reserves its generation so a later build in
/// this process cannot mint the same number; a miss builds into a scratch
/// directory and stores a copy, so what a warm run maps is exactly what a cold
/// run built. Without a provider there is no stable linkage identity, so the
/// uncached build path is used.
pub fn build_cached(
    adapters: &[interface::GeneratedAdapter<'_>],
    cache: Option<(&Path, &str)>,
    provider: Option<&Path>,
) -> Result<AdapterCrate, String> {
    let (Some((root, key)), Some(provider)) = (cache, provider) else {
        return build_next_against(adapters, provider);
    };
    let generation = interface::next_provider_generation();
    let source = render_source(adapters, generation)?;
    let rlib = adapter_rt_rlib()?;
    let provider = std::fs::canonicalize(provider).map_err(|e| {
        format!(
            "cannot resolve provider {} for adapter caching: {e}",
            provider.display()
        )
    })?;
    let digest = crate::cache::adapter_digest(&source, generation, &provider, &rlib)?;
    match crate::cache::load_adapter(root, key, &digest) {
        Ok(Some((path, cached_generation))) => {
            interface::reserve_generation(cached_generation);
            return Ok(AdapterCrate {
                path,
                generation: cached_generation,
                exports: adapters.iter().flat_map(|a| a.exported_symbols()).collect(),
                retire_symbols: adapters.iter().flat_map(|a| a.retirement_symbols()).collect(),
                drain_symbols: adapters.iter().flat_map(|a| a.drain_symbols()).collect(),
            });
        }
        Ok(None) => {}
        Err(reason) => eprintln!("umbrella: adapter cache entry refused: {reason}"),
    }
    // A cache store copies the artifact out, so this staging directory does
    // not need to outlive the call: the guard removes it on drop.
    let scratch = crate::staging::Staging::create("adapters")
        .map_err(|e| format!("create adapter staging directory: {e}"))?;
    let built = build_at(adapters, scratch.path(), generation, Some(&provider))?;
    let cached = crate::cache::store_adapter(root, key, &digest, &built.path, generation)?;
    drop(scratch);
    Ok(AdapterCrate {
        path: cached,
        ..built
    })
}

/// Build the next generation linked against the admitted provider. The legacy
/// `build_next` leaves the reference unresolved for tests that map the provider
/// globally themselves; the driver uses this form.
pub fn build_next_against(
    adapters: &[interface::GeneratedAdapter<'_>],
    provider: Option<&Path>,
) -> Result<AdapterCrate, String> {
    let generation = interface::next_provider_generation();
    let dir = staged_scratch()?;
    build_at(adapters, &dir, generation, provider)
}

/// Map an [`AdapterCrate`] into the process with the prototype's global scope.
/// Kept for the reload tests, which preload their provider globally and call the
/// wrappers directly. The driver uses [`load_for_jit`].
pub fn load(built: &AdapterCrate) -> Result<(), String> {
    crate::policy::dlopen(&built.path).map(|_| ())
}

/// Resolve `symbols` from one mapped image and register each address with the
/// bridge, so the JIT binds the import to *this* build instead of to whatever
/// global scope resolves first. `source` names the image in errors.
///
/// Shared by [`load_for_jit`] and the supervised worker, which maps its
/// libraries itself (they have to be mapped before its generation is compiled,
/// in a process with no `AdapterCrate` of its own).
pub fn register_exports(
    image: *mut libc::c_void,
    source: &str,
    symbols: &[String],
) -> Result<(), String> {
    let existing = austral_cranelift_bridge::registered_static_symbols();
    let mut resolved = Vec::with_capacity(symbols.len());
    for symbol in symbols {
        let name = std::ffi::CString::new(symbol.as_str()).map_err(|e| format!("{symbol}: {e}"))?;
        let address = unsafe { libc::dlsym(image, name.as_ptr()) };
        if address.is_null() {
            return Err(format!(
                "adapter crate {source} does not export `{symbol}`; the JIT import cannot \
                 be bound to this build"
            ));
        }
        if let Some((_, old)) = existing.iter().find(|(n, _)| n == symbol) {
            if *old != address as usize {
                return Err(format!(
                    "adapter export `{symbol}` collides with an existing static \
                     registration at 0x{old:x} (selected 0x{:x})",
                    address as usize
                ));
            }
        }
        resolved.push((symbol, address));
    }
    for (symbol, address) in resolved {
        austral_cranelift_bridge::register_static_symbol(symbol, address as *const u8)
            .map_err(|e| format!("adapter export `{symbol}`: {e}"))?;
    }
    Ok(())
}

/// Map an adapter crate locally and register its exports by exact address, the
/// shape the JIT needs when the provider is `RTLD_LOCAL`: the loader can find
/// each adapter symbol through the crate's own handle, and a preloaded same-named
/// export cannot answer instead.
pub fn load_for_jit(built: &AdapterCrate) -> Result<(), String> {
    // A reload drains the *previous* builds' handle tables, then retires their
    // retained callbacks, before the next table becomes visible. Draining runs
    // the provider's destructors for values the replaced table still owned, so
    // a generation swap neither leaks them nor lets a stale handle resolve a
    // slot the new build numbers differently. A live view refuses the drain and
    // the reload stops while the old build is still intact. Retirement is
    // second because it makes a provider's kept callback pointer unusable:
    // after that the old generation is no longer a complete build.
    drain_older_than(built.generation)?;
    retire_older_than(built.generation)?;
    let handle = crate::policy::dlopen_local(&built.path)
        .map_err(|e| format!("map adapter crate {}: {e}", built.path.display()))?;
    register_exports(
        handle.as_ptr(),
        &built.path.display().to_string(),
        &built.exports,
    )?;
    // Keep the image (never unmapped: the forwarders still point into it) and
    // the hooks a later reload must call.
    let mut previous = match LOADED.lock() {
        Ok(previous) => previous,
        Err(poisoned) => poisoned.into_inner(),
    };
    previous.push((
        built.generation,
        handle.as_ptr() as usize,
        built.retire_symbols.clone(),
        built.drain_symbols.clone(),
    ));
    Ok(())
}

/// Loaded adapter crates, oldest first: `(generation, image, retire hooks,
/// drain hooks)`. The image is kept as an address because a raw pointer is not
/// `Send`; the library is never unmapped, so it stays valid.
static LOADED: std::sync::Mutex<Vec<(u32, usize, Vec<String>, Vec<String>)>> =
    std::sync::Mutex::new(Vec::new());

/// Retire every already-loaded build older than `next`. Each build exposes its
/// own hook inside its own image, so `dlsym` is scoped to that image: two
/// generations export the same hook name.
fn retire_older_than(next: u32) -> Result<(), String> {
    let loaded = match LOADED.lock() {
        Ok(loaded) => loaded,
        Err(poisoned) => poisoned.into_inner(),
    };
    for (generation, image, hooks, _) in loaded.iter() {
        if *generation >= next {
            continue;
        }
        for hook in hooks {
            let name = std::ffi::CString::new(hook.as_str())
                .map_err(|e| format!("{hook}: {e}"))?;
            let address = unsafe { libc::dlsym(*image as *mut libc::c_void, name.as_ptr()) };
            if address.is_null() {
                return Err(format!(
                    "generation {generation} does not export `{hook}`; the retained \
                     callbacks of the replaced build cannot be retired"
                ));
            }
            // SAFETY: the generated hook is `extern \"C\" fn(u32) -> i64`.
            let retire: unsafe extern "C" fn(u32) -> i64 =
                unsafe { std::mem::transmute(address) };
            let status = unsafe { retire(*generation) };
            if status != 0 {
                return Err(format!(
                    "`{hook}` refused to retire generation {generation} (status {status})"
                ));
            }
        }
    }
    Ok(())
}

/// Drain every already-loaded build older than `next`: call each build's own
/// `__drain` hook inside its own image, so two generations exporting the same
/// hook name cannot answer for each other. A value a module still holds a view
/// of makes the table refuse; that refusal stops the reload, because replacing
/// a generation must not free a value that is still readable.
fn drain_older_than(next: u32) -> Result<(), String> {
    let loaded = match LOADED.lock() {
        Ok(loaded) => loaded,
        Err(poisoned) => poisoned.into_inner(),
    };
    for (generation, image, _, hooks) in loaded.iter() {
        if *generation >= next {
            continue;
        }
        for hook in hooks {
            let name = std::ffi::CString::new(hook.as_str())
                .map_err(|e| format!("{hook}: {e}"))?;
            let address = unsafe { libc::dlsym(*image as *mut libc::c_void, name.as_ptr()) };
            if address.is_null() {
                return Err(format!(
                    "generation {generation} does not export `{hook}`; the live \
                     handles of the replaced build cannot be drained"
                ));
            }
            // SAFETY: the generated hook is `extern \"C\" fn() -> i64`.
            let drain: unsafe extern "C" fn() -> i64 = unsafe { std::mem::transmute(address) };
            let status = unsafe { drain() };
            if status != 0 {
                return Err(format!(
                    "`{hook}` refused to drain generation {generation} (status {status}): \
                     a value in the replaced table is still borrowed"
                ));
            }
        }
    }
    Ok(())
}

/// Resolve one symbol from one mapped image. `dlsym` here is scoped to the
/// image, not `RTLD_DEFAULT`: two generations export the same forwarder names,
/// and the reload needs the implementation from a *named* build.
fn resolve(image: *mut libc::c_void, symbol: &str) -> Result<*mut libc::c_void, String> {
    let name = std::ffi::CString::new(symbol).map_err(|e| format!("{symbol}: {e}"))?;
    let ptr = unsafe { libc::dlsym(image, name.as_ptr()) };
    if ptr.is_null() {
        return Err(format!("`{symbol}` is not exported by the mapped build"));
    }
    Ok(ptr)
}

/// Point a loaded build's forwarders at another build's implementations: the
/// live reload's last step. `forwarding` is the image the module's compiled
/// calls target (the first build loaded); `implementations` is the build that
/// just loaded. Both stay mapped — the forwarders still frame the call, and
/// the previous generation's values keep the destructor their own table names.
///
/// This is what lets a reload reach a module that is *already running*: the
/// JIT baked the forwarder addresses when it compiled, so nothing here
/// recompiles or renames; it swaps the body behind those addresses.
pub fn bind(
    forwarding: &Path,
    implementations: &AdapterCrate,
    adapter: &interface::HandleAdapter,
) -> Result<(), String> {
    let forwarding_image = crate::policy::dlopen(forwarding)?;
    let implementations_image = crate::policy::dlopen(&implementations.path)?;
    let bind_symbol = resolve(forwarding_image.as_ptr(), &adapter.bind_symbol())?;
    // SAFETY: the generated signature is `(name: *const u8, len: usize,
    // ptr: *mut c_void) -> i64`, and the image's own export produced it.
    let bind: unsafe extern "C" fn(*const u8, usize, *mut libc::c_void) -> i64 =
        unsafe { std::mem::transmute(bind_symbol) };
    for forwarder in adapter.forwarded_symbols() {
        let implementation_symbol =
            interface::HandleAdapter::implementation_symbol(&forwarder, implementations.generation);
        let implementation = resolve(implementations_image.as_ptr(), &implementation_symbol)?;
        // SAFETY: the name bytes live for the call; the implementation
        // pointer is this build's export of the same forwarder's signature.
        let status = unsafe {
            bind(
                forwarder.as_ptr(),
                forwarder.len(),
                implementation.cast::<libc::c_void>(),
            )
        };
        if status != 0 {
            return Err(format!(
                "`{}` refused to bind `{forwarder}` to `{implementation_symbol}` (status {status})",
                adapter.bind_symbol()
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rlib_holding(name: &str, symbols: &[&str]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "umbrella-adapters-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("libavm_adapter_rt.rlib");
        let object = crate::elf::fixture::elf_with_symbols(symbols);
        std::fs::write(&path, crate::elf::fixture::ar_with(&object)).unwrap();
        path
    }

    #[test]
    fn an_runtime_naming_another_scalar_abi_is_refused_before_it_is_linked() {
        let rlib = rlib_holding("mismatch", &["au_scalar_abi_v2"]);
        let err = require_runtime_handshake(&rlib).unwrap_err();
        assert!(err.contains("adapter runtime"), "{err}");
        assert!(err.contains("exports scalar ABI 2"), "{err}");
        assert!(err.contains("this binary writes 1"), "{err}");
        assert!(err.contains("refusing before it is loaded"), "{err}");
    }

    #[test]
    fn an_runtime_naming_this_scalar_abi_passes_the_handshake() {
        let rlib = rlib_holding("agree", &["au_scalar_abi_v1"]);
        assert_eq!(require_runtime_handshake(&rlib), Ok(()));
    }

    #[test]
    fn a_pre_marker_runtime_passes_the_handshake_and_is_left_to_doctor() {
        // The checkout's own staged rlib can be older than the marker. Load
        // cannot prove a mismatch from its silence, so it proceeds; `doctor`'s
        // `abi-on-disk` is the required check that names the rebuild.
        let rlib = rlib_holding("unversioned", &["au_scalar_abi_version"]);
        assert_eq!(require_runtime_handshake(&rlib), Ok(()));
    }
}
