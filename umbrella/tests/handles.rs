//! U13 (bounded start) acceptance: an owned value is used only through the
//! handle that its own provider issued, and destruction is exact.
//!
//! Every test is a different mistake the registry has to refuse, and each one
//! would otherwise be a use-after-free, a cross-type reinterpretation or a
//! double destructor in generated code. The drop counter is the oracle for
//! destruction: it is independent of the registry's own release accounting, so
//! the two must agree.

mod support;

use std::cell::RefCell;
use std::rc::Rc;

use umbrella::handles::{Handle, HandleError, HandleRegistry, Owner, TypeTag, HANDLE_SCHEMA};

/// A value that counts its own destructions.
#[derive(Debug)]
struct Tracked {
    id: u32,
    drops: Rc<RefCell<Vec<u32>>>,
}

impl Drop for Tracked {
    fn drop(&mut self) {
        self.drops.borrow_mut().push(self.id);
    }
}

fn drops() -> Rc<RefCell<Vec<u32>>> {
    Rc::new(RefCell::new(Vec::new()))
}

fn tracked(id: u32, drops: &Rc<RefCell<Vec<u32>>>) -> Tracked {
    Tracked {
        id,
        drops: Rc::clone(drops),
    }
}

fn registry() -> HandleRegistry<Tracked> {
    HandleRegistry::new(Owner::issued(11), TypeTag::named("Tracked"), 1)
}

#[test]
fn the_handle_schema_is_versioned() {
    assert_eq!(HANDLE_SCHEMA, 1);
}

#[test]
fn a_stored_value_is_readable_through_its_own_handle() {
    let drops = drops();
    let mut registry = registry();
    let handle = registry.insert(tracked(1, &drops)).expect("insert");

    assert_eq!(registry.get(handle).expect("get").id, 1);
    registry.get_mut(handle).expect("get_mut").id = 2;
    assert_eq!(registry.get(handle).expect("get").id, 2);
    assert_eq!(registry.live(), 1);

    registry.destroy(handle).expect("destroy");
    assert_eq!(&*drops.borrow(), &[2]);
    assert_eq!(registry.live(), 0);
    assert_eq!(registry.released(), 1);
}

#[test]
fn destroying_a_handle_twice_does_not_drop_the_value_twice() {
    let drops = drops();
    let mut registry = registry();
    let handle = registry.insert(tracked(1, &drops)).expect("insert");

    registry.destroy(handle).expect("first destroy");
    let err = registry.destroy(handle).expect_err("second destroy");
    assert!(matches!(err, HandleError::Stale { .. }), "{err}");

    assert_eq!(&*drops.borrow(), &[1], "the destructor ran exactly once");
    assert_eq!(registry.released(), 1, "the release count did not double");
}

#[test]
fn a_reused_slot_does_not_resurrect_the_destroyed_value() {
    let drops = drops();
    let mut registry = registry();
    let old = registry.insert(tracked(1, &drops)).expect("insert");
    registry.destroy(old).expect("destroy");

    let new = registry.insert(tracked(2, &drops)).expect("insert");
    assert_eq!(new.slot(), old.slot(), "the freed slot is reused");
    assert_ne!(new, old, "but the handle is a different one");

    let err = registry.get(old).expect_err("stale handle");
    assert!(matches!(err, HandleError::Stale { .. }), "{err}");
    assert_eq!(registry.get(new).expect("new handle").id, 2);
    assert_eq!(&*drops.borrow(), &[1]);

    registry.destroy(new).expect("destroy");
    assert_eq!(&*drops.borrow(), &[1, 2]);
    assert_eq!(registry.issued(), 2);
    assert_eq!(registry.released(), 2);
}

#[test]
fn a_handle_from_another_provider_instance_is_refused() {
    let drops = drops();
    let mut mine = HandleRegistry::<Tracked>::new(Owner::issued(1), TypeTag::named("Tracked"), 1);
    let mut theirs = HandleRegistry::<Tracked>::new(Owner::issued(2), TypeTag::named("Tracked"), 1);

    let handle: Handle = theirs.insert(tracked(9, &drops)).expect("insert");
    let err = mine.get(handle).expect_err("foreign handle");
    match err {
        HandleError::ForeignOwner { expected, found } => {
            assert_eq!((expected, found), (1, 2));
        }
        other => panic!("expected ForeignOwner, got {other}"),
    }

    // Same slot index and generation in this table is still not this handle.
    let local = mine.insert(tracked(1, &drops)).expect("insert");
    assert_eq!(local.slot(), handle.slot());
    assert_ne!(local, handle);
    assert_eq!(mine.get(local).expect("local").id, 1);
}

#[test]
fn a_handle_for_another_type_is_refused() {
    let numbers = HandleRegistry::<u32>::new(Owner::issued(1), TypeTag::named("Counter"), 1);
    let mut strings = HandleRegistry::<u32>::new(Owner::issued(1), TypeTag::named("Label"), 1);

    let handle = strings.insert(7).expect("insert");
    let err = numbers.get(handle).expect_err("wrong type");
    match err {
        HandleError::ForeignType { expected, found } => {
            assert_eq!((expected, found), ("Counter", "Label"));
        }
        other => panic!("expected ForeignType, got {other}"),
    }
}

#[test]
fn a_handle_from_a_previous_provider_generation_is_refused() {
    let drops = drops();
    let mut old = HandleRegistry::<Tracked>::new(Owner::issued(1), TypeTag::named("Tracked"), 1);
    let handle = old.insert(tracked(1, &drops)).expect("insert");

    // The provider reloaded: same instance tag, same type, next generation.
    let mut new = HandleRegistry::<Tracked>::new(Owner::issued(1), TypeTag::named("Tracked"), 2);
    let err = new.get(handle).expect_err("stale provider");
    match err {
        HandleError::StaleProvider { expected, found } => assert_eq!((expected, found), (2, 1)),
        other => panic!("expected StaleProvider, got {other}"),
    }

    let fresh = new.insert(tracked(2, &drops)).expect("insert");
    assert_eq!(fresh.slot(), handle.slot());
    assert_ne!(fresh, handle);
    assert_eq!(new.get(fresh).expect("fresh").id, 2);
}

#[test]
fn a_word_pair_round_trips_and_the_null_pair_is_refused() {
    let mut registry = HandleRegistry::<u32>::new(Owner::issued(3), TypeTag::named("W"), 4);
    let handle = registry.insert(7).expect("insert");
    let (lo, hi) = handle.to_words();

    // Every component is 32 bits, so both words are the pair's fields verbatim.
    assert_eq!((lo >> 32, lo as u32), (3, handle.slot()));
    assert_eq!((hi >> 32, hi as u32), (4, 0));
    assert_eq!(*registry.get_words(lo, hi).expect("words"), 7);

    assert_eq!(
        registry.get_words(0, 0),
        Err(HandleError::Malformed { lo: 0, hi: 0 }),
        "the null pair is refused rather than read as slot 0"
    );
    assert_eq!(
        registry.get_words(0, hi),
        Err(HandleError::ForeignOwner {
            expected: 3,
            found: 0
        })
    );
    assert_eq!(
        registry.get_words(lo, hi + (1 << 32)),
        Err(HandleError::StaleProvider {
            expected: 4,
            found: 5
        })
    );
}

#[test]
fn allocation_and_free_counters_stand_apart_from_the_drop_oracle() {
    let drops = drops();
    let mut registry = registry();
    let destroyed = registry.insert(tracked(1, &drops)).expect("insert");
    let moved = registry.insert(tracked(2, &drops)).expect("insert");

    registry.destroy(destroyed).expect("destroy");
    let value = registry.take(moved).expect("take");

    assert_eq!(registry.allocated(), 2, "two values were stored");
    assert_eq!(registry.freed(), 1, "only `destroy` frees in the table");
    assert_eq!(registry.released(), 2, "both slots are free");
    assert_eq!(registry.live(), 0);
    assert_eq!(
        &*drops.borrow(),
        &[1],
        "a moved value is the caller's to drop"
    );

    drop(value);
    assert_eq!(
        &*drops.borrow(),
        &[1, 2],
        "the oracle agrees with `freed` + the moved drop"
    );
}

#[test]
fn take_moves_the_value_out_and_leaves_the_handle_stale() {
    let drops = drops();
    let mut registry = registry();
    let handle = registry.insert(tracked(5, &drops)).expect("insert");

    let value = registry.take(handle).expect("take");
    assert_eq!(value.id, 5);
    assert!(drops.borrow().is_empty(), "moving does not drop");
    drop(value);
    assert_eq!(&*drops.borrow(), &[5]);

    let err = registry.take(handle).expect_err("second take");
    assert!(matches!(err, HandleError::Stale { .. }), "{err}");
    assert_eq!(&*drops.borrow(), &[5], "the value was not dropped again");
}

#[test]
fn borrow_claims_work_through_the_umbrella_reexport() {
    // `umbrella::handles` is a re-export of the bridge's table, not a second
    // type; these calls name nothing outside it, so a split definition would
    // not compile here.
    let drops = drops();
    let mut registry = registry();
    let handle = registry.insert(tracked(1, &drops)).expect("insert");

    // A group of immutable views: readers coexist, writes and destruction are
    // refused while any of them is live.
    let first = registry.borrow(handle).expect("borrow");
    let second = registry.borrow(handle).expect("borrow");
    assert_eq!(registry.get_borrowed(&first).expect("read").id, 1);
    assert_eq!(registry.get_borrowed(&second).expect("read").id, 1);
    assert!(matches!(
        registry.get_mut(handle),
        Err(HandleError::Borrowed { mutable: false, .. })
    ));
    assert!(matches!(
        registry.destroy(handle),
        Err(HandleError::Borrowed { mutable: false, .. })
    ));
    assert!(
        drops.borrow().is_empty(),
        "a refused destroy dropped nothing"
    );

    registry.release(first).expect("release");
    registry.release(second).expect("release");

    // An exclusive claim is the only mutation path, and it excludes reads.
    let edit = registry.borrow_mut(handle).expect("exclusive");
    registry.get_mut_borrowed(&edit).expect("write").id = 2;
    assert!(matches!(
        registry.get(handle),
        Err(HandleError::Borrowed { mutable: true, .. })
    ));
    registry.release(edit).expect("release");
    assert_eq!(registry.get(handle).expect("read").id, 2);

    registry.destroy(handle).expect("destroy");
    assert_eq!(&*drops.borrow(), &[2], "the mutated value was dropped once");
}

