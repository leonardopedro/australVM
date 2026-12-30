use cranelift::prelude::*;
// 0.138 moved memory flags to a `MemFlagsData` value (the old `MemFlags`
// index is no longer constructible without a `MemFlagsSet`).
use cranelift_codegen::ir::{FuncRef, MemFlagsData};
use cranelift_module::{FuncId, Linkage, Module};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

// The restart block and parameter names of the function currently being
// compiled, for self-tail-call elimination. `emit_stmt_list`/`emit_expr` are
// threaded through many recursive call sites, so the target lives here instead
// of in every signature; it is set for one function at a time.
thread_local! {
    static SELF_TAIL: RefCell<Option<(Block, Vec<String>)>> = const { RefCell::new(None) };
}

// PLAN_lfi.md L2: whether this compile meters at all. `false` is the historic
// unmetered path, and it must stay byte-identical: the W5 object digest is
// pinned against it. A budget is opt-in per compile (`AVM_FUEL_BUDGET`, or the
// host's `set_fuel_budget`), and only then is a step inserted at loop back
// edges, self-tail restarts and calls.
thread_local! {
    static METERED: Cell<bool> = const { Cell::new(false) };
    // L2: the one budget an entry's work comes out of. Every call spends it,
    // tail or not, and so does every loop turn (`emit_fuel_step`); a
    // per-function counter would bound each function's loop separately and so
    // allow `calls × per-function budget` steps in one entry. `None` means
    // unmetered.
    static GLOBAL_FUEL: RefCell<Option<i64>> = const { RefCell::new(None) };
    // L3: a hosted module compiles with checked memory only. Raw `Deref`
    // (0x20), `Store` (0x30), `__slot_get` and `__deref` are refused, so a
    // module cannot be admitted through the host without the front end's
    // `__sandbox_*` rewriting.
    static REQUIRE_SANDBOX: Cell<bool> = const { Cell::new(false) };
}

fn sandbox_required() -> bool {
    REQUIRE_SANDBOX.with(|flag| flag.get())
}

fn require_checked_memory(what: &str) -> Result<(), String> {
    if sandbox_required() {
        return Err(format!(
            "LFI-3002: {what} requires checked memory; recompile with --lfi-sandbox \
             (AVM_LFI_SANDBOX=1) so it lowers to __sandbox_load/__sandbox_store"
        ));
    }
    Ok(())
}

/// Arm or disarm the shared call budget. Called by the budgeted compile path
/// and by `austral_reset_fuel`; the runtime `au_fuel_step` decrements it.
pub fn set_global_fuel(budget: Option<i64>) {
    GLOBAL_FUEL.with(|slot| *slot.borrow_mut() = budget);
}

/// The runtime half of the shared budget: one decrement per metered step,
/// whether that step is a call or a loop turn.
/// Returning when the budget is exhausted would let a guest keep running one
/// step per decrement, so exhaustion aborts. The message has no call/loop
/// suffix on purpose: one counter means one diagnosis, and it cannot say
/// which kind of step was the last one.
pub fn global_fuel_step() {
    global_fuel_charge(1);
}

/// L2: spend `steps` at once. A host call is charged for the work it declares
/// (see [`HOST_BYTES_PER_STEP`]) before it runs, so one call cannot be granted
/// more host work than the budget still holds; `au_alloc`/`au_calloc` charge
/// the bytes they are asked to hand out. A request larger than what is left is
/// the same uncatchable abort as a single exhausted step — the message is
/// shared so there is still one diagnosis.
pub fn global_fuel_charge(steps: i64) {
    if steps <= 0 {
        return;
    }
    GLOBAL_FUEL.with(|slot| {
        let mut left = slot.borrow_mut();
        match *left {
            Some(n) if steps > n => {
                eprintln!("Austral: Fuel budget exhausted");
                std::process::abort();
            }
            Some(n) => *left = Some(n - steps),
            None => {}
        }
    });
}

/// L2: the unit host work is charged in. A kernel call declares the bytes it is
/// asked to handle in its last argument (the unfer ABI's `(…, ptr, len)` and
/// `(…, buf, cap)` shapes), and allocation declares its size, so charging one
/// step per this many bytes is what stops a single host call from being free.
/// The unit is a policy number, not a measurement: the charge bounds the work a
/// caller *declared*, and a host function that does more than its arguments say
/// is outside what any call-site charge can see.
pub const HOST_BYTES_PER_STEP: i64 = 256;

/// L2: the per-call host names whose last argument is the byte count they are
/// asked to handle. `au_*` names are compiled straight into the runtime, so
/// they charge themselves (`au_alloc`, `au_calloc`); a kernel call is the one
/// shape the lowering can price at the call site.
pub fn host_work_is_declared_in_last_arg(name: &str) -> bool {
    name.starts_with("uk_") || name.starts_with("uz_") || name.starts_with("rs_")
}

static FUEL_BUDGET: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

/// The budget a module-host compile uses when its manifest says nothing.
/// Module-host loads are untrusted by construction, so they are metered by
/// default; the compiler's own `austral` path stays unmetered unless
/// `AVM_FUEL_BUDGET` asks otherwise (the pinned digests depend on that).
pub const DEFAULT_FUEL_BUDGET: i64 = 10_000_000;

// PLAN_lfi.md L6: the hosted arena. Every allocation a CPS module makes goes
// through `au_alloc` (records, unions, and the string/span structs at opcode
// 0x21), so routing that allocator here is what puts the module's heap inside
// the region the checked load clamps against. Without it, checked memory is
// not merely unimplemented: an in-bounds-looking pointer to malloc'd memory is
// outside the region, and the clamp redirects it to the base.
//
// One arena per hosted module (L6): every `install_arena` reserves a fresh
// region, and the entry trampoline names which one is live (the base goes into
// the pinned register, L5). `au_alloc` therefore hands a module addresses
// inside *its* region, not inside whichever module happened to load first, and
// the checked clamp bounds it by its own manifest's `arena_bytes`.
const ARENA_ALIGN: usize = 16;

/// The arena a hosted module gets when its manifest says nothing.
pub const DEFAULT_ARENA_BYTES: usize = 8 << 20;

pub enum ArenaAlloc {
    /// No arena installed: the caller falls back to the system allocator.
    NotInstalled,
    Ok(*mut u8),
    /// The arena is installed and full. The caller fails visibly.
    Exhausted,
}

struct Arena {
    base: u64,
    len: usize,
    used: std::sync::atomic::AtomicUsize,
    /// L7: a shared arena is backed by a memfd and this is that descriptor, so
    /// an exec'd worker can map the *same* pages at the same base instead of
    /// inheriting a copy-on-write view of the host (
    /// [`arena_shared_fd`] / [`install_arena_from_fd`]).
    fd: Option<libc::c_int>,
}

// SAFETY: the arena is a fixed mapping; `used` is only ever bumped, and every
// returned pointer is below `base + len`.
unsafe impl Send for Arena {}
unsafe impl Sync for Arena {}

/// Every arena this process has installed, newest last. Boxed and leaked, so
/// the pointers stay valid for the life of the process (a module may still
/// point into its arena after another module loads).
static ARENAS: std::sync::Mutex<Vec<&'static Arena>> = std::sync::Mutex::new(Vec::new());

// The arena `au_alloc` hands memory from, one choice per thread. Set by an
// install on that thread and switched by [`set_active_arena`] at entry, so a
// module entered on another thread keeps its own region instead of racing on
// a process-wide pointer. Null before any install on this thread.
thread_local! {
    static ACTIVE: Cell<*mut Arena> = const { Cell::new(std::ptr::null_mut()) };
}

fn arenas() -> std::sync::MutexGuard<'static, Vec<&'static Arena>> {
    ARENAS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn active_arena() -> Option<&'static Arena> {
    let ptr = ACTIVE.with(|slot| slot.get());
    if ptr.is_null() {
        return None;
    }
    // SAFETY: every installed arena is leaked, so the pointer outlives the
    // process state; the child-only stack arena is restored before it returns.
    Some(unsafe { &*ptr })
}

/// The host page size. Guard pages have to be page-aligned whatever the host
/// uses (4 KiB, 16 KiB and 64 KiB are all real), so nothing here assumes 4096.
fn page_size() -> usize {
    let size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    if size > 0 {
        size as usize
    } else {
        4096
    }
}

/// Reserve `bytes` as a new module arena and make it the region the checked
/// lowering clamps against.
///
/// Called by the hosted compile before the CLIF is emitted, because the checked
/// lowering reads the base and limit at emission time. Each call reserves its
/// own mapping: two hosted modules do not share a heap, and a module asking for
/// more never silently receives another module's smaller region.
///
/// The mapping is `guard | arena | guard` with both guards `PROT_NONE`, so the
/// region's own bounds are unreadable and unwritable (L7): a module that runs a
/// store past its clamp — or computes a neighbour's address — faults at the
/// page boundary instead of reaching the next mapping. The guards cost one page
/// each and are never committed.
pub fn install_arena(bytes: usize) -> Result<u64, String> {
    install_arena_mapping(bytes, false)
}

/// The arena an isolated module (L7) runs against: the same guarded layout,
/// but `MAP_SHARED|MAP_ANONYMOUS`, so when the module runs in its own forked
/// address space the pages it writes stay visible to the host. Only the module
/// whose arena this is inherits it: every other module's mappings are dropped
/// in the child before the entry runs.
pub fn install_shared_arena(bytes: usize) -> Result<u64, String> {
    install_arena_mapping(bytes, true)
}

fn install_arena_mapping(bytes: usize, shared: bool) -> Result<u64, String> {
    if bytes == 0 {
        return Err("arena size must be positive".to_string());
    }
    let page = page_size();
    let len = bytes.next_multiple_of(page);
    let span = len
        .checked_add(2 * page)
        .ok_or_else(|| format!("LFI-6001: {bytes}-byte arena does not fit an address space"))?;
    // One mapping so the guards cannot be stolen by an intervening allocation,
    // NORESERVE because most modules never touch most of their arena; the pages
    // are committed on first store, so an 8 MiB budget costs nothing up front.
    //
    // A shared arena is reserved in the dedicated region below rather than at
    // whatever `mmap(NULL)` returns: an exec'd worker (L7) maps the same memfd
    // at the same address, and the loader's own mappings sit exactly where the
    // parent's `mmap(NULL)` would have put it. A private arena keeps the plain
    // anonymous reservation.
    let kind = if shared {
        libc::MAP_SHARED
    } else {
        libc::MAP_PRIVATE
    };
    let map = if shared {
        let hint = shared_arena_hint(span);
        let fixed = unsafe {
            libc::mmap(
                hint,
                span,
                libc::PROT_NONE,
                kind | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE | libc::MAP_FIXED_NOREPLACE,
                -1,
                0,
            )
        };
        if fixed != libc::MAP_FAILED {
            fixed
        } else {
            // The region was not free after all; fall back to a free address.
            // Fork isolation still works there, and `call_exec` refuses an
            // arena whose address a worker cannot take, rather than running it
            // somewhere the module's guest pointers would mean something else.
            unsafe {
                libc::mmap(
                    std::ptr::null_mut(),
                    span,
                    libc::PROT_NONE,
                    kind | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE,
                    -1,
                    0,
                )
            }
        }
    } else {
        unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                span,
                libc::PROT_NONE,
                kind | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE,
                -1,
                0,
            )
        }
    };
    if map == libc::MAP_FAILED {
        return Err(format!(
            "LFI-6001: cannot reserve a {span}-byte arena: {}",
            std::io::Error::last_os_error()
        ));
    }
    // Only the middle becomes the arena; the guards keep the PROT_NONE the whole
    // mapping was created with.
    let base = map as usize + page;
    // A shared arena is backed by a memfd rather than MAP_ANONYMOUS, so an
    // exec'd worker (L7) maps the same pages instead of inheriting a private
    // copy-on-write view of the host. The descriptor is kept for that handoff;
    // a private arena has no fd and keeps the anonymous mapping.
    let fd = if shared {
        match shared_arena_fd(len) {
            Ok(fd) => Some(fd),
            Err(e) => {
                unsafe { libc::munmap(map, span) };
                return Err(e);
            }
        }
    } else {
        None
    };
    let armed = match fd {
        Some(fd) => {
            let mapped = unsafe {
                libc::mmap(
                    base as *mut libc::c_void,
                    len,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_SHARED | libc::MAP_FIXED,
                    fd,
                    0,
                )
            };
            mapped != libc::MAP_FAILED
        }
        None => unsafe {
            libc::mprotect(
                base as *mut libc::c_void,
                len,
                libc::PROT_READ | libc::PROT_WRITE,
            ) == 0
        },
    };
    if !armed {
        let error = std::io::Error::last_os_error();
        if let Some(fd) = fd {
            unsafe { libc::close(fd) };
        }
        unsafe { libc::munmap(map, span) };
        return Err(format!("LFI-6001: cannot make the arena writable: {error}"));
    }
    let arena: &'static Arena = Box::leak(Box::new(Arena {
        base: base as u64,
        len,
        used: std::sync::atomic::AtomicUsize::new(0),
        fd,
    }));
    let base = arena.base;
    arenas().push(arena);
    ACTIVE.with(|slot| slot.set(arena as *const Arena as *mut Arena));
    set_sandbox_region(base, len as u64);
    Ok(base)
}

/// Where shared arenas are reserved: a low, fixed region that the dynamic
/// loader, the PIE image, the stack and the general `mmap` arena all leave
/// alone, so a fresh process can map the same address. Slots are strided so a
/// process with several isolated modules has several distinct bases.
const SHARED_ARENA_BASE: usize = 0x2_0000_0000;
const SHARED_ARENA_STRIDE: usize = 0x1000_0000; // 256 MiB per slot
const SHARED_ARENA_SLOTS: usize = 64;
static SHARED_ARENA_ORDINAL: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

fn shared_arena_hint(span: usize) -> *mut libc::c_void {
    if span > SHARED_ARENA_STRIDE {
        // Too large for the strided region: let the kernel place it.
        return std::ptr::null_mut();
    }
    let slot = SHARED_ARENA_ORDINAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        % SHARED_ARENA_SLOTS;
    (SHARED_ARENA_BASE + slot * SHARED_ARENA_STRIDE) as *mut libc::c_void
}

/// A memfd of exactly `len` bytes, for a shared arena's pages.
fn shared_arena_fd(len: usize) -> Result<libc::c_int, String> {
    let name = c"avm-arena";
    // CLOEXEC by default: the isolation parent re-arms the descriptor on the
    // one child it spawns, so no unrelated exec inherits a writable region.
    let fd = unsafe { libc::memfd_create(name.as_ptr(), libc::MFD_CLOEXEC) };
    if fd < 0 {
        return Err(format!(
            "LFI-6001: cannot create the arena's memfd: {}",
            std::io::Error::last_os_error()
        ));
    }
    let sized = unsafe { libc::ftruncate(fd, len as libc::off_t) };
    if sized != 0 {
        let error = std::io::Error::last_os_error();
        unsafe { libc::close(fd) };
        return Err(format!("LFI-6001: cannot size the arena's memfd: {error}"));
    }
    Ok(fd)
}

/// The memfd and length behind the shared arena at `base`, if it has one.
///
/// L7's exec'd worker receives this descriptor and maps it at `base` with
/// [`install_arena_from_fd`], which is what makes the module's heap the same
/// memory in both processes without the child inheriting the host's image.
pub fn arena_shared_fd(base: u64) -> Option<(libc::c_int, usize)> {
    arenas()
        .iter()
        .find(|arena| arena.base == base)
        .and_then(|arena| arena.fd.map(|fd| (fd, arena.len)))
}

/// Map an already-sealed arena memfd at `base` in this process (the exec'd
/// worker's half of [`arena_shared_fd`]).
///
/// The address is fixed: guest pointers stored in the arena and the clamp the
/// JIT baked into the code both name absolute addresses, so a worker that
/// mapped the same bytes somewhere else would silently reinterpret them. A
/// different address is therefore a refusal (`LFI-7004`), not a remap.
pub fn install_arena_from_fd(
    fd: libc::c_int,
    base: u64,
    len: usize,
    used: usize,
) -> Result<u64, String> {
    let page = page_size();
    let span = len
        .checked_add(2 * page)
        .ok_or_else(|| format!("LFI-7004: {len}-byte arena does not fit an address space"))?;
    if base < page as u64 || !base.is_multiple_of(page as u64) {
        return Err(format!("LFI-7004: arena base {base:#x} is not a page"));
    }
    let start = (base as usize - page) as *mut libc::c_void;
    let reserved = unsafe {
        libc::mmap(
            start,
            span,
            libc::PROT_NONE,
            libc::MAP_PRIVATE
                | libc::MAP_ANONYMOUS
                | libc::MAP_NORESERVE
                | libc::MAP_FIXED_NOREPLACE,
            -1,
            0,
        )
    };
    if reserved == libc::MAP_FAILED {
        return Err(format!(
            "LFI-7004: the arena's address ({base:#x}) is not free in the worker: {}",
            std::io::Error::last_os_error()
        ));
    }
    let mapped = unsafe {
        libc::mmap(
            base as *mut libc::c_void,
            len,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED | libc::MAP_FIXED,
            fd,
            0,
        )
    };
    if mapped == libc::MAP_FAILED {
        let error = std::io::Error::last_os_error();
        unsafe { libc::munmap(reserved, span) };
        return Err(format!(
            "LFI-7004: cannot map the arena in the worker: {error}"
        ));
    }
    let arena: &'static Arena = Box::leak(Box::new(Arena {
        base,
        len,
        used: std::sync::atomic::AtomicUsize::new(used),
        fd: None,
    }));
    arenas().push(arena);
    set_active_arena(base);
    set_sandbox_region(base, len as u64);
    Ok(base)
}

