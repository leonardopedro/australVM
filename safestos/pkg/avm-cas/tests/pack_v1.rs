//! The legacy v1 wire front (`PLAN_avm_pkg.md` §9.6), measured with the real
//! v1 client.
//!
//! `crate::remote::Remote` is the v1 client — the same code an older avm-pkg
//! runs — so it speaks plain HTTP/1.1 to `LegacyServer` here, with no test
//! double in between. The regions and the origin are `fs:` repositories, so
//! the assertions can see which region holds the bytes and that the origin is
//! what a push wrote.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use avm_cas::engine::{ChunkStore, Digest, Manifest};
use avm_cas::pack_repo::PackRepo;
use avm_cas::regional::RegionalProxy;
use avm_cas::remote::{block_on, Remote};
use avm_cas::LegacyServer;

fn chunk(name: &str) -> Vec<u8> {
    // Repetitive enough that the v1 client's zstd wire codec kicks in, so the
    // front's `Content-Encoding: zstd` decode is load-bearing.
    format!("{name}:{}", "payload-".repeat(64)).into_bytes()
}

fn hash(bytes: &[u8]) -> Digest {
    *blake3::hash(bytes).as_bytes()
}

fn repo(path: &Path) -> PackRepo {
    PackRepo::open(&format!("fs:{}", path.display())).unwrap()
}

fn store(path: &Path) -> ChunkStore {
    ChunkStore::open(path).unwrap()
}

/// Three regions plus the origin behind them.
struct Fleet {
    /// Held so the region and origin directories outlive the test.
    _root: tempfile::TempDir,
    regions: Vec<(String, PathBuf)>,
    origin: PathBuf,
}

impl Fleet {
    fn new() -> Fleet {
        let root = tempfile::tempdir().unwrap();
        let regions = ["alpha", "beta", "gamma"]
            .iter()
            .map(|name| {
                let path = root.path().join(name);
                std::fs::create_dir_all(&path).unwrap();
                (name.to_string(), path)
            })
            .collect();
        let origin = root.path().join("origin");
        std::fs::create_dir_all(&origin).unwrap();
        Fleet { _root: root, regions, origin }
    }

    fn proxy(&self) -> RegionalProxy {
        let regions = self
            .regions
            .iter()
            .map(|(name, path)| (name.clone(), repo(path)))
            .collect();
        RegionalProxy::new(regions, repo(&self.origin)).unwrap()
    }

    /// The `.pack` objects the origin holds.
    fn origin_packs(&self) -> Vec<String> {
        let mut found: Vec<String> = std::fs::read_dir(self.origin.join("packs"))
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

    fn region_holds(&self, name: &str, path: &str) -> bool {
        self.regions
            .iter()
            .find(|(region, _)| region == name)
            .is_some_and(|(_, dir)| dir.join("packs").join(path).exists())
    }
}

/// Serves the v1 protocol over `proxy` from a thread with its own runtime, and
/// returns the base URL a `Remote` would be built from.
fn serve(proxy: Arc<RegionalProxy>) -> String {
    let (server, addr) = LegacyServer::bind("127.0.0.1:0", proxy).unwrap();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _ = runtime.block_on(server.serve());
    });
    format!("http://{addr}")
}

/// The same front, closed to requests that do not carry `token`.
fn serve_with_token(proxy: Arc<RegionalProxy>, token: &str) -> String {
    let (mut server, addr) = LegacyServer::bind("127.0.0.1:0", proxy).unwrap();
    server.require_token(token);
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _ = runtime.block_on(server.serve());
    });
    format!("http://{addr}")
}

/// A cell: three chunks and the manifest that reassembles them.
struct Cell {
    store: ChunkStore,
    chunks: Vec<Vec<u8>>,
    ids: Vec<Digest>,
    manifest_id: Digest,
    drv: Digest,
}

