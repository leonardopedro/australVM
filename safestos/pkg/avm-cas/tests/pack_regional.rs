//! Consistent-hashing regional caches (PLAN_avm_pkg.md Sprint 8.3), measured
//! over real repositories on disk.
//!
//! The routing above a pack repository is transport-independent, so the
//! regions and the origin are `fs:` repositories here: what is under test is
//! the ring (which region answers for an object, and what a membership change
//! moves), the read-through fill, the failover order, and the ranged path
//! through both. The transport itself — HTTP/2 range GETs, `POST /packs/plan`
//! — is covered by `pack_ranges.rs`, and these tests use the same `PackRepo`
//! calls a client would.

use std::path::{Path, PathBuf};

use avm_cas::pack::{pack_file_name, PackWriter};
use avm_cas::pack_repo::PackRepo;
use avm_cas::regional::{RegionalProxy, Ring};
use avm_cas::remote::block_on;

fn pack_of(chunks: &[&[u8]]) -> Vec<u8> {
    let mut writer = PackWriter::new();
    for chunk in chunks {
        writer.add(chunk);
    }
    writer.finish(None)
}

fn repo(path: &Path) -> PackRepo {
    PackRepo::open(&format!("fs:{}", path.display())).unwrap()
}

fn chunk(name: &str) -> Vec<u8> {
    format!("{name}:{}", "payload-".repeat(64)).into_bytes()
}

fn hash(bytes: &[u8]) -> [u8; 32] {
    *blake3::hash(bytes).as_bytes()
}

/// The three regions plus the origin behind them.
struct Fleet {
    root: tempfile::TempDir,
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
        Fleet { root, regions, origin }
    }

    fn proxy(&self) -> RegionalProxy {
        let regions = self
            .regions
            .iter()
            .map(|(name, path)| (name.clone(), repo(path)))
            .collect();
        RegionalProxy::new(regions, repo(&self.origin)).unwrap()
    }

    fn region(&self, name: &str) -> &Path {
        let (_, path) = self
            .regions
            .iter()
            .find(|(region, _)| region == name)
            .expect("a named region");
        path
    }

    fn origin(&self) -> PackRepo {
        repo(&self.origin)
    }
}

#[test]
fn the_ring_moves_only_the_removed_regions_objects() {
    let keys: Vec<String> = (0..512)
        .map(|i| format!("packs/{:064x}.pack", i))
        .collect();
    let three = Ring::new(["alpha", "beta", "gamma"].map(str::to_string)).unwrap();
    assert_eq!(three.len(), 3);

    let shares = three.shares(keys.clone());
    assert!(
        shares.iter().all(|count| *count > 0),
        "every region owns some keys: {shares:?}"
    );

    let removed = Ring::new(["alpha", "beta"].map(str::to_string)).unwrap();
    let added = Ring::new(["alpha", "beta", "gamma", "delta"].map(str::to_string)).unwrap();
    for key in &keys {
        let before = three.owner(key);
        let after = removed.owner(key);
        if before != "gamma" {
            assert_eq!(
                after, before,
                "{key}: removing gamma moved a key it did not own"
            );
        }
        let grown = added.owner(key);
        if grown != before {
            assert_eq!(
                grown, "delta",
                "{key}: adding delta took a key it does not own"
            );
        }

        // Failover order starts at the owner and visits every region once.
        let order = three.order(key);
        assert_eq!(order.len(), 3);
        assert_eq!(three.names()[order[0]], before);
        let mut seen = order.clone();
        seen.sort_unstable();
        assert_eq!(seen, vec![0, 1, 2]);
    }

    assert!(Ring::new(Vec::new()).is_err());
    assert_eq!(
        Ring::new(["alpha".to_string(), "alpha".to_string()])
            .unwrap()
            .len(),
        1,
        "a repeated name is one region"
    );
}

#[test]
fn a_miss_fills_the_owning_region_and_the_next_fetch_is_a_hit() {
    let fleet = Fleet::new();
    let origin = fleet.origin();
    let pack = pack_of(&[b"alpha", b"beta"]);
    let id = block_on(origin.put_pack(&pack)).unwrap();

    let proxy = fleet.proxy();
    let name = pack_file_name(&id);
    let uri = format!("packs/{name}");
    let owner = proxy.region_for(&uri).to_string();

    assert_eq!(block_on(proxy.get_pack(&id)).unwrap(), pack);
    let stats = proxy.stats();
    assert_eq!((stats.hits, stats.misses, stats.fills), (0, 1, 1), "{stats:?}");

    // Only the owning region was filled: the others stay cold, which is the
    // point of hashing rather than replicating every object everywhere.
    for (region, path) in &fleet.regions {
        let held = path.join("packs").join(&name).exists();
        assert_eq!(held, *region == owner, "region {region} holds the pack: {held}");
    }

    assert_eq!(block_on(proxy.get_pack(&id)).unwrap(), pack);
    let stats = proxy.stats();
    assert_eq!((stats.hits, stats.misses, stats.fills), (1, 1, 1), "{stats:?}");
    assert_eq!(stats.hit_rate(), Some(0.5));
    assert_eq!(stats.lookups(), 2);
}