/// The `PROT_NONE` pages flanking the arena at `base`, as
/// `(page_before, page_after)`: each is one page, and each covers exactly the
/// first address outside the arena on that side. `None` when no arena has that
/// base.
pub fn arena_guards(base: u64) -> Option<(u64, u64)> {
    let page = page_size() as u64;
    arenas()
        .iter()
        .find(|arena| arena.base == base)
        .map(|arena| (arena.base - page, arena.base + arena.len as u64))
}

/// `(base, len, used)` of the installed arena at `base`.
///
/// L7: the isolation parent reads this before `fork` so the child can start
/// from the module's real bump pointer (its changes are private to its own
/// address space), and writes the returned `used` back afterwards.
pub fn arena_state(base: u64) -> Option<(u64, usize, usize)> {
    arenas()
        .iter()
        .find(|arena| arena.base == base)
        .map(|arena| {
            (
                arena.base,
                arena.len,
                arena.used.load(std::sync::atomic::Ordering::Acquire),
            )
        })
}

/// Guard-inclusive `(start, span)` of every installed arena.
///
/// Collected in the parent before `fork`: the isolation child must not take
/// the registry lock, which a thread that forked away might already hold.
/// `span` includes both `PROT_NONE` pages, so unmapping it leaves nothing of
/// the module's region reachable.
pub fn arena_mappings() -> Vec<(u64, usize)> {
    let page = page_size();
    arenas()
        .iter()
        .map(|arena| (arena.base - page as u64, arena.len + 2 * page))
        .collect()
}

/// Publish the bump pointer a child's isolated run reached.
///
/// The child's writes to the arena are shared, but its copy of the counter is
/// not, so the parent stores the value the child reported before the next call
/// can see the allocations it made.
pub fn set_arena_used(base: u64, used: usize) -> bool {
    let found = arenas().iter().copied().find(|arena| arena.base == base);
    match found {
        Some(arena) => {
            arena.used.store(used, std::sync::atomic::Ordering::Release);
            true
        }
        None => false,
    }
}

/// Run one entry against an arena described by value, taking no lock.
///
/// This is the isolation child's entry path (L7): after `fork` a thread can
/// hold any of this process's locks, so the child may not touch the arena
/// registry, the allocator or anything else that locks. It installs a local
/// [`Arena`] as this thread's ACTIVE, arms the fuel budget, and calls the
/// function, restoring the previous choice before the stack arena goes away;
/// the returned `used` is what the parent publishes with [`set_arena_used`].
pub fn enter_child_no_locks(
    base: u64,
    len: usize,
    used: usize,
    ptr: usize,
    args: &[i64],
    fuel: usize,
) -> (i64, usize) {
    let mut arena = Arena {
        base,
        len,
        used: std::sync::atomic::AtomicUsize::new(used),
        fd: None,
    };
    let previous = ACTIVE.with(|slot| slot.get());
    if base != 0 {
        ACTIVE.with(|slot| slot.set(&mut arena as *mut Arena));
    }
    set_global_fuel(Some(fuel as i64));
    #[cfg(target_arch = "aarch64")]
    let result = if base != 0 && crate::pinned_reg_requested() {
        unsafe { crate::pinned_entry_call(base as i64, ptr, args) }
    } else {
        unsafe { crate::module::raw_call_jit_function(ptr, args) }
    };
    #[cfg(not(target_arch = "aarch64"))]
    let result = unsafe { crate::module::raw_call_jit_function(ptr, args) };
    if base != 0 {
        ACTIVE.with(|slot| slot.set(previous));
    }
    (
        result,
        arena.used.load(std::sync::atomic::Ordering::Acquire),
    )
}

/// Make `base` the arena `au_alloc` hands memory from. Returns `false` (and
/// leaves the current one in place) when no arena with that base is installed.
pub fn set_active_arena(base: u64) -> bool {
    if base == 0 {
        return false;
    }
    let found = arenas().iter().copied().find(|a| a.base == base);
    match found {
        Some(arena) => {
            ACTIVE.with(|slot| slot.set(arena as *const Arena as *mut Arena));
            true
        }
        None => false,
    }
}

/// The size of the active module's arena, if one is installed.
pub fn arena_size() -> Option<usize> {
    active_arena().map(|a| a.len)
}

/// How many bytes of the active arena have been handed out.
pub fn arena_used() -> Option<usize> {
    active_arena().map(|a| a.used.load(std::sync::atomic::Ordering::Acquire))
}

/// Allocate from the active module's arena, if one is installed.
pub fn arena_alloc(size: usize) -> ArenaAlloc {
    let Some(arena) = active_arena() else {
        return ArenaAlloc::NotInstalled;
    };
    use std::sync::atomic::Ordering;
    let mut cur = arena.used.load(Ordering::Acquire);
    loop {
        let start = cur.next_multiple_of(ARENA_ALIGN);
        let Some(end) = start.checked_add(size) else {
            return ArenaAlloc::Exhausted;
        };
        if end > arena.len {
            return ArenaAlloc::Exhausted;
        }
        match arena
            .used
            .compare_exchange_weak(cur, end, Ordering::AcqRel, Ordering::Acquire)
        {
            Ok(_) => {
                // SAFETY: `end <= len`, so the offset is inside the mapping.
                return ArenaAlloc::Ok((arena.base as usize + start) as *mut u8);
            }
            Err(actual) => cur = actual,
        }
    }
}

/// Is `addr` inside any installed arena? `au_free` asks this to tell an arena
/// pointer (nothing to do) from a system allocation (really `free` it), and a
/// module may still free a pointer its own arena handed out after another
/// module installed its region.
pub fn arena_owns(addr: u64) -> bool {
    arenas()
        .iter()
        .any(|arena| addr >= arena.base && addr < arena.base + arena.len as u64)
}

// L10: the ring page the host handed a module, keyed by the arena it lives in.
//
// The page is inside the module's own arena (`ModuleHost::hand_ring_page`
// allocates it there), so the entry that runs against that arena is the one
// that can see it: `au_ring_page` answers from the *active* arena's entry.
// Keying by the arena base is what keeps two hosted modules' pages apart — a
// process-wide "last page handed" would let the second module's page answer
// the first module's `au_ring_page`.
//
// Value: `(arena base, page base, span in bytes)`.
static RING_PAGES: std::sync::Mutex<Vec<(u64, u64, u64)>> = std::sync::Mutex::new(Vec::new());

fn ring_pages() -> std::sync::MutexGuard<'static, Vec<(u64, u64, u64)>> {
    RING_PAGES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Record the `span`-byte ring control page at `page` as the page belonging to
/// the arena that contains it.
///
/// The arena is looked up rather than passed, because the page was allocated
/// from it: a page outside every installed arena is a bug in the caller, and is
/// refused instead of recorded against a region it is not in.
pub fn set_ring_page(page: u64, span: usize) -> Result<(), String> {
    let arena_base = arena_base_containing(page)
        .ok_or_else(|| format!("LFI-7102: the page at {page:#x} is inside no installed arena"))?;
    let mut pages = ring_pages();
    pages.retain(|(base, _, _)| *base != arena_base);
    pages.push((arena_base, page, span as u64));
    Ok(())
}

/// The ring page the arena at `arena_base` was handed, if any.
pub fn ring_page_for(arena_base: u64) -> Option<(u64, usize)> {
    let pages = ring_pages();
    pages
        .iter()
        .find(|(base, _, _)| *base == arena_base)
        .map(|(_, page, span)| (*page, *span as usize))
}

/// The ring page the active arena's module was handed, if any. `None` before a
/// page is handed, and for a module whose arena has none: `au_ring_page` answers
/// `0` in both cases, so a module cannot mistake a stale page for its own.
pub fn ring_page() -> Option<(u64, usize)> {
    ring_page_for(active_arena()?.base)
}

/// The base of the installed arena that contains `addr`, if any. `arena_owns`
/// answers the same question as a yes/no; this names the region, which is how a
/// caller looks up what belongs to it (the L10 ring page).
pub fn arena_base_containing(addr: u64) -> Option<u64> {
    arenas()
        .iter()
        .find(|arena| addr >= arena.base && addr < arena.base + arena.len as u64)
        .map(|arena| arena.base)
}

/// Is `addr` inside the arena at `base`? Tests use this to prove a module's
/// allocation lands in its own region and not in a neighbour's.
pub fn arena_contains(base: u64, addr: u64) -> bool {
    arenas().iter().any(|arena| {
        arena.base == base && addr >= arena.base && addr < arena.base + arena.len as u64
    })
}

// PLAN_lfi.md L3: the configured sandbox arena. `limit == 0` means no arena
// is configured, in which case the sandbox intrinsics refuse to compile
// (fail-closed) rather than silently degrade to unchecked accesses.
static SANDBOX_BASE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static SANDBOX_LIMIT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

// L3/L6: the region *this compile* clamps against, when the caller knows it.
//
// The install path also records the region process-wide (the unpinned entry and
// the `AVM_SANDBOX_*` fallback read it), but a compile that was handed its own
// region must not read whatever module was installed *last*: two hosted compiles
// can interleave — thread A installs, thread B installs, A emits — and the
// global would then bake B's base into A's code while A's entry sets x21 to A.
//
// Thread-local because a compile is one thread's work, and taken-and-restored by
// [compile_cps_to_clif_checked_in_region] through a guard, so an error halfway
// through a module cannot leak the override into the next compile.
type SandboxRegion = (u64, u64);
thread_local! {
    static REGION_OVERRIDE: std::cell::Cell<Option<SandboxRegion>> =
        const { std::cell::Cell::new(None) };
}

/// Install the region `__sandbox_load`/`__sandbox_store` clamp against. The
/// host calls this once per arena before compiling a module that uses the
/// intrinsics; `limit` is a byte count.
pub fn set_sandbox_region(base: u64, limit: u64) {
    SANDBOX_BASE.store(base, std::sync::atomic::Ordering::Relaxed);
    SANDBOX_LIMIT.store(limit, std::sync::atomic::Ordering::Relaxed);
}

pub fn clear_sandbox_region() {
    set_sandbox_region(0, 0);
}

/// The base the pinned register carries at entry (L5). Public so the entry
/// trampoline installs exactly the value the lowering clamps against.
pub fn sandbox_arena_base() -> Option<i64> {
    sandbox_region().map(|(base, _)| base)
}

fn sandbox_region() -> Option<(i64, i64)> {
    // The caller's own region wins over the process-global one; see
    // [REGION_OVERRIDE]. An unset override is exactly the historic path.
    if let Some((base, limit)) = REGION_OVERRIDE.with(|cell| cell.get()) {
        return Some((base as i64, limit as i64));
    }
    let limit = SANDBOX_LIMIT.load(std::sync::atomic::Ordering::Relaxed);
    if limit != 0 {
        let base = SANDBOX_BASE.load(std::sync::atomic::Ordering::Relaxed);
        return Some((base as i64, limit as i64));
    }
    // A launcher that cannot call the FFI (a test driver, the termux worker)
    // can name the arena in the environment: `AVM_SANDBOX_BASE` /
    // `AVM_SANDBOX_LIMIT`. The explicit setter still wins when both are set.
    let base = std::env::var("AVM_SANDBOX_BASE")
        .ok()?
        .parse::<u64>()
        .ok()?;
    let limit = std::env::var("AVM_SANDBOX_LIMIT")
        .ok()?
        .parse::<u64>()
        .ok()?;
    if limit == 0 {
        None
    } else {
        Some((base as i64, limit as i64))
    }
}

/// Set the default fuel budget (0 = unmetered). A host that runs untrusted
/// modules sets this once; `AVM_FUEL_BUDGET` overrides it per compile and is
/// what the tests use, because the budget is read at emission time.
pub fn set_fuel_budget(budget: i64) {
    FUEL_BUDGET.store(budget, std::sync::atomic::Ordering::Relaxed);
}

fn fuel_budget() -> i64 {
    match std::env::var("AVM_FUEL_BUDGET") {
        Ok(v) => v.parse().unwrap_or(0),
        Err(_) => FUEL_BUDGET.load(std::sync::atomic::Ordering::Relaxed),
    }
}

/// The checked address form: subtract the arena base, compare the unsigned
/// offset against the byte limit, and feed the clamped pair through
/// `select_spectre_guard`. That instruction is what keeps the *speculated*
/// address in the arena on cores that bypass the branch, not just the
/// committed one. With no region configured the caller refuses before this
/// is reached.
fn sandbox_clamp_addr<'a, 'b>(mgr: &mut BlockManager<'a, 'b>, addr: Value) -> Value {
    let (base, limit) = sandbox_region().expect("caller checked the region");
    // L5: with x21 reserved, the base comes from the pinned register, which
    // the host sets at entry (`enter_jit`). That is what lets one compiled
    // cell serve any arena, and it costs no instruction. Without the opt-in
    // the base stays an immediate, so the pinned digests do not move.
    let base_v = if crate::pinned_reg_requested() {
        mgr.builder.ins().get_pinned_reg(types::I64)
    } else {
        mgr.builder.ins().iconst(types::I64, base)
    };
    let limit_v = mgr.builder.ins().iconst(types::I64, limit);
    let offset = mgr.builder.ins().isub(addr, base_v);
    let in_bounds = mgr
        .builder
        .ins()
        .icmp(IntCC::UnsignedLessThan, offset, limit_v);
    mgr.builder
        .ins()
        .select_spectre_guard(in_bounds, addr, base_v)
}

fn self_tail_target(caller: &str, callee: &str, argc: usize) -> Option<Block> {
    if caller != callee {
        return None;
    }
    SELF_TAIL.with(|slot| {
        slot.borrow()
            .as_ref()
            .and_then(|(block, params)| (params.len() == argc).then_some(*block))
    })
}

/// Does this CPS body contain `return <self>(…)`?
///
/// The restart block must exist *before* the body is emitted, but creating it
/// for every function would add a jump to every compiled module and change
/// the bytes the certificates and the CLIF census are pinned against. The
/// tail-call encoding is `0x07 0x04 <u32 len> <name>`, so the exact byte
/// sequence is searched for; a string payload that happens to contain it only
/// adds an unused (harmless) restart block. A false negative is not possible,
/// because the real call is encoded exactly this way.
fn body_has_self_tail(body: &[u8], name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    let name = name.as_bytes();
    let len = (name.len() as u32).to_le_bytes();
    let mut pattern = Vec::with_capacity(6 + name.len());
    pattern.extend_from_slice(&[0x07, 0x04]);
    pattern.extend_from_slice(&len);
    pattern.extend_from_slice(name);
    body.windows(pattern.len()).any(|w| w == pattern.as_slice())
}

fn self_tail_params() -> Vec<String> {
    SELF_TAIL.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|(_, params)| params.clone())
            .unwrap_or_default()
    })
}

fn check_call_permission(caller: &str, module_name: &str, callee: &str) -> Result<(), String> {
    // EX7d: host capability verbs (`au_cap_*`/`rs_cap_*`) are never covered
    // by the ordinary `au_*`/self exemption. They require the root grant or
    // an explicit root-declared delegation chain.
    let is_cap_verb = callee.starts_with("au_cap_") || callee.starts_with("rs_cap_");
    if !is_cap_verb
        && (callee.starts_with("__") || callee.starts_with("au_") || caller == callee)
    {
        return Ok(());
    }
    // Only kernel-boundary calls (`uk_*`/`uz_*` FFI), tier-1 extern rust
    // calls (`rs_*`, PLAN_valen §4), and host capability verbs are gated
    // against the manifest grant list. Internal Austral calls — intra- or
    // cross-module (e.g. a library wrapper like `kernelModelCreateStr`
    // calling back into the same compiled program) — are part of the
    // module's own code, not kernel calls, and must never be denied here.
    // The namespaces are independent grants: a manifest granting
    // `uk_version` does not grant `rs_checksum`.
    if !is_cap_verb
        && !callee.starts_with("uk_")
        && !callee.starts_with("uz_")
        && !callee.starts_with("rs_")
    {
        return Ok(());
    }
    // D08: if a host entered an instance context, that context is the authority:
    // its module is the principal (never "whichever manifest loaded last"), its
    // liveness is checked before its grants, and its strict profile decides
    // whether the symbol must be a declared ABI entry.
    if let Some(context) = crate::auth::current_caller() {
        return crate::auth::check_instance_call(&context, callee);
    }
    // No context (a legacy binary compiled outside a module host): the strict
    // profile, when on, still refuses a gated symbol no table declares.
    if crate::auth::strict_profile() && !crate::auth::is_declared_abi_symbol(callee) {
        return Err(format!(
            "UK-4001: strict profile refuses '{}' — it is not a declared ABI symbol \
             (a prefix is not a grant)",
            callee
        ));
    }
    // Prefer the deployment principal (the manifest's module name, e.g.
    // "demo_module") over the CPS header's Austral module name, falling back to
    // the caller name for legacy binaries that lack module headers.
    let principal = crate::auth::deployment_principal()
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| {
            if module_name.is_empty() {
                caller.to_string()
            } else {
                module_name.to_string()
            }
        });
    crate::auth::check(&principal, "Call", callee)
}