#[test]
fn a_held_view_token_round_trips_through_the_umbrella_reexport() {
    let drops = drops();
    let mut registry = registry();
    let handle = registry.insert(tracked(3, &drops)).expect("insert");
    let (lo, hi) = handle.to_words();

    // The module-facing form: a two-word token, read and released by its words.
    let (w0, w1) = registry.borrow_to_words(lo, hi).expect("view");
    assert_eq!(registry.get_words_view(w0, w1).expect("read").id, 3);
    assert!(matches!(
        registry.destroy_words(lo, hi),
        Err(HandleError::Borrowed { mutable: false, .. })
    ));

    registry.release_words(w0, w1).expect("release");
    assert!(matches!(
        registry.get_words_view(w0, w1),
        Err(HandleError::UnknownBorrow { .. })
    ));
    assert!(matches!(
        registry.release_words(w0, w1),
        Err(HandleError::UnknownBorrow { .. })
    ));

    registry.destroy_words(lo, hi).expect("destroy");
    assert_eq!(&*drops.borrow(), &[3], "the value was dropped once");
}

// ── the generated `__new`/`__dispose` wrappers, through the real ABI ────────
//
// The registry above is the table. These tests are the other half: wrappers
// rendered from `abi handle` descriptors, compiled next to a provider that
// implements the declared constructor and destructor, and called the way the
// JIT calls them — two 64-bit handle words in, a status word out. The
// provider's own drop counter is the oracle; nothing in the test can ask the
// registry what it thinks.

use std::ffi::CString;
use std::path::{Path, PathBuf};
use std::process::Command;

use umbrella::handles::{STATUS_OK, STATUS_PANIC};
use umbrella::interface::{
    render_handle_wrapper, GeneratedAdapter, HandleAdapter, DESCRIPTOR_SCHEMA, HANDLE_ABI_VERSION,
};

fn scratch(name: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "umbrella-handles-{}-{unique}-{name}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch");
    support::cleanup_on_exit("umbrella-handles");
    support::cleanup_on_exit("umbrella-adapters");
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
    found.pop().unwrap_or_else(|| {
        panic!(
            "no avm-adapter-rt rlib under {}; run `cargo test` first",
            target.display()
        )
    })
}

/// One native build at a time.
///
/// Every fixture below that needs a provider or a generated wrapper crate
/// links the whole bridge rlib into a fresh cdylib, and a debug link of that
/// rlib peaks around 1.7 GB. Six of them at once on this class of host (12
/// cores, 15 GB) put the machine at a load of ~90 and no build finishes, which
/// is what made this file require `--test-threads=1`. The tests themselves are
/// independent — the *link step* is what contends — so only the builds are
/// serialized and the tests still run concurrently. The guard covers the
/// `rustc` invocation and nothing else: held across a `dlopen` it forms a cycle
/// with the loader lock and the building tests deadlock.
fn native_build_lock() -> std::sync::MutexGuard<'static, ()> {
    use std::sync::{Mutex, OnceLock};
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    // The adapter crates are built by `umbrella::adapters::build_next`, which
    // names them `umbrella-adapters-<pid>-*`; this file's own fixtures are
    // `umbrella-handles-<pid>-*`. Both are cleanup's business.
    support::cleanup_on_exit("umbrella-handles");
    support::cleanup_on_exit("umbrella-adapters");
    LOCK.get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn handle_adapter(
    target: &str,
    type_name: &str,
    owner: u32,
    accessor: Option<&str>,
) -> HandleAdapter {
    HandleAdapter {
        schema: DESCRIPTOR_SCHEMA,
        abi_version: HANDLE_ABI_VERSION,
        symbol: format!("{target}__new"),
        target: target.to_string(),
        constructor: format!("{target}_ctor"),
        destructor: format!("{target}_dtor"),
        type_name: type_name.to_string(),
        params: 1,
        owner,
        use_symbol: accessor.map(str::to_string),
        write_symbol: None,
        subscribe_symbol: None,
        callback: Default::default(),
    }
}

/// The declared targets, written the way Rust declares them, followed by the
/// two generated wrapper modules. Both counters live in the provider, so a
/// destructor call that did not happen (or happened twice) is visible.
fn library_source() -> String {
    let mut source = String::from(
        r##"// the provider's side of the declared handle targets
static WIDGET_LIVE: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
static WIDGET_DROPS: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
static GADGET_DROPS: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

#[export_name = "avm_widget_ctor"]
pub extern "C" fn widget_ctor(value: i64) -> *mut core::ffi::c_void {
    WIDGET_LIVE.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    Box::into_raw(Box::new(value)) as *mut core::ffi::c_void
}

#[export_name = "avm_widget_dtor"]
pub unsafe extern "C" fn widget_dtor(ptr: *mut core::ffi::c_void) {
    if ptr.is_null() {
        return;
    }
    WIDGET_LIVE.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    WIDGET_DROPS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    drop(Box::from_raw(ptr as *mut i64));
}

#[export_name = "avm_gadget_ctor"]
pub extern "C" fn gadget_ctor(value: i64) -> *mut core::ffi::c_void {
    Box::into_raw(Box::new(value)) as *mut core::ffi::c_void
}

#[export_name = "avm_gadget_dtor"]
pub unsafe extern "C" fn gadget_dtor(ptr: *mut core::ffi::c_void) {
    if ptr.is_null() {
        return;
    }
    GADGET_DROPS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    drop(Box::from_raw(ptr as *mut i64));
}

#[export_name = "avm_widget_live"]
pub extern "C" fn widget_live() -> i64 {
    WIDGET_LIVE.load(std::sync::atomic::Ordering::SeqCst)
}

#[export_name = "avm_widget_read"]
pub unsafe extern "C" fn widget_read(ptr: *mut core::ffi::c_void) -> i64 {
    if ptr.is_null() {
        return -1;
    }
    *(ptr as *mut i64)
}

#[export_name = "avm_widget_write"]
pub unsafe extern "C-unwind" fn widget_write(ptr: *mut core::ffi::c_void, value: i64) {
    if !ptr.is_null() {
        *(ptr as *mut i64) = value;
    }
}

#[export_name = "avm_widget_drops"]
pub extern "C" fn widget_drops() -> i64 {
    WIDGET_DROPS.load(std::sync::atomic::Ordering::SeqCst)
}

// U16: a panicking callback trampoline in the same library as the wrapper.
// The catch in `__with` and this panic share one Rust runtime; a panic raised
// in another DSO is a foreign exception Rust refuses to catch, so the fixture
// (like a real host trampoline) keeps the panic on its own side of the ABI.
#[export_name = "avm_widget_panicking_callback"]
pub unsafe extern "C-unwind" fn widget_panicking_callback(_ptr: *mut core::ffi::c_void) -> i64 {
    panic!("the callback failed");
}

#[export_name = "avm_gadget_drops"]
pub extern "C" fn gadget_drops() -> i64 {
    GADGET_DROPS.load(std::sync::atomic::Ordering::SeqCst)
}

// U15: a provider that panics through the `C-unwind` ABI the wrappers
// declare. Its constructor refuses a negative value by panicking and its
// reader always panics, so both catch sites are exercised; the value it does
// create stays live and disposable.
static FAULT_LIVE: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

#[export_name = "avm_fault_ctor"]
pub extern "C-unwind" fn fault_ctor(value: i64) -> *mut core::ffi::c_void {
    if value < 0 {
        panic!("the provider constructor failed");
    }
    FAULT_LIVE.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    Box::into_raw(Box::new(value)) as *mut core::ffi::c_void
}

#[export_name = "avm_fault_dtor"]
pub unsafe extern "C" fn fault_dtor(ptr: *mut core::ffi::c_void) {
    if ptr.is_null() {
        return;
    }
    FAULT_LIVE.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    drop(Box::from_raw(ptr as *mut i64));
}

#[export_name = "avm_fault_read"]
pub extern "C-unwind" fn fault_read(_ptr: *mut core::ffi::c_void) -> i64 {
    panic!("the provider reader failed");
}

#[export_name = "avm_fault_live"]
pub extern "C" fn fault_live() -> i64 {
    FAULT_LIVE.load(std::sync::atomic::Ordering::SeqCst)
}

"##,
    );
    let mut widget = handle_adapter("avm_widget", "widget", 1, Some("avm_widget_read"));
    widget.write_symbol = Some("avm_widget_write".to_string());
    let gadget = handle_adapter("avm_gadget", "gadget", 2, None);
    let fault = handle_adapter("avm_fault", "fault", 3, Some("avm_fault_read"));
    for (i, adapter) in [&widget, &gadget, &fault].iter().enumerate() {
        source.push_str(&format!(
            "mod w{i} {{\n{}\n}}\n",
            render_handle_wrapper(adapter).expect("render")
        ));
    }
    source
}

fn compiled_library() -> PathBuf {
    use std::sync::OnceLock;
    static LIBRARY: OnceLock<PathBuf> = OnceLock::new();
    LIBRARY
        .get_or_init(|| {
            let dir = scratch("wrappers");
            let file = dir.join("lib.rs");
            std::fs::write(&file, library_source()).expect("write library");
            let deps = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/debug/deps");
            let rlib = adapter_rt_rlib();
            let out = dir.join("libhandles.so");
            let output = {
                let _build = native_build_lock();
                Command::new("rustc")
                    .arg("--crate-type=cdylib")
                    .arg("--edition=2021")
                    .arg("--crate-name=handle_wrappers")
                    .arg("-L")
                    .arg(format!("dependency={}", deps.display()))
                    .arg("--extern")
                    .arg(format!("avm_adapter_rt={}", rlib.display()))
                    .arg("-o")
                    .arg(&out)
                    .arg(&file)
                    .output()
                    .expect("spawn rustc")
            };
            assert!(
                output.status.success(),
                "the provider and its generated wrappers must compile:\n{}",
                String::from_utf8_lossy(&output.stderr)
            );
            out
        })
        .clone()
}