#[test]
fn a_failing_region_falls_over_to_the_next_one() {
    let fleet = Fleet::new();
    let proxy = fleet.proxy();

    // A pack whose owner is `beta`, placed only in `alpha`.
    let mut found = None;
    for i in 0..200u32 {
        let pack = pack_of(&[format!("payload-{i}").as_bytes()]);
        let id = hash(&pack);
        let uri = format!("packs/{}", pack_file_name(&id));
        if proxy.region_for(&uri) == "beta" {
            found = Some((pack, id));
            break;
        }
    }
    let (pack, id) = found.expect("some pack hashes to beta's range");
    block_on(repo(fleet.region("alpha")).put_pack(&pack)).unwrap();

    // `beta` is not a repository at all: its root is a regular file, so a read
    // is an I/O error (a failure), not an absence.
    let broken = fleet.root.path().join("beta-is-a-file");
    std::fs::write(&broken, b"not a directory").unwrap();
    let proxy = RegionalProxy::new(
        vec![
            ("alpha".to_string(), repo(fleet.region("alpha"))),
            ("beta".to_string(), repo(&broken)),
            ("gamma".to_string(), repo(fleet.region("gamma"))),
        ],
        fleet.origin(),
    )
    .unwrap();

    assert_eq!(block_on(proxy.get_pack(&id)).unwrap(), pack);
    let stats = proxy.stats();
    assert_eq!(stats.fallbacks, 1, "{stats:?}");
    assert_eq!(stats.misses, 0, "the origin was not needed: {stats:?}");
    assert_eq!(stats.hits, 0);
}

#[test]
fn a_planned_fetch_fills_the_object_once_then_serves_ranges_from_the_region() {
    let fleet = Fleet::new();
    let a = chunk("alpha");
    let b = chunk("beta");
    let pack = pack_of(&[&a, &b]);
    let id = block_on(fleet.origin().put_pack(&pack)).unwrap();

    let proxy = fleet.proxy();
    let (first, missing) = block_on(proxy.fetch_planned(&[hash(&a), hash(&b)])).unwrap();
    assert!(missing.is_empty());
    assert_eq!(first[&hash(&a)], a);
    assert_eq!(first[&hash(&b)], b);
    let stats = proxy.stats();
    assert_eq!(
        (stats.hits, stats.misses, stats.fills),
        (1, 1, 1),
        "the first range misses and fills the object, the second is a hit: {stats:?}"
    );

    let (second, _) = block_on(proxy.fetch_planned(&[hash(&a), hash(&b)])).unwrap();
    assert_eq!(second[&hash(&a)], a);
    assert_eq!(second[&hash(&b)], b);
    let stats = proxy.stats();
    assert_eq!(
        (stats.hits, stats.misses, stats.fills),
        (3, 1, 1),
        "both ranges now come from the region: {stats:?}"
    );

    // The region holds the whole pack, not a fragment: a fill copies the
    // object, and a later range is read out of it.
    let name = pack_file_name(&id);
    let owner = proxy.region_for(&format!("packs/{name}")).to_string();
    let held = std::fs::read(fleet.region(&owner).join("packs").join(name)).unwrap();
    assert_eq!(held, pack);
    assert_eq!(
        stats.hit_rate(),
        Some(0.75),
        "three region answers out of four lookups"
    );
}

#[test]
fn hashes_no_object_holds_are_reported_missing() {
    let fleet = Fleet::new();
    let present = chunk("alpha");
    block_on(fleet.origin().put_pack(&pack_of(&[&present]))).unwrap();

    let proxy = fleet.proxy();
    let absent = hash(b"nothing holds this");
    let (chunks, missing) =
        block_on(proxy.fetch_planned(&[hash(&present), absent])).unwrap();
    assert_eq!(chunks.len(), 1);
    assert_eq!(missing, vec![absent]);
    assert_eq!(
        proxy.stats().lookups(),
        1,
        "only the present chunk was looked up"
    );
}
