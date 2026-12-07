//! U21 — an ordinary Rust library behind checked adapters.
//!
//! The claims this measures are the shapes an ordinary library uses, not a
//! hand-written ABI shim: a free function, an inherent method on a retained
//! value, a `Drop` that really runs, a concrete generic instantiation over
//! `String`, an owned `Vec<String>` collection, and two client paths with
//! deliberately different trust:
//!
//! * **capability-aware** — the caller reads through `rs_cap_read`, so the
//!   bytes exist because a granted root allowed them. The library only ever
//!   sees that buffer; it is handed no authority of its own.
//! * **trusted-ambient** — `rs_lib_read_ambient` opens a path with
//!   `std::fs` and therefore exercises the process's ambient authority. It is
//!   labelled as such here precisely because it is *not* contained: no
//!   project grant covers it, and a module that needs it must say so.
//!
//! The generated wrappers are rendered from descriptor blocks and compiled
//! into the same cdylib as the library, then called through the real ABI.
//! Every value is compared with a direct Rust oracle computed here, so a
//! wrapper that returns a canned answer fails.
//!
//! Not covered: Austral-side bindings generated from a schema. This suite
//! drives the Rust adapter half only; the compiler still emits no `abi text`
//! block because Austral has no text type.

mod support;

use std::collections::HashSet;
use std::ffi::{c_void, CStr, CString};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;

use austral_cranelift_bridge::capstd_mod::caps::{FsRights, InstanceCaps, RootGrant};
use umbrella::interface::{
    render_buffer_wrapper, render_text_wrapper, render_wrapper, Adapter, BufferAdapter, Scalar,
    TextAdapter,
};

fn scratch(name: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "umbrella-ordinary-{}-{unique}-{name}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch");
    support::cleanup_on_exit("umbrella-ordinary");
    dir
}

