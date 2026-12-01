//! The legacy v1 transport over a pack repository (`PLAN_avm_pkg.md` §9.6),
//! measured in both directions against real repositories on disk.
//!
//! The adapter implements [`RemoteTransport`], so the assertions are the ones
//! the v1 sync code depends on: only missing chunks travel, a push is one
//! pack, a pull reads through the range planner, and a manifest is fail-closed
//! behind its chunks. Nothing here is a mock of the transport — the write half
//! is a real `fs:` pack repository and the read half is a fresh `ChunkStore`.

use std::path::Path;

use avm_cas::backend::RemoteTransport;
use avm_cas::engine::{ChunkStore, Digest, Manifest};
use avm_cas::remote::block_on;
use avm_cas::LegacyAdapter;

fn chunk(name: &str) -> Vec<u8> {
    format!("{name}:{}", "payload-".repeat(64)).into_bytes()
}

fn hash(bytes: &[u8]) -> Digest {
    *blake3::hash(bytes).as_bytes()
}

fn store(path: &Path) -> ChunkStore {
    ChunkStore::open(path).unwrap()
}

fn adapter(path: &Path) -> LegacyAdapter {
    LegacyAdapter::open(&format!("fs:{}", path.display())).unwrap()
}

/// A cell: two chunks and the manifest that reassembles them.
struct Cell {
    store: ChunkStore,
    a: Vec<u8>,
    b: Vec<u8>,
    ids: Vec<Digest>,
    manifest: Manifest,
    manifest_id: Digest,
    drv: Digest,
}

fn cell(dir: &Path) -> Cell {
    let store = store(dir);
    let a = chunk("alpha");
    let b = chunk("beta");
    let ids = vec![store.put_chunk_data(&a).unwrap(), store.put_chunk_data(&b).unwrap()];
    let mut manifest = Manifest::new("demo", "1.0");
    manifest.chunks = ids.clone();
    manifest.total_size = (a.len() + b.len()) as u64;
    let drv = hash(b"the derivation that produced it");
    manifest.drv_hash = Some(drv);
    let manifest_id = store.put_manifest(&manifest).unwrap();
    Cell { store, a, b, ids, manifest, manifest_id, drv }
}

/// The `.pack` objects a repository holds.
fn packs(path: &Path) -> Vec<String> {
    let mut found: Vec<String> = std::fs::read_dir(path.join("packs"))
        .map(|entries| {
            entries
                .filter_map(|entry| Some(entry.ok()?.file_name().to_string_lossy().into_owned()))
                .filter(|name| name.ends_with(".pack"))
                .collect()
        })
        .unwrap_or_default();
    found.sort();
    found
}

#[test]
fn a_v1_push_writes_one_pack_and_a_v1_pull_reads_it_back() {
    let source = tempfile::tempdir().unwrap();
    let cell = cell(source.path());
    let repo_dir = tempfile::tempdir().unwrap();
    let adapter = adapter(repo_dir.path());

    assert_eq!(block_on(adapter.push_chunks(&cell.store, &cell.ids)).unwrap(), 2);
    assert_eq!(
        packs(repo_dir.path()).len(),
        1,
        "two chunks are one pack, not one object per chunk"
    );
    assert!(
        !repo_dir.path().join("chunks").exists(),
        "the v1 layout was created instead of packs"
    );

    // A push of chunks the repository already holds travels nothing and
    // writes nothing: the packs are the index.
    assert_eq!(block_on(adapter.push_chunks(&cell.store, &cell.ids)).unwrap(), 0);
    assert_eq!(packs(repo_dir.path()).len(), 1);

    block_on(adapter.push_manifest(&cell.store, &cell.manifest_id)).unwrap();
    assert_eq!(
        block_on(adapter.repo().lookup_derivations(&[cell.drv])).unwrap()[&cell.drv],
        Some(cell.manifest_id),
        "the derivation index entry follows the manifest"
    );

    // Read-through into an empty store: the chunks come out of the pack
    // repository through the plan, and the manifest last.
    let target = tempfile::tempdir().unwrap();
    let fresh = store(target.path());
    assert_eq!(block_on(adapter.pull_chunks(&fresh, &cell.ids)).unwrap(), 2);
    assert_eq!(fresh.get_chunk(&cell.ids[0]).unwrap(), cell.a);
    assert_eq!(fresh.get_chunk(&cell.ids[1]).unwrap(), cell.b);

    block_on(adapter.pull_manifest(&fresh, &cell.manifest_id)).unwrap();
    let manifest = fresh.get_manifest(&cell.manifest_id).unwrap();
    assert_eq!(manifest.chunks, cell.manifest.chunks);
    assert_eq!(manifest.name, "demo");
    assert_eq!(manifest.drv_hash, Some(cell.drv));

    // Nothing left to move in either direction.
    assert_eq!(block_on(adapter.pull_chunks(&fresh, &cell.ids)).unwrap(), 0);
    assert_eq!(block_on(adapter.push_chunks(&fresh, &cell.ids)).unwrap(), 0);
}

#[test]
fn the_probes_answer_from_the_packs() {
    let source = tempfile::tempdir().unwrap();
    let cell = cell(source.path());
    let repo_dir = tempfile::tempdir().unwrap();
    let adapter = adapter(repo_dir.path());
    let absent = hash(b"nothing stores this");

    // Before the push nothing is held; `missing_chunks` is the push's
    // one-round-trip question, so it must agree with the single probe.
    assert_eq!(block_on(adapter.missing_chunks(&cell.ids)).unwrap(), cell.ids);
    assert!(!block_on(adapter.has_chunk(&cell.ids[0])).unwrap());

    block_on(adapter.push_chunks(&cell.store, &cell.ids)).unwrap();
    assert!(block_on(adapter.has_chunk(&cell.ids[0])).unwrap());
    assert!(block_on(adapter.has_chunk(&cell.ids[1])).unwrap());
    assert!(!block_on(adapter.has_chunk(&absent)).unwrap());
    assert_eq!(
        block_on(adapter.missing_chunks(&[cell.ids[0], absent])).unwrap(),
        vec![absent]
    );
}

#[test]
fn a_chunk_no_pack_holds_fails_the_pull_instead_of_shortening_it() {
    let repo_dir = tempfile::tempdir().unwrap();
    let adapter = adapter(repo_dir.path());
    let target = tempfile::tempdir().unwrap();
    let fresh = store(target.path());
    let absent = hash(b"nothing stores this");

    let error = block_on(adapter.pull_chunks(&fresh, &[absent])).unwrap_err();
    assert!(
        error.to_string().contains("is in no pack"),
        "unexpected error: {error}"
    );

    // An absent manifest is a not-found, not an empty manifest.
    let error = block_on(adapter.fetch_manifest(&absent)).unwrap_err();
    assert!(
        matches!(error, avm_cas::CasError::NotFound(_)),
        "unexpected error: {error}"
    );
}