fn cell(dir: &Path) -> Cell {
    let store = store(dir);
    let chunks: Vec<Vec<u8>> = ["alpha", "beta", "gamma"].iter().map(|name| chunk(name)).collect();
    let ids: Vec<Digest> = chunks.iter().map(|raw| store.put_chunk_data(raw).unwrap()).collect();
    let mut manifest = Manifest::new("v1-demo", "1.0");
    manifest.chunks = ids.clone();
    manifest.total_size = chunks.iter().map(|raw| raw.len() as u64).sum();
    let drv = hash(b"the derivation that produced the cell");
    manifest.drv_hash = Some(drv);
    let manifest_id = store.put_manifest(&manifest).unwrap();
    Cell { store, chunks, ids, manifest_id, drv }
}

#[test]
fn a_v1_client_pushes_and_pulls_through_the_wire_front() {
    let source = tempfile::tempdir().unwrap();
    let cell = cell(source.path());
    let fleet = Fleet::new();
    let proxy = Arc::new(fleet.proxy());
    // One chunk per round trip, so the ring's counters are deterministic.
    let remote = Remote::new(serve(proxy.clone())).with_concurrency(1);

    // Write-through, spooled: the chunks are acknowledged with one pack per
    // push rather than one per chunk, so nothing is in the origin yet.
    assert_eq!(block_on(remote.push_chunks(&cell.store, &cell.ids)).unwrap(), 3);
    assert!(fleet.origin_packs().is_empty(), "the spool has not been written");

    // A second push travels nothing: the probe sees the spool.
    assert_eq!(block_on(remote.push_chunks(&cell.store, &cell.ids)).unwrap(), 0);

    // Read from the spool before it becomes a pack — the bytes are owed by
    // the front, so a pull must not 404 in the window between PUT and flush.
    let before_flush = tempfile::tempdir().unwrap();
    let early = store(before_flush.path());
    assert_eq!(block_on(remote.pull_chunks(&early, &cell.ids)).unwrap(), 3);
    for (id, raw) in cell.ids.iter().zip(&cell.chunks) {
        assert_eq!(early.get_chunk(id).unwrap(), *raw);
    }

    // The manifest completes the push: it flushes the spool first, so the
    // origin holds one pack with three chunks and a manifest that names them.
    block_on(remote.push_manifest(&cell.store, &cell.manifest_id)).unwrap();
    let packs = fleet.origin_packs();
    assert_eq!(packs.len(), 1, "three chunks are one pack: {packs:?}");

    // Read-through into a fresh store: the ranges come from a region, which
    // was filled from the origin on the first chunk's miss.
    let target = tempfile::tempdir().unwrap();
    let fresh = store(target.path());
    assert_eq!(block_on(remote.pull_chunks(&fresh, &cell.ids)).unwrap(), 3);
    for (id, raw) in cell.ids.iter().zip(&cell.chunks) {
        assert_eq!(fresh.get_chunk(id).unwrap(), *raw);
    }
    let stats = proxy.stats();
    assert_eq!(
        (stats.hits, stats.misses, stats.fills),
        (2, 1, 1),
        "one miss filled the owner, the next two chunks were region hits: {stats:?}"
    );
    let owner = proxy.region_for(&format!("packs/{}", packs[0].as_str()));
    for (name, _) in &fleet.regions {
        assert_eq!(
            fleet.region_holds(name, &packs[0]),
            name == owner,
            "region {name} holds the pack"
        );
    }

    // The manifest and the derivation index are the origin's, as on the v1
    // path: a client asks the index which manifest a derivation resolved to.
    block_on(remote.pull_manifest(&fresh, &cell.manifest_id)).unwrap();
    let manifest = fresh.get_manifest(&cell.manifest_id).unwrap();
    assert_eq!(manifest.chunks, cell.ids);
    assert_eq!(manifest.drv_hash, Some(cell.drv));
    assert_eq!(
        block_on(remote.derivation_manifest(&cell.drv)).unwrap(),
        Some(cell.manifest_id)
    );
    let found = block_on(remote.lookup_derivations(&[cell.drv])).unwrap();
    assert_eq!(found[&cell.drv], Some(cell.manifest_id));

    // The probes agree with the packs.
    assert!(block_on(remote.has_chunk(&cell.ids[0])).unwrap());
    assert!(!block_on(remote.has_chunk(&hash(b"nothing stores this"))).unwrap());
    assert!(block_on(remote.missing_chunks(&cell.ids)).unwrap().is_empty());
    assert!(block_on(remote.has_manifest(&cell.manifest_id)).unwrap());
}