fn adapter_rt_rlib() -> PathBuf {
    let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/debug");
    let mut found: Vec<PathBuf> = Vec::new();
    for dir in [target.join("deps"), target.clone()] {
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
    found
        .pop()
        .unwrap_or_else(|| panic!("no avm-adapter-rt rlib under {}", target.display()))
}

/// The ordinary library and the wrappers rendered from their descriptors.
///
/// Implementations carry `#[export_name = …]` because the generated wrapper
/// declares `extern "C" { fn <target>(…) }` in the same crate; the exported
/// name is what the wrapper's declaration resolves to.
fn library_source(scalars: &[Adapter], buffers: &[BufferAdapter], texts: &[TextAdapter]) -> String {
    let mut source = String::from(
        r#"
// ── an ordinary Rust library ────────────────────────────────────────────────
// Not an ABI shim: the store's shape, its drop, the generic function and the
// collection are the library. Only the `rs_lib_*` entry points are exports.
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

static DROPS: AtomicUsize = AtomicUsize::new(0);
static NEXT: AtomicI64 = AtomicI64::new(1);

struct Store {
    items: Vec<String>,
}

impl Store {
    fn new() -> Self {
        Store { items: Vec::new() }
    }

    // An inherent method: the collection belongs to the value, not the caller.
    fn push(&mut self, item: String) -> i64 {
        self.items.push(item);
        self.items.len() as i64
    }

    // Concrete generic instantiation: `T = String`.
    fn normalize(&mut self) -> i64 {
        self.items = sorted_unique(self.items.iter().cloned().collect());
        self.items.len() as i64
    }

    fn join_len(&self) -> i64 {
        self.items.join("\n").len() as i64
    }

    // A non-word return, so this one really needs the scalar adapter rather
    // than a direct symbol call; the average is computed from the collection.
    fn average_len(&self) -> f64 {
        if self.items.is_empty() {
            0.0
        } else {
            self.join_len() as f64 / self.items.len() as f64
        }
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        DROPS.fetch_add(1, Ordering::SeqCst);
    }
}

/// A concrete instantiation of a generic, not a special case for `String`.
fn sorted_unique<T: Ord + Clone>(mut items: Vec<T>) -> Vec<T> {
    items.sort();
    items.dedup();
    items
}

fn registry() -> &'static Mutex<HashMap<i64, Store>> {
    static REGISTRY: OnceLock<Mutex<HashMap<i64, Store>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

#[export_name = "rs_lib_new"]
pub extern "C" fn ordinary_new() -> i64 {
    let id = NEXT.fetch_add(1, Ordering::SeqCst);
    registry().lock().unwrap().insert(id, Store::new());
    id
}

#[export_name = "rs_lib_push"]
pub extern "C" fn ordinary_push(handle: i64, buf: *const u8, len: i64) -> i64 {
    if len < 0 {
        return -1;
    }
    let bytes = unsafe { std::slice::from_raw_parts(buf, len as usize) };
    let Ok(text) = std::str::from_utf8(bytes) else {
        return -2;
    };
    match registry().lock().unwrap().get_mut(&handle) {
        Some(store) => store.push(text.to_string()),
        None => -3,
    }
}

#[export_name = "rs_lib_normalize"]
pub extern "C" fn ordinary_normalize(handle: i64) -> i64 {
    match registry().lock().unwrap().get_mut(&handle) {
        Some(store) => store.normalize(),
        None => -3,
    }
}

#[export_name = "rs_lib_join_len"]
pub extern "C" fn ordinary_join_len(handle: i64) -> i64 {
    match registry().lock().unwrap().get(&handle) {
        Some(store) => store.join_len(),
        None => -3,
    }
}

#[export_name = "rs_lib_drop"]
pub extern "C" fn ordinary_drop(handle: i64) -> i64 {
    match registry().lock().unwrap().remove(&handle) {
        // Dropping the value here is what runs `Drop::drop`.
        Some(_store) => 1,
        None => 0,
    }
}

#[export_name = "rs_lib_drops"]
pub extern "C" fn ordinary_drops() -> i64 {
    DROPS.load(Ordering::SeqCst) as i64
}

#[export_name = "rs_lib_average_len"]
pub extern "C" fn ordinary_average_len(handle: i64) -> f64 {
    match registry().lock().unwrap().get(&handle) {
        Some(store) => store.average_len(),
        None => -1.0,
    }
}

/// Trusted-ambient: this opens a path with the process's own authority. The
/// label is part of the demo — a caller that wants containment must not route
/// its reads here.
#[export_name = "rs_lib_read_ambient"]
pub extern "C" fn ordinary_read_ambient(path: &str) -> String {
    match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(_) => String::new(),
    }
}

/// Trusted-ambient network client: a plain loopback connection, again outside
/// any `rs_cap_net_*` policy. Returns the first response byte, or -1.
#[export_name = "rs_lib_net_probe"]
pub extern "C" fn ordinary_net_probe(port: i64) -> i64 {
    if !(0..=65535).contains(&port) {
        return -1;
    }
    let mut stream = match TcpStream::connect(("127.0.0.1", port as u16)) {
        Ok(stream) => stream,
        Err(_) => return -1,
    };
    let _ = stream.write_all(b"probe\n");
    let mut byte = [0u8; 1];
    match stream.read_exact(&mut byte) {
        Ok(()) => byte[0] as i64,
        Err(_) => -1,
    }
}
"#,
    );
    for (i, adapter) in scalars.iter().enumerate() {
        source.push_str(&format!(
            "mod s{i} {{\n{}\n}}\n",
            render_wrapper(adapter).expect("render scalar")
        ));
    }
    for (i, adapter) in buffers.iter().enumerate() {
        source.push_str(&format!(
            "mod b{i} {{\n{}\n}}\n",
            render_buffer_wrapper(adapter).expect("render buffer")
        ));
    }
    for (i, adapter) in texts.iter().enumerate() {
        source.push_str(&format!(
            "mod t{i} {{\n{}\n}}\n",
            render_text_wrapper(adapter).expect("render text")
        ));
    }
    source
}

/// A dlopened artifact; `get` resolves a symbol from that exact image.
struct Library(*mut c_void);

impl Library {
    fn open(path: &Path) -> Self {
        let path = CString::new(path.to_str().expect("utf-8 path")).unwrap();
        let handle = unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        if handle.is_null() {
            let reason = unsafe { CStr::from_ptr(libc::dlerror()) }
                .to_string_lossy()
                .into_owned();
            panic!("dlopen: {reason}");
        }
        Library(handle)
    }

    fn get(&self, name: &str) -> *mut c_void {
        let name = CString::new(name).unwrap();
        let entry = unsafe { libc::dlsym(self.0, name.as_ptr()) };
        assert!(!entry.is_null(), "dlsym {name:?}");
        entry
    }
}

type ScalarFn1 = unsafe extern "C" fn(u64) -> u64;
type BufferFn = unsafe extern "C" fn(u64, u64, u64) -> u64;
type TextFn = unsafe extern "C" fn(*const u8, u64) -> *mut TextOut;
type FreeFn = unsafe extern "C" fn(*mut TextOut);

#[repr(C)]
struct TextOut {
    ptr: *mut u8,
    len: u64,
}

fn scalar_descriptor(symbol: &str, params: &str, returns: Scalar) -> String {
    format!(
        "schema 1\nabi scalar 1\nsymbol {symbol}__adapter\ntarget {symbol}\nparams {params}\nreturns {}\n",
        match returns {
            Scalar::F64 => "Float64",
            other => panic!("this demo declares one Float64 return, got {other:?}"),
        }
    )
}

