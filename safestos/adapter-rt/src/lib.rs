//! `avm-adapter-rt` — the lightweight runtime behind generated adapters.
//!
//! The three modules here ([`adapters`], [`handles`], [`callbacks`]) are the
//! whole of what an adapter cdylib needs at run time. They are compiled into
//! `austral_cranelift_bridge` (which re-exports them, so every existing
//! `austral_cranelift_bridge::handles::…` path keeps working), and the
//! umbrella links a generated adapter against *this* rlib only, so an adapter
//! does not carry Cranelift, Cedar, rustls or the `unfer_*` kernel with it.
//!
//! The one thing shared with the bridge is the error channel: the adapter
//! entry points record a reason here and the bridge's `cranelift_last_error`
//! reads it, so a caller sees the same message whichever crate produced it.

use std::cell::RefCell;
use std::ffi::{c_char, CString};

pub mod adapters;
pub mod callbacks;
pub mod handles;

thread_local! {
    static LAST_ERROR: RefCell<Option<CString>> = const { RefCell::new(None) };
}

/// Record the reason the last adapter call refused. A message containing a
/// NUL cannot be represented as a C string and clears the slot, which is also
/// what a successful call leaves behind.
pub fn set_last_error(msg: &str) {
    LAST_ERROR.with(|e| {
        *e.borrow_mut() = CString::new(msg).ok();
    });
}

/// The recorded reason, or null when the last call had none. The pointer is
/// valid until the next call on this thread.
pub fn last_error_ptr() -> *const c_char {
    LAST_ERROR.with(|e| {
        e.borrow()
            .as_ref()
            .map(|s| s.as_ptr())
            .unwrap_or(std::ptr::null())
    })
}

/// Clear the recorded reason.
pub fn clear_last_error() {
    LAST_ERROR.with(|e| *e.borrow_mut() = None);
}
