//! `avm-cas` — the avm-pkg dual-tier storage engine (PLAN_avm_pkg.md §S1).
//!
//! * **Cold store** ([`engine::ChunkStore`]): append-only packfiles of
//!   LZ4-compressed, content-defined chunks, addressed by unkeyed BLAKE3 of
//!   the *plaintext* chunk data, with Ed25519-signed manifests.
//! * **Hot store** ([`hot_store::HotStore`]): an ephemeral, bounded,
//!   mmap-backed page cache for active cells. Eviction is zero-cost: clean
//!   mapping pages are dropped with no writeback, because every cell is
//!   reproducibly re-constructible from the cold store.
//!
//! Engineering directives honored here (spec §6): the whole subsystem is
//! `#![deny(unsafe_op_in_unsafe_fn)]`, and in fact contains *no* `unsafe`
//! blocks at all — `memmap2`'s safe wrappers cover every `mmap` call, and
//! hashing/serialization are pure safe Rust. All identity digests are
//! computed over explicitly sorted or fixed-order encodings; nothing is
//! ever hashed from an unordered container's iteration order.

#![deny(unsafe_op_in_unsafe_fn)]

pub mod backend;
pub mod chunker;
pub mod compression;
// Sprint 8.3 — the client's half of compaction: read a `GAVMCV01` cover and
// locate the byte range of one chunk inside it.
pub mod cover;
pub mod crypto;
pub mod deploy;
pub mod engine;
pub mod hot_store;
// Sprint 8.3 — the legacy v1 transport over a pack repository: the v1 sync
// logic behind `RemoteTransport`, unchanged, with the bytes in packs.
pub mod legacy;
pub mod pack;
// Sprint 8.3 — the "Express" fetch front: consistent-hashing regional pack
// caches with read-through fills from the origin, served over the pack wire
// protocol (h2c) so a client's range fetch is answered by the ring.
pub mod regional;
pub mod serve;
pub mod sigv4;
pub mod pack_repo;
pub mod remote;

pub use backend::{RemoteTransport, StoreBackend};
pub use deploy::{DeployReport, Deployment, RollbackReport};
pub use cover::{ChunkSpan, Cover, COVER_MAGIC};
pub use pack::{Pack, PackWriter, PackError, PACK_MAGIC};
pub use pack_repo::{
    FetchPlan, Lookup, ObjectKind, PackInfo, PackRepo, PlannedObject, PlannedRange,
};
pub use legacy::{LegacyAdapter, LegacyServer};
pub use regional::{ProxyStats, RegionalProxy, Ring};
pub use serve::{RegionalServer, ServerStats};
pub use chunker::{chunk_payload, Chunk, ChunkerConfig};
pub use engine::{ChunkStore, Digest, GcReport, Manifest};
pub use hot_store::{HotStats, HotStore};

use std::fmt;

/// 32-byte BLAKE3 digest, the store's universal address type.
pub type Blake3Digest = [u8; 32];

/// Unified error type for the storage subsystem. Hand-rolled (no deps) so
/// the crate stays inside the offline-cached dependency set.
#[derive(Debug)]
pub enum CasError {
    Io(std::io::Error),
    NotFound(String),
    Corrupt(String),
    Signature(String),
    Capacity(String),
    Codec(u8),
    /// Remote binary-cache failure (Sprint 5.1): transport, protocol, or
    /// server-side refusal — never a local storage state.
    Remote(String),
    /// A hydration this thread waited on (singleflight) failed; the text is
    /// the leader's error, carried so every waiter sees why.
    Hydration(String),
    /// Two immutable objects claim one name differently (a deployment id
    /// reused for another manifest, Sprint 7.3).
    Conflict(String),
}

impl fmt::Display for CasError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CasError::Io(e) => write!(f, "i/o error: {e}"),
            CasError::NotFound(what) => write!(f, "not found: {what}"),
            CasError::Corrupt(what) => write!(f, "corrupt store data: {what}"),
            CasError::Signature(what) => write!(f, "signature check failed: {what}"),
            CasError::Capacity(what) => write!(f, "capacity error: {what}"),
            CasError::Codec(c) => write!(f, "unknown compression codec id {c}"),
            CasError::Remote(what) => write!(f, "remote cache error: {what}"),
            CasError::Hydration(what) => write!(f, "hydration error: {what}"),
            CasError::Conflict(what) => write!(f, "conflict: {what}"),
        }
    }
}

impl std::error::Error for CasError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            CasError::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<std::io::Error> for CasError {
    fn from(e: std::io::Error) -> Self {
        CasError::Io(e)
    }
}

/// Manifest parsing lives in `avm-manifest`; its failures map onto the
/// store's existing error variants so callers keep one error type.
impl From<avm_manifest::ManifestError> for CasError {
    fn from(e: avm_manifest::ManifestError) -> Self {
        match e {
            avm_manifest::ManifestError::Corrupt(what) => CasError::Corrupt(what),
            avm_manifest::ManifestError::Signature(what) => CasError::Signature(what),
        }
    }
}
