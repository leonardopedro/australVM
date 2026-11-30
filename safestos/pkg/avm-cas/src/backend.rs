//! Storage and transport seams (Sprint 7.1).
//!
//! [`StoreBackend`] is everything a sync needs from a local store, and
//! [`RemoteTransport`] is everything it needs from a remote. `ChunkStore` and
//! `Remote` implement them as their existing implementations, so the generic
//! sync paths below run unchanged; `PackRepo` substitutes the pack transport
//! without touching the transfer logic ([`crate::legacy::LegacyAdapter`] is
//! that implementation of [`RemoteTransport`]).
//!
//! Signatures are deliberately object-shaped: a backend that only knows how
//! to read and write addressed objects, and a transport that moves those
//! objects. Neither trait knows how a store lays out packs or how a remote
//! names its URLs.

use crate::engine::{ChunkStore, Digest, Manifest};
use crate::CasError;

/// A local content-addressed store: chunks by digest, manifests by identity.
pub trait StoreBackend {
    fn has_chunk(&self, hash: &Digest) -> bool;
    fn get_chunk(&self, hash: &Digest) -> Result<Vec<u8>, CasError>;
    fn put_chunk(&self, raw: &[u8]) -> Result<Digest, CasError>;

    /// Batch append. The default keeps the trait minimal for backends that
    /// have no batch primitive; [`ChunkStore`] overrides it to append the
    /// whole batch under one writer lock.
    fn put_chunks(&self, raws: Vec<Vec<u8>>) -> Result<Vec<Digest>, CasError> {
        raws.iter().map(|raw| self.put_chunk(raw)).collect()
    }

    fn get_manifest(&self, id: &Digest) -> Result<Manifest, CasError>;
    fn put_manifest(&self, manifest: &Manifest) -> Result<Digest, CasError>;
}

impl StoreBackend for ChunkStore {
    fn has_chunk(&self, hash: &Digest) -> bool {
        ChunkStore::has_chunk(self, hash)
    }

    fn get_chunk(&self, hash: &Digest) -> Result<Vec<u8>, CasError> {
        ChunkStore::get_chunk(self, hash)
    }

    fn put_chunk(&self, raw: &[u8]) -> Result<Digest, CasError> {
        ChunkStore::put_chunk_data(self, raw)
    }

    fn put_chunks(&self, raws: Vec<Vec<u8>>) -> Result<Vec<Digest>, CasError> {
        ChunkStore::put_chunk_batch(self, raws)
    }

    fn get_manifest(&self, id: &Digest) -> Result<Manifest, CasError> {
        ChunkStore::get_manifest(self, id)
    }

    fn put_manifest(&self, manifest: &Manifest) -> Result<Digest, CasError> {
        ChunkStore::put_manifest(self, manifest)
    }
}

/// A remote binary cache: object probes and transfers, no storage policy.
///
/// The store is a parameter rather than a field so a transport never owns a
/// backend: the caller decides which store the bytes come from and go to.
#[allow(async_fn_in_trait)] // object-shaped, never used as `dyn`
pub trait RemoteTransport {
    /// True when the remote holds the chunk (single probe).
    async fn has_chunk(&self, id: &Digest) -> Result<bool, CasError>;

    /// Which of `ids` the remote does not hold yet, in one round-trip.
    async fn missing_chunks(&self, ids: &[Digest]) -> Result<Vec<Digest>, CasError>;

    /// Upload the chunks `store` holds; returns how many travelled.
    async fn push_chunks<S: StoreBackend + Sync>(
        &self,
        store: &S,
        ids: &[Digest],
    ) -> Result<usize, CasError>;

    /// Download the chunks `store` lacks; returns how many travelled.
    async fn pull_chunks<S: StoreBackend + Sync>(
        &self,
        store: &S,
        ids: &[Digest],
    ) -> Result<usize, CasError>;

    /// Upload a manifest's canonical bytes and its derivation-index entry.
    async fn push_manifest<S: StoreBackend + Sync>(
        &self,
        store: &S,
        id: &Digest,
    ) -> Result<(), CasError>;

    /// Fetch a manifest and verify its identity, without persisting it.
    async fn fetch_manifest(&self, id: &Digest) -> Result<Manifest, CasError>;

    /// Fetch a manifest, verify it, then persist it (fail-closed: chunks
    /// must already be present).
    async fn pull_manifest<S: StoreBackend + Sync>(
        &self,
        store: &S,
        id: &Digest,
    ) -> Result<(), CasError>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    /// The smallest backend that satisfies the trait: enough to prove the
    /// sync paths do not secretly need a `ChunkStore`.
    #[derive(Default)]
    struct MemBackend {
        chunks: Mutex<HashMap<Digest, Vec<u8>>>,
        manifests: Mutex<HashMap<Digest, Manifest>>,
    }

    impl StoreBackend for MemBackend {
        fn has_chunk(&self, hash: &Digest) -> bool {
            self.chunks.lock().unwrap().contains_key(hash)
        }

        fn get_chunk(&self, hash: &Digest) -> Result<Vec<u8>, CasError> {
            self.chunks
                .lock()
                .unwrap()
                .get(hash)
                .cloned()
                .ok_or_else(|| CasError::NotFound(crate::engine::hex(hash)))
        }

        fn put_chunk(&self, raw: &[u8]) -> Result<Digest, CasError> {
            let id = *blake3::hash(raw).as_bytes();
            self.chunks.lock().unwrap().insert(id, raw.to_vec());
            Ok(id)
        }

        fn get_manifest(&self, id: &Digest) -> Result<Manifest, CasError> {
            self.manifests
                .lock()
                .unwrap()
                .get(id)
                .cloned()
                .ok_or_else(|| CasError::NotFound(crate::engine::hex(id)))
        }

        fn put_manifest(&self, manifest: &Manifest) -> Result<Digest, CasError> {
            let id = manifest.identity_digest();
            self.manifests.lock().unwrap().insert(id, manifest.clone());
            Ok(id)
        }
    }

    #[test]
    fn a_foreign_backend_satisfies_the_same_sync_shape() {
        let backend = MemBackend::default();
        let id = backend.put_chunk(b"payload").unwrap();
        assert!(backend.has_chunk(&id));
        assert_eq!(backend.get_chunk(&id).unwrap(), b"payload");

        let ids = backend
            .put_chunks(vec![b"one".to_vec(), b"two".to_vec()])
            .unwrap();
        assert_eq!(ids.len(), 2);
        assert!(ids.iter().all(|id| backend.has_chunk(id)));

        let m = Manifest::new("demo", "1");
        let mid = backend.put_manifest(&m).unwrap();
        assert_eq!(backend.get_manifest(&mid).unwrap(), m);
    }
}