/// A width-typed memory access: the lowering names the width and the extension
/// in the symbol because the operand list is runtime `Value`s here, not the
/// constants the OCaml side wrote. `Span[Nat8]`/`Span[Int32]` elements need
/// this: the plain `Deref`/`Store` opcodes and `__sandbox_load`/
/// `__sandbox_store` move eight bytes, so a narrow element wrote over its
/// neighbours and read as a value that compared unequal to its literal.
#[derive(Clone, Copy)]
struct TypedMemOp {
    width: u8,
    signed: bool,
    sandbox: bool,
    store: bool,
}

fn typed_mem_op(name: &str) -> Option<TypedMemOp> {
    let (sandbox, rest) = match name.strip_prefix("__sandbox_") {
        Some(rest) => (true, rest),
        None => (false, name.strip_prefix("__")?),
    };
    let (store, rest) = match rest.strip_prefix("store") {
        Some(rest) => (true, rest),
        None => (false, rest.strip_prefix("load_")?),
    };
    if store {
        let width = match rest {
            "8" => 1,
            "16" => 2,
            "32" => 4,
            _ => return None,
        };
        return Some(TypedMemOp {
            width,
            signed: false,
            sandbox,
            store,
        });
    }
    let (signed, digits) = match rest.strip_prefix('i') {
        Some(d) => (true, d),
        None => (false, rest.strip_prefix('u')?),
    };
    let width = match digits {
        "8" => 1,
        "16" => 2,
        "32" => 4,
        _ => return None,
    };
    Some(TypedMemOp {
        width,
        signed,
        sandbox,
        store,
    })
}

fn mem_type(width: u8) -> Type {
    match width {
        1 => types::I8,
        2 => types::I16,
        4 => types::I32,
        _ => types::I64,
    }
}

/// Emit one `typed_mem_op`: clamp the address when the name is a sandbox one
/// (the same `select_spectre_guard` the eight-byte intrinsics use), load and
/// extend, or narrow and store. The value is always an i64 word, which is how
/// every scalar lives in this model; only memory traffic is narrower.
fn emit_typed_mem(mgr: &mut BlockManager, name: &str, args: &[Value]) -> Result<Value, String> {
    let op = typed_mem_op(name).ok_or_else(|| format!("not a width-typed memory op: {name}"))?;
    let addr = if op.sandbox {
        if sandbox_region().is_none() {
            return Err(format!(
                "LFI-3001: {name} compiled with no sandbox region configured \
                 (call set_sandbox_region first)"
            ));
        }
        sandbox_clamp_addr(mgr, args[0])
    } else {
        args[0]
    };
    let ty = mem_type(op.width);
    if op.store {
        let val = mgr.builder.ins().ireduce(ty, args[1]);
        mgr.builder.ins().store(MemFlagsData::new(), val, addr, 0);
        return Ok(mgr.builder.ins().iconst(types::I64, 0));
    }
    let raw = mgr.builder.ins().load(ty, MemFlagsData::new(), addr, 0);
    if op.signed {
        Ok(mgr.builder.ins().sextend(types::I64, raw))
    } else {
        Ok(mgr.builder.ins().uextend(types::I64, raw))
    }
}

/// Intrinsics that `emit_expr` / `emit_stmt_list` lower by indexing `args`
/// directly. A body that names one with too few operands is malformed: refuse
/// it here, before any operand is emitted, instead of panicking on the missing
/// index (CPS05 — a malformed instruction is a bounded refusal, never a crash).
fn check_intrinsic_arity(name: &str, arg_count: u32) -> Result<(), String> {
    if name == "__word_sub64" && arg_count != 2 {
        return Err(format!(
            "__word_sub64 needs exactly 2 operands, got {arg_count}"
        ));
    }
    if name == "__word_add64" && arg_count != 2 {
        return Err(format!(
            "__word_add64 needs exactly 2 operands, got {arg_count}"
        ));
    }
    if let Some(op) = typed_mem_op(name) {
        let want = if op.store { 2 } else { 1 };
        if arg_count as usize != want {
            return Err(format!(
                "{} needs exactly {} operand(s), the call declares {}",
                name, want, arg_count
            ));
        }
        return Ok(());
    }
    let min = match name {
        "__slot_get" | "__ptr_slot_get" => 2,
        "__deref" => 1,
        "__record_new" => 1,
        "__union_new" => 2,
        "__sandbox_load" => 1,
        "__sandbox_store" => 2,
        "__sandbox_addr" => 1,
        _ => return Ok(()),
    };
    if (arg_count as usize) < min {
        return Err(format!(
            "{} needs at least {} operand(s), the call declares {}",
            name, min, arg_count
        ));
    }
    Ok(())
}

/// The external symbol an *unlowered* `@embed` call declares.
///
/// The JIT cannot execute the C text of an arbitrary embed, so the call is a
/// link-time import. `cranelift_module::ModuleDeclarations` keys imports by
/// name and refuses a second declaration of one name at a different signature,
/// which made a module containing embeds of two shapes (`load` takes one word,
/// `store`/an allocating embed two) fail to compile at all with "incompatible
/// with previous declaration". The arity is therefore part of the symbol: each
/// shape declares its own import, and if one is ever actually reached the
/// resolution error names the shape that had no lowering.
fn embed_symbol(argc: usize) -> String {
    format!("__embed${}", argc)
}

/// Declare `name` as an external import with `argc` i64 params returning i64,
/// returning its `FuncId`. Used for runtime/kernel builtins and for cross-module
/// Austral calls (resolved by name to a definition in the persistent JITModule).
fn declare_import<M: Module>(jit: &mut M, name: &str, argc: usize) -> Result<FuncId, String> {
    // Unknown embeds are keyed by shape (see `embed_symbol`); every other
    // import keeps the name the runtime or the other module exports.
    let name = if name == "__embed" {
        embed_symbol(argc)
    } else {
        name.to_string()
    };
    let mut sig = jit.make_signature();
    for _ in 0..argc {
        sig.params.push(AbiParam::new(types::I64));
    }
    sig.returns.push(AbiParam::new(types::I64));
    jit.declare_function(&name, Linkage::Import, &sig)
        .map_err(|e| format!("Failed to declare import {}: {}", name, e))
}

/// Emit the checked form of the `sub`/`mul` instruction.
///
/// The language's `-`/`*` trap on overflow (`BuiltInModules.ml`), so the opcodes
/// must trap too: now that the lowering emits them, a wrapping `isub`/`imul`
/// would silently change program meaning. The overflow branch calls the very
/// helper the call-based lowering used, so both paths abort with the same
/// message and cannot drift.
/// Opcode 0x0B, `div`, under the trapping contract of the `trappingDivide`
/// method it replaces. `sdiv` itself faults on a zero divisor and on
/// `i64::MIN / -1` — a hardware exception, not the `abort` the contract
/// promises, and one a JIT caller cannot catch — so both cases branch to the
/// method's own abort path first and the `sdiv` only runs where it is
/// defined.
fn emit_trapping_div<M: Module>(
    jit: &mut M,
    mgr: &mut BlockManager,
    a: Value,
    b: Value,
) -> Result<Value, String> {
    let zero = mgr.builder.ins().iconst(types::I64, 0);
    let is_zero = mgr.builder.ins().icmp(IntCC::Equal, b, zero);
    let worst = mgr.builder.ins().iconst(types::I64, i64::MIN);
    let is_worst = mgr.builder.ins().icmp(IntCC::Equal, a, worst);
    let minus_one = mgr.builder.ins().iconst(types::I64, -1);
    let is_minus_one = mgr.builder.ins().icmp(IntCC::Equal, b, minus_one);
    let overflow = mgr.builder.ins().band(is_worst, is_minus_one);
    let undefined = mgr.builder.ins().bor(is_zero, overflow);
    let ok_block = mgr.create_block();
    let trap_block = mgr.create_block();
    mgr.builder
        .ins()
        .brif(undefined, trap_block, &[], ok_block, &[]);
    mgr.switch_to_block(trap_block);
    let fid = declare_import(jit, "Austral.Pervasive::trappingDivide", 2)?;
    let fref = jit.declare_func_in_func(fid, mgr.builder.func);
    mgr.builder.ins().call(fref, &[a, b]);
    mgr.emit_jump(ok_block);
    mgr.switch_to_block(ok_block);
    Ok(mgr.builder.ins().sdiv(a, b))
}

fn emit_trapping_arith<M: Module>(
    jit: &mut M,
    mgr: &mut BlockManager,
    a: Value,
    b: Value,
    op: char,
) -> Result<Value, String> {
    let (res, overflow) = match op {
        '+' => mgr.builder.ins().sadd_overflow(a, b),
        '-' => mgr.builder.ins().ssub_overflow(a, b),
        _ => mgr.builder.ins().smul_overflow(a, b),
    };
    let ok_block = mgr.create_block();
    let overflow_block = mgr.create_block();
    mgr.builder
        .ins()
        .brif(overflow, overflow_block, &[], ok_block, &[]);
    mgr.switch_to_block(overflow_block);
    let symbol = match op {
        '+' => "Austral.Pervasive::trappingAdd",
        '-' => "Austral.Pervasive::trappingSubtract",
        _ => "Austral.Pervasive::trappingMultiply",
    };
    let fid = declare_import(jit, symbol, 2)?;
    let fref = jit.declare_func_in_func(fid, mgr.builder.func);
    mgr.builder.ins().call(fref, &[a, b]);
    mgr.emit_jump(ok_block);
    mgr.switch_to_block(ok_block);
    Ok(res)
}

pub struct CpsModule {
    pub name_map: HashMap<String, FuncId>,
    pub module_name: String,
    /// The signature each function *declares* in the CPS header: parameter
    /// count and return-type byte. The CLIF signature is always
    /// `(i64*) -> i64` (the transport is 64-bit words), so this is the only
    /// place the declared type survives; entry admission compares against it
    /// before a caller invokes the pointer.
    pub signatures: HashMap<String, (u32, u8)>,
    /// The `(base, limit)` the checked lowering clamped against while this
    /// module was emitted (L3/L6), when one was configured. The host compares
    /// it with the arena it is about to enter with, so a module can never be
    /// run against a region it was not compiled for.
    pub region: Option<(u64, u64)>,
}

pub struct CpsReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> CpsReader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }
    pub fn remaining(&self) -> usize {
        self.data.len() - self.pos
    }
    pub fn read_u8(&mut self) -> Result<u8, String> {
        if self.pos >= self.data.len() {
            return Err("EOF".to_string());
        }
        let val = self.data[self.pos];
        self.pos += 1;
        Ok(val)
    }
    pub fn peek_u8(&self) -> Option<u8> {
        if self.pos >= self.data.len() {
            None
        } else {
            Some(self.data[self.pos])
        }
    }
    pub fn read_u32(&mut self) -> Result<u32, String> {
        if self.pos + 4 > self.data.len() {
            return Err("EOF".to_string());
        }
        let val = u32::from_le_bytes(self.data[self.pos..self.pos + 4].try_into().unwrap());
        self.pos += 4;
        Ok(val)
    }
    pub fn read_i64(&mut self) -> Result<i64, String> {
        if self.pos + 8 > self.data.len() {
            return Err("EOF".to_string());
        }
        let val = i64::from_le_bytes(self.data[self.pos..self.pos + 8].try_into().unwrap());
        self.pos += 8;
        Ok(val)
    }
    pub fn read_string(&mut self) -> Result<String, String> {
        let len = self.read_u32()? as usize;
        if self.pos + len > self.data.len() {
            return Err("EOF".to_string());
        }
        let s = String::from_utf8_lossy(&self.data[self.pos..self.pos + len]).to_string();
        self.pos += len;
        Ok(s)
    }
    pub fn read_bytes(&mut self, len: usize) -> Result<&'a [u8], String> {
        if self.pos + len > self.data.len() {
            return Err("EOF".to_string());
        }
        let data = &self.data[self.pos..self.pos + len];
        self.pos += len;
        Ok(data)
    }
}

/// Robust Block Manager for Cranelift
struct BlockManager<'a, 'b> {
    builder: &'a mut FunctionBuilder<'b>,
    all_blocks: Vec<Block>,
    terminated: bool,
}

impl<'a, 'b> BlockManager<'a, 'b> {
    fn new(builder: &'a mut FunctionBuilder<'b>) -> Self {
        Self {
            builder,
            all_blocks: Vec::new(),
            terminated: false,
        }
    }

    fn create_block(&mut self) -> Block {
        let block = self.builder.create_block();
        self.all_blocks.push(block);
        block
    }

    fn seal_all(&mut self) {
        for &block in &self.all_blocks {
            self.builder.seal_block(block);
        }
    }

    fn switch_to_block(&mut self, block: Block) {
        self.builder.switch_to_block(block);
        self.terminated = false;
    }

    fn emit_return(&mut self, vals: &[Value]) {
        if !self.terminated {
            self.builder.ins().return_(vals);
            self.terminated = true;
        }
    }

    /// L2: one shared-budget step before a call. Emitted only when this
    /// compile is metered, so the unmetered path stays byte-identical.
    fn emit_global_fuel_step<M: Module>(&mut self, jit: &mut M) -> Result<(), String> {
        let metered = METERED.with(|flag| flag.get());
        if !metered {
            return Ok(());
        }
        let fid = declare_import(jit, "au_fuel_step", 0)?;
        let fref = jit.declare_func_in_func(fid, self.builder.func);
        self.builder.ins().call(fref, &[]);
        Ok(())
    }

    fn emit_return_call(&mut self, func: FuncRef, args: &[Value]) {
        if !self.terminated {
            let call = self.builder.ins().call(func, args);
            let results = self.builder.inst_results(call).to_vec();
            self.builder.ins().return_(&results);
            self.terminated = true;
        }
    }

    fn emit_jump(&mut self, target: Block) {
        if !self.terminated {
            self.builder.ins().jump(target, &[]);
            self.terminated = true;
        }
    }

    /// L2: one metered step at a loop back edge or a self-tail restart. It is
    /// the *same* shared counter a call spends, so an entry's loop turns and
    /// its calls come out of one budget. It used to decrement a per-function
    /// SSA value, which bounded each function's loop on its own and therefore
    /// allowed `calls × per-function budget` steps in one entry — the product
    /// the shared budget exists to remove. Exhaustion aborts inside
    /// `au_fuel_step`, so the trap is the same SIGABRT a call overrun gets.
    fn emit_fuel_step<M: Module>(&mut self, jit: &mut M) -> Result<(), String> {
        self.emit_global_fuel_step(jit)
    }

    /// L2: the host-work half of the budget. A kernel call carries the byte
    /// count it is asked to handle as its last argument, so it spends that
    /// many bytes' worth of steps *before* the call runs: a guest cannot hand
    /// the host a megabyte of work under a hundred-step budget, and a call that
    /// declares more than is left aborts. A call with no arguments
    /// (`uk_version`) declares no host work and spends only its step. Emitted
    /// only when this compile is metered, so the unmetered path — the one the
    /// pinned object digest describes — stays byte-identical.
    fn emit_host_work_charge<M: Module>(
        &mut self,
        jit: &mut M,
        callee: &str,
        args: &[Value],
    ) -> Result<(), String> {
        if !METERED.with(|flag| flag.get()) || !host_work_is_declared_in_last_arg(callee) {
            return Ok(());
        }
        let Some(&declared) = args.last() else {
            return Ok(());
        };
        // A negative word is not a length; clamping it to zero keeps the
        // charge from ever becoming a credit, so no argument can buy the
        // caller steps back.
        let zero = self.builder.ins().iconst(types::I64, 0);
        let negative = self
            .builder
            .ins()
            .icmp(IntCC::SignedLessThan, declared, zero);
        let bytes = self.builder.ins().select(negative, zero, declared);
        let unit = self.builder.ins().iconst(types::I64, HOST_BYTES_PER_STEP);
        let steps = self.builder.ins().sdiv(bytes, unit);
        let fid = declare_import(jit, "au_fuel_charge", 1)?;
        let fref = jit.declare_func_in_func(fid, self.builder.func);
        self.builder.ins().call(fref, &[steps]);
        Ok(())
    }

    fn ensure_terminated(&mut self, merge_block: Option<Block>) {
        if !self.terminated {
            if let Some(target) = merge_block {
                self.emit_jump(target);
            } else {
                let zero = self.builder.ins().iconst(types::I64, 0);
                self.emit_return(&[zero]);
            }
        }
    }
}

/// Largest field offset the audit will follow from an allocation. Records, and
/// the string/span structs, are small; a larger constant is not a field offset
/// and is refused rather than being treated as a trustworthy bound.
const MAX_FIELD_OFFSET: i64 = 1 << 16;

