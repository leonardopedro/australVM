//! Atomic deployments over immutable packs (PLAN_avm_pkg.md Sprint 7.3).
//!
//! A deployment pins a manifest to the exact set of packs that can
//! reconstruct it, without copying the local store: packs are downloaded
//! once into `<root>/packs/` under their content address, and a deployment
//! is a small metadata directory that names them.
//!
//! ```text
//! <root>/packs/<pack-id>.pack          immutable, verified on arrival
//! <root>/deployments/<name>-<ver>-<id>/
//!         manifest.mfx                 canonical manifest bytes
//!         .avm-deployment.json         {schema, manifest, name, version, packs, previous}
//! <root>/current -> deployments/<id>   atomically renamed into place
//! <root>/previous -> deployments/<id>  the rollback target
//! ```
//!
//! Switching is one `rename` of a temporary symlink over `current`, so a
//! reader sees either the old deployment or the new one — never a partially
//! written tree. Redeploying the same manifest reuses its existing directory
//! and packs, which is what keeps a 30-byte cell from moving a 12 MiB store.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::engine::{hex, Digest, Manifest};
use crate::pack::{pack_file_name, Pack, PackHash};
use crate::pack_repo::PackRepo;
use crate::CasError;

const META: &str = ".avm-deployment.json";
const META_SCHEMA: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Meta {
    schema: u32,
    manifest: String,
    name: String,
    version: String,
    packs: Vec<String>,
    previous: Option<String>,
    created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeployReport {
    pub deployment: String,
    pub manifest: Digest,
    pub name: String,
    pub version: String,
    pub chunks: usize,
    pub packs: usize,
    /// Packs that were not already in the deployment root.
    pub packs_fetched: usize,
    pub previous: Option<String>,
    pub reused: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RollbackReport {
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeploymentInfo {
    pub id: String,
    pub manifest: Digest,
    pub name: String,
    pub version: String,
    pub packs: usize,
    pub previous: Option<String>,
}

/// A deployment root: a directory of immutable packs and switched symlinks.
pub struct Deployment {
    root: PathBuf,
}

impl Deployment {
    pub fn open(root: impl Into<PathBuf>) -> Deployment {
        Deployment { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Fetch any pack the root lacks and reassemble `manifest`'s bytes,
    /// without creating a deployment directory or switching `current`. The
    /// D24 claim gate uses this to compare the signed payload with the bytes
    /// that would be deployed before anything moves. Fetched packs are the
    /// same immutable content-addressed cache `deploy` reuses.
    pub async fn assemble_payload(
        &self,
        repo: &PackRepo,
        manifest: &Digest,
    ) -> Result<Vec<u8>, CasError> {
        let bytes = repo.get_manifest(manifest).await?;
        let parsed = Manifest::from_bytes(&bytes)
            .map_err(|e| CasError::Corrupt(format!("manifest {}: {e}", hex(manifest))))?;
        if parsed.identity_digest() != *manifest {
            return Err(CasError::Corrupt(format!(
                "manifest {} does not hash to its identity",
                hex(manifest)
            )));
        }
        std::fs::create_dir_all(self.root.join("packs"))?;
        let lookup = repo.lookup(&parsed.chunks).await?;
        if !lookup.missing.is_empty() {
            return Err(CasError::NotFound(format!(
                "{} chunk(s) of manifest {} are in no repository pack (first {})",
                lookup.missing.len(),
                hex(manifest),
                hex(&lookup.missing[0])
            )));
        }
        for id in &lookup.packs {
            if self.pack_path(id).exists() {
                continue;
            }
            let pack_bytes = repo.get_pack(id).await?;
            let pack = Pack::open(&pack_bytes)
                .map_err(|e| CasError::Corrupt(format!("pack {}: {e}", hex(id))))?;
            if pack.id() != *id {
                return Err(CasError::Corrupt(format!(
                    "downloaded pack {} does not hash to its name",
                    hex(id)
                )));
            }
            write_atomic(&self.pack_path(id), &pack_bytes)?;
        }
        let mut out = Vec::with_capacity(parsed.total_size as usize);
        for chunk in &parsed.chunks {
            let data = self.read_chunk(chunk)?.ok_or_else(|| {
                CasError::Corrupt(format!(
                    "deployment root is missing chunk {} after fetching packs",
                    hex(chunk)
                ))
            })?;
            out.extend_from_slice(&data);
        }
        if out.len() as u64 != parsed.total_size {
            return Err(CasError::Corrupt(format!(
                "assembled size {} disagrees with manifest {}",
                out.len(),
                parsed.total_size
            )));
        }
        Ok(out)
    }

    /// Install `manifest` from `repo` into a new deployment and switch
    /// `current` atomically. Only packs the root lacks are downloaded.
    pub async fn deploy(
        &self,
        repo: &PackRepo,
        manifest: &Digest,
    ) -> Result<DeployReport, CasError> {
        let bytes = repo.get_manifest(manifest).await?;
        let parsed = Manifest::from_bytes(&bytes)
            .map_err(|e| CasError::Corrupt(format!("manifest {}: {e}", hex(manifest))))?;
        if parsed.identity_digest() != *manifest {
            return Err(CasError::Corrupt(format!(
                "manifest {} does not hash to its identity",
                hex(manifest)
            )));
        }

        std::fs::create_dir_all(self.root.join("packs"))?;
        std::fs::create_dir_all(self.root.join("deployments"))?;

        // Plan: which immutable packs cover this manifest's chunks?
        let lookup = repo.lookup(&parsed.chunks).await?;
        if !lookup.missing.is_empty() {
            return Err(CasError::NotFound(format!(
                "{} chunk(s) of manifest {} are in no repository pack (first {})",
                lookup.missing.len(),
                hex(manifest),
                hex(&lookup.missing[0])
            )));
        }
        let mut fetched = 0usize;
        for id in &lookup.packs {
            if self.pack_path(id).exists() {
                continue;
            }
            let bytes = repo.get_pack(id).await?;
            let pack = Pack::open(&bytes)
                .map_err(|e| CasError::Corrupt(format!("pack {}: {e}", hex(id))))?;
            if pack.id() != *id {
                return Err(CasError::Corrupt(format!(
                    "downloaded pack {} does not hash to its name",
                    hex(id)
                )));
            }
            write_atomic(&self.pack_path(id), &bytes)?;
            fetched += 1;
        }

        // Verify every chunk is reconstructible before switching.
        let held = self.held_chunks()?;
        let mut wanted: HashSet<Digest> = parsed.chunks.iter().copied().collect();
        wanted.retain(|chunk| !held.contains(chunk));
        if !wanted.is_empty() {
            return Err(CasError::Corrupt(format!(
                "deployment root is missing {} chunk(s) after fetching packs",
                wanted.len()
            )));
        }

        let id = deployment_id(&parsed.name, &parsed.version, manifest);
        let destination = self.root.join("deployments").join(&id);
        let current = self.current_id()?;

        if destination.is_dir() {
            let meta = read_meta(&destination)?;
            if meta.manifest != hex(manifest) {
                return Err(CasError::Conflict(format!(
                    "deployment {id} exists with a different manifest"
                )));
            }
            let previous = current
                .clone()
                .filter(|current| *current != id);
            self.switch_current(&id, previous.as_deref())?;
            return Ok(DeployReport {
                deployment: id,
                manifest: *manifest,
                name: parsed.name,
                version: parsed.version,
                chunks: parsed.chunks.len(),
                packs: lookup.packs.len(),
                packs_fetched: fetched,
                previous,
                reused: true,
            });
        }

        let ticket = ticket();
        let temp = self
            .root
            .join("deployments")
            .join(format!(".{id}.tmp-{ticket}"));
        std::fs::create_dir_all(&temp)?;
        let meta = Meta {
            schema: META_SCHEMA,
            manifest: hex(manifest),
            name: parsed.name.clone(),
            version: parsed.version.clone(),
            packs: lookup.packs.iter().map(|id| hex(id)).collect(),
            previous: current.clone(),
            created_at: now_unix(),
        };
        let build = (|| -> Result<(), CasError> {
            std::fs::write(temp.join("manifest.mfx"), &bytes)?;
            std::fs::write(
                temp.join(META),
                serde_json::to_vec_pretty(&meta).map_err(|e| CasError::Corrupt(e.to_string()))?,
            )?;
            Ok(())
        })();
        if let Err(err) = build {
            let _ = std::fs::remove_dir_all(&temp);
            return Err(err);
        }
        if let Err(err) = std::fs::rename(&temp, &destination) {
            let _ = std::fs::remove_dir_all(&temp);
            return Err(err.into());
        }

        self.switch_current(&id, current.as_deref())?;
        Ok(DeployReport {
            deployment: id,
            manifest: *manifest,
            name: parsed.name,
            version: parsed.version,
            chunks: parsed.chunks.len(),
            packs: lookup.packs.len(),
            packs_fetched: fetched,
            previous: current,
            reused: false,
        })
    }

    /// Switch `current` back to the predecessor recorded by the active
    /// deployment.
    pub fn rollback(&self) -> Result<RollbackReport, CasError> {
        let from = self
            .current_id()?
            .ok_or_else(|| CasError::NotFound(format!("no active deployment in {}", self.root.display())))?;
        let meta = read_meta(&self.root.join("deployments").join(&from))?;
        let to = match meta.previous {
            Some(previous) => previous,
            None => self
                .link_id("previous")?
                .filter(|previous| *previous != from)
                .ok_or_else(|| CasError::NotFound("the active deployment has no previous".into()))?,
        };
        if !self.root.join("deployments").join(&to).is_dir() {
            return Err(CasError::NotFound(format!("deployment {to} is gone")));
        }
        read_meta(&self.root.join("deployments").join(&to))?;
        self.switch_current(&to, Some(&from))?;
        Ok(RollbackReport { from, to })
    }

    /// The active deployment, if any.
    pub fn status(&self) -> Result<Option<DeploymentInfo>, CasError> {
        let Some(id) = self.current_id()? else {
            return Ok(None);
        };
        let dir = self.root.join("deployments").join(&id);
        let meta = read_meta(&dir)?;
        Ok(Some(DeploymentInfo {
            id,
            manifest: crate::engine::unhex(&meta.manifest)?,
            name: meta.name,
            version: meta.version,
            packs: meta.packs.len(),
            previous: meta.previous,
        }))
    }

    /// One chunk's bytes, read from the immutable packs this root holds.
    pub fn read_chunk(&self, hash: &Digest) -> Result<Option<Vec<u8>>, CasError> {
        for entry in std::fs::read_dir(self.root.join("packs"))? {
            let entry = entry?;
            let bytes = std::fs::read(entry.path())?;
            let Ok(pack) = Pack::open(&bytes) else { continue };
            if let Some(chunk) = pack.chunk(hash) {
                return Ok(Some(chunk.to_vec()));
            }
        }
        Ok(None)
    }

    fn pack_path(&self, id: &PackHash) -> PathBuf {
        self.root.join("packs").join(pack_file_name(id))
    }

    fn held_chunks(&self) -> Result<HashSet<Digest>, CasError> {
        let mut held = HashSet::new();
        let dir = self.root.join("packs");
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(held),
            Err(e) => return Err(CasError::Io(e)),
        };
        for entry in entries {
            let entry = entry?;
            let bytes = std::fs::read(entry.path())?;
            if let Ok(pack) = Pack::open(&bytes) {
                held.extend(pack.hashes());
            }
        }
        Ok(held)
    }

    fn switch_current(&self, id: &str, previous: Option<&str>) -> Result<(), CasError> {
        switch_symlink(&self.root, "current", &Path::new("deployments").join(id))?;
        match previous {
            Some(previous) if previous != id => {
                switch_symlink(&self.root, "previous", &Path::new("deployments").join(previous))?
            }
            _ => {
                let _ = std::fs::remove_file(self.root.join("previous"));
            }
        }
        Ok(())
    }

    fn current_id(&self) -> Result<Option<String>, CasError> {
        self.link_id("current")
    }

    fn link_id(&self, name: &str) -> Result<Option<String>, CasError> {
        let path = self.root.join(name);
        match std::fs::read_link(&path) {
            Ok(target) => Ok(target
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
}

fn read_meta(dir: &Path) -> Result<Meta, CasError> {
    let bytes = std::fs::read(dir.join(META))?;
    let meta: Meta = serde_json::from_slice(&bytes)
        .map_err(|e| CasError::Corrupt(format!("{}: {e}", dir.display())))?;
    if meta.schema != META_SCHEMA {
        return Err(CasError::Corrupt(format!(
            "{}: unsupported deployment schema {}",
            dir.display(),
            meta.schema
        )));
    }
    Ok(meta)
}

/// Points `<root>/<name>` at `target` with one `rename` of a freshly made
/// symlink: a reader sees the old target or the new one, never a half-built
/// tree. A caller that builds `target` under another name and renames it into
/// place first gets an atomic switch of the whole generation.
pub fn switch_symlink(root: &Path, name: &str, target: &Path) -> Result<(), CasError> {
    let link = root.join(name);
    let temp = root.join(format!(".{name}.tmp-{}", ticket()));
    let _ = std::fs::remove_file(&temp);
    std::os::unix::fs::symlink(target, &temp)?;
    std::fs::rename(&temp, &link)?;
    Ok(())
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), CasError> {
    use std::io::Write;
    let dir = path.parent().expect("pack path has a parent");
    std::fs::create_dir_all(dir)?;
    let temp = dir.join(format!(".tmp-{}", ticket()));
    {
        let mut file = std::fs::File::create(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    std::fs::rename(&temp, path)?;
    if let Ok(dir) = std::fs::File::open(dir) {
        let _ = dir.sync_all();
    }
    Ok(())
}

fn deployment_id(name: &str, version: &str, manifest: &Digest) -> String {
    let mut id = format!("{}-{}-", sanitize(name), sanitize(version));
    id.push_str(&hex(&manifest[..6]));
    id
}

fn sanitize(value: &str) -> String {
    let cleaned: String = value
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() { "unnamed".to_string() } else { cleaned }
}

fn ticket() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{}-{nanos}", std::process::id())
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pack::PackWriter;
    use crate::remote::block_on;

    fn publish(repo: &PackRepo, name: &str, chunks: &[&[u8]]) -> Digest {
        let mut writer = PackWriter::new();
        let mut digests = Vec::new();
        for chunk in chunks {
            digests.push(writer.add(chunk).0);
        }
        let bytes = writer.finish(None);
        block_on(repo.put_pack(&bytes)).unwrap();
        let mut manifest = Manifest::new(name, "1.0");
        manifest.total_size = chunks.iter().map(|c| c.len() as u64).sum();
        manifest.chunks = digests;
        let id = manifest.identity_digest();
        block_on(repo.put_manifest(&id, &manifest.to_bytes())).unwrap();
        id
    }

    #[test]
    fn deploy_fetches_only_missing_packs_and_switches_atomically() {
        let remote = tempfile::tempdir().unwrap();
        let repo = PackRepo::open(&format!("fs:{}", remote.path().display())).unwrap();
        let first = publish(&repo, "tcc", &[b"one".as_slice(), b"two".as_slice()]);
        let second = publish(&repo, "hello", &[b"two".as_slice(), b"three".as_slice()]);

        let root = tempfile::tempdir().unwrap();
        let deployment = Deployment::open(root.path());

        let report = block_on(deployment.deploy(&repo, &first)).unwrap();
        assert_eq!(report.chunks, 2);
        // Both packs cover a wanted chunk (they share "two"), so both travel.
        assert_eq!(report.packs, 2);
        assert_eq!(report.packs_fetched, 2);
        assert!(!report.reused);
        assert_eq!(deployment.status().unwrap().unwrap().manifest, first);
        let current = std::fs::read_link(root.path().join("current")).unwrap();
        assert_eq!(current, Path::new("deployments").join(&report.deployment));

        // The manifest's chunks are readable from the packs, no store copy.
        let manifest = Manifest::from_bytes(&block_on(repo.get_manifest(&first)).unwrap()).unwrap();
        for chunk in &manifest.chunks {
            assert!(deployment.read_chunk(chunk).unwrap().is_some());
        }

        // Redeploying the same manifest reuses its pack and does not fetch.
        let again = block_on(deployment.deploy(&repo, &first)).unwrap();
        assert!(again.reused);
        assert_eq!(again.packs_fetched, 0);

        // A second manifest that shares a chunk needs no pack the root does
        // not already hold (its one new chunk came in the first fetch).
        let third = block_on(deployment.deploy(&repo, &second)).unwrap();
        assert!(!third.reused);
        assert_eq!(third.packs_fetched, 0);
        assert_eq!(third.previous.as_deref(), Some(report.deployment.as_str()));
        assert_eq!(deployment.status().unwrap().unwrap().manifest, second);

        // Rollback returns to the previous deployment.
        let rolled = deployment.rollback().unwrap();
        assert_eq!(rolled.to, report.deployment);
        assert_eq!(deployment.status().unwrap().unwrap().manifest, first);
    }

    #[test]
    fn a_manifest_whose_chunks_are_in_no_pack_is_refused_before_switching() {
        let remote = tempfile::tempdir().unwrap();
        let repo = PackRepo::open(&format!("fs:{}", remote.path().display())).unwrap();
        let mut orphan = Manifest::new("orphan", "1.0");
        orphan.chunks = vec![*blake3::hash(b"nowhere".as_slice()).as_bytes()];
        let id = orphan.identity_digest();
        block_on(repo.put_manifest(&id, &orphan.to_bytes())).unwrap();

        let root = tempfile::tempdir().unwrap();
        let deployment = Deployment::open(root.path());
        let err = block_on(deployment.deploy(&repo, &id)).unwrap_err();
        assert!(err.to_string().contains("in no repository pack"), "{err}");
        assert!(deployment.status().unwrap().is_none());
        assert!(!root.path().join("current").exists());
    }

    #[test]
    fn deployment_ids_are_sanitised() {
        let id = deployment_id("../evil name", "1.0/x", &[0u8; 32]);
        assert!(!id.contains('/'), "{id}");
        assert!(id.starts_with(".._evil_name-1.0_x-"));
    }
}