/// The v1 front takes the same credential as the pack front: without it every
/// route — a chunk read, a push, the probes — is a `401`, and with it the real
/// v1 client works unchanged.
#[test]
fn a_v1_front_with_a_token_refuses_a_request_that_does_not_carry_it() {
    let fleet = Fleet::new();
    let base = serve_with_token(Arc::new(fleet.proxy()), "v1-secret");
    let id = hash(b"the chunk nobody may read without the token");
    let url = format!("{base}/chunks/{}", avm_cas::engine::hex(&id));

    let response = block_on(async { reqwest::Client::new().get(&url).send().await }).unwrap();
    assert_eq!(response.status().as_u16(), 401);
    assert_eq!(
        response
            .headers()
            .get("www-authenticate")
            .and_then(|value| value.to_str().ok()),
        Some("Bearer"),
        "a 401 must say which credential it wants"
    );

    // A wrong token is refused too, so the check is the credential and not
    // merely the presence of the header.
    let response = block_on(async {
        reqwest::Client::new()
            .get(&url)
            .header("authorization", "Bearer not-the-secret")
            .send()
            .await
    })
    .unwrap();
    assert_eq!(response.status().as_u16(), 401);

    // With the token the ordinary v1 client (which sends a bearer header)
    // pushes and reads through the same front.
    let source = tempfile::tempdir().unwrap();
    let cell = cell(source.path());
    let remote = Remote::new(base.clone())
        .with_token("v1-secret")
        .with_concurrency(1);
    assert_eq!(
        block_on(remote.push_chunks(&cell.store, &cell.ids)).unwrap(),
        3
    );
    assert!(block_on(remote.has_chunk(&cell.ids[0])).unwrap());
    let target = tempfile::tempdir().unwrap();
    let fresh = store(target.path());
    assert_eq!(
        block_on(remote.pull_chunks(&fresh, &cell.ids)).unwrap(),
        3
    );
    for (id, raw) in cell.ids.iter().zip(&cell.chunks) {
        assert_eq!(fresh.get_chunk(id).unwrap(), *raw);
    }
}

#[test]
fn a_v1_chunk_body_that_does_not_hash_to_its_id_is_refused() {
    let fleet = Fleet::new();
    let remote = Remote::new(serve(Arc::new(fleet.proxy()))).with_concurrency(1);
    let lie = hash(b"the body this id claims");
    let url = format!("{}/chunks/{}", remote.base(), avm_cas::engine::hex(&lie));
    let response = block_on(async {
        reqwest::Client::new()
            .put(&url)
            .body(b"different bytes".to_vec())
            .send()
            .await
    })
    .unwrap();
    assert_eq!(
        response.status().as_u16(),
        409,
        "a mismatched chunk body must be a conflict, not a 2xx"
    );
    assert!(
        !block_on(remote.has_chunk(&lie)).unwrap(),
        "a refused body must not be stored"
    );
}

#[test]
fn an_unknown_v1_route_is_404_and_not_a_silent_success() {
    let fleet = Fleet::new();
    let remote = Remote::new(serve(Arc::new(fleet.proxy())));
    let response = block_on(async {
        reqwest::get(format!("{}/chunks", remote.base())).await
    })
    .unwrap();
    assert_eq!(response.status().as_u16(), 404);
}