/// L5's checked pass: a checked function's memory traffic must take its
/// address from a clamp. `sandbox_clamp_addr` returns the value
/// `select_spectre_guard` yields (the requested address or the arena base), so
/// every `load`/`store` in a sandboxed function has to read an address defined
/// by that instruction, or one the host allocator returned (a record's fields
/// are stored at `au_alloc`'s pointer). A lowering that addressed memory as
/// `base + uextend(wN)` — the `[x21, wN, uxtw]` form, whose 32-bit offset wraps
/// for a region narrower than 4 GiB — would be refused here by name instead of
/// being read as a bound, and an unchecked compile (which may dereference raw
/// pointers by design) is not audited at all.
///
/// The address is only half of `[address, #off]`: the displacement is audited
/// too, at `MAX_FIELD_OFFSET`. An access can name a blessed address and then
/// step past the record with its own immediate — the allocator rule would have
/// admitted `au_alloc() + 8` stored at `#(1 GiB)`, because the pointer is
/// in-arena by construction while the displacement beside it was never read.
fn audit_sandbox_addresses(
    func: &cranelift_codegen::ir::Function,
    name: &str,
    alloc_index: Option<u32>,
) -> Result<(), String> {
    use cranelift_codegen::ir::{InstructionData, Opcode, ValueDef};
    for block in func.layout.blocks() {
        for inst in func.layout.block_insts(block) {
            let (kind, addrs, immediate): (&str, Vec<Value>, Option<i32>) = match &func.dfg.insts
                [inst]
            {
                InstructionData::Load { arg, offset, .. } => {
                    ("load", vec![*arg], Some(i32::from(*offset)))
                }
                // A store's value list is `(value, address)`: the address is
                // `args[1]`. Reading `args[0]` audited the *stored value*, so
                // every checked module that stored anything was refused at load
                // with LFI-5001 naming its own entry point (measured
                // 2026-12-09: L8's transcripts a, c, d and e all failed this
                // way while a load-only unit test stayed green).
                InstructionData::Store { args, offset, .. } => {
                    ("store", vec![args[1]], Some(i32::from(*offset)))
                }
                // Read-modify-write traffic is memory traffic, and the atomics
                // carry their address first (`atomic_rmw p, x`, `atomic_cas p,
                // e, x`). Nothing in the lowering emits them today, so this
                // covers a path that does not exist yet — which is the point:
                // without these arms the pass would run, print nothing, and
                // return Ok for a module whose only access was an atomic.
                // The atomics carry no displacement of their own — the address
                // in `args[0]` is the whole access — so there is no immediate
                // to bound beside it (`load_store_offset` does not list them
                // either).
                InstructionData::AtomicRmw { args, .. } => ("atomic_rmw", vec![args[0]], None),
                InstructionData::AtomicCas { args, .. } => ("atomic_cas", vec![args[0]], None),
                // The same access with the displacement folded into the
                // address (`[x, #0]` written as `LoadNoOffset`). It carries
                // no immediate to bound, but it is the *same* memory
                // traffic, so leaving it to `_ => continue` made it a
                // bypass: a body whose only access used this form was
                // audited as if it touched nothing and returned Ok.
                InstructionData::LoadNoOffset { arg, .. } => ("load_no_offset", vec![*arg], None),
                // As with `store`, the value list is `(value, address)`.
                InstructionData::StoreNoOffset { args, .. } => {
                    ("store_no_offset", vec![args[1]], None)
                }
                _ => continue,
            };
            if let Some(offset) = immediate {
                if !field_offset_bytes(i64::from(offset)) {
                    return Err(format!(
                        "LFI-5001: function '{name}' has a {kind} at immediate offset {offset}, \
                         which is outside the field-offset bound 0..={MAX_FIELD_OFFSET}; a checked \
                         module may reach into a record's fields, not past them"
                    ));
                }
            }
            for addr in addrs {
                let clamped = matches!(
                    func.dfg.value_def(addr),
                    ValueDef::Result(def, 0)
                        if matches!(
                            func.dfg.insts[def],
                            InstructionData::Ternary {
                                opcode: Opcode::SelectSpectreGuard,
                                ..
                            }
                        )
                );
                if !clamped && !address_comes_from_allocator(func, addr, alloc_index, 0) {
                    return Err(format!(
                        "LFI-5001: function '{name}' has a {kind} whose address is neither \
                         the sandbox clamp's select_spectre_guard nor a pointer the host \
                         allocator returned; a checked module may not dereference an address \
                         it produced itself"
                    ));
                }
            }
        }
    }
    Ok(())
}

/// The other address producer the lowering trusts: `__record_new` and
/// `__union_new` store a record's fields at the pointer `au_alloc` returned, at
/// a constant field offset (`iadd`, or the store's own offset immediate). That
/// pointer is fresh arena memory the host handed out, so it is in-arena by
/// construction and never went through the clamp — which is why the audit has
/// to accept it and why a rule that only knew about
/// `select_spectre_guard` refused every checked module that built a record
/// (measured 2026-12-09: L8's transcripts a, c, d and e all failed at load
/// with LFI-5001 naming `main`).
fn address_comes_from_allocator(
    func: &cranelift_codegen::ir::Function,
    value: Value,
    alloc_index: Option<u32>,
    depth: u8,
) -> bool {
    use cranelift_codegen::ir::{ExternalName, InstructionData, Opcode, ValueDef};
    // A field offset is a few `iadd`s deep; a bound this small keeps the walk
    // from following a long chain of arithmetic looking for a blessed root.
    if depth > 8 {
        return false;
    }
    let ValueDef::Result(def, 0) = func.dfg.value_def(value) else {
        return false;
    };
    match &func.dfg.insts[def] {
        // One side is the allocator's pointer, the other a compile-time field
        // offset. A *runtime* operand is refused: `iadd(au_alloc(n), x)` admits
        // any address in the arena the module can compute, which is the
        // arbitrary pointer arithmetic the clamp exists to prevent, and the
        // walk cannot tell a field offset from a stolen length. The lowering
        // passes only literals here — `__ptr_slot_get`'s offset is resolved
        // from the record's own field table in `Compiler_cps.ml`, and every
        // `slot_load_expr` call site passes `IntLit` — so the constant rule is
        // what is actually emitted, not a narrowing of it (measured
        // 2026-12-10: `dune build @runtest`, 448 tests, and L8's transcripts
        // a–e all green under it).
        InstructionData::Binary {
            opcode: Opcode::Iadd,
            args,
        } => {
            (address_comes_from_allocator(func, args[0], alloc_index, depth + 1)
                && field_offset(func, args[1]))
                || (address_comes_from_allocator(func, args[1], alloc_index, depth + 1)
                    && field_offset(func, args[0]))
        }
        InstructionData::Call { func_ref, .. } => {
            let Some(index) = alloc_index else {
                return false;
            };
            match func.dfg.ext_funcs[*func_ref].name {
                ExternalName::User(r) => func
                    .params
                    .user_named_funcs()
                    .get(r)
                    .is_some_and(|n| n.namespace == 0 && n.index == index),
                _ => false,
            }
        }
        _ => false,
    }
}

/// A compile-time, non-negative, bounded field offset: an `iconst` holding
/// `0..=MAX_FIELD_OFFSET`. Anything else — a block parameter, a load, an
/// `iadd` of the module's own making — is not a field offset.
fn field_offset(func: &cranelift_codegen::ir::Function, value: Value) -> bool {
    use cranelift_codegen::ir::{InstructionData, Opcode, ValueDef};
    let ValueDef::Result(def, 0) = func.dfg.value_def(value) else {
        return false;
    };
    match &func.dfg.insts[def] {
        InstructionData::UnaryImm {
            opcode: Opcode::Iconst,
            imm,
        } => field_offset_bytes(i64::from(*imm)),
        _ => false,
    }
}

/// The same bound as `field_offset`, for the displacement an access carries in
/// the instruction itself. Negative offsets are refused: the lowering always
/// adds `(index - 1) * 8` to the record's own pointer, so a negative
/// displacement addresses whatever lies before the record.
fn field_offset_bytes(offset: i64) -> bool {
    (0..=MAX_FIELD_OFFSET).contains(&offset)
}