fn scalar(name: &str, params: Vec<Scalar>, returns: Scalar) -> Adapter {
    Adapter::new(&format!("{name}__adapter"), name, params, returns)
}

fn buffer_descriptor(symbol: &str) -> String {
    format!(
        "schema 1\nabi buffer 2\nsymbol {symbol}__adapter\ntarget {symbol}\nparams 3\n\
         lengths Int64\nbuffers read:1:2\nscalars 0:Int64\nempty null-len0\nreturns Int64\n"
    )
}

fn text_descriptor(symbol: &str) -> String {
    format!(
        "schema 1\nabi text 1\nsymbol {symbol}__adapter\ntarget {symbol}\nparams Text\nreturns Text\n"
    )
}

/// An independent oracle for the record transform: trim, drop blank lines,
/// sort, deduplicate, join with newlines.
fn oracle_transform(input: &str) -> (i64, i64) {
    let mut unique: HashSet<&str> = input.lines().filter(|line| !line.is_empty()).collect();
    let mut items: Vec<&str> = unique.drain().collect();
    items.sort_unstable();
    (items.len() as i64, items.join("\n").len() as i64)
}

#[test]
fn an_ordinary_library_is_reachable_through_checked_adapters() {
    let dir = scratch("library");
    // The build must parse the same descriptor text a project would pin.
    // Only the float return needs a scalar adapter; the word-native functions
    // are called by their declared symbol, as the compiler does for them.
    let scalar_docs = vec![scalar_descriptor(
        "rs_lib_average_len",
        "Int64",
        Scalar::F64,
    )];
    let scalars: Vec<Adapter> = Adapter::parse_descriptors(&scalar_docs.join("\n"))
        .expect("parse scalar descriptors");
    assert_eq!(scalars.len(), 1);
    let buffers =
        BufferAdapter::parse_descriptors(&buffer_descriptor("rs_lib_push")).expect("parse buffer");
    let texts = TextAdapter::parse_descriptors(&text_descriptor("rs_lib_read_ambient"))
        .expect("parse text");

    // The typed constructors must describe the same blocks the parser read, so
    // the descriptors are not only exercise text.
    let typed = vec![scalar(
        "rs_lib_average_len",
        vec![Scalar::I64],
        Scalar::F64,
    )];
    for (parsed, typed) in scalars.iter().zip(typed.iter()) {
        assert_eq!(
            parsed.descriptor_text(),
            typed.descriptor_text(),
            "parser and constructor disagree"
        );
    }

    let source_path = dir.join("ordinary.rs");
    std::fs::write(
        &source_path,
        library_source(&scalars, &buffers, &texts),
    )
    .expect("write library source");
    let dylib = dir.join("libordinary.so");
    let deps = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/debug/deps");
    let out = Command::new("rustc")
        .arg("--crate-type=cdylib")
        .arg("--edition=2021")
        .arg("--crate-name=ordinary_library")
        .arg("-C")
        .arg("opt-level=2")
        .arg("-L")
        .arg(format!("dependency={}", deps.display()))
        .arg("--extern")
        .arg(format!(
            "avm_adapter_rt={}",
            adapter_rt_rlib().display()
        ))
        .arg("-o")
        .arg(&dylib)
        .arg(&source_path)
        .output()
        .expect("spawn rustc");
    assert!(
        out.status.success(),
        "rustc: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let library = Library::open(&dylib);
    // Word-native calls resolve to the declared symbols, exactly as the JIT
    // resolves a signature that needs no mediation.
    let new: extern "C" fn() -> i64 = unsafe { std::mem::transmute(library.get("rs_lib_new")) };
    let push: BufferFn = unsafe { std::mem::transmute(library.get("rs_lib_push__adapter")) };
    let normalize: extern "C" fn(i64) -> i64 =
        unsafe { std::mem::transmute(library.get("rs_lib_normalize")) };
    let join_len: extern "C" fn(i64) -> i64 =
        unsafe { std::mem::transmute(library.get("rs_lib_join_len")) };
    let average: ScalarFn1 =
        unsafe { std::mem::transmute(library.get("rs_lib_average_len__adapter")) };
    let drop_one: extern "C" fn(i64) -> i64 =
        unsafe { std::mem::transmute(library.get("rs_lib_drop")) };
    let drops: extern "C" fn() -> i64 = unsafe { std::mem::transmute(library.get("rs_lib_drops")) };
    let net_probe: extern "C" fn(i64) -> i64 =
        unsafe { std::mem::transmute(library.get("rs_lib_net_probe")) };
    let ambient: TextFn = unsafe { std::mem::transmute(library.get("rs_lib_read_ambient__adapter")) };
    let ambient_free: FreeFn =
        unsafe { std::mem::transmute(library.get("rs_lib_read_ambient__adapter__text_free")) };

    // ── capability-aware fs: the bytes exist because a root was granted ────
    let state = dir.join("state");
    std::fs::create_dir_all(state.join("data")).expect("state/data");
    let input = "# notes\nalpha\n\nbeta\nalpha\n";
    std::fs::write(state.join("data/records.txt"), input).expect("write input");
    let grants = vec![RootGrant {
        root: "data".to_string(),
        rights: FsRights::READ,
        live_quota: None,
    }];
    let caps = InstanceCaps::new_with_grants(
        "ordinary_lib",
        &state,
        Vec::new(),
        FsRights::NONE,
        grants,
        None,
    )
    .expect("construct capabilities");
    let context = austral_cranelift_bridge::auth::bind_instance_with_identity(
        "ordinary_lib",
        false,
        None,
        None,
        austral_cranelift_bridge::auth::ManifestAuthEngine::new(),
    );
    let _scope = austral_cranelift_bridge::auth::enter_caller(&context);
    austral_cranelift_bridge::capstd_mod::caps::install(context.instance, caps);

    let handle = austral_cranelift_bridge::capstd_mod::rs_cap_open_root(1);
    assert!(handle >= 0, "the granted root opens: {handle}");
    let path = b"records.txt";
    let mut bytes = [0u8; 256];
    let read = unsafe {
        austral_cranelift_bridge::capstd_mod::rs_cap_read(
            handle,
            path.as_ptr(),
            path.len() as i64,
            bytes.as_mut_ptr(),
            bytes.len() as i64,
        )
    };
    assert_eq!(read, input.len() as i64, "capability read returns the file");
    let capability_bytes = bytes[..read as usize].to_vec();

    // A traversal is refused by the capability, not by luck: the pre-seeded
    // sentinel exists and is named with `..`.
    std::fs::create_dir_all(state.join("outside")).expect("state/outside");
    std::fs::write(state.join("outside/sentinel.txt"), b"outside").expect("sentinel");
    let escape = b"../outside/sentinel.txt";
    let refused = unsafe {
        austral_cranelift_bridge::capstd_mod::rs_cap_read(
            handle,
            escape.as_ptr(),
            escape.len() as i64,
            bytes.as_mut_ptr(),
            bytes.len() as i64,
        )
    };
    assert!(
        refused < 0,
        "`../outside/sentinel.txt` must be refused, got {refused}"
    );

    // ── the library consumes the capability-owned bytes ───────────────────
    let store = new();
    assert!(store > 0);
    // Every non-empty line is one owned `String` in the collection; the buffer
    // adapter carries each line over the real wire.
    let mut pushed = 0i64;
    for line in capability_bytes.split(|byte| *byte == b'\n') {
        if line.is_empty() {
            continue;
        }
        pushed = unsafe { push(store as u64, line.as_ptr() as u64, line.len() as u64) } as i64;
    }
    assert_eq!(pushed, 4, "one push per non-empty line");
    let normalized = normalize(store);
    let joined = join_len(store);
    let (oracle_count, oracle_len) = oracle_transform(input);
    assert_eq!(normalized, oracle_count, "generic dedup count");
    assert_eq!(joined, oracle_len, "owned-collection join length");
    let average = unsafe { average(store as u64) };
    let oracle_average = oracle_len as f64 / oracle_count as f64;
    assert_eq!(
        f64::from_bits(average),
        oracle_average,
        "scalar adapter carries a non-word return"
    );

    // ── Drop: removing the value runs the destructor ──────────────────────
    assert_eq!(drops(), 0);
    assert_eq!(drop_one(store), 1);
    assert_eq!(drops(), 1, "Drop ran exactly once");

    // ── trusted-ambient fs: the same bytes, read without a capability ─────
    let absolute = state.join("data/records.txt");
    let absolute = absolute.to_str().expect("utf-8 path");
    let out = unsafe { ambient(absolute.as_ptr(), absolute.len() as u64) };
    assert!(!out.is_null(), "ambient read returns a pair");
    let pair = unsafe { &*out };
    let ambient_text = unsafe { std::slice::from_raw_parts(pair.ptr, pair.len as usize) };
    assert_eq!(
        ambient_text,
        capability_bytes,
        "both classifications read the same file"
    );
    unsafe { ambient_free(out) };

    // ── trusted-ambient loopback client ───────────────────────────────────
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind loopback");
    let port = listener.local_addr().expect("addr").port();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let mut probe = [0u8; 6];
        stream.read_exact(&mut probe).expect("read probe");
        assert_eq!(&probe, b"probe\n");
        stream.write_all(b"K").expect("reply");
    });
    let reply = net_probe(port as i64);
    server.join().expect("server thread");
    assert_eq!(reply, b'K' as i64, "loopback reply crosses the adapter");
}
