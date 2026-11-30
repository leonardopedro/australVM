// An ordinary Rust library behind rust_kv's checked adapters.
//
// The module hands it the bytes a granted root produced; the library keeps an
// owned collection, sums the `key=value` records and renders a summary into a
// caller buffer. It opens no file and no socket, so it holds no authority of
// its own — a deliberate contrast with cap_fs's trusted-ambient client.

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Mutex, OnceLock};

struct Ledger {
    values: Vec<u64>,
}

impl Ledger {
    fn new() -> Self {
        Ledger { values: Vec::new() }
    }

    // Inherent method: the collection belongs to the retained value.
    fn ingest(&mut self, text: &str) -> i64 {
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            if let Some((_, raw)) = line.split_once('=') {
                if let Ok(value) = raw.trim().parse::<u64>() {
                    self.values.push(value);
                }
            }
        }
        self.values.len() as i64
    }

    fn total(&self) -> i64 {
        self.values.iter().copied().sum::<u64>() as i64
    }
}

impl Drop for Ledger {
    fn drop(&mut self) {
        DROPPED.fetch_add(1, Ordering::SeqCst);
    }
}

static LEDGER: OnceLock<Mutex<Ledger>> = OnceLock::new();
static NEXT: AtomicI64 = AtomicI64::new(1);
static DROPPED: AtomicI64 = AtomicI64::new(0);

fn ledger() -> &'static Mutex<Ledger> {
    LEDGER.get_or_init(|| Mutex::new(Ledger::new()))
}

#[no_mangle]
pub extern "C" fn rs_kv_reset() -> i64 {
    *ledger().lock().unwrap() = Ledger::new();
    NEXT.fetch_add(1, Ordering::SeqCst)
}

#[no_mangle]
pub extern "C" fn rs_kv_ingest(buf: *const u8, len: i64) -> i64 {
    if len < 0 {
        return -1;
    }
    let bytes = unsafe { std::slice::from_raw_parts(buf, len as usize) };
    let Ok(text) = std::str::from_utf8(bytes) else {
        return -2;
    };
    ledger().lock().unwrap().ingest(text)
}

#[no_mangle]
pub extern "C" fn rs_kv_total() -> i64 {
    ledger().lock().unwrap().total()
}

/// Render `count=<n> total=<t>\n` into the caller's buffer. A capacity smaller
/// than the rendered summary is refused with a negative value instead of a
/// truncated record.
#[no_mangle]
pub extern "C" fn rs_kv_summary(buf: *mut u8, capacity: i64) -> i64 {
    if capacity < 0 || buf.is_null() {
        return -1;
    }
    let ledger = ledger().lock().unwrap();
    let text = format!("count={} total={}\n", ledger.values.len(), ledger.total());
    if text.len() as i64 > capacity {
        return -2;
    }
    unsafe { std::ptr::copy_nonoverlapping(text.as_ptr(), buf, text.len()) };
    text.len() as i64
}

#[no_mangle]
pub extern "C" fn rs_kv_dropped() -> i64 {
    DROPPED.load(Ordering::SeqCst)
}