/// L4: refuse a function whose body contains an indirect call. The lowering
/// emits only direct `call`s, so a computed target can only arrive from a bug
/// or a smuggled pointer; it is not something the sandbox may execute.
fn audit_direct_calls(func: &cranelift_codegen::ir::Function, name: &str) -> Result<(), String> {
    use cranelift_codegen::ir::InstructionData;
    for block in func.layout.blocks() {
        for inst in func.layout.block_insts(block) {
            if matches!(func.dfg.insts[inst], InstructionData::CallIndirect { .. }) {
                return Err(format!(
                    "LFI-4001: function '{name}' contains an indirect call; the sandbox \
                     admits direct calls only"
                ));
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)] // threaded through the whole CPS emit chain
fn emit_expr<M: Module>(
    jit: &mut M,
    reader: &mut CpsReader,
    mgr: &mut BlockManager,
    vars: &mut HashMap<String, Variable>,
    name_map: &HashMap<String, FuncId>,
    import_map: &HashMap<String, FuncId>,
    caller_name: &str,
    module_name: &str,
) -> Result<Value, String> {
    let opcode = reader.read_u8()?;
    crate::isa::note(opcode);
    match opcode {
        0x01 => {
            let val = reader.read_i64()?;
            Ok(mgr.builder.ins().iconst(types::I64, val))
        }
        0x02 => {
            let name = reader.read_string()?;
            if let Some(&var) = vars.get(&name) {
                Ok(mgr.builder.use_var(var))
            } else if let Some(&fid) = name_map.get(&name) {
                // A function used as a value: the lowering writes the emitted
                // function's own name, so the reference resolves to its
                // address here — an i64 the foreign ABI can carry (the module's
                // `__with` callback). Locals win over functions of the same
                // name, because a function value is only ever a bare name.
                let fref = jit.declare_func_in_func(fid, mgr.builder.func);
                Ok(mgr.builder.ins().func_addr(types::I64, fref))
            } else {
                Err(format!("Undefined variable: {}", name))
            }
        }
        0x04 => {
            let func_name = reader.read_string()?;
            let arg_count = reader.read_u32()?;
            check_intrinsic_arity(&func_name, arg_count)?;
            let mut args = Vec::new();
            for _ in 0..arg_count {
                args.push(emit_expr(
                    jit,
                    reader,
                    mgr,
                    vars,
                    name_map,
                    import_map,
                    caller_name,
                    module_name,
                )?);
            }

            // Authorization check (module_name threaded through call chain)
            check_call_permission(caller_name, module_name, &func_name)?;

            if func_name == "__word_sub64" {
                return Ok(mgr.builder.ins().isub(args[0], args[1]));
            } else if func_name == "__word_add64" {
                return Ok(mgr.builder.ins().iadd(args[0], args[1]));
            } else if func_name == "__slot_get" {
                require_checked_memory("__slot_get")?;
                // (ptr, offset) -> val
                let ptr = args[0];
                let offset_val = args[1];
                let addr = mgr.builder.ins().iadd(ptr, offset_val);
                return Ok(mgr
                    .builder
                    .ins()
                    .load(types::I64, MemFlagsData::new(), addr, 0));
            } else if func_name == "__ptr_slot_get" {
                // (ptr, offset) -> address of the slot. `MPointerSlotAccessor`
                // denotes the *address* (the C backend wraps it in `AddressOf`)
                // and the lowering applies `Deref` to it, so this must not load:
                // doing so made every `record->field` read a load of the field
                // as an address. It is the unchecked form: a hosted compile
                // must have rewritten it to `__sandbox_addr`, so a raw one is
                // a raw address and is refused (L3).
                require_checked_memory("__ptr_slot_get")?;
                let ptr = args[0];
                let offset_val = args[1];
                return Ok(mgr.builder.ins().iadd(ptr, offset_val));
            } else if func_name == "__deref" {
                require_checked_memory("__deref")?;
                // (ptr) -> val: `MDeref` lowers to this. Every value in this JIT is
                // one 64-bit word, so a dereference is a load of the pointee.
                return Ok(mgr
                    .builder
                    .ins()
                    .load(types::I64, MemFlagsData::new(), args[0], 0));
            } else if typed_mem_op(&func_name).is_some() {
                // A width-typed access: the name carries the width and the
                // extension, because `args` are runtime values here.
                return emit_typed_mem(mgr, &func_name, &args);
            } else if func_name == "__sandbox_load" {
                // L3: (addr) -> value, with the address clamped into the
                // configured arena through `select_spectre_guard`.
                if sandbox_region().is_none() {
                    return Err("LFI-3001: __sandbox_load compiled with no sandbox \
                                region configured (call set_sandbox_region first)"
                        .to_string());
                }
                let addr = sandbox_clamp_addr(mgr, args[0]);
                return Ok(mgr
                    .builder
                    .ins()
                    .load(types::I64, MemFlagsData::new(), addr, 0));
            } else if func_name == "__sandbox_addr" {
                // L3: (addr) -> a *checked* address, for a site that needs the
                // address rather than a load (the pointer slot accessor). The
                // clamp is the same one `__sandbox_load` applies, so an
                // address that escapes this module still names the arena.
                if sandbox_region().is_none() {
                    return Err("LFI-3001: __sandbox_addr compiled with no sandbox region \
                                configured (call set_sandbox_region first)"
                        .to_string());
                }
                return Ok(sandbox_clamp_addr(mgr, args[0]));
            } else if func_name == "__sandbox_store" {
                // L3: (addr, value) -> unit. An out-of-arena address is
                // redirected to the arena base, never dereferenced.
                if sandbox_region().is_none() {
                    return Err("LFI-3001: __sandbox_store compiled with no sandbox \
                                region configured (call set_sandbox_region first)"
                        .to_string());
                }
                let addr = sandbox_clamp_addr(mgr, args[0]);
                mgr.builder
                    .ins()
                    .store(MemFlagsData::new(), args[1], addr, 0);
                return Ok(mgr.builder.ins().iconst(types::I64, 0));
            } else if func_name == "__record_new" {
                // (size, field1, field2, ...) -> ptr
                let size_val = args[0];
                let alloc_fid = jit
                    .declare_function("au_alloc", cranelift_module::Linkage::Import, &{
                        let mut sig = jit.make_signature();
                        sig.params.push(AbiParam::new(types::I64));
                        sig.returns.push(AbiParam::new(types::I64));
                        sig
                    })
                    .map_err(|e| format!("Failed to declare au_alloc: {}", e))?;
                let alloc_fref = jit.declare_func_in_func(alloc_fid, mgr.builder.func);
                let call = mgr.builder.ins().call(alloc_fref, &[size_val]);
                let ptr = mgr.builder.inst_results(call)[0];
                for (i, field_val) in args.iter().enumerate().skip(1) {
                    let offset = (i - 1) * 8;
                    mgr.builder
                        .ins()
                        .store(MemFlagsData::new(), *field_val, ptr, offset as i32);
                }
                return Ok(ptr);
            } else if func_name == "__union_new" {
                // (size, tag, field1, ...) -> ptr
                let size_val = args[0];
                let tag_val = args[1];
                let alloc_fid = jit
                    .declare_function("au_alloc", cranelift_module::Linkage::Import, &{
                        let mut sig = jit.make_signature();
                        sig.params.push(AbiParam::new(types::I64));
                        sig.returns.push(AbiParam::new(types::I64));
                        sig
                    })
                    .map_err(|e| format!("Failed to declare au_alloc: {}", e))?;
                let alloc_fref = jit.declare_func_in_func(alloc_fid, mgr.builder.func);
                let call = mgr.builder.ins().call(alloc_fref, &[size_val]);
                let ptr = mgr.builder.inst_results(call)[0];

                // Store tag at offset 0
                mgr.builder
                    .ins()
                    .store(MemFlagsData::new(), tag_val, ptr, 0);

                // Store fields starting at offset 8
                for (i, field_val) in args.iter().enumerate().skip(2) {
                    let offset = (i - 1) * 8;
                    mgr.builder
                        .ins()
                        .store(MemFlagsData::new(), *field_val, ptr, offset as i32);
                }
                return Ok(ptr);
            }

            let func_ref = if let Some(&fid) = name_map.get(&func_name) {
                jit.declare_func_in_func(fid, mgr.builder.func)
            } else if let Some(&fid) = import_map.get(&func_name) {
                jit.declare_func_in_func(fid, mgr.builder.func)
            } else {
                // Not defined in this module's table. Declare it as an external
                // import and let the linker resolve it by name. This covers both
                // (a) runtime/kernel builtins (au_/uk_/__ registered as native
                // symbols) and (b) cross-module Austral calls: the callee was
                // defined (Linkage::Export) when its own module was compiled into
                // this same persistent JITModule, so an Import of the same name
                // links to that definition at finalize time.
                let fid = declare_import(jit, &func_name, args.len())?;
                jit.declare_func_in_func(fid, mgr.builder.func)
            };
            // L2: every call spends the shared budget, not only tail calls, so
            // a call chain (including ordinary recursion) is bounded too, and a
            // kernel call additionally pays for the host work its last argument
            // declares.
            mgr.emit_host_work_charge(jit, &func_name, &args)?;
            mgr.emit_global_fuel_step(jit)?;
            let call = mgr.builder.ins().call(func_ref, &args);
            let results = mgr.builder.inst_results(call);
            Ok(if results.is_empty() {
                mgr.builder.ins().iconst(types::I64, 0)
            } else {
                results[0]
            })
        }
        0x05 => {
            let a = emit_expr(
                jit,
                reader,
                mgr,
                vars,
                name_map,
                import_map,
                caller_name,
                module_name,
            )?;
            let b = emit_expr(
                jit,
                reader,
                mgr,
                vars,
                name_map,
                import_map,
                caller_name,
                module_name,
            )?;
            emit_trapping_arith(jit, mgr, a, b, '+')
        }
        0x06 => {
            let a = emit_expr(
                jit,
                reader,
                mgr,
                vars,
                name_map,
                import_map,
                caller_name,
                module_name,
            )?;
            let b = emit_expr(
                jit,
                reader,
                mgr,
                vars,
                name_map,
                import_map,
                caller_name,
                module_name,
            )?;
            emit_trapping_arith(jit, mgr, a, b, '-')
        }
        0x0B => {
            let a = emit_expr(
                jit,
                reader,
                mgr,
                vars,
                name_map,
                import_map,
                caller_name,
                module_name,
            )?;
            let b = emit_expr(
                jit,
                reader,
                mgr,
                vars,
                name_map,
                import_map,
                caller_name,
                module_name,
            )?;
            emit_trapping_div(jit, mgr, a, b)
        }
        0x10 => {
            let a = emit_expr(
                jit,
                reader,
                mgr,
                vars,
                name_map,
                import_map,
                caller_name,
                module_name,
            )?;
            let b = emit_expr(
                jit,
                reader,
                mgr,
                vars,
                name_map,
                import_map,
                caller_name,
                module_name,
            )?;
            let cmp = mgr.builder.ins().icmp(IntCC::SignedLessThan, a, b);
            Ok(mgr.builder.ins().uextend(types::I64, cmp))
        }
        0x11 => {
            let a = emit_expr(
                jit,
                reader,
                mgr,
                vars,
                name_map,
                import_map,
                caller_name,
                module_name,
            )?;
            let b = emit_expr(
                jit,
                reader,
                mgr,
                vars,
                name_map,
                import_map,
                caller_name,
                module_name,
            )?;
            let cmp = mgr.builder.ins().icmp(IntCC::SignedGreaterThan, a, b);
            Ok(mgr.builder.ins().uextend(types::I64, cmp))
        }
        0x12 => {
            let a = emit_expr(
                jit,
                reader,
                mgr,
                vars,
                name_map,
                import_map,
                caller_name,
                module_name,
            )?;
            let b = emit_expr(
                jit,
                reader,
                mgr,
                vars,
                name_map,
                import_map,
                caller_name,
                module_name,
            )?;
            let cmp = mgr.builder.ins().icmp(IntCC::SignedLessThanOrEqual, a, b);
            Ok(mgr.builder.ins().uextend(types::I64, cmp))
        }
        0x13 => {
            let a = emit_expr(
                jit,
                reader,
                mgr,
                vars,
                name_map,
                import_map,
                caller_name,
                module_name,
            )?;
            let b = emit_expr(
                jit,
                reader,
                mgr,
                vars,
                name_map,
                import_map,
                caller_name,
                module_name,
            )?;
            let cmp = mgr
                .builder
                .ins()
                .icmp(IntCC::SignedGreaterThanOrEqual, a, b);
            Ok(mgr.builder.ins().uextend(types::I64, cmp))
        }
        0x14 => {
            let a = emit_expr(
                jit,
                reader,
                mgr,
                vars,
                name_map,
                import_map,
                caller_name,
                module_name,
            )?;
            let b = emit_expr(
                jit,
                reader,
                mgr,
                vars,
                name_map,
                import_map,
                caller_name,
                module_name,
            )?;
            let cmp = mgr.builder.ins().icmp(IntCC::Equal, a, b);
            Ok(mgr.builder.ins().uextend(types::I64, cmp))
        }
        0x15 => {
            let a = emit_expr(
                jit,
                reader,
                mgr,
                vars,
                name_map,
                import_map,
                caller_name,
                module_name,
            )?;
            let b = emit_expr(
                jit,
                reader,
                mgr,
                vars,
                name_map,
                import_map,
                caller_name,
                module_name,
            )?;
            let cmp = mgr.builder.ins().icmp(IntCC::NotEqual, a, b);
            Ok(mgr.builder.ins().uextend(types::I64, cmp))
        }
        // 0x16 / 0x17: boolean And / Or. `And`/`Or` in the source lower to these
        // opcodes (lib/CpsGen.ml), and their operands are already 0/1 i64 — the
        // comparisons above widen with `uextend`. Implemented as a bitwise
        // `band`/`bor` on those, which is the truth table for 0/1 inputs. 0x19
        // is the 0/1 complement the serializer emits for `not`, so it is a
        // `bxor` with 1: a bitwise `bnot` would turn 1 into -2, a truthy value.
        // Without these two arms any module that conjoins two
        // conditions — including every kernel `main` that checks its own
        // obligations — was rejected as "Unknown opcode: 0x16".
        0x16 => {
            let a = emit_expr(
                jit,
                reader,
                mgr,
                vars,
                name_map,
                import_map,
                caller_name,
                module_name,
            )?;
            let b = emit_expr(
                jit,
                reader,
                mgr,
                vars,
                name_map,
                import_map,
                caller_name,
                module_name,
            )?;
            Ok(mgr.builder.ins().band(a, b))
        }
        0x17 => {
            let a = emit_expr(
                jit,
                reader,
                mgr,
                vars,
                name_map,
                import_map,
                caller_name,
                module_name,
            )?;
            let b = emit_expr(
                jit,
                reader,
                mgr,
                vars,
                name_map,
                import_map,
                caller_name,
                module_name,
            )?;
            Ok(mgr.builder.ins().bor(a, b))
        }
        0x18 => {
            let a = emit_expr(
                jit,
                reader,
                mgr,
                vars,
                name_map,
                import_map,
                caller_name,
                module_name,
            )?;
            let b = emit_expr(
                jit,
                reader,
                mgr,
                vars,
                name_map,
                import_map,
                caller_name,
                module_name,
            )?;
            emit_trapping_arith(jit, mgr, a, b, '*')
        }
        0x19 => {
            let a = emit_expr(
                jit,
                reader,
                mgr,
                vars,
                name_map,
                import_map,
                caller_name,
                module_name,
            )?;
            let one = mgr.builder.ins().iconst(types::I64, 1);
            Ok(mgr.builder.ins().bxor(a, one))
        }
        0x20 => {
            require_checked_memory("Deref")?;
            let ptr = emit_expr(
                jit,
                reader,
                mgr,
                vars,
                name_map,
                import_map,
                caller_name,
                module_name,
            )?;
            Ok(mgr
                .builder
                .ins()
                .load(types::I64, MemFlagsData::new(), ptr, 0))
        }
        0x21 => {
            // String/byte constant. Embed the bytes in heap memory and yield a
            // Span value, represented as a pointer to a heap {data@0, size@8}
            // struct (so `@embed "$1.data"`/`"$1.size"` are slot-0/slot-8 loads,
            // and the kernel C ABI receives a real (ptr, len) pair after the
            // module decomposes the span). This sidesteps the by-value 16-byte
            // au_span_t aggregate, which the i64-centric JIT cannot pass.
            let len = reader.read_u32()? as usize;
            let bytes = reader.read_bytes(len)?.to_vec();
            let alloc_fref = {
                let mut sig = jit.make_signature();
                sig.params.push(AbiParam::new(types::I64));
                sig.returns.push(AbiParam::new(types::I64));
                let fid = jit
                    .declare_function("au_alloc", Linkage::Import, &sig)
                    .map_err(|e| format!("Failed to declare au_alloc: {}", e))?;
                jit.declare_func_in_func(fid, mgr.builder.func)
            };
            // Data buffer (at least 1 byte so au_alloc never sees 0).
            let data_size = mgr.builder.ins().iconst(types::I64, len.max(1) as i64);
            let data_call = mgr.builder.ins().call(alloc_fref, &[data_size]);
            let data_ptr = mgr.builder.inst_results(data_call)[0];
            for (i, &b) in bytes.iter().enumerate() {
                let bv = mgr.builder.ins().iconst(types::I8, b as i64);
                mgr.builder
                    .ins()
                    .store(MemFlagsData::new(), bv, data_ptr, i as i32);
            }
            // Span struct {data, size}.
            let span_size = mgr.builder.ins().iconst(types::I64, 16);
            let span_call = mgr.builder.ins().call(alloc_fref, &[span_size]);
            let span_ptr = mgr.builder.inst_results(span_call)[0];
            let len_val = mgr.builder.ins().iconst(types::I64, len as i64);
            mgr.builder
                .ins()
                .store(MemFlagsData::new(), data_ptr, span_ptr, 0);
            mgr.builder
                .ins()
                .store(MemFlagsData::new(), len_val, span_ptr, 8);
            Ok(span_ptr)
        }
        _ => Err(format!("Unknown opcode: 0x{:02x}", opcode)),
    }
}

#[allow(clippy::too_many_arguments)] // threaded through the whole CPS emit chain
fn emit_stmt_list<M: Module>(
    jit: &mut M,
    reader: &mut CpsReader,
    mgr: &mut BlockManager,
    vars: &mut HashMap<String, Variable>,
    name_map: &HashMap<String, FuncId>,
    import_map: &HashMap<String, FuncId>,
    caller_name: &str,
    module_name: &str,
) -> Result<(), String> {
    while reader.remaining() > 0 {
        if mgr.terminated {
            return Ok(());
        }
        match reader.peek_u8() {
            Some(0x07) => {
                crate::isa::note(reader.read_u8()?);
                if reader.peek_u8() == Some(0x04) {
                    crate::isa::note(reader.read_u8()?); // App
                    let func_name = reader.read_string()?;
                    let arg_count = reader.read_u32()?;
                    check_intrinsic_arity(&func_name, arg_count)?;
                    let mut args = Vec::new();
                    for _ in 0..arg_count {
                        args.push(emit_expr(
                            jit,
                            reader,
                            mgr,
                            vars,
                            name_map,
                            import_map,
                            caller_name,
                            module_name,
                        )?);
                    }

                    // Authorization check
                    check_call_permission(caller_name, module_name, &func_name)?;

                    if typed_mem_op(&func_name).is_some() {
                        let val = emit_typed_mem(mgr, &func_name, &args)?;
                        mgr.builder.ins().return_(&[val]);
                        mgr.terminated = true;
                        return Ok(());
                    }
                    if func_name == "__word_sub64" {
                        let diff = mgr.builder.ins().isub(args[0], args[1]);
                        mgr.emit_return(&[diff]);
                        return Ok(());
                    }
                    if func_name == "__word_add64" {
                        let sum = mgr.builder.ins().iadd(args[0], args[1]);
                        mgr.emit_return(&[sum]);
                        return Ok(());
                    }
                    if func_name == "__sandbox_addr" {
                        // Same intrinsic as the emit_expr arm; see the comment there.
                        if sandbox_region().is_none() {
                            return Err("LFI-3001: __sandbox_addr compiled with no sandbox \
                                        region configured (call set_sandbox_region first)"
                                .to_string());
                        }
                        let addr = sandbox_clamp_addr(mgr, args[0]);
                        mgr.builder.ins().return_(&[addr]);
                        mgr.terminated = true;
                        return Ok(());
                    }
                    if func_name == "__slot_get" || func_name == "__ptr_slot_get" {
                        if func_name == "__ptr_slot_get" {
                            require_checked_memory("__ptr_slot_get")?;
                        }
                        let ptr = args[0];
                        let offset_val = args[1];
                        let addr = mgr.builder.ins().iadd(ptr, offset_val);
                        // `__ptr_slot_get` yields the address; `__slot_get` the
                        // loaded value (see the matching branch in `emit_expr`).
                        let val = if func_name == "__ptr_slot_get" {
                            addr
                        } else {
                            mgr.builder
                                .ins()
                                .load(types::I64, MemFlagsData::new(), addr, 0)
                        };
                        mgr.builder.ins().return_(&[val]);
                        mgr.terminated = true;
                        return Ok(());
                    } else if func_name == "__deref" {
                        // Same intrinsic as the emit_expr arm; see the comment there.
                        let val =
                            mgr.builder
                                .ins()
                                .load(types::I64, MemFlagsData::new(), args[0], 0);
                        mgr.builder.ins().return_(&[val]);
                        mgr.terminated = true;
                        return Ok(());
                    } else if func_name == "__sandbox_load" {
                        if sandbox_region().is_none() {
                            return Err("LFI-3001: __sandbox_load compiled with no \
                                        sandbox region configured (call \
                                        set_sandbox_region first)"
                                .to_string());
                        }
                        let addr = sandbox_clamp_addr(mgr, args[0]);
                        let val = mgr
                            .builder
                            .ins()
                            .load(types::I64, MemFlagsData::new(), addr, 0);
                        mgr.builder.ins().return_(&[val]);
                        mgr.terminated = true;
                        return Ok(());
                    } else if func_name == "__sandbox_store" {
                        if sandbox_region().is_none() {
                            return Err("LFI-3001: __sandbox_store compiled with no \
                                        sandbox region configured (call \
                                        set_sandbox_region first)"
                                .to_string());
                        }
                        let addr = sandbox_clamp_addr(mgr, args[0]);
                        mgr.builder
                            .ins()
                            .store(MemFlagsData::new(), args[1], addr, 0);
                        let zero = mgr.builder.ins().iconst(types::I64, 0);
                        mgr.builder.ins().return_(&[zero]);
                        mgr.terminated = true;
                        return Ok(());
                    } else if func_name == "__record_new" {
                        let size_val = args[0];
                        let alloc_fid = jit
                            .declare_function("au_alloc", cranelift_module::Linkage::Import, &{
                                let mut sig = jit.make_signature();
                                sig.params.push(AbiParam::new(types::I64));
                                sig.returns.push(AbiParam::new(types::I64));
                                sig
                            })
                            .map_err(|e| format!("Failed to declare au_alloc: {}", e))?;
                        let alloc_fref = jit.declare_func_in_func(alloc_fid, mgr.builder.func);
                        let call = mgr.builder.ins().call(alloc_fref, &[size_val]);
                        let ptr = mgr.builder.inst_results(call)[0];
                        for (i, field_val) in args.iter().enumerate().skip(1) {
                            let offset = (i - 1) * 8;
                            mgr.builder.ins().store(
                                MemFlagsData::new(),
                                *field_val,
                                ptr,
                                offset as i32,
                            );
                        }
                        mgr.builder.ins().return_(&[ptr]);
                        mgr.terminated = true;
                        return Ok(());
                    } else if func_name == "__union_new" {
                        // A union constructed in *tail position* (`return Case(…)`)
                        // reaches this path, not `emit_expr`. Lower it the same
                        // way: allocate, store the tag at 0 and the fields from
                        // offset 8. Without this arm it was treated as an
                        // external import whose arity is the number of fields,
                        // so two different cases produced two incompatible
                        // declarations of `__union_new`.
                        let size_val = args[0];
                        let tag_val = args[1];
                        let alloc_fid = jit
                            .declare_function("au_alloc", cranelift_module::Linkage::Import, &{
                                let mut sig = jit.make_signature();
                                sig.params.push(AbiParam::new(types::I64));
                                sig.returns.push(AbiParam::new(types::I64));
                                sig
                            })
                            .map_err(|e| format!("Failed to declare au_alloc: {}", e))?;
                        let alloc_fref = jit.declare_func_in_func(alloc_fid, mgr.builder.func);
                        let call = mgr.builder.ins().call(alloc_fref, &[size_val]);
                        let ptr = mgr.builder.inst_results(call)[0];
                        mgr.builder
                            .ins()
                            .store(MemFlagsData::new(), tag_val, ptr, 0);
                        for (i, field_val) in args.iter().enumerate().skip(2) {
                            let offset = (i - 1) * 8;
                            mgr.builder.ins().store(
                                MemFlagsData::new(),
                                *field_val,
                                ptr,
                                offset as i32,
                            );
                        }
                        mgr.builder.ins().return_(&[ptr]);
                        mgr.terminated = true;
                        return Ok(());
                    }

                    // `return f(...)` where `f` is the function being compiled:
                    // assign the parameters and jump back to the restart block.
                    // Without this, a linear state machine's polling loop (the
                    // shape `Waiting` token -> poll -> `Waiting` again) recurses
                    // once per poll and overflows the stack whenever completion
                    // takes longer than the recursion budget.
                    if let Some(loop_block) = self_tail_target(caller_name, &func_name, args.len())
                    {
                        for (pname, val) in self_tail_params().iter().zip(args.iter()) {
                            if let Some(&var) = vars.get(pname) {
                                mgr.builder.def_var(var, *val);
                            }
                        }
                        // L2: a self tail chain is a loop; meter every turn.
                        mgr.emit_fuel_step(jit)?;
                        mgr.builder.ins().jump(loop_block, &[]);
                        mgr.terminated = true;
                        return Ok(());
                    }

                    let func_ref = if let Some(&fid) = name_map.get(&func_name) {
                        jit.declare_func_in_func(fid, mgr.builder.func)
                    } else if let Some(&fid) = import_map.get(&func_name) {
                        jit.declare_func_in_func(fid, mgr.builder.func)
                    } else {
                        // External import: builtin or cross-module Austral call
                        // (see the matching branch in emit_expr).
                        let fid = declare_import(jit, &func_name, args.len())?;
                        jit.declare_func_in_func(fid, mgr.builder.func)
                    };
                    mgr.emit_host_work_charge(jit, &func_name, &args)?;
                    mgr.emit_global_fuel_step(jit)?;
                    mgr.emit_return_call(func_ref, &args);
                } else {
                    let val = emit_expr(
                        jit,
                        reader,
                        mgr,
                        vars,
                        name_map,
                        import_map,
                        caller_name,
                        module_name,
                    )?;
                    mgr.emit_return(&[val]);
                }
                return Ok(());
            }
            Some(0x08) => {
                crate::isa::note(reader.read_u8()?);
                let cond = emit_expr(
                    jit,
                    reader,
                    mgr,
                    vars,
                    name_map,
                    import_map,
                    caller_name,
                    module_name,
                )?;
                let zero = mgr.builder.ins().iconst(types::I64, 0);
                let cond_bool = mgr.builder.ins().icmp(IntCC::NotEqual, cond, zero);

                let then_len = reader.read_u32()?;
                let then_data = reader.read_bytes(then_len as usize)?;
                let else_len = reader.read_u32()?;
                let else_data = reader.read_bytes(else_len as usize)?;

                let then_block = mgr.create_block();
                let else_block = mgr.create_block();
                let merge_block = mgr.create_block();
                mgr.builder
                    .ins()
                    .brif(cond_bool, then_block, &[], else_block, &[]);

                // Then branch
                mgr.switch_to_block(then_block);
                let mut then_reader = CpsReader::new(then_data);
                emit_stmt_list(
                    jit,
                    &mut then_reader,
                    mgr,
                    vars,
                    name_map,
                    import_map,
                    caller_name,
                    module_name,
                )?;
                mgr.ensure_terminated(Some(merge_block));

                // Else branch
                mgr.switch_to_block(else_block);
                let mut else_reader = CpsReader::new(else_data);
                emit_stmt_list(
                    jit,
                    &mut else_reader,
                    mgr,
                    vars,
                    name_map,
                    import_map,
                    caller_name,
                    module_name,
                )?;
                mgr.ensure_terminated(Some(merge_block));

                // Merge
                mgr.switch_to_block(merge_block);
            }
            Some(0x09) => {
                crate::isa::note(reader.read_u8()?);

                let header_block = mgr.create_block();
                let body_block = mgr.create_block();
                let exit_block = mgr.create_block();

                mgr.emit_jump(header_block);

                // Header: check condition
                mgr.switch_to_block(header_block);
                let cond = emit_expr(
                    jit,
                    reader,
                    mgr,
                    vars,
                    name_map,
                    import_map,
                    caller_name,
                    module_name,
                )?;
                let zero = mgr.builder.ins().iconst(types::I64, 0);
                let cond_bool = mgr.builder.ins().icmp(IntCC::NotEqual, cond, zero);

                let body_len = reader.read_u32()?;
                let body_data = reader.read_bytes(body_len as usize)?;

                mgr.builder
                    .ins()
                    .brif(cond_bool, body_block, &[], exit_block, &[]);

                // Body
                mgr.switch_to_block(body_block);
                let mut body_reader = CpsReader::new(body_data);
                emit_stmt_list(
                    jit,
                    &mut body_reader,
                    mgr,
                    vars,
                    name_map,
                    import_map,
                    caller_name,
                    module_name,
                )?;
                // L2: the back edge is the loop's metering point.
                mgr.emit_fuel_step(jit)?;
                mgr.emit_jump(header_block);

                // Seal header only after back-edge is added
                // Wait, mgr.seal_all() handles sealing all blocks at the end.
                // But for loops, sealing early helps optimizations.
                // However, since we seal everything at the end, it's fine.

                // Exit
                mgr.switch_to_block(exit_block);
            }
            Some(0x0A) => {
                crate::isa::note(reader.read_u8()?);
                let cond = emit_expr(
                    jit,
                    reader,
                    mgr,
                    vars,
                    name_map,
                    import_map,
                    caller_name,
                    module_name,
                )?;
                let case_count = reader.read_u32()?;

                let merge_block = mgr.create_block();

                for _ in 0..case_count {
                    let val_const = reader.read_i64()?;
                    let body_len = reader.read_u32()?;
                    let body_data = reader.read_bytes(body_len as usize)?;

                    let val_v = mgr.builder.ins().iconst(types::I64, val_const);
                    let is_match = mgr.builder.ins().icmp(IntCC::Equal, cond, val_v);

                    let match_block = mgr.create_block();
                    let next_case_block = mgr.create_block();

                    mgr.builder
                        .ins()
                        .brif(is_match, match_block, &[], next_case_block, &[]);

                    // Match branch
                    mgr.switch_to_block(match_block);
                    let mut body_reader = CpsReader::new(body_data);
                    emit_stmt_list(
                        jit,
                        &mut body_reader,
                        mgr,
                        vars,
                        name_map,
                        import_map,
                        caller_name,
                        module_name,
                    )?;
                    mgr.ensure_terminated(Some(merge_block));

                    // Continue to next case
                    mgr.switch_to_block(next_case_block);
                }

                // Default branch (current block is now the 'last' next_case_block)
                let def_len = reader.read_u32()?;
                let def_data = reader.read_bytes(def_len as usize)?;
                let mut def_reader = CpsReader::new(def_data);
                emit_stmt_list(
                    jit,
                    &mut def_reader,
                    mgr,
                    vars,
                    name_map,
                    import_map,
                    caller_name,
                    module_name,
                )?;
                mgr.ensure_terminated(Some(merge_block));

                // Merge
                mgr.switch_to_block(merge_block);
            }
            Some(0x03) => {
                crate::isa::note(reader.read_u8()?);
                let name = reader.read_string()?;
                let val = emit_expr(
                    jit,
                    reader,
                    mgr,
                    vars,
                    name_map,
                    import_map,
                    caller_name,
                    module_name,
                )?;
                let var = if let Some(&v) = vars.get(&name) {
                    v
                } else {
                    let v = mgr.builder.declare_var(types::I64);
                    vars.insert(name.clone(), v);
                    v
                };
                mgr.builder.def_var(var, val);
            }
            Some(0x30) => {
                require_checked_memory("Store")?;
                crate::isa::note(reader.read_u8()?);
                let ptr = emit_expr(
                    jit,
                    reader,
                    mgr,
                    vars,
                    name_map,
                    import_map,
                    caller_name,
                    module_name,
                )?;
                let val = emit_expr(
                    jit,
                    reader,
                    mgr,
                    vars,
                    name_map,
                    import_map,
                    caller_name,
                    module_name,
                )?;
                mgr.builder.ins().store(MemFlagsData::new(), val, ptr, 0);
            }
            Some(_) => {
                let _ = emit_expr(
                    jit,
                    reader,
                    mgr,
                    vars,
                    name_map,
                    import_map,
                    caller_name,
                    module_name,
                )?;
            }
            None => break,
        }
    }
    Ok(())
}

pub fn compile_cps_to_clif<M: Module>(jit: &mut M, data: &[u8]) -> Result<CpsModule, String> {
    compile_cps_to_clif_with_budget(jit, data, fuel_budget())
}

/// [compile_cps_to_clif_with_budget] is the explicit-budget form. A
/// module-host load passes the manifest's `[limits] fuel` (or
/// [DEFAULT_FUEL_BUDGET]); 0 means unmetered.
pub fn compile_cps_to_clif_with_budget<M: Module>(
    jit: &mut M,
    data: &[u8],
    budget: i64,
) -> Result<CpsModule, String> {
    compile_cps_to_clif_checked(jit, data, budget, false)
}

/// [compile_cps_to_clif_checked_in_region] is the per-module form of
/// [compile_cps_to_clif_checked]: `region` is the `(base, limit)` *this*
/// module's arena was reserved at, and it is what the checked lowering clamps
/// against for the whole compile — even when another module has since
/// installed its own region process-wide. A hosted load passes the arena it
/// just reserved (`install_arena` + `arena_state`); `None` keeps the historic
/// behaviour and reads the installed region.
///
/// The override is thread-local and restored by a guard, so a refusal halfway
/// through this module leaves the next compile reading the installed region.
pub fn compile_cps_to_clif_checked_in_region<M: Module>(
    jit: &mut M,
    data: &[u8],
    budget: i64,
    require_sandbox: bool,
    region: Option<SandboxRegion>,
) -> Result<CpsModule, String> {
    struct RestoreOverride(Option<SandboxRegion>);
    impl Drop for RestoreOverride {
        fn drop(&mut self) {
            let previous = self.0;
            REGION_OVERRIDE.with(|cell| cell.set(previous));
        }
    }
    // `None` means "inherit" — the installed region, or an enclosing
    // compile's — never "there is no region", so the hosted path can pass the
    // arena it reserved and a nested compile still sees the outer one.
    let previous = REGION_OVERRIDE.with(|cell| {
        let previous = cell.get();
        if let Some(region) = region {
            cell.set(Some(region));
        }
        previous
    });
    let _restore = RestoreOverride(previous);
    compile_cps_to_clif_checked(jit, data, budget, require_sandbox)
}

/// [compile_cps_to_clif_checked] is the hosted form: with
/// `require_sandbox`, any raw memory operation in the artifact is refused
/// (`LFI-3002`) instead of being lowered unguarded.
pub fn compile_cps_to_clif_checked<M: Module>(
    jit: &mut M,
    data: &[u8],
    budget: i64,
    require_sandbox: bool,
) -> Result<CpsModule, String> {
    REQUIRE_SANDBOX.with(|flag| flag.set(require_sandbox));
    // Arm the shared tail-call budget for this compile. A budget of 0 means
    // unmetered and clears any budget left by a previous compile in this
    // thread.
    set_global_fuel(if budget > 0 { Some(budget) } else { None });

    let mut reader = CpsReader::new(data);
    let magic = reader.read_u32()?;

    // Module name: v1 (magic 0x43505331) uses the first function's name
    // as the module principal; v2+ (magic 0x43505332) has an explicit
    // module name field after the magic.
    let module_name = match magic {
        0x43505331 => String::new(), // backwards compat — no module header
        0x43505332 => reader.read_string()?,
        _ => return Err(format!("Invalid magic: 0x{:08x}", magic)),
    };

    let func_count = reader.read_u32()?;
    let mut name_map = HashMap::new();
    let mut signatures = HashMap::new();
    let import_map = HashMap::new();

    let mut func_headers = Vec::new();
    for _ in 0..func_count {
        let name = reader.read_string()?;
        let param_count = reader.read_u32()?;
        let mut params = Vec::new();
        for _ in 0..param_count {
            params.push(reader.read_string()?);
        }
        let ret_type = reader.read_u8()?;
        let body_len = reader.read_u32()?;
        let body_data = reader.read_bytes(body_len as usize)?;

        let mut sig = jit.make_signature();
        for _ in 0..param_count {
            sig.params.push(AbiParam::new(types::I64));
        }
        sig.returns.push(AbiParam::new(types::I64));

        // X4a: declare under a unique symbol name if this thread's engine has
        // already defined this one, but keep `name_map` keyed by the caller's
        // name. Without this, two compiles in one thread that both export `run`
        // fail on the engine's single symbol namespace -- which is what made
        // `JitTest` red for reasons unrelated to the code under test.
        //
        // Imports are still resolved by the *original* name, so cross-module
        // linking keeps working against the first definition.
        let symbol = crate::claim_export_symbol(&name);
        let func_id = jit
            .declare_function(&symbol, Linkage::Export, &sig)
            .map_err(|e| format!("Declare {}: {:?}", symbol, e))?;

        name_map.insert(name.clone(), func_id);
        signatures.insert(name.clone(), (param_count, ret_type));
        func_headers.push((name, param_count, params, body_data, func_id, sig));
    }

    for (name, param_count, param_names, body_data, func_id, sig) in func_headers {
        let mut ctx = cranelift::codegen::Context::new();
        ctx.func.signature = sig;
        let mut func_ctx = FunctionBuilderContext::new();
        let mut builder = FunctionBuilder::new(&mut ctx.func, &mut func_ctx);
        {
            let mut mgr = BlockManager::new(&mut builder);
            let entry_block = mgr.create_block();
            mgr.switch_to_block(entry_block);
            mgr.builder
                .append_block_params_for_function_params(entry_block);

            let mut vars = HashMap::new();
            for i in 0..param_count {
                let val = mgr.builder.block_params(entry_block)[i as usize];
                let var = mgr.builder.declare_var(types::I64);
                mgr.builder.def_var(var, val);
                let pname = param_names
                    .get(i as usize)
                    .cloned()
                    .unwrap_or_else(|| format!("p{}", i));
                vars.insert(pname, var);
            }

            // L2: switch metering on for this function's body. Zero emits no
            // instruction at all, so the pinned unmetered path is untouched.
            METERED.with(|flag| flag.set(budget > 0));

            // A restart block so a tail self call can jump back instead of
            // recursing (see `self_tail_target`). Only when the body really
            // contains one: every other function keeps its exact previous
            // code, which the pinned digests and the CLIF census depend on.
            let restart_block = if body_has_self_tail(body_data, &name) {
                let block = mgr.create_block();
                mgr.builder.ins().jump(block, &[]);
                mgr.switch_to_block(block);
                SELF_TAIL.with(|slot| *slot.borrow_mut() = Some((block, param_names.clone())));
                Some(block)
            } else {
                None
            };

            let mut body_reader = CpsReader::new(body_data);
            let emitted = emit_stmt_list(
                jit,
                &mut body_reader,
                &mut mgr,
                &mut vars,
                &name_map,
                &import_map,
                &name,
                &module_name,
            );
            if restart_block.is_some() {
                SELF_TAIL.with(|slot| *slot.borrow_mut() = None);
            }
            METERED.with(|flag| flag.set(false));
            emitted?;

            mgr.ensure_terminated(None);
            mgr.seal_all();
        }
        // 0.138's `finalize` takes the target's frontend config explicitly.
        builder.finalize(jit.target_config());

        // L4: the generated code may not dispatch through a computed target.
        // Every call the lowering can produce is direct and named, so an
        // indirect call here would be a lowering bug (or a smuggled escape),
        // and the object is refused rather than executed.
        audit_direct_calls(&ctx.func, &name)?;

        // L5: a checked module's address arithmetic is audited, not assumed.
        // The audit is skipped for an unchecked compile, which is allowed to
        // dereference raw pointers, so it is conditioned on the same flag that
        // makes `require_checked_memory` refuse those opcodes.
        if sandbox_required() {
            // Which `FuncId` is the allocator here? `get_name` answers without
            // declaring anything, so a module that never builds a record keeps
            // no `au_alloc` import. `namespace: 0, index: id` is the name
            // `Module::declare_func_in_func` writes into the function's own
            // name table, so the audit can recognise the call by identity
            // rather than by a string it cannot see from the IR.
            let alloc_index = match jit.get_name("au_alloc") {
                Some(cranelift_module::FuncOrDataId::Func(id)) => Some(id.as_u32()),
                _ => None,
            };
            audit_sandbox_addresses(&ctx.func, &name, alloc_index)?;
        }

        // Verified against the *ISA*, not just the shared flags: the pinned
        // register (L5) is an ISA-level fact, and a flags-only verifier
        // reports `GetPinnedReg/SetPinnedReg need an ISA!` for the sandbox
        // clamp. This is also what `define_function` re-checks, so the audit
        // here sees the same rules the compiler will.
        let isa = jit.isa();
        if let Err(errors) = cranelift_codegen::verify_function(&ctx.func, isa) {
            return Err(format!(
                "Verifier failed for function '{}':\n{}",
                name, errors
            ));
        }

        jit.define_function(func_id, &mut ctx)
            .map_err(|e| format!("Define {}: {:?}", name, e))?;
    }

    Ok(CpsModule {
        name_map,
        module_name,
        signatures,
        // Read back after emission, so the field describes the region the
        // code actually baked (the override, the global install or the
        // `AVM_SANDBOX_*` fallback, whichever supplied it).
        region: sandbox_region().map(|(base, limit)| (base as u64, limit as u64)),
    })
}

#[cfg(test)]
mod region_override_tests {
    use super::*;
    use crate::capture::CaptureModule;

    /// The installed region is process-global and this binary's tests run in
    /// parallel, so every test here that sets or clears it takes this first.
    static SANDBOX_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn lock() -> std::sync::MutexGuard<'static, ()> {
        SANDBOX_LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A v2 module whose one function is `return NAME(addr)` — the shape a
    /// sandbox intrinsic is called in, so the lowering reaches the clamp.
    fn intrinsic_body(name: &str, addr: i64) -> Vec<u8> {
        let mut ir: Vec<u8> = Vec::new();
        ir.extend_from_slice(&0x43505332u32.to_le_bytes());
        ir.extend_from_slice(&2u32.to_le_bytes());
        ir.extend_from_slice(b"m0");
        ir.extend_from_slice(&1u32.to_le_bytes());
        ir.extend_from_slice(&2u32.to_le_bytes());
        ir.extend_from_slice(b"f0");
        ir.extend_from_slice(&0u32.to_le_bytes());
        ir.push(0);
        let mut body: Vec<u8> = vec![0x07u8, 0x04]; // return (app NAME [addr])
        body.extend_from_slice(&(name.len() as u32).to_le_bytes());
        body.extend_from_slice(name.as_bytes());
        body.extend_from_slice(&1u32.to_le_bytes());
        body.push(0x01); // int_lit
        body.extend_from_slice(&addr.to_le_bytes());
        ir.extend_from_slice(&(body.len() as u32).to_le_bytes());
        ir.extend_from_slice(&body);
        ir
    }

    fn compile(ir: &[u8], region: Option<SandboxRegion>) -> Result<CpsModule, String> {
        let mut cap = CaptureModule::new().expect("capture module");
        compile_cps_to_clif_checked_in_region(&mut cap, ir, 0, true, region)
    }

    /// L3/L6: the region a compile clamps against is the one it was *given*,
    /// not whatever is installed process-wide. The proof is the refusal itself:
    /// with no region installed, a `__sandbox_load` body compiles only because
    /// the caller passed one, and the module records that region.
    #[test]
    fn a_compile_uses_the_region_it_was_given() {
        let _guard = lock();
        clear_sandbox_region();
        let ir = intrinsic_body("__sandbox_load", 0x1000);
        assert!(
            compile(&ir, None).is_err(),
            "no region anywhere must stay a refusal"
        );

        let module = compile(&ir, Some((0x1_0000, 64)))
            .expect("a caller-supplied region is enough to lower the clamp");
        assert_eq!(module.region, Some((0x1_0000, 64)));
        assert_eq!(
            sandbox_region(),
            None,
            "the override must not leak into the process-global region"
        );
    }

    /// … and the installed region still wins for a compile that did not name
    /// one, so the hosted path can pass `None` without losing the clamp.
    #[test]
    fn the_installed_region_is_the_fallback() {
        let _guard = lock();
        set_sandbox_region(0x2_0000, 128);
        let module = compile(&intrinsic_body("__sandbox_load", 0x1000), None)
            .expect("an installed region lowers the clamp");
        assert_eq!(module.region, Some((0x2_0000, 128)));

        let own = compile(
            &intrinsic_body("__sandbox_load", 0x1000),
            Some((0x3_0000, 32)),
        )
        .expect("a named region lowers the clamp");
        assert_eq!(own.region, Some((0x3_0000, 32)));
        assert_eq!(
            sandbox_region(),
            Some((0x2_0000, 128)),
            "a named region must restore the installed one afterwards"
        );
        clear_sandbox_region();
    }

    /// A refusal halfway through a compile must restore the override too,
    /// otherwise the next module silently clamps against a dead arena.
    #[test]
    fn a_refused_compile_restores_the_override() {
        let _guard = lock();
        set_sandbox_region(0x4_0000, 64);
        // No `__sandbox_store` when require_sandbox refuses a raw Deref: a
        // truncated artifact fails after the region has been read.
        let truncated = [0x43u8, 0x50, 0x53, 0x32];
        assert!(compile(&truncated, Some((0x5_0000, 64))).is_err());
        assert_eq!(
            sandbox_region(),
            Some((0x4_0000, 64)),
            "a failed compile must leave the installed region in place"
        );
        let after = compile(&intrinsic_body("__sandbox_load", 0x1000), None)
            .expect("the next compile reads the installed region");
        assert_eq!(after.region, Some((0x4_0000, 64)));
        clear_sandbox_region();
    }
}

#[cfg(test)]
mod a10_live_grant_tests {
    use super::check_call_permission;
    use crate::auth;

    /// The installed engine and the deployment principal are process-global,
    /// and cargo runs the tests in this binary in parallel. Two tests here
    /// install engines, so without a lock they swap each other's engine
    /// mid-assertion: that passed on a many-core development host and failed on
    /// a two-core CI runner (2026-11-23). Every test that installs an engine
    /// takes this first; it is poisoning-tolerant because a test that panics
    /// holding it must not fail the next one.
    static AUTH_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn auth_lock() -> std::sync::MutexGuard<'static, ()> {
        AUTH_LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// D08: one test for all context scenarios, because the installed engine is
    /// process-global and this binary's tests run in parallel — a second test
    /// mutating it would race this one through no fault of either.
    #[test]
    fn an_instance_context_is_the_authority_and_a_stale_one_is_refused() {
        let _auth = auth_lock();
        let engine = auth::ManifestAuthEngine::from_toml_str(
            "[module]\nname = \"d08_a\"\n\n[grants]\nkernel = [\"uk_version\"]\n",
        )
        .expect("A's manifest parses");
        let mut merged = engine.clone();
        merged.merge(
            auth::ManifestAuthEngine::from_toml_str(
                "[module]\nname = \"d08_b\"\n\n[grants]\nkernel = [\"uk_evolve\"]\n",
            )
            .expect("B's manifest parses"),
        );
        auth::set_auth_engine(Box::new(merged.clone()));
        // A stale process-global principal must not matter any more: this is the
        // value the old gate attributed *every* module to.
        auth::set_deployment_principal("d08_b".to_string());

        let a = auth::bind_instance("d08_a", false);
        let b = auth::bind_instance("d08_b", false);

        {
            let _scope = auth::enter_caller(&a);
            assert!(
                check_call_permission("run", "", "uk_version").is_ok(),
                "A's own grant must authorize A, whatever principal was installed last"
            );
            let denied =
                check_call_permission("run", "", "uk_evolve").expect_err("B's grant is not A's");
            assert!(
                denied.contains("d08_a") && !denied.contains("'d08_b'"),
                "the refusal must name A as the principal, got: {denied}"
            );
        }
        {
            let _scope = auth::enter_caller(&b);
            assert!(check_call_permission("run", "", "uk_evolve").is_ok());
            assert!(
                check_call_permission("run", "", "uk_version").is_err(),
                "module B never borrows module A's grants"
            );
        }
        // Outside any scope the legacy fallback is unchanged (the global
        // principal here is d08_b, exactly as `safestos_load_auth_manifest` leaves
        // it for binaries compiled without a host).
        assert!(check_call_permission("run", "", "uk_evolve").is_ok());
        assert!(check_call_permission("run", "", "uk_version").is_err());

        // A revoked identity is refused before any grant is consulted: already
        // compiled code cannot keep using authority it obtained earlier.
        assert!(auth::revoke_instance(a.instance));
        let stale =
            auth::check_instance_call(&a, "uk_version").expect_err("a revoked context is not live");
        assert!(stale.contains("no longer live"), "got: {stale}");
        assert!(auth::check_instance_call(&b, "uk_evolve").is_ok());

        // A rebind moves the epoch, which also retires the old context.
        let reborn = auth::rebind_instance(&b, "d08_b");
        assert!(auth::is_live(&reborn));
        assert!(!auth::is_live(&b), "the pre-rebind context is stale");
        assert!(auth::check_instance_call(&b, "uk_evolve").is_err());
        assert!(auth::check_instance_call(&reborn, "uk_evolve").is_ok());
        auth::revoke_instance(reborn.instance);

        // Strict profile: a granted symbol that no table declares is still not a
        // call — a prefix is not an ambient grant.
        let strict_engine = auth::ManifestAuthEngine::from_toml_str(
            "[module]\nname = \"d08_strict\"\n\n[grants]\nkernel = [\"uk_version\", \"uk_not_a_real_symbol\"]\n",
        )
        .expect("strict manifest parses");
        auth::set_auth_engine(Box::new(strict_engine));
        let strict = auth::bind_instance("d08_strict", true);
        assert!(
            auth::check_instance_call(&strict, "uk_version").is_ok(),
            "a declared ABI symbol that the manifest grants is callable"
        );
        let undeclared = auth::check_instance_call(&strict, "uk_not_a_real_symbol")
            .expect_err("strict profile refuses an undeclared symbol");
        assert!(
            undeclared.contains("not a declared ABI symbol"),
            "got: {undeclared}"
        );
        auth::revoke_instance(strict.instance);

        // The receiver-side wrapper: the peer identity comes from the transport,
        // never from the context it is checking. (The strict block above replaced
        // the engine, so put the two-module policy back first.)
        auth::set_auth_engine(Box::new(merged.clone()));
        let node = auth::bind_instance("d08_a", false).delegated(
            Some("did:unfer:alice".to_string()),
            Some("node-7".to_string()),
        );
        // `delegated` returns a copy of the registered identity; re-register it
        // so the copy (not just the one `bind_instance` returned) is the live one.
        let node = auth::rebind_instance(&node, "d08_a");
        assert_eq!(node.node.as_deref(), Some("node-7"));
        assert_eq!(node.delegator.as_deref(), Some("did:unfer:alice"));
        assert!(
            auth::check_remote_use("node-7", &node, "Call", "uk_version").is_ok(),
            "matching peer, live context, granted symbol"
        );
        let spoofed = auth::check_remote_use("node-8", &node, "Call", "uk_version")
            .expect_err("a context cannot certify its own node");
        assert!(
            spoofed.contains("cannot certify its own node"),
            "got: {spoofed}"
        );
        let local = auth::bind_instance("d08_a", false);
        assert!(
            auth::check_remote_use("node-7", &local, "Call", "uk_version").is_err(),
            "a context with no remote node is not usable across the boundary"
        );
        assert!(auth::revoke_instance(node.instance));
        assert!(auth::check_remote_use("node-7", &node, "Call", "uk_version").is_err());
        auth::revoke_instance(local.instance);
        auth::set_deployment_principal(String::new());
        auth::set_strict_profile(false);
    }

    /// A10: the LIVE JIT gate — the function the CPS emitter itself calls at
    /// compile time, not `modhost authorize` (which the module e2e jobs
    /// already prove) — must attribute a kernel call to the **module** the
    /// manifest grants by, and deny anything that module does not grant.
    ///
    /// One test, run sequentially on purpose: the auth engine and the
    /// deployment principal are process-global, so concurrent tests in this
    /// binary would race each other's engines.
    #[test]
    fn live_jit_denies_uk_calls_the_module_manifest_does_not_grant() {
        let _auth = auth_lock();
        let engine = auth::ManifestAuthEngine::from_toml_str(
            "[module]\nname = \"a10_widget\"\n\n[grants]\nkernel = [\"uk_version\"]\n",
        )
        .expect("manifest parses");
        auth::set_auth_engine(Box::new(engine));
        auth::set_deployment_principal("a10_widget".to_string());

        // Granted: the manifest names uk_version for this module.
        assert!(
            check_call_permission("run", "", "uk_version").is_ok(),
            "a granted kernel call must pass"
        );

        // Denied: not granted to this module — UK-4001, and the principal in
        // the message is the MODULE, not the calling function ("run"), which
        // is exactly the A10 distinction the old extension point described.
        for callee in ["uk_evolve", "uk_model_free"] {
            let err = check_call_permission("run", "", callee).unwrap_err();
            assert!(
                err.contains("UK-4001"),
                "expected UK-4001 for {callee}, got: {err}"
            );
            assert!(
                err.contains("'a10_widget'") && !err.contains("'run'"),
                "the principal must be the module, not the caller, got: {err}"
            );
        }

        // Non-kernel calls are never gated: internal/cross-module Austral
        // code is the module's own, not a kernel capability.
        assert!(check_call_permission("run", "", "kernelModelCreateStr").is_ok());
        assert!(check_call_permission("run", "", "__slot_get").is_ok());
        assert!(check_call_permission("run", "au_alloc", "au_alloc").is_ok());

        // EX7d: an `au_cap_*` host verb is not an ordinary `au_*` internal
        // symbol. An ungranted host capability call must be denied, not
        // accepted by the `au_` prefix exemption.
        let cap_err = check_call_permission("run", "", "au_cap_read")
            .expect_err("an ungranted host capability verb must be denied");
        assert!(
            cap_err.contains("UK-4001"),
            "expected UK-4001 for au_cap_read, got: {cap_err}"
        );
        let cap_engine = auth::ManifestAuthEngine::from_toml_str(
            "[module]\nname = \"a10_widget\"\n\n[grants]\nkernel = [\"au_cap_read\"]\n",
        )
        .expect("cap manifest parses");
        auth::set_auth_engine(Box::new(cap_engine));
        assert!(
            check_call_permission("run", "", "au_cap_read").is_ok(),
            "a root grant for au_cap_read must pass"
        );
        assert!(
            check_call_permission("run", "", "au_cap_write").is_err(),
            "a different host capability verb must stay denied"
        );

        // PLAN_valen §4 Tier 1: the rs_ namespace is gated too, and its
        // grants are independent of the kernel namespace — a manifest that
        // grants `uk_version` does NOT thereby grant `rs_checksum`.
        let engine = auth::ManifestAuthEngine::from_toml_str(
            "[module]\nname = \"a10_widget\"\n\n[grants]\nkernel = [\"uk_version\", \"rs_checksum\"]\n",
        )
        .expect("manifest parses");
        auth::set_auth_engine(Box::new(engine));
        auth::set_deployment_principal("a10_widget".to_string());
        assert!(
            check_call_permission("run", "", "rs_checksum").is_ok(),
            "a grant naming rs_checksum must pass an rs_ call"
        );
        let engine = auth::ManifestAuthEngine::from_toml_str(
            "[module]\nname = \"a10_widget\"\n\n[grants]\nkernel = [\"uk_version\"]\n",
        )
        .expect("manifest parses");
        auth::set_auth_engine(Box::new(engine));
        auth::set_deployment_principal("a10_widget".to_string());
        let err = check_call_permission("run", "", "rs_checksum").unwrap_err();
        assert!(
            err.contains("UK-4001"),
            "a uk-only manifest must deny rs_ calls with UK-4001, got: {err}"
        );
        assert!(
            err.contains("'a10_widget'") && !err.contains("'run'"),
            "the rs_ denial's principal must be the module, got: {err}"
        );

        // No deployment principal (empty = unset) -> the CPS header's module
        // name is the principal: same grants, keyed by header name.
        auth::set_deployment_principal(String::new());
        assert!(
            check_call_permission("run", "a10_widget", "uk_version").is_ok(),
            "header module name must carry the manifest's grants"
        );
        let err = check_call_permission("run", "a10_other", "uk_version").unwrap_err();
        assert!(
            err.contains("UK-4001"),
            "a different header module must NOT inherit the grants, got: {err}"
        );

        // Neither principal present -> the caller name is the legacy fallback
        // for binaries without module headers: grants keyed by that name work,
        // any other name does not.
        assert!(check_call_permission("a10_widget", "", "uk_version").is_ok());
        let err = check_call_permission("some_legacy_fn", "", "uk_version").unwrap_err();
        assert!(err.contains("UK-4001"), "got: {err}");

        // Restore the documented default (no manifest -> DenyAll) so this
        // test leaves the process-global state it found.
        auth::set_auth_engine(Box::new(auth::DenyAll));
        auth::set_deployment_principal(String::new());
    }
}

#[cfg(test)]
mod sandbox_audit_tests {
    use super::{audit_sandbox_addresses, declare_import, MAX_FIELD_OFFSET};
    use cranelift::prelude::*;
    use cranelift_codegen::ir::{AtomicRmwOp, Function, UserFuncName};
    use cranelift_codegen::isa::TargetFrontendConfig;
    use cranelift_jit::{JITBuilder, JITModule};
    use cranelift_module::{default_libcall_names, Module};

    /// One function that returns `load(p)`. With `clamped`, `p` is first put
    /// through the shape `sandbox_clamp_addr` emits (subtract, unsigned
    /// compare, `select_spectre_guard`); without it the access reads `p`
    /// directly — the shape a bare `[x21, wN, uxtw]` access would have. The
    /// access's own displacement is `offset`, the `#imm` of `[address, #imm]`.
    fn body(clamped: bool, cfg: TargetFrontendConfig, offset: i32) -> Function {
        let mut sig = Signature::new(cfg.default_call_conv);
        sig.params.push(AbiParam::new(types::I64));
        sig.returns.push(AbiParam::new(types::I64));
        let mut func = Function::with_name_signature(UserFuncName::user(0, 0), sig);
        let mut bcx = FunctionBuilderContext::new();
        {
            let mut b = FunctionBuilder::new(&mut func, &mut bcx);
            let block = b.create_block();
            b.append_block_params_for_function_params(block);
            b.switch_to_block(block);
            b.seal_block(block);
            let p = b.block_params(block)[0];
            let addr = if clamped {
                let base = b.ins().iconst(types::I64, 0x1000);
                let limit = b.ins().iconst(types::I64, 4096);
                let offset = b.ins().isub(p, base);
                let ok = b.ins().icmp(IntCC::UnsignedLessThan, offset, limit);
                b.ins().select_spectre_guard(ok, p, base)
            } else {
                p
            };
            let v = b.ins().load(types::I64, MemFlagsData::new(), addr, offset);
            b.ins().return_(&[v]);
            b.finalize(cfg);
        }
        func
    }

    /// The same shape for a store: `store(value, addr)`, so the address is the
    /// second operand of the value list. A store's *value* is never the thing
    /// audited, which is the distinction a load-only test cannot see.
    fn storing_body(clamped: bool, cfg: TargetFrontendConfig, offset: i32) -> Function {
        let mut sig = Signature::new(cfg.default_call_conv);
        sig.params.push(AbiParam::new(types::I64));
        let mut func = Function::with_name_signature(UserFuncName::user(0, 0), sig);
        let mut bcx = FunctionBuilderContext::new();
        {
            let mut b = FunctionBuilder::new(&mut func, &mut bcx);
            let block = b.create_block();
            b.append_block_params_for_function_params(block);
            b.switch_to_block(block);
            b.seal_block(block);
            let p = b.block_params(block)[0];
            let addr = if clamped {
                let base = b.ins().iconst(types::I64, 0x1000);
                let limit = b.ins().iconst(types::I64, 4096);
                let offset = b.ins().isub(p, base);
                let ok = b.ins().icmp(IntCC::UnsignedLessThan, offset, limit);
                b.ins().select_spectre_guard(ok, p, base)
            } else {
                p
            };
            let v = b.ins().iconst(types::I64, 42);
            b.ins().store(MemFlagsData::new(), v, addr, offset);
            b.ins().return_(&[]);
            b.finalize(cfg);
        }
        func
    }

    /// Which offset a synthetic field store adds to the allocator's pointer:
    /// the literal the lowering emits, or a value only a caller can supply.
    #[derive(Clone, Copy)]
    enum FieldOffset {
        Const(i64),
        Runtime,
    }

    /// The lowering's second trusted address producer, built the way the
    /// lowering builds it: call an imported symbol (an `ExternalName::User`
    /// naming the import's `FuncId` under namespace 0), then store a field at
    /// `result + offset` — the shape `__record_new`/`__union_new` emit. The
    /// callee is a parameter so the same body can call `au_alloc` or another
    /// import for the identity check below.
    fn allocating_body(
        jit: &mut JITModule,
        cfg: TargetFrontendConfig,
        callee: cranelift_module::FuncId,
        offset: FieldOffset,
    ) -> Function {
        let mut sig = Signature::new(cfg.default_call_conv);
        // A runtime offset has to come from somewhere the audit cannot resolve.
        sig.params.push(AbiParam::new(types::I64));
        sig.returns.push(AbiParam::new(types::I64));
        let mut func = Function::with_name_signature(UserFuncName::user(0, 0), sig);
        // Declared before the builder borrows `func`, exactly as the lowering
        // does (`jit.declare_func_in_func(alloc_fid, mgr.builder.func)`).
        let fref = jit.declare_func_in_func(callee, &mut func);
        let mut bcx = FunctionBuilderContext::new();
        {
            let mut b = FunctionBuilder::new(&mut func, &mut bcx);
            let block = b.create_block();
            b.append_block_params_for_function_params(block);
            b.switch_to_block(block);
            b.seal_block(block);
            let runtime = b.block_params(block)[0];
            let size = b.ins().iconst(types::I64, 24);
            let call = b.ins().call(fref, &[size]);
            let ptr = b.inst_results(call)[0];
            let field = b.ins().iconst(types::I64, 7);
            let delta = match offset {
                FieldOffset::Const(n) => b.ins().iconst(types::I64, n),
                FieldOffset::Runtime => runtime,
            };
            let field_addr = b.ins().iadd(ptr, delta);
            b.ins().store(MemFlagsData::new(), field, field_addr, 0);
            b.ins().return_(&[ptr]);
            b.finalize(cfg);
        }
        func
    }

    /// An address-only body whose traffic is atomic: `atomic_rmw p, x` or
    /// `atomic_cas p, e, x`, both of which take the address in `args[0]`.
    fn atomic_body(clamped: bool, cfg: TargetFrontendConfig, cas: bool) -> Function {
        let mut sig = Signature::new(cfg.default_call_conv);
        sig.params.push(AbiParam::new(types::I64));
        sig.returns.push(AbiParam::new(types::I64));
        let mut func = Function::with_name_signature(UserFuncName::user(0, 0), sig);
        let mut bcx = FunctionBuilderContext::new();
        {
            let mut b = FunctionBuilder::new(&mut func, &mut bcx);
            let block = b.create_block();
            b.append_block_params_for_function_params(block);
            b.switch_to_block(block);
            b.seal_block(block);
            let p = b.block_params(block)[0];
            let addr = if clamped {
                let base = b.ins().iconst(types::I64, 0x1000);
                let limit = b.ins().iconst(types::I64, 4096);
                let offset = b.ins().isub(p, base);
                let ok = b.ins().icmp(IntCC::UnsignedLessThan, offset, limit);
                b.ins().select_spectre_guard(ok, p, base)
            } else {
                p
            };
            let old = if cas {
                let expected = b.ins().iconst(types::I64, 0);
                let new = b.ins().iconst(types::I64, 1);
                b.ins().atomic_cas(MemFlagsData::new(), addr, expected, new)
            } else {
                let x = b.ins().iconst(types::I64, 1);
                b.ins()
                    .atomic_rmw(types::I64, MemFlagsData::new(), AtomicRmwOp::Add, addr, x)
            };
            b.ins().return_(&[old]);
            b.finalize(cfg);
        }
        func
    }

    /// PLAN_lfi.md L5's checked pass: an address the clamp did not produce is
    /// refused by name, and the `select_spectre_guard` form the lowering really
    /// emits is accepted — so a future `[x21, wN, uxtw]` access cannot be
    /// introduced without the pass seeing it.
    #[test]
    fn the_sandbox_audit_refuses_an_unclamped_access() {
        let jit = JITModule::new(JITBuilder::new(default_libcall_names()).unwrap());
        let unclamped = body(false, jit.target_config(), 0);
        let reason = audit_sandbox_addresses(&unclamped, "drifty", None)
            .expect_err("an unclamped load is refused");
        assert!(reason.contains("LFI-5001"), "got: {reason}");
        assert!(reason.contains("drifty"), "got: {reason}");
        let clamped = body(true, jit.target_config(), 0);
        audit_sandbox_addresses(&clamped, "clamped", None).expect("the clamp satisfies the audit");

        // A store is audited on its address (`args[1]`), not its value: the
        // unclamped store is refused and the clamped one admitted, so an
        // implementation that audits the stored value cannot pass this test.
        let storing = storing_body(false, jit.target_config(), 0);
        let reason = audit_sandbox_addresses(&storing, "storing", None)
            .expect_err("an unclamped store is refused");
        assert!(reason.contains("LFI-5001"), "got: {reason}");
        let storing_clamped = storing_body(true, jit.target_config(), 0);
        audit_sandbox_addresses(&storing_clamped, "storing clamped", None)
            .expect("a store through the clamp satisfies the audit");
        // A pointer nobody blessed is still refused: the allocator rule is an
        // identity check, not "any call result is fine", so an address read
        // from a bare block parameter keeps failing.
        audit_sandbox_addresses(&unclamped, "unallocated", Some(0))
            .expect_err("an address that is neither clamped nor allocator-produced is refused");
    }

    /// The allocator rule is an *identity* check on the callee, not "a call
    /// result", and it is keyed by the `FuncId` the module actually bound to
    /// `au_alloc` — so this pins the trusted producer against a synthetic
    /// imported call without needing a live arena. Both directions matter: a
    /// field store at `au_alloc() + 8` must be admitted (it is in-arena by
    /// construction and never went through the clamp), and any other import's
    /// result must still be refused.
    #[test]
    fn the_sandbox_audit_trusts_the_au_alloc_import_and_no_other_callee() {
        let mut jit = JITModule::new(JITBuilder::new(default_libcall_names()).unwrap());
        let cfg = jit.target_config();
        let alloc = declare_import(&mut jit, "au_alloc", 1).expect("au_alloc declares");
        let calloc = declare_import(&mut jit, "au_calloc", 1).expect("au_calloc declares");
        let alloc_index = alloc.as_u32();
        assert_ne!(alloc_index, calloc.as_u32(), "the imports are distinct ids");

        let record = allocating_body(&mut jit, cfg, alloc, FieldOffset::Const(8));
        audit_sandbox_addresses(&record, "record", Some(alloc_index))
            .expect("a field store at the allocator's pointer is in-arena by construction");
        // Neither a missing index nor a different import's id may bless it:
        // the rule must name `au_alloc`, not "some call".
        let reason = audit_sandbox_addresses(&record, "record", None)
            .expect_err("without an allocator entry point nothing is trusted");
        assert!(reason.contains("LFI-5001"), "got: {reason}");
        audit_sandbox_addresses(&record, "record", Some(calloc.as_u32()))
            .expect_err("a different import's id must not bless au_alloc's result");

        let other = allocating_body(&mut jit, cfg, calloc, FieldOffset::Const(8));
        let reason = audit_sandbox_addresses(&other, "other", Some(alloc_index))
            .expect_err("au_alloc's id must not bless another import's result");
        assert!(reason.contains("LFI-5001"), "got: {reason}");
    }

    /// The offset half of the allocator rule: a field offset is a compile-time
    /// constant, and a bounded one. `iadd(au_alloc(), n)` at a literal is the
    /// shape `__record_new`/`__union_new` emit; the same `iadd` with a value
    /// the module computed is arbitrary arena arithmetic, and the pass must say
    /// so rather than "a blessed root appears somewhere in this expression".
    #[test]
    fn the_sandbox_audit_trusts_only_a_bounded_constant_field_offset() {
        let mut jit = JITModule::new(JITBuilder::new(default_libcall_names()).unwrap());
        let cfg = jit.target_config();
        let alloc = declare_import(&mut jit, "au_alloc", 1).expect("au_alloc declares");
        let alloc_index = Some(alloc.as_u32());

        let near = allocating_body(&mut jit, cfg, alloc, FieldOffset::Const(MAX_FIELD_OFFSET));
        audit_sandbox_addresses(&near, "near", alloc_index)
            .expect("the largest field offset is still a field offset");

        let runtime = allocating_body(&mut jit, cfg, alloc, FieldOffset::Runtime);
        let reason = audit_sandbox_addresses(&runtime, "runtime", alloc_index)
            .expect_err("a runtime offset on the allocator's pointer is refused");
        assert!(reason.contains("LFI-5001"), "got: {reason}");
        assert!(reason.contains("runtime"), "got: {reason}");

        let far = allocating_body(
            &mut jit,
            cfg,
            alloc,
            FieldOffset::Const(MAX_FIELD_OFFSET + 8),
        );
        audit_sandbox_addresses(&far, "far", alloc_index)
            .expect_err("an offset past MAX_FIELD_OFFSET is not a field offset");
    }

    /// Read-modify-write traffic is audited like any other access, on the
    /// address in `args[0]` of `atomic_rmw`/`atomic_cas`. No lowering path
    /// emits an atomic today; this pins the verdict so the first one cannot
    /// arrive unaudited and pass by default.
    #[test]
    fn the_sandbox_audit_refuses_an_unclamped_atomic() {
        let jit = JITModule::new(JITBuilder::new(default_libcall_names()).unwrap());
        let cfg = jit.target_config();
        for cas in [false, true] {
            let raw = atomic_body(false, cfg, cas);
            let reason = audit_sandbox_addresses(&raw, "atomic", None)
                .expect_err("an atomic on a raw address is refused");
            assert!(reason.contains("LFI-5001"), "got: {reason}");
            assert!(
                reason.contains(if cas { "atomic_cas" } else { "atomic_rmw" }),
                "the refusal names the atomic: {reason}"
            );
            let clamped = atomic_body(true, cfg, cas);
            audit_sandbox_addresses(&clamped, "atomic clamped", None)
                .expect("an atomic through the clamp satisfies the audit");
        }
    }

    /// The displacement is audited with the address. `[clamp(p), #imm]` names a
    /// blessed address and can still step past the arena, so the pass has to
    /// read the instruction's own offset: before this, the address was checked
    /// and the `#imm` beside it was not. Both the load and the store arm are
    /// exercised, because they are separate matches over separate `offset`
    /// fields.
    #[test]
    fn the_sandbox_audit_bounds_the_access_immediate_offset() {
        let jit = JITModule::new(JITBuilder::new(default_libcall_names()).unwrap());
        let cfg = jit.target_config();
        let near = i32::try_from(MAX_FIELD_OFFSET).expect("the bound fits in an Offset32");
        for offset in [0, near] {
            let load = body(true, cfg, offset);
            audit_sandbox_addresses(&load, "near load", None)
                .expect("a displacement within the bound is a field offset");
            let store = storing_body(true, cfg, offset);
            audit_sandbox_addresses(&store, "near store", None)
                .expect("a displacement within the bound is a field offset");
        }
        // Past the bound, and behind the record: the lowering adds
        // `(index - 1) * 8`, so a negative displacement is never a field
        // either.
        for offset in [near + 8, -8] {
            let load = body(true, cfg, offset);
            let reason = audit_sandbox_addresses(&load, "far load", None)
                .expect_err("a displacement outside the bound is refused");
            assert!(reason.contains("LFI-5001"), "got: {reason}");
            assert!(
                reason.contains("load"),
                "the refusal names the access: {reason}"
            );
            assert!(reason.contains("offset"), "got: {reason}");

            let store = storing_body(true, cfg, offset);
            let reason = audit_sandbox_addresses(&store, "far store", None)
                .expect_err("a clamped address does not bless its displacement");
            assert!(reason.contains("LFI-5001"), "got: {reason}");
            assert!(
                reason.contains("store"),
                "the refusal names the access: {reason}"
            );
        }
    }

    /// Rewrite every `load`/`store` into its no-displacement form
    /// (`LoadNoOffset`/`StoreNoOffset`), which is the same traffic with the
    /// `#imm` folded into the address. Returns how many were rewritten, so a
    /// fixture that lost its access cannot make the test below vacuous.
    fn without_immediate(func: &mut Function) -> usize {
        use cranelift_codegen::ir::InstructionData;
        let insts: Vec<_> = func
            .layout
            .blocks()
            .flat_map(|block| func.layout.block_insts(block).collect::<Vec<_>>())
            .collect();
        let mut rewritten = 0;
        for inst in insts {
            match func.dfg.insts[inst] {
                InstructionData::Load {
                    opcode,
                    arg,
                    flags,
                    offset,
                } if i32::from(offset) == 0 => {
                    func.dfg.insts[inst] = InstructionData::LoadNoOffset { opcode, arg, flags };
                    rewritten += 1;
                }
                InstructionData::Store {
                    opcode,
                    args,
                    flags,
                    offset,
                } if i32::from(offset) == 0 => {
                    func.dfg.insts[inst] = InstructionData::StoreNoOffset {
                        opcode,
                        args,
                        flags,
                    };
                    rewritten += 1;
                }
                _ => {}
            }
        }
        rewritten
    }

    /// The last two access forms the audit could miss: `LoadNoOffset` and
    /// `StoreNoOffset` carry no `#imm`, so the displacement rule has nothing to
    /// bound — but they are the same memory traffic, and going to `_ =>
    /// continue` audited a body that used only this form as if it touched no
    /// memory at all (the pass printed nothing and returned `Ok`). The clamp
    /// is still admitted under both names and a raw address is still refused by
    /// name, which is what makes these arms a check rather than a match.
    #[test]
    fn the_sandbox_audit_covers_the_no_offset_access_forms() {
        let jit = JITModule::new(JITBuilder::new(default_libcall_names()).unwrap());
        let cfg = jit.target_config();

        let mut clamped_load = body(true, cfg, 0);
        assert_eq!(
            without_immediate(&mut clamped_load),
            1,
            "the load was rewritten"
        );
        audit_sandbox_addresses(&clamped_load, "clamped no-offset load", None)
            .expect("a no-offset load through the clamp satisfies the audit");

        let mut raw_load = body(false, cfg, 0);
        assert_eq!(
            without_immediate(&mut raw_load),
            1,
            "the load was rewritten"
        );
        let reason = audit_sandbox_addresses(&raw_load, "raw no-offset load", None)
            .expect_err("a no-offset load on a raw address is refused");
        assert!(reason.contains("LFI-5001"), "got: {reason}");
        assert!(
            reason.contains("load_no_offset"),
            "the refusal names the access form: {reason}"
        );

        // A store's no-offset form keeps the value list `(value, address)`, so
        // the address is still `args[1]`.
        let mut clamped_store = storing_body(true, cfg, 0);
        assert_eq!(
            without_immediate(&mut clamped_store),
            1,
            "the store was rewritten"
        );
        audit_sandbox_addresses(&clamped_store, "clamped no-offset store", None)
            .expect("a no-offset store through the clamp satisfies the audit");

        let mut raw_store = storing_body(false, cfg, 0);
        assert_eq!(
            without_immediate(&mut raw_store),
            1,
            "the store was rewritten"
        );
        let reason = audit_sandbox_addresses(&raw_store, "raw no-offset store", None)
            .expect_err("a no-offset store on a raw address is refused");
        assert!(reason.contains("LFI-5001"), "got: {reason}");
        assert!(
            reason.contains("store_no_offset"),
            "the refusal names the access form: {reason}"
        );
    }
}

#[cfg(test)]
mod embed_shape_tests {
    use super::{declare_import, embed_symbol};
    use cranelift_jit::{JITBuilder, JITModule};
    use cranelift_module::default_libcall_names;

    /// REGRESSION: cranelift-module keys imports by name, so one module that
    /// contained an unlowered `__embed` of two shapes (one word, as `load` is;
    /// two, as an allocating embed is) failed at the *second* declaration —
    /// "Failed to declare import __embed: … incompatible with previous
    /// declaration" — and the compiler emitted no C at all. The shape is part
    /// of the symbol now, so both declarations succeed.
    #[test]
    fn one_module_can_declare_embeds_of_two_arities() {
        let mut jit = JITModule::new(JITBuilder::new(default_libcall_names()).unwrap());
        assert_ne!(embed_symbol(1), embed_symbol(2));
        let one = declare_import(&mut jit, "__embed", 1).expect("one-word embed declares");
        let two = declare_import(&mut jit, "__embed", 2).expect("two-word embed declares");
        assert_ne!(one, two, "each shape must be its own declaration");
        // A second call of the same shape names the same import, so two
        // `load`s in one function do not multiply the table.
        let again = declare_import(&mut jit, "__embed", 1).expect("re-declaration is accepted");
        assert_eq!(one, again);
    }
}
