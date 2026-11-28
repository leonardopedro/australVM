//! The legacy v1 transport over a pack repository (`PLAN_avm_pkg.md` §9.6).
//!
//! The v1 (`Remote`) protocol and the pack protocol store the same thing —
//! BLAKE3-addressed chunks and identity-addressed manifests — behind two
//! different wire shapes. `backend.rs` put the v1 transfer logic behind two
//! traits for exactly this substitution ([`StoreBackend`] for the local store,
//! [`RemoteTransport`] for the remote), so no transfer logic has to be
//! rewritten to move a cache onto packs:
//!
//! ```text
//! push_chunks(store, ids) ──lookup──▶ which ids no pack holds
//!                         ──PackWriter──▶ one L0 pack ──put_pack──▶ packs/<id>.pack
//! pull_chunks(store, ids) ──plan + Range──▶ chunks ──put_chunks──▶ the local store
//! ```
//!
//! The properties kept identical to [`crate::remote::Remote`], because the
//! transfer logic around the seam relies on them:
//!
//! * **Only missing chunks travel.** `push_chunks` asks the repository first,
//!   so pushing the same chunks twice uploads nothing the second time;
//!   `pull_chunks` filters against the local store, so the request list *is*
//!   the missing set.
//! * **Writes are one immutable pack.** A pack is the repository's write
//!   unit, so N chunks are one `put_pack` and one object (named by the digest
//!   of the pack's bytes) instead of N objects.
//! * **Reads verify.** `pull_chunks` reads through
//!   [`PackRepo::fetch_planned`], which decodes each planned range and
//!   re-hashes it against the digest it was planned for; a chunk no pack
//!   holds is an error rather than a silent gap.
//! * **Manifests are fail-closed**, as on the v1 path: a manifest is written
//!   only after its bytes reproduce the identity it is addressed by, a pull
//!   persists it only after that check, and `StoreBackend::put_manifest`
//!   refuses one whose chunks are still absent. `push_manifest` records the
//!   derivation-index entry *after* the manifest lands, so a half-finished
//!   push cannot advertise a derivation whose manifest is missing.
//!
//! What this is **not**: a v1 wire listener. An old client still speaks the
//! REST protocol to [`crate::remote::Remote`]'s server side; this adapter is
//! the *transport* half of the seam, so the sync logic is unchanged while the
//! bytes live in packs. `pull_chunks` needs a repository that can answer a
//! plan (`fs:` or an HTTP endpoint); `push_*` works on every backend,
//! `s3:` included.

use std::collections::HashSet;

use crate::backend::{RemoteTransport, StoreBackend};
use crate::engine::{hex, Digest, Manifest};
use crate::pack::PackWriter;
use crate::pack_repo::PackRepo;
use crate::CasError;

/// The legacy v1 sync paths, reading and writing through a pack repository.
pub struct LegacyAdapter {
    repo: PackRepo,
}

impl LegacyAdapter {
    pub fn new(repo: PackRepo) -> LegacyAdapter {
        LegacyAdapter { repo }
    }

    /// A `fs:`/`http:`/`http2:`/`h3:`/`s3:` pack repository by locator.
    pub fn open(spec: &str) -> Result<LegacyAdapter, CasError> {
        Ok(LegacyAdapter::new(PackRepo::open(spec)?))
    }

    pub fn repo(&self) -> &PackRepo {
        &self.repo
    }
}

impl RemoteTransport for LegacyAdapter {
    async fn has_chunk(&self, id: &Digest) -> Result<bool, CasError> {
        Ok(self.repo.lookup(std::slice::from_ref(id)).await?.missing.is_empty())
    }

    async fn missing_chunks(&self, ids: &[Digest]) -> Result<Vec<Digest>, CasError> {
        Ok(self.repo.lookup(ids).await?.missing)
    }

    /// Upload the chunks no pack holds, as one L0 pack.
    ///
    /// The repository decides what is missing (its packs are the index), and
    /// nothing is read out of `store` for a chunk it already holds. A chunk
    /// the local store returns that does not hash to its id is refused here:
    /// the pack would be named by its own bytes, so a corrupt chunk would
    /// otherwise travel under a name that vouches for it.
    async fn push_chunks<S: StoreBackend + Sync>(
        &self,
        store: &S,
        ids: &[Digest],
    ) -> Result<usize, CasError> {
        let missing = self.repo.lookup(ids).await?.missing;
        let mut seen: HashSet<Digest> = HashSet::new();
        let mut writer = PackWriter::new();
        let mut carried = 0usize;
        for id in missing {
            if !seen.insert(id) {
                continue;
            }
            let raw = store.get_chunk(&id)?;
            if *blake3::hash(&raw).as_bytes() != id {
                return Err(CasError::Corrupt(format!(
                    "local chunk {} does not hash to its id",
                    hex(&id)
                )));
            }
            writer.add(&raw);
            carried += 1;
        }
        if carried == 0 {
            return Ok(0);
        }
        self.repo.put_pack(&writer.finish(None)).await?;
        Ok(carried)
    }

    /// Download the chunks `store` lacks, in request order, in one batch
    /// insert per call.
    async fn pull_chunks<S: StoreBackend + Sync>(
        &self,
        store: &S,
        ids: &[Digest],
    ) -> Result<usize, CasError> {
        let mut seen: HashSet<Digest> = HashSet::new();
        let want: Vec<Digest> = ids
            .iter()
            .copied()
            .filter(|id| !store.has_chunk(id) && seen.insert(*id))
            .collect();
        if want.is_empty() {
            return Ok(0);
        }
        let (chunks, missing) = self.repo.fetch_planned(&want).await?;
        if let Some(id) = missing.first() {
            // The same refusal the v1 client makes when a chunk vanishes
            // between the lookup and the fetch: a half servable request is an
            // error, not a smaller success.
            return Err(CasError::Remote(format!(
                "chunk {} is in no pack",
                hex(id)
            )));
        }
        let mut raws = Vec::with_capacity(want.len());
        for id in &want {
            let raw = chunks
                .get(id)
                .cloned()
                .ok_or_else(|| CasError::Remote(format!("chunk {} was not fetched", hex(id))))?;
            raws.push(raw);
        }
        Ok(store.put_chunks(raws)?.len())
    }

    async fn push_manifest<S: StoreBackend + Sync>(
        &self,
        store: &S,
        id: &Digest,
    ) -> Result<(), CasError> {
        let manifest = store.get_manifest(id)?;
        self.repo.put_manifest(id, &manifest.to_bytes()).await?;
        // The index entry follows the manifest: a push that stopped here
        // would have an unreachable manifest rather than a dangling entry.
        if let Some(drv) = manifest.drv_hash {
            self.repo.put_derivation(&drv, id).await?;
        }
        Ok(())
    }

    async fn fetch_manifest(&self, id: &Digest) -> Result<Manifest, CasError> {
        let bytes = self.repo.get_manifest(id).await?;
        let manifest = Manifest::from_bytes(&bytes)
            .map_err(|e| CasError::Remote(format!("pack manifest {} undecodable: {e}", hex(id))))?;
        if manifest.identity_digest() != *id {
            return Err(CasError::Corrupt(format!(
                "pack manifest {} has identity {}",
                hex(id),
                hex(&manifest.identity_digest())
            )));
        }
        Ok(manifest)
    }

    async fn pull_manifest<S: StoreBackend + Sync>(
        &self,
        store: &S,
        id: &Digest,
    ) -> Result<(), CasError> {
        let manifest = self.fetch_manifest(id).await?;
        store.put_manifest(&manifest)?;
        Ok(())
    }
}