struct Library(*mut libc::c_void);

impl Library {
    fn open(path: &Path) -> Self {
        let c = CString::new(path.to_str().expect("utf-8 path")).expect("no NUL");
        let handle = unsafe { libc::dlopen(c.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        assert!(!handle.is_null(), "dlopen {}", path.display());
        Self(handle)
    }

    fn symbol(&self, name: &str) -> *mut libc::c_void {
        let c = CString::new(name).expect("no NUL");
        let ptr = unsafe { libc::dlsym(self.0, c.as_ptr()) };
        assert!(!ptr.is_null(), "dlsym {name}");
        ptr
    }

    fn try_symbol(&self, name: &str) -> Option<*mut libc::c_void> {
        let c = CString::new(name).expect("no NUL");
        let ptr = unsafe { libc::dlsym(self.0, c.as_ptr()) };
        if ptr.is_null() {
            None
        } else {
            Some(ptr)
        }
    }

    fn new_fn(&self, name: &str) -> unsafe extern "C" fn(i64, *mut i64) -> i64 {
        unsafe { std::mem::transmute(self.symbol(name)) }
    }

    fn use_fn(&self, name: &str) -> unsafe extern "C" fn(i64, i64, *mut i64) -> i64 {
        unsafe { std::mem::transmute(self.symbol(name)) }
    }

    fn dispose_fn(&self, name: &str) -> unsafe extern "C" fn(i64, i64) -> i64 {
        unsafe { std::mem::transmute(self.symbol(name)) }
    }

    fn write_fn(&self, name: &str) -> unsafe extern "C" fn(i64, i64, i64) -> i64 {
        unsafe { std::mem::transmute(self.symbol(name)) }
    }

    #[allow(clippy::type_complexity)]
    fn with_fn(
        &self,
        name: &str,
    ) -> unsafe extern "C" fn(
        i64,
        i64,
        Option<unsafe extern "C-unwind" fn(*mut libc::c_void) -> i64>,
        *mut i64,
    ) -> i64 {
        unsafe { std::mem::transmute(self.symbol(name)) }
    }

    fn count_fn(&self, name: &str) -> unsafe extern "C" fn() -> i64 {
        unsafe { std::mem::transmute(self.symbol(name)) }
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        unsafe {
            libc::dlclose(self.0);
        }
    }
}

/// The wrappers' provider counters (`live`, `drops`) are statics in the loaded
/// library, and tests run in parallel, so two tests sharing one image would
/// read each other's numbers. `dlopen` keys on the file, so each test gets its
/// own copy of the compiled wrappers and therefore its own statics.
fn fresh_library(name: &str) -> PathBuf {
    let dir = scratch(name);
    let copy = dir.join("libhandles.so");
    std::fs::copy(compiled_library(), &copy).expect("copy the compiled wrappers");
    copy
}

#[test]
fn the_generated_wrappers_create_and_destroy_a_provider_value_once() {
    let lib = Library::open(&fresh_library("create"));
    let widget_new = lib.new_fn("avm_widget__new");
    let widget_dispose = lib.dispose_fn("avm_widget__dispose");
    let widget_live = lib.count_fn("avm_widget_live");
    let widget_drops = lib.count_fn("avm_widget_drops");
    let gadget_dispose = lib.dispose_fn("avm_gadget__dispose");
    let gadget_drops = lib.count_fn("avm_gadget_drops");

    // 1. A constructor writes two words and reports done.
    let mut words = [0i64; 2];
    let status = unsafe { widget_new(7, words.as_mut_ptr()) };
    assert_eq!(status, 0, "the constructor reports done");
    assert_ne!(words, [0, 0], "the handle is not the null pair");
    assert_eq!(unsafe { widget_live() }, 1);
    assert_eq!(unsafe { widget_drops() }, 0, "nothing is freed yet");

    // 2. Disposing the same words frees exactly once; the second attempt is a
    //    refusal, not a second destructor call.
    let status = unsafe { widget_dispose(words[0], words[1]) };
    assert_eq!(status, 0, "the first dispose succeeds");
    assert_eq!(unsafe { widget_live() }, 0);
    assert_eq!(unsafe { widget_drops() }, 1);
    let status = unsafe { widget_dispose(words[0], words[1]) };
    assert_ne!(status, 0, "the second dispose is refused");
    assert_eq!(
        unsafe { widget_drops() },
        1,
        "the destructor did not run twice"
    );

    // 3. Another type's registry refuses these words: the owner tag differs,
    //    so no cross-type destructor is reachable.
    let mut gadget_words = [0i64; 2];
    let gadget_new = lib.new_fn("avm_gadget__new");
    assert_eq!(unsafe { gadget_new(9, gadget_words.as_mut_ptr()) }, 0);
    assert_ne!(
        unsafe { gadget_dispose(words[0], words[1]) },
        0,
        "a widget's words do not dispose a gadget's table entry"
    );
    assert_eq!(
        unsafe { gadget_dispose(gadget_words[0], gadget_words[1]) },
        0,
        "the gadget's own words still work"
    );
    assert_eq!(unsafe { gadget_drops() }, 1);

    // 4. A slot reused after disposal bumps its generation, so the old words
    //    stay stale and the new value survives their refusal.
    let mut first = [0i64; 2];
    assert_eq!(unsafe { widget_new(1, first.as_mut_ptr()) }, 0);
    assert_eq!(unsafe { widget_dispose(first[0], first[1]) }, 0);
    let mut reused = [0i64; 2];
    assert_eq!(unsafe { widget_new(2, reused.as_mut_ptr()) }, 0);
    assert_eq!(
        reused[0], first[0],
        "the same slot is handed out again (same low word)"
    );
    assert_ne!(reused[1], first[1], "but its generation moved on");
    assert_ne!(
        unsafe { widget_dispose(first[0], first[1]) },
        0,
        "the stale words are refused"
    );
    assert_eq!(
        unsafe { widget_live() },
        1,
        "the live value was not touched"
    );
    assert_eq!(unsafe { widget_dispose(reused[0], reused[1]) }, 0);
    assert_eq!(unsafe { widget_live() }, 0);

    // 5. Forged words: a previous provider generation, a null out pointer and
    //    the null pair are all refusals before any provider code runs.
    let mut live = [0i64; 2];
    assert_eq!(unsafe { widget_new(5, live.as_mut_ptr()) }, 0);
    assert_ne!(
        unsafe { widget_dispose(live[0], live[1] + (1 << 32)) },
        0,
        "a future provider generation is not this provider"
    );
    assert_eq!(unsafe { widget_live() }, 1);
    assert_ne!(
        unsafe { widget_new(6, std::ptr::null_mut()) },
        0,
        "a null out pointer is refused"
    );
    assert_eq!(unsafe { widget_live() }, 1, "nothing was allocated for it");
    assert_ne!(
        unsafe { widget_dispose(0, 0) },
        0,
        "the null pair is refused"
    );
    assert_eq!(unsafe { widget_dispose(live[0], live[1]) }, 0);
    assert_eq!(unsafe { widget_live() }, 0);
}

#[test]
fn the_reading_wrapper_hands_back_the_provider_value() {
    let lib = Library::open(&fresh_library("use"));
    let widget_new = lib.new_fn("avm_widget__new");
    let widget_dispose = lib.dispose_fn("avm_widget__dispose");
    let widget_use = lib.use_fn("avm_widget__use");
    let widget_live = lib.count_fn("avm_widget_live");
    let widget_drops = lib.count_fn("avm_widget_drops");

    let mut words = [0i64; 2];
    assert_eq!(unsafe { widget_new(41, words.as_mut_ptr()) }, 0);

    // 1. The reader resolves the words through the same registry the
    //    constructor wrote them to, and the provider's accessor is what turns
    //    its pointer into the word the module reads.
    let mut out = [0i64; 1];
    assert_eq!(
        unsafe { widget_use(words[0], words[1], out.as_mut_ptr()) },
        0,
        "reading a live handle succeeds"
    );
    assert_eq!(out[0], 41, "the value the constructor stored");
    assert_eq!(unsafe { widget_live() }, 1, "reading does not destroy");

    // 2. A refusal leaves the out slot untouched: no provider code ran, so
    //    the module cannot mistake an old word for a fresh read.
    let mut untouched = [-9i64; 1];
    assert_ne!(
        unsafe { widget_use(words[0], words[1] + (1 << 32), untouched.as_mut_ptr()) },
        0,
        "a future provider generation is not this table"
    );
    assert_eq!(untouched[0], -9, "a refusal does not write the out slot");
    assert_ne!(
        unsafe { widget_use(0, 0, untouched.as_mut_ptr()) },
        0,
        "the null pair is refused"
    );
    assert_eq!(untouched[0], -9);
    assert_ne!(
        unsafe { widget_use(words[0], words[1], std::ptr::null_mut()) },
        0,
        "a null out pointer is refused"
    );

    // 3. After disposal the words are stale, so the reader refuses them too —
    //    the read path cannot see a value the destroy path already freed.
    assert_eq!(unsafe { widget_dispose(words[0], words[1]) }, 0);
    assert_ne!(
        unsafe { widget_use(words[0], words[1], out.as_mut_ptr()) },
        0,
        "a destroyed handle is not readable"
    );
    assert_eq!(out[0], 41, "the refusal did not rewrite the last read");
    assert_eq!(unsafe { widget_drops() }, 1);

    // 4. A target with no `use` line gets no reading wrapper: the descriptor
    //    decides, so a provider cannot be made to expose a reader it never
    //    named.
    assert!(
        lib.try_symbol("avm_gadget__use").is_none(),
        "a descriptor without `use` renders no `__use` wrapper"
    );
}

static WITH_CALLS: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
static WITH_SEEN: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

/// The "Austral callback": it is handed the provider's own pointer, sees the
/// value for the duration of the call, and gives one word back.
unsafe extern "C-unwind" fn widget_double(ptr: *mut libc::c_void) -> i64 {
    WITH_CALLS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    if ptr.is_null() {
        return -1;
    }
    let value = *(ptr as *mut i64);
    WITH_SEEN.store(value, std::sync::atomic::Ordering::SeqCst);
    value * 2
}

#[test]
fn the_scoped_borrow_lends_the_value_and_keeps_it_live() {
    let lib = Library::open(&fresh_library("with"));
    let widget_new = lib.new_fn("avm_widget__new");
    let widget_with = lib.with_fn("avm_widget__with");
    let widget_dispose = lib.dispose_fn("avm_widget__dispose");
    let widget_live = lib.count_fn("avm_widget_live");
    let widget_drops = lib.count_fn("avm_widget_drops");
    WITH_CALLS.store(0, std::sync::atomic::Ordering::SeqCst);

    let mut words = [0i64; 2];
    assert_eq!(unsafe { widget_new(41, words.as_mut_ptr()) }, 0);

    // 1. The callback is called with the provider's pointer, sees the value,
    //    and its word is what the caller receives — the module never gets the
    //    pointer and never gets the value itself.
    let mut out = [-7i64; 1];
    assert_eq!(
        unsafe { widget_with(words[0], words[1], Some(widget_double), out.as_mut_ptr()) },
        0,
        "lending a live handle succeeds"
    );
    assert_eq!(out[0], 82, "the callback's word came back");
    assert_eq!(
        WITH_SEEN.load(std::sync::atomic::Ordering::SeqCst),
        41,
        "the callback saw the provider's value"
    );
    assert_eq!(unsafe { widget_live() }, 1, "lending does not destroy");

    // 2. The borrow was scoped: the same words are still the caller's to
    //    dispose, and the destructor runs exactly once when they are.
    assert_eq!(unsafe { widget_dispose(words[0], words[1]) }, 0);
    assert_eq!(unsafe { widget_drops() }, 1);

    // 3. Every refusal is before the callback: a stale pair, a null callback
    //    and a null out pointer each leave the callback uncalled and the out
    //    slot untouched.
    let calls = WITH_CALLS.load(std::sync::atomic::Ordering::SeqCst);
    let mut untouched = [-9i64; 1];
    assert_ne!(
        unsafe {
            widget_with(
                words[0],
                words[1],
                Some(widget_double),
                untouched.as_mut_ptr(),
            )
        },
        0,
        "a destroyed handle is not lendable"
    );
    assert_ne!(
        unsafe {
            widget_with(
                words[0],
                words[1] + (1 << 32),
                Some(widget_double),
                untouched.as_mut_ptr(),
            )
        },
        0,
        "a future provider generation is not this table"
    );
    assert_ne!(
        unsafe { widget_with(0, 0, Some(widget_double), untouched.as_mut_ptr()) },
        0,
        "the null pair is refused"
    );
    assert_eq!(
        WITH_CALLS.load(std::sync::atomic::Ordering::SeqCst),
        calls,
        "no refusal reached the callback"
    );
    assert_eq!(untouched[0], -9, "a refusal does not write the out slot");

    let mut live = [0i64; 2];
    assert_eq!(unsafe { widget_new(3, live.as_mut_ptr()) }, 0);
    assert_ne!(
        unsafe { widget_with(live[0], live[1], None, untouched.as_mut_ptr()) },
        0,
        "a null callback is refused"
    );
    assert_ne!(
        unsafe { widget_with(live[0], live[1], Some(widget_double), std::ptr::null_mut()) },
        0,
        "a null out pointer is refused"
    );
    assert_eq!(
        WITH_CALLS.load(std::sync::atomic::Ordering::SeqCst),
        calls,
        "a refused call does not lend the value"
    );
    assert_eq!(unsafe { widget_dispose(live[0], live[1]) }, 0);
    assert_eq!(unsafe { widget_live() }, 0);
}

// U16: the callback runs without the registry lock, under an immutable claim,
// through a call-scoped checked token. The three properties are observable from
// outside: a panic is a status word, a nested call is allowed, and a mutation
// of the lent value is refused until the callback has returned.
thread_local! {
    static LENT_WORDS: std::cell::Cell<(i64, i64)> = const { std::cell::Cell::new((0, 0)) };
    static NESTED_STATUS: std::cell::Cell<i64> = const { std::cell::Cell::new(i64::MIN) };
    static MUTATE_STATUS: std::cell::Cell<i64> = const { std::cell::Cell::new(i64::MIN) };
}

static WITH_POINTER: std::sync::OnceLock<
    unsafe extern "C" fn(
        i64,
        i64,
        Option<unsafe extern "C-unwind" fn(*mut libc::c_void) -> i64>,
        *mut i64,
    ) -> i64,
> = std::sync::OnceLock::new();
static BORROW_MUT_POINTER: std::sync::OnceLock<
    unsafe extern "C" fn(i64, i64, *mut i64) -> i64,
> = std::sync::OnceLock::new();

unsafe extern "C-unwind" fn inner_reader(ptr: *mut libc::c_void) -> i64 {
    if ptr.is_null() {
        return -1;
    }
    *(ptr as *mut i64) + 1
}

unsafe extern "C-unwind" fn rooted_callback(ptr: *mut libc::c_void) -> i64 {
    let (lo, hi) = LENT_WORDS.with(|words| words.get());
    let borrow_mut = *BORROW_MUT_POINTER.get().expect("borrow_mut installed");
    let widget_with = *WITH_POINTER.get().expect("with installed");

    // A mutation of the borrowed value is refused by the live claim, but it is
    // a status, not a deadlock or a second mutable reference.
    let mut token = [0i64; 2];
    let mutate = unsafe { borrow_mut(lo, hi, token.as_mut_ptr()) };
    MUTATE_STATUS.with(|status| status.set(mutate));

    // A second immutable borrow through a nested `__with` is valid: the claims
    // coexist and neither holds the table lock.
    let mut nested = [-1i64; 1];
    let nested_status = unsafe { widget_with(lo, hi, Some(inner_reader), nested.as_mut_ptr()) };
    NESTED_STATUS.with(|status| status.set(nested_status));

    if ptr.is_null() || mutate == 0 || nested_status != 0 {
        return -1;
    }
    *(ptr as *mut i64) + nested[0]
}

#[test]
fn a_callback_panic_is_a_status_word_and_the_value_survives() {
    let lib = Library::open(&fresh_library("with-panic"));
    let widget_new = lib.new_fn("avm_widget__new");
    let widget_with = lib.with_fn("avm_widget__with");
    let widget_dispose = lib.dispose_fn("avm_widget__dispose");
    let widget_live = lib.count_fn("avm_widget_live");
    let widget_drops = lib.count_fn("avm_widget_drops");

    let panicking: unsafe extern "C-unwind" fn(*mut libc::c_void) -> i64 =
        unsafe { std::mem::transmute(lib.symbol("avm_widget_panicking_callback")) };

    let mut words = [0i64; 2];
    assert_eq!(unsafe { widget_new(41, words.as_mut_ptr()) }, 0);

    let mut out = [-7i64; 1];
    assert_eq!(
        unsafe { widget_with(words[0], words[1], Some(panicking), out.as_mut_ptr()) },
        2,
        "a caught callback panic is `STATUS_PANIC`, not a value"
    );
    assert_eq!(out[0], -7, "a panicking callback writes no out word");
    assert_eq!(unsafe { widget_live() }, 1, "the panic did not destroy");

    // The claim was released on the panic path too, so the caller can still
    // destroy the value it lent.
    assert_eq!(unsafe { widget_dispose(words[0], words[1]) }, 0);
    assert_eq!(unsafe { widget_drops() }, 1);
}

#[test]
fn a_callback_cannot_mutate_the_value_it_borrowed() {
    let lib = Library::open(&fresh_library("with-claim"));
    let widget_new = lib.new_fn("avm_widget__new");
    let widget_with = lib.with_fn("avm_widget__with");
    let widget_borrow_mut = lib.use_fn("avm_widget__borrow_mut");
    let widget_write = lib.write_fn("avm_widget__write");
    let widget_release = lib.dispose_fn("avm_widget__release");
    let widget_use = lib.use_fn("avm_widget__use");
    let widget_dispose = lib.dispose_fn("avm_widget__dispose");
    let widget_live = lib.count_fn("avm_widget_live");
    let widget_drops = lib.count_fn("avm_widget_drops");

    WITH_POINTER
        .set(widget_with)
        .unwrap_or_else(|_| panic!("installed once"));
    BORROW_MUT_POINTER
        .set(widget_borrow_mut)
        .unwrap_or_else(|_| panic!("installed once"));

    let mut words = [0i64; 2];
    assert_eq!(unsafe { widget_new(41, words.as_mut_ptr()) }, 0);
    LENT_WORDS.with(|lent| lent.set((words[0], words[1])));

    let mut out = [-1i64; 1];
    assert_eq!(
        unsafe { widget_with(words[0], words[1], Some(rooted_callback), out.as_mut_ptr()) },
        0,
        "a nested valid callback and a refused mutation are both statuses"
    );
    assert_eq!(out[0], 83, "the callback saw 41 and its nested call saw 42");
    assert_ne!(
        MUTATE_STATUS.with(|status| status.get()),
        0,
        "the live claim refused the mutation"
    );
    assert_eq!(
        NESTED_STATUS.with(|status| status.get()),
        0,
        "a nested immutable borrow is valid"
    );
    assert_eq!(unsafe { widget_live() }, 1, "no refusal destroyed the value");

    // After the callback the claim is gone, so the same mutation succeeds.
    let mut token = [0i64; 2];
    assert_eq!(unsafe { widget_borrow_mut(words[0], words[1], token.as_mut_ptr()) }, 0);
    assert_eq!(unsafe { widget_write(token[0], token[1], 99) }, 0);
    assert_eq!(unsafe { widget_release(token[0], token[1]) }, 0);

    let mut read = [-1i64; 1];
    assert_eq!(unsafe { widget_use(words[0], words[1], read.as_mut_ptr()) }, 0);
    assert_eq!(read[0], 99, "the post-callback mutation is the module's");

    assert_eq!(unsafe { widget_dispose(words[0], words[1]) }, 0);
    assert_eq!(unsafe { widget_drops() }, 1);
}

#[test]
fn a_held_view_blocks_disposal_until_the_module_releases_it() {
    let lib = Library::open(&fresh_library("view"));
    let widget_new = lib.new_fn("avm_widget__new");
    let widget_borrow = lib.use_fn("avm_widget__borrow");
    let widget_view = lib.use_fn("avm_widget__view");
    let widget_release = lib.dispose_fn("avm_widget__release");
    let widget_dispose = lib.dispose_fn("avm_widget__dispose");
    let widget_live = lib.count_fn("avm_widget_live");
    let widget_drops = lib.count_fn("avm_widget_drops");

    let mut words = [0i64; 2];
    assert_eq!(unsafe { widget_new(41, words.as_mut_ptr()) }, 0);

    // 1. The module mints a view token and reads through it.
    let mut token = [0i64; 2];
    assert_eq!(
        unsafe { widget_borrow(words[0], words[1], token.as_mut_ptr()) },
        0,
        "a live handle can be viewed"
    );
    assert_ne!(token, [0, 0], "the token is not the refusal pair");
    let mut out = [-1i64; 1];
    assert_eq!(
        unsafe { widget_view(token[0], token[1], out.as_mut_ptr()) },
        0,
        "the held view reads the provider's word"
    );
    assert_eq!(out[0], 41);

    // 2. While the module holds the view, disposal is refused — the value
    //    cannot be freed under a token the module still has.
    assert_ne!(
        unsafe { widget_dispose(words[0], words[1]) },
        0,
        "a held view blocks disposal"
    );
    assert_eq!(unsafe { widget_live() }, 1);
    assert_eq!(unsafe { widget_drops() }, 0);

    // 3. After the release the same words dispose exactly once, and the token
    //    is dead: a second release and a post-release read are refusals that
    //    leave the out slot untouched.
    assert_eq!(unsafe { widget_release(token[0], token[1]) }, 0);
    assert_ne!(
        unsafe { widget_release(token[0], token[1]) },
        0,
        "a token is released once"
    );
    let mut untouched = [-9i64; 1];
    assert_ne!(
        unsafe { widget_view(token[0], token[1], untouched.as_mut_ptr()) },
        0,
        "a released view reads nothing"
    );
    assert_eq!(untouched[0], -9, "a refusal does not write the out slot");
    assert_eq!(unsafe { widget_dispose(words[0], words[1]) }, 0);
    assert_eq!(unsafe { widget_drops() }, 1);

    // 4. A null out and the zero token are refusals, not claims: the module
    //    checking only the status word can never release claim 0.
    assert_ne!(
        unsafe { widget_borrow(words[0], words[1], std::ptr::null_mut()) },
        0,
        "a null out pointer is refused"
    );
    assert_ne!(
        unsafe { widget_view(0, 0, out.as_mut_ptr()) },
        0,
        "the zero token names no view"
    );
    assert_ne!(unsafe { widget_release(0, 0) }, 0);
}

#[test]
fn a_panic_abort_provider_aborts_the_worker_instead_of_reporting_a_status() {
    // The generated wrappers catch an unwinding panic with
    // `std::panic::catch_unwind`. A provider built with `panic = "abort"`
    // never unwinds: the process aborts, which is the documented worker-crash
    // contract, not a `STATUS_PANIC` word.
    //
    // The fixture is self-contained instead of linking the avm-adapter-rt rlib: this
    // toolchain refuses to link a crate whose `crate-type` includes `cdylib`
    // into a `panic=abort` binary ("requires panic strategy `unwind`"). The
    // catch site below is the same `catch_unwind` the rendered wrapper uses.
    let dir = scratch("abort");
    let file = dir.join("main.rs");
    let source = r##"
#[export_name = "fault_provider"]
pub extern "C-unwind" fn fault_provider() {
    panic!("the provider panicked");
}

fn main() {
    let caught = std::panic::catch_unwind(|| unsafe { fault_provider() });
    if caught.is_ok() {
        // Reaching this line would mean the abort was swallowed.
        std::process::exit(0);
    }
    std::process::exit(3);
}
"##;
    std::fs::write(&file, source).expect("write abort fixture");
    let out = dir.join("abort-provider");
    let output = {
        let _build = native_build_lock();
        Command::new("rustc")
            .arg("--edition=2021")
            .arg("-C")
            .arg("panic=abort")
            .arg("--crate-name=abort_provider")
            .arg("-o")
            .arg(&out)
            .arg(&file)
            .output()
            .expect("spawn rustc")
    };
    assert!(
        output.status.success(),
        "the abort fixture must compile:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let status = Command::new(&out).status().expect("run the abort fixture");
    use std::os::unix::process::ExitStatusExt;
    assert_eq!(
        status.signal(),
        Some(libc::SIGABRT),
        "a `panic=abort` provider must crash the worker, not return a status: {status:?}"
    );
}

#[test]
fn a_mutable_view_writes_and_the_write_is_visible_after_release() {
    let lib = Library::open(&fresh_library("mutview"));
    let widget_new = lib.new_fn("avm_widget__new");
    let widget_borrow = lib.use_fn("avm_widget__borrow");
    let widget_borrow_mut = lib.use_fn("avm_widget__borrow_mut");
    let widget_write = lib.write_fn("avm_widget__write");
    let widget_view = lib.use_fn("avm_widget__view");
    let widget_use = lib.use_fn("avm_widget__use");
    let widget_release = lib.dispose_fn("avm_widget__release");
    let widget_dispose = lib.dispose_fn("avm_widget__dispose");

    let mut words = [0i64; 2];
    assert_eq!(unsafe { widget_new(41, words.as_mut_ptr()) }, 0);

    // 1. A read-only token is not a writer: the registry refuses it.
    let mut reader = [0i64; 2];
    assert_eq!(
        unsafe { widget_borrow(words[0], words[1], reader.as_mut_ptr()) },
        STATUS_OK
    );
    assert_ne!(
        unsafe { widget_write(reader[0], reader[1], 7) },
        STATUS_OK,
        "an immutable view cannot write"
    );
    assert_eq!(unsafe { widget_release(reader[0], reader[1]) }, STATUS_OK);

    // 2. An exclusive token writes, still blocks disposal, and the value reads
    //    back through the token while the view is live.
    let mut token = [0i64; 2];
    assert_eq!(
        unsafe { widget_borrow_mut(words[0], words[1], token.as_mut_ptr()) },
        STATUS_OK
    );
    assert_ne!(
        unsafe { widget_dispose(words[0], words[1]) },
        STATUS_OK,
        "a mutable view still blocks disposal"
    );
    assert_eq!(unsafe { widget_write(token[0], token[1], 7) }, STATUS_OK);
    let mut out = [-1i64; 1];
    assert_eq!(
        unsafe { widget_view(token[0], token[1], out.as_mut_ptr()) },
        STATUS_OK
    );
    assert_eq!(out[0], 7);
    assert_eq!(unsafe { widget_release(token[0], token[1]) }, STATUS_OK);

    // 3. The write is what the provider now holds: `__use` reads it, and a
    //    released token cannot write again.
    assert_ne!(
        unsafe { widget_write(token[0], token[1], 9) },
        STATUS_OK,
        "a released token is not a writer"
    );
    assert_eq!(
        unsafe { widget_use(words[0], words[1], out.as_mut_ptr()) },
        STATUS_OK
    );
    assert_eq!(out[0], 7, "the mutation is visible after the view ends");
    assert_eq!(unsafe { widget_dispose(words[0], words[1]) }, STATUS_OK);
}

#[test]
fn a_panicking_provider_is_a_status_word_and_keeps_the_value_live() {
    let lib = Library::open(&fresh_library("panic"));
    let fault_new = lib.new_fn("avm_fault__new");
    let fault_use = lib.use_fn("avm_fault__use");
    let fault_borrow = lib.use_fn("avm_fault__borrow");
    let fault_view = lib.use_fn("avm_fault__view");
    let fault_release = lib.dispose_fn("avm_fault__release");
    let fault_dispose = lib.dispose_fn("avm_fault__dispose");
    let fault_live = lib.count_fn("avm_fault_live");

    // 1. A panicking constructor is caught before the ABI: the status says so
    //    and nothing is stored or written through `out`.
    let mut words = [-9i64; 2];
    assert_eq!(
        unsafe { fault_new(-1, words.as_mut_ptr()) },
        STATUS_PANIC,
        "a provider panic is not read as success or refusal"
    );
    assert_eq!(words, [-9, -9], "a caught panic writes no handle");
    assert_eq!(unsafe { fault_live() }, 0, "no value was stored");

    // 2. A live value whose reader panics: the panic becomes a status, the out
    //    slot stays untouched, and the value is still live and disposable.
    assert_eq!(unsafe { fault_new(5, words.as_mut_ptr()) }, STATUS_OK);
    let mut out = [-9i64; 1];
    assert_eq!(
        unsafe { fault_use(words[0], words[1], out.as_mut_ptr()) },
        STATUS_PANIC
    );
    assert_eq!(out[0], -9, "a panicking reader writes nothing");

    // 3. The same through a held view; the claim survives the panic, so the
    //    module can still release and dispose, and the value dies once.
    let mut token = [0i64; 2];
    assert_eq!(
        unsafe { fault_borrow(words[0], words[1], token.as_mut_ptr()) },
        STATUS_OK
    );
    assert_eq!(
        unsafe { fault_view(token[0], token[1], out.as_mut_ptr()) },
        STATUS_PANIC
    );
    assert_eq!(out[0], -9);
    assert_eq!(unsafe { fault_release(token[0], token[1]) }, STATUS_OK);
    assert_eq!(unsafe { fault_dispose(words[0], words[1]) }, STATUS_OK);
    assert_eq!(unsafe { fault_live() }, 0);
}

/// A tiny provider for the reload test. Its symbols are named apart from the
/// other tests' provider on purpose: the wrapper crates this test loads are
/// separate images that bind these symbols from the global scope, and a
/// shared `avm_widget_ctor` would let the loader pick the other provider.
const HOT_PROVIDER: &str = r##"
static HOT_LIVE: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

#[export_name = "avm_hotbuild_ctor"]
pub extern "C" fn hot_ctor(value: i64) -> *mut core::ffi::c_void {
    HOT_LIVE.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    Box::into_raw(Box::new(value)) as *mut core::ffi::c_void
}

#[export_name = "avm_hotbuild_dtor"]
pub unsafe extern "C" fn hot_dtor(ptr: *mut core::ffi::c_void) {
    if ptr.is_null() {
        return;
    }
    HOT_LIVE.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    drop(Box::from_raw(ptr as *mut i64));
}

#[export_name = "avm_hotbuild_live"]
pub extern "C" fn hot_live() -> i64 {
    HOT_LIVE.load(std::sync::atomic::Ordering::SeqCst)
}
"##;

/// The provider, built and loaded the way `main.rs` step 2 loads it: one
/// cdylib, mapped globally so the adapter crates built later can bind its
/// constructors and destructors with `RTLD_NOW`.
fn hot_provider() -> PathBuf {
    // One copy per process: the adapter crates bind `avm_hot_*` through
    // `RTLD_GLOBAL`, so a second copy would make `avm_hot_live` in this test
    // read a different registry than the constructors the adapters reached.
    // The reload keeps its own adapter tables, which is the part under test.
    static PROVIDER: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    if let Some(path) = PROVIDER.get() {
        return path.clone();
    }
    let dir = scratch("hot-provider");
    let file = dir.join("lib.rs");
    std::fs::write(&file, HOT_PROVIDER).expect("write provider");
    let out = dir.join("libhot_provider.so");
    let output = {
        let _build = native_build_lock();
        Command::new("rustc")
            .arg("--crate-type=cdylib")
            .arg("--edition=2021")
            .arg("--crate-name=hot_provider")
            .arg("-o")
            .arg(&out)
            .arg(&file)
            .output()
            .expect("spawn rustc")
    };
    assert!(
        output.status.success(),
        "the provider must compile:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    umbrella::policy::dlopen(&out).expect("load the provider globally");
    PROVIDER.get_or_init(|| out).clone()
}

#[test]
fn a_host_reload_builds_and_loads_the_next_generation() {
    let provider = hot_provider();
    let live = Library::open(&provider).count_fn("avm_hotbuild_live");
    let adapter = handle_adapter("avm_hotbuild", "hot", 1, None);
    let adapters = [GeneratedAdapter::Handle(&adapter)];

    // The host's own build path, twice: each call renders at the next provider
    // generation and writes a new artifact, and the reload *loads* the second
    // one instead of rendering into the previous crate.
    let first = {
        let _build = native_build_lock();
        umbrella::adapters::build_next(&adapters).expect("first build")
    };
    umbrella::adapters::load(&first).expect("load the first adapter crate");

    assert!(first.generation >= 1, "generation 0 is reserved");
    let second = {
        let _build = native_build_lock();
        umbrella::adapters::build_next(&adapters).expect("reload build")
    };
    umbrella::adapters::load(&second).expect("load the reloaded adapter crate");
    // Compared by order, not by adjacency: the generation counter is shared by
    // every test in this binary, so another test's build can land between the
    // two here when the suite runs in parallel, and `first + 1` would then
    // describe the scheduler rather than the reload.
    assert!(
        second.generation > first.generation,
        "a reload is a later build, not a second render of the same one \
         ({} then {})",
        first.generation,
        second.generation
    );
    assert_ne!(
        first.path, second.path,
        "a reload writes a new image: dlopen keys on the path, so reusing it \
         would hand back the previous build"
    );

    let old = Library::open(&first.path);
    let reloaded = Library::open(&second.path);
    let first_new = old.new_fn("avm_hotbuild__new");
    let first_dispose = old.dispose_fn("avm_hotbuild__dispose");
    let reload_new = reloaded.new_fn("avm_hotbuild__new");
    let reload_dispose = reloaded.dispose_fn("avm_hotbuild__dispose");

    // One provider value per build: the two tables are separate registries,
    // as a reload's are.
    let mut before = [0i64; 2];
    assert_eq!(unsafe { first_new(1, before.as_mut_ptr()) }, 0);
    let mut after = [0i64; 2];
    assert_eq!(unsafe { reload_new(2, after.as_mut_ptr()) }, 0);
    assert_eq!(unsafe { live() }, 2);

    // The new table refuses the old build's words: the slot they name is this
    // table's slot too, and the value behind it is a different one.
    assert_ne!(
        unsafe { reload_dispose(before[0], before[1]) },
        0,
        "the previous build's words are refused by the reloaded table"
    );
    assert_eq!(
        unsafe { live() },
        2,
        "the refusal ran no destructor: the old value is still alive"
    );

    // The old value is still usable through the table that minted it, which is
    // what "refused by the new build" has to mean rather than "leaked".
    assert_eq!(
        unsafe { first_dispose(before[0], before[1]) },
        0,
        "the previous crate still resolves its own words"
    );
    assert_eq!(unsafe { live() }, 1);
    assert_eq!(unsafe { reload_dispose(after[0], after[1]) }, 0);
    assert_eq!(unsafe { live() }, 0);
}

// A provider for the drain test: two targets share one constructor/destructor,
// so the live counter says whether the replaced generation's values were
// destroyed. Distinct from the hot provider above so the two tests, which run
// in the same process, do not share a counter.
const DRAIN_PROVIDER: &str = r##"
use std::sync::atomic::{AtomicI64, Ordering};
static LIVE: AtomicI64 = AtomicI64::new(0);

#[export_name = "avm_drain_ctor"]
pub extern "C" fn drain_ctor(value: i64) -> *mut core::ffi::c_void {
    LIVE.fetch_add(1, Ordering::SeqCst);
    Box::into_raw(Box::new(value)) as *mut core::ffi::c_void
}

#[export_name = "avm_drain_dtor"]
pub unsafe extern "C" fn drain_dtor(ptr: *mut core::ffi::c_void) {
    if ptr.is_null() {
        return;
    }
    LIVE.fetch_sub(1, Ordering::SeqCst);
    drop(Box::from_raw(ptr as *mut i64));
}

#[export_name = "avm_drain_live"]
pub extern "C" fn drain_live() -> i64 {
    LIVE.load(Ordering::SeqCst)
}
"##;

fn drain_provider() -> PathBuf {
    let dir = scratch("drain-provider");
    let file = dir.join("lib.rs");
    std::fs::write(&file, DRAIN_PROVIDER).expect("write provider");
    let out = dir.join("libdrain_provider.so");
    let output = {
        let _build = native_build_lock();
        Command::new("rustc")
            .arg("--crate-type=cdylib")
            .arg("--edition=2021")
            .arg("--crate-name=drain_provider")
            .arg("-o")
            .arg(&out)
            .arg(&file)
            .output()
            .expect("spawn rustc")
    };
    assert!(
        output.status.success(),
        "the provider must compile:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    umbrella::policy::dlopen(&out).expect("load the provider globally");
    out
}

/// A reload through `load_for_jit` destroys the values the replaced table
/// still owned: the provider's destructors run at replacement instead of the
/// process leaking them, and the old words are stale afterwards.
#[test]
fn a_generation_replacement_drains_the_old_tables_live_values() {
    let provider = drain_provider();
    let live = Library::open(&provider).count_fn("avm_drain_live");
    let mut second_adapter = handle_adapter("avm_drain_next", "hot", 1, None);
    // Both generations construct and destroy the same provider type.
    second_adapter.constructor = "avm_drain_ctor".to_string();
    second_adapter.destructor = "avm_drain_dtor".to_string();
    let first_adapter = handle_adapter("avm_drain", "hot", 1, None);

    let first = {
        let _build = native_build_lock();
        umbrella::adapters::build_next_against(
            &[GeneratedAdapter::Handle(&first_adapter)],
            Some(&provider),
        )
        .expect("build generation one")
    };
    assert!(
        first.drain_symbols.contains(&"avm_drain__drain".to_string()),
        "a handle build must export its drain hook: {:?}",
        first.drain_symbols
    );
    umbrella::adapters::load_for_jit(&first).expect("load generation one");

    let first_lib = Library::open(&first.path);
    let new = first_lib.new_fn("avm_drain__new");
    let dispose = first_lib.dispose_fn("avm_drain__dispose");
    let mut a = [0i64; 2];
    let mut b = [0i64; 2];
    assert_eq!(unsafe { new(1, a.as_mut_ptr()) }, 0);
    assert_eq!(unsafe { new(2, b.as_mut_ptr()) }, 0);
    assert_eq!(unsafe { live() }, 2);

    let second = {
        let _build = native_build_lock();
        umbrella::adapters::build_next_against(
            &[GeneratedAdapter::Handle(&second_adapter)],
            Some(&provider),
        )
        .expect("reload build")
    };
    umbrella::adapters::load_for_jit(&second).expect("load the reloaded adapter crate");
    assert!(
        second.generation > first.generation,
        "a reload is a later build ({} then {})",
        first.generation,
        second.generation
    );

    assert_eq!(
        unsafe { live() },
        0,
        "replacing the generation must run the destructors of every value it held"
    );
    assert_ne!(
        unsafe { dispose(a[0], a[1]) },
        0,
        "a drained value is stale: its slot moved on"
    );
    assert_eq!(unsafe { live() }, 0, "the refusal ran no second destructor");

    // The new generation is a working table of its own.
    let second_lib = Library::open(&second.path);
    let new_next = second_lib.new_fn("avm_drain_next__new");
    let dispose_next = second_lib.dispose_fn("avm_drain_next__dispose");
    let mut c = [0i64; 2];
    assert_eq!(unsafe { new_next(3, c.as_mut_ptr()) }, 0);
    assert_eq!(unsafe { live() }, 1);
    assert_eq!(unsafe { dispose_next(c[0], c[1]) }, 0);
    assert_eq!(unsafe { live() }, 0);
}

// The provider for the live-reload test. Its own image is loaded once, before
// any wrapper crate, so the wrapper crates' `RTLD_NOW` binding finds these
// symbols. `wait`/`waiting`/`release` are the host-module gate; `remember`/
// `recall` carry the pre-reload handle words out to the host.
const RELOAD_PROVIDER: &str = r##"
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{Duration, Instant};

static LIVE: AtomicI64 = AtomicI64::new(0);
static DROPS: AtomicI64 = AtomicI64::new(0);
static WAITING: AtomicI64 = AtomicI64::new(0);
static RELEASED: AtomicI64 = AtomicI64::new(0);
static HELD_LO: AtomicI64 = AtomicI64::new(0);
static HELD_HI: AtomicI64 = AtomicI64::new(0);

#[export_name = "avm_hot_ctor"]
pub extern "C" fn hot_ctor(value: i64) -> *mut core::ffi::c_void {
    LIVE.fetch_add(1, Ordering::SeqCst);
    Box::into_raw(Box::new(value)) as *mut core::ffi::c_void
}

#[export_name = "avm_hot_dtor"]
pub unsafe extern "C" fn hot_dtor(ptr: *mut core::ffi::c_void) {
    if ptr.is_null() {
        return;
    }
    LIVE.fetch_sub(1, Ordering::SeqCst);
    DROPS.fetch_add(1, Ordering::SeqCst);
    drop(Box::from_raw(ptr as *mut i64));
}

#[export_name = "avm_hot_read"]
pub unsafe extern "C" fn hot_read(ptr: *mut core::ffi::c_void) -> i64 {
    if ptr.is_null() { -1 } else { *(ptr as *mut i64) }
}

#[export_name = "avm_hot_live"]
pub extern "C" fn hot_live() -> i64 { LIVE.load(Ordering::SeqCst) }

#[export_name = "avm_hot_drops"]
pub extern "C" fn hot_drops() -> i64 { DROPS.load(Ordering::SeqCst) }

#[export_name = "avm_hot_wait"]
pub extern "C" fn hot_wait() -> i64 {
    WAITING.store(1, Ordering::SeqCst);
    let start = Instant::now();
    while RELEASED.load(Ordering::SeqCst) == 0 {
        if start.elapsed() > Duration::from_secs(30) {
            WAITING.store(0, Ordering::SeqCst);
            return 1;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    0
}

#[export_name = "avm_hot_waiting"]
pub extern "C" fn hot_waiting() -> i64 { WAITING.load(Ordering::SeqCst) }

#[export_name = "avm_hot_release"]
pub extern "C" fn hot_release() -> i64 {
    RELEASED.store(1, Ordering::SeqCst);
    0
}

#[export_name = "avm_hot_remember"]
pub extern "C" fn hot_remember(lo: i64, hi: i64) -> i64 {
    HELD_LO.store(lo, Ordering::SeqCst);
    HELD_HI.store(hi, Ordering::SeqCst);
    0
}

#[export_name = "avm_hot_recall"]
pub unsafe extern "C" fn hot_recall(out: *mut i64) -> i64 {
    if out.is_null() {
        return 1;
    }
    *out = HELD_LO.load(Ordering::SeqCst);
    *out.add(1) = HELD_HI.load(Ordering::SeqCst);
    0
}
"##;

/// Build the live-reload provider into its own scratch directory. It is not
/// loaded here: the test maps it globally first, because a wrapper crate's
/// `RTLD_NOW` has to find its constructor at load time.
fn reload_provider() -> PathBuf {
    let dir = scratch("reload-provider");
    let file = dir.join("lib.rs");
    std::fs::write(&file, RELOAD_PROVIDER).expect("write provider");
    let out = dir.join("libreload_provider.so");
    let output = {
        let _build = native_build_lock();
        Command::new("rustc")
            .arg("--crate-type=cdylib")
            .arg("--edition=2021")
            .arg("--crate-name=reload_provider")
            .arg("-o")
            .arg(&out)
            .arg(&file)
            .output()
            .expect("spawn rustc")
    };
    assert!(
        output.status.success(),
        "the reload provider must compile:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    out
}

/// The same provider with its own symbol prefix: both reload tests map a
/// provider `RTLD_GLOBAL`, and a shared `avm_hot_*` name would let one test's
/// image answer the other's calls.
fn live_provider() -> PathBuf {
    let dir = scratch("live-provider");
    let file = dir.join("lib.rs");
    std::fs::write(&file, RELOAD_PROVIDER.replace("avm_hot_", "avm_live_"))
        .expect("write provider");
    let out = dir.join("liblive_provider.so");
    let output = {
        let _build = native_build_lock();
        Command::new("rustc")
            .arg("--crate-type=cdylib")
            .arg("--edition=2021")
            .arg("--crate-name=live_provider")
            .arg("-o")
            .arg(&out)
            .arg(&file)
            .output()
            .expect("spawn rustc")
    };
    assert!(
        output.status.success(),
        "the live provider must compile:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    out
}

#[test]
fn a_module_running_across_a_reload_sees_the_next_generation() {
    let front_end = Path::new(env!("CARGO_MANIFEST_DIR")).join("../austral");
    assert!(
        front_end.exists(),
        "the live reload test needs the dune-built front-end at {}; \
         build it with `nix develop \"git+file://$PWD#ocaml\" -c make all`",
        front_end.display()
    );
    let bridge_dir =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../safestos/cranelift/target/release");

    // 1. The provider image, mapped globally before any wrapper crate.
    let provider = live_provider();
    umbrella::policy::dlopen(&provider).expect("load the provider globally");
    let provider_lib = Library::open(&provider);
    let live = provider_lib.count_fn("avm_live_live");
    let drops = provider_lib.count_fn("avm_live_drops");
    let waiting = provider_lib.count_fn("avm_live_waiting");
    let release = provider_lib.count_fn("avm_live_release");
    let recall: unsafe extern "C" fn(*mut i64) -> i64 =
        unsafe { std::mem::transmute(provider_lib.symbol("avm_live_recall")) };

    // 2. The front-end over the real fixture module: CPS bytes plus the
    //    `abi handle 1` descriptor the generator renders.
    let dir = scratch("reload-front-end");
    let cps_path = dir.join("HotHandle.cps");
    let adapters_path = dir.join("HotHandle.adapters");
    let mut command = Command::new(&front_end);
    command
        .arg("compile")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("modules/HotHandle.aum"))
        .arg("--use-cps-jit")
        .arg("--allow-all")
        .arg("--target-type=tc")
        .arg(format!("--emit-cps={}", cps_path.display()))
        .arg(format!("--emit-adapters={}", adapters_path.display()))
        // The front-end's own JIT attempt runs before the wrappers exist; the
        // test compiles the CPS itself with them loaded.
        .env("CPS_JIT_ADVISORY", "1");
    // Always prepend the release bridge directory: cargo puts this workspace's
    // own build on `LD_LIBRARY_PATH`, and that cdylib is built from the bridge
    // with umbrella's feature set, which does not include `hardware-gate`. The
    // front-end links the default-feature bridge, so inheriting it fails at load
    // with `undefined symbol: hardware_bounds_gate`.
    {
        let existing = std::env::var_os("LD_LIBRARY_PATH").unwrap_or_default();
        let joined = if existing.is_empty() {
            bridge_dir.display().to_string()
        } else {
            format!("{}:{}", bridge_dir.display(), existing.to_string_lossy())
        };
        command.env("LD_LIBRARY_PATH", joined);
    }
    let out = command.output().expect("run the front-end");
    assert!(
        out.status.success(),
        "the front-end must typecheck the fixture:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let cps = std::fs::read(&cps_path).expect("read CPS");
    let descriptor_text = std::fs::read_to_string(&adapters_path).expect("read descriptors");
    let mut parsed = HandleAdapter::parse_descriptors(&descriptor_text).expect("parse descriptors");
    assert_eq!(parsed.len(), 1, "the fixture names one handle target");
    let adapter = parsed.remove(0);
    assert_eq!(adapter.target, "avm_live");
    let adapters = [GeneratedAdapter::Handle(&adapter)];

    // 3. The first generation, built and loaded after the provider.
    let first = {
        let _build = native_build_lock();
        umbrella::adapters::build_next(&adapters).expect("first build")
    };
    umbrella::adapters::load(&first).expect("load the first adapter crate");

    // 4. Compile the module with the gate open and the wrappers resolvable.
    austral_cranelift_bridge::auth::set_allow_all();
    let entry = b"liveReload";
    let function = austral_cranelift_bridge::compile_entry_i64(
        cps.as_ptr(),
        cps.len(),
        entry.as_ptr(),
        entry.len(),
        0,
    );
    assert!(!function.is_null(), "the module must compile once the wrappers are loaded");

    // 5. Run it on another thread, so the host can swap the generation while
    //    the module is inside `avm_live_wait`.
    let address = function as usize;
    let run = std::thread::spawn(move || {
        austral_cranelift_bridge::execute_function(address as *const std::ffi::c_void)
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while unsafe { waiting() } == 0 {
        assert!(
            std::time::Instant::now() < deadline,
            "the module never reached the reload gate"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    // 6. The reload: next generation, loaded, and the live forwarders bound to
    //    it. The module was compiled against generation one, and keeps working.
    let second = {
        let _build = native_build_lock();
        umbrella::adapters::build_next(&adapters).expect("reload build")
    };
    umbrella::adapters::load(&second).expect("load the reloaded adapter crate");
    // Order, not adjacency: the counter is process-global and tests run in
    // parallel, so a neighbouring test's build may sit between these two.
    assert!(second.generation > first.generation);
    assert_ne!(first.path, second.path);
    umbrella::adapters::bind(&first.path, &second, &adapter).expect("bind the reload");
    unsafe { release() };

    let result = run.join().expect("the module thread must not panic");
    assert_eq!(
        result, 0,
        "the module reports a wrong step (11 mint, 12 read, 13 gate, \
         14 stale accepted, 18 remember); provider live={}, drops={}, \
         generations {}/{}",
        unsafe { live() },
        unsafe { drops() },
        first.generation,
        second.generation
    );

    // 7. The refusal ran no destructor and the old value is still owned; the
    //    new generation has minted nothing yet.
    assert_eq!(unsafe { live() }, 1, "the pre-reload value is still owned");
    assert_eq!(unsafe { drops() }, 0, "a refused dispose drops nothing");

    // 8. The forwarders the running module called now answer from the new
    //    generation: the same addresses mint, read and dispose a handle whose
    //    words name generation two.
    let forwarding = Library::open(&first.path);
    let mint = forwarding.new_fn("avm_live__new");
    let read = forwarding.use_fn("avm_live__use");
    let dispose = forwarding.dispose_fn("avm_live__dispose");
    let mut fresh = [0i64; 2];
    assert_eq!(unsafe { mint(9, fresh.as_mut_ptr()) }, 0, "post-reload mint");
    assert_eq!(
        (fresh[1] >> 32) as u32,
        second.generation,
        "the post-reload handle names the generation that minted it"
    );
    let mut word = [0i64; 2];
    assert_eq!(unsafe { read(fresh[0], fresh[1], word.as_mut_ptr()) }, 0);
    assert_eq!(word[0], 9, "the forwarder read the value the provider holds");
    assert_eq!(unsafe { dispose(fresh[0], fresh[1]) }, 0);
    assert_eq!(unsafe { live() }, 1);
    assert_eq!(unsafe { drops() }, 1);

    // 9. The old value was not leaked: its own generation still resolves its
    //    words, so the host frees it through the table that minted it.
    let mut words = [0i64; 2];
    assert_eq!(unsafe { recall(words.as_mut_ptr()) }, 0, "recall the words");
    assert_ne!(words, [0, 0], "the fixture recorded a real handle");
    let first_lib = Library::open(&first.path);
    let first_dispose = first_lib.dispose_fn(&HandleAdapter::implementation_symbol(
        &adapter.dispose_symbol(),
        first.generation,
    ));
    assert_eq!(
        unsafe { first_dispose(words[0], words[1]) },
        0,
        "the previous crate still resolves the words its table minted"
    );
    assert_eq!(unsafe { live() }, 0);
    assert_eq!(unsafe { drops() }, 2);
}

#[test]
fn a_forwarder_reaches_the_generation_it_was_bound_to() {
    let dir = scratch("binding-provider");
    let file = dir.join("lib.rs");
    std::fs::write(&file, RELOAD_PROVIDER).expect("write provider");
    let provider = dir.join("libbinding_provider.so");
    let output = {
        let _build = native_build_lock();
        Command::new("rustc")
            .arg("--crate-type=cdylib")
            .arg("--edition=2021")
            .arg("--crate-name=binding_provider")
            .arg("-o")
            .arg(&provider)
            .arg(&file)
            .output()
            .expect("spawn rustc")
    };
    assert!(output.status.success(), "provider build");
    umbrella::policy::dlopen(&provider).expect("load provider");

    let adapter = handle_adapter("avm_hot", "hot", 1, Some("avm_hot_read"));
    let adapters = [GeneratedAdapter::Handle(&adapter)];
    let first = {
        let _build = native_build_lock();
        umbrella::adapters::build_next(&adapters).expect("first build")
    };
    umbrella::adapters::load(&first).expect("load first");
    let second = {
        let _build = native_build_lock();
        umbrella::adapters::build_next(&adapters).expect("second build")
    };
    umbrella::adapters::load(&second).expect("load second");

    let first_lib = Library::open(&first.path);
    let new = first_lib.new_fn("avm_hot__new");
    let dispose = first_lib.dispose_fn("avm_hot__dispose");
    let mut before = [0i64; 2];
    assert_eq!(unsafe { new(5, before.as_mut_ptr()) }, 0);
    assert_eq!((before[1] >> 32) as u32, first.generation);

    umbrella::adapters::bind(&first.path, &second, &adapter).expect("bind");
    let mut after = [0i64; 2];
    assert_eq!(unsafe { new(9, after.as_mut_ptr()) }, 0);
    assert_eq!(
        (after[1] >> 32) as u32,
        second.generation,
        "the forwarder now reaches the bound build's table"
    );
    assert_ne!(
        unsafe { dispose(before[0], before[1]) },
        0,
        "the bound table refuses the previous generation's words"
    );
    assert_eq!(unsafe { dispose(after[0], after[1]) }, 0);
}

/// U30/PKG05: repeated in-process generation reloads stay bounded. Ignored by
/// default so the pinned suite count is unchanged; `scripts/umbrella-budget
/// --phase churn` runs it and parses the `pkg05 ` lines.
///
/// Each reload builds and maps a new adapter image. The images are retained for
/// the process lifetime by design (the JIT holds their addresses), and the
/// staging directories are removed together at exit, so the bound is *per
/// generation*: one descriptor and at most one scratch directory, not zero.
/// What would fail is growth beyond that, which is a leak rather than a reload.
#[test]
#[ignore]
fn pkg05_reload_churn_stays_bounded() {
    fn open_fds() -> usize {
        std::fs::read_dir("/proc/self/fd")
            .map(|entries| entries.count())
            .unwrap_or(0)
    }
    fn adapter_dirs() -> usize {
        std::fs::read_dir(std::env::temp_dir())
            .map(|entries| {
                entries
                    .filter_map(|entry| entry.ok())
                    .filter(|entry| {
                        entry
                            .file_name()
                            .to_string_lossy()
                            .starts_with("umbrella-adapters-")
                    })
                    .count()
            })
            .unwrap_or(0)
    }

    let _provider = hot_provider();
    let adapter = handle_adapter("avm_hotbuild", "hot", 1, None);
    let adapters = [GeneratedAdapter::Handle(&adapter)];
    const ROUNDS: u32 = 6;

    let fd_before = open_fds();
    let dirs_before = adapter_dirs();
    let mut last = 0;
    for _ in 0..ROUNDS {
        let built = {
            let _build = native_build_lock();
            umbrella::adapters::build_next(&adapters).expect("build the next generation")
        };
        umbrella::adapters::load(&built).expect("load the next generation");
        assert!(
            built.generation > last,
            "a reload must advance the generation ({} then {})",
            last, built.generation
        );
        last = built.generation;
    }

    let fd_growth = open_fds().saturating_sub(fd_before);
    let scratch_growth = adapter_dirs().saturating_sub(dirs_before);
    println!("pkg05 reload_generations={ROUNDS}");
    println!("pkg05 reload_fd_growth={fd_growth}");
    println!("pkg05 reload_scratch_dirs={scratch_growth}");

    // One mapped image per generation, plus a small allowance for cargo's own
    // files while the test binary is running.
    assert!(
        fd_growth <= ROUNDS as usize + 2,
        "{fd_growth} descriptor(s) grew over {ROUNDS} reloads"
    );
    assert!(
        scratch_growth <= ROUNDS as usize,
        "{scratch_growth} adapter scratch director(ies) grew over {ROUNDS} reloads"
    );
}

/// U30: handle crossing latency (mint + destroy), measured rather than
/// asserted. Ignored by default; `scripts/umbrella-budget --phase latency`
/// runs it and parses the `budget ` lines.
///
/// The direct side calls the provider's constructor/destructor exactly as Rust
/// declares them; the adapter side calls the generated `__new`/`__dispose`
/// pair, which is the mediated path (slot allocation, generation check).
#[test]
#[ignore]
fn adapter_crossing_latency_is_measured() {
    let provider = hot_provider();
    let adapter = handle_adapter("avm_hotbuild", "hot", 1, None);
    let adapters = [GeneratedAdapter::Handle(&adapter)];
    let built = {
        let _build = native_build_lock();
        umbrella::adapters::build_next(&adapters).expect("build the handle generation")
    };
    umbrella::adapters::load(&built).expect("load the handle generation");

    let wrapper_lib = Library::open(&built.path);
    let new = wrapper_lib.new_fn("avm_hotbuild__new");
    let dispose = wrapper_lib.dispose_fn("avm_hotbuild__dispose");
    let provider_lib = Library::open(&provider);
    let ctor: extern "C" fn(i64) -> *mut libc::c_void =
        unsafe { std::mem::transmute(provider_lib.symbol("avm_hotbuild_ctor")) };
    let dtor: unsafe extern "C" fn(*mut libc::c_void) =
        unsafe { std::mem::transmute(provider_lib.symbol("avm_hotbuild_dtor")) };

    const N: u64 = 200_000;
    let value = std::hint::black_box(7i64);
    let mut out = [0i64; 2];
    let mut acc = 0i64;
    for _ in 0..(N / 10) {
        let ptr = ctor(value);
        unsafe { dtor(ptr) };
    }
    let start = std::time::Instant::now();
    for _ in 0..N {
        let ptr = ctor(std::hint::black_box(value));
        unsafe { dtor(std::hint::black_box(ptr)) };
        acc += ptr.is_null() as i64;
    }
    let direct_ns = start.elapsed().as_nanos() as f64 / N as f64;

    for _ in 0..(N / 10) {
        unsafe { new(value, out.as_mut_ptr()) };
        unsafe { dispose(out[0], out[1]) };
    }
    let start = std::time::Instant::now();
    for _ in 0..N {
        let status = unsafe { new(std::hint::black_box(value), out.as_mut_ptr()) };
        let disposed = unsafe { dispose(out[0], out[1]) };
        acc += status + disposed;
    }
    let wrapper_ns = start.elapsed().as_nanos() as f64 / N as f64;
    std::hint::black_box(acc);

    println!("budget handle_direct_ns_per_call={direct_ns:.3}");
    println!("budget handle_adapter_ns_per_call={wrapper_ns:.3}");
    println!(
        "budget handle_adapter_overhead_ns_per_call={:.3}",
        wrapper_ns - direct_ns
    );
}
