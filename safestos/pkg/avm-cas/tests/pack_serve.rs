//! The pack wire protocol served from a regional ring
//! (`PLAN_avm_pkg.md` Sprint 8.3).
//!
//! The listener is measured the way a client meets it: a real `PackRepo`
//! over `http2://` asks for a plan, reads the ranges it names, and lists and
//! looks up packs. The regions and the origin are `fs:` repositories, so the
//! assertions can look at which region actually holds the bytes — and the
//! origin's packs are parked after the first fetch, which is what makes the
//! second one "answered by the ring" rather than merely "answered".

use std::path::{Path, PathBuf};
use std::sync::Arc;

use avm_cas::cover::ChunkSpan;
use avm_cas::pack::{pack_file_name, PackWriter};
use avm_cas::pack_repo::{ObjectKind, PackRepo};
use avm_cas::regional::RegionalProxy;
use avm_cas::remote::block_on;
use avm_cas::{RegionalServer, ServerStats};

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

/// Three regional directories plus the origin behind them.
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
}

/// Binds the server on a loopback port and serves it from a thread with its
/// own runtime; returns the locator a client would use and the listener's
/// connection counters (taken before `serve` consumes the server).
fn serve(proxy: Arc<RegionalProxy>) -> (String, Arc<ServerStats>) {
    let (server, addr) = RegionalServer::bind("127.0.0.1:0", proxy).unwrap();
    let stats = server.stats();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _ = runtime.block_on(server.serve());
    });
    (format!("http2://{addr}"), stats)
}

/// Binds a front that requires `token`, serves it from a thread, and returns
/// the locator a client would use.
fn serve_with_token(proxy: Arc<RegionalProxy>, token: &str) -> String {
    let (mut server, addr) = RegionalServer::bind("127.0.0.1:0", proxy).unwrap();
    server.require_token(token);
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _ = runtime.block_on(server.serve());
    });
    format!("http2://{addr}")
}

/// A front with a token is closed: no request — the plan, a range or the
/// `stats` scrape — is answered without `Authorization: Bearer <token>`, and
/// the right token gets the same answers an open front gives.
#[test]
fn a_front_with_a_token_refuses_a_request_that_does_not_carry_it() {
    let fleet = Fleet::new();
    let a = chunk("alpha");
    let pack = pack_of(&[&a]);
    block_on(repo(&fleet.origin).put_pack(&pack)).unwrap();

    let locator = serve_with_token(Arc::new(fleet.proxy()), "s3cr3t");

    // Without a credential, even the scrape route is a 401 — the token is not
    // optional for "operating" routes either.
    let anonymous = PackRepo::open(&locator).unwrap();
    let error = block_on(anonymous.get_object("stats")).unwrap_err();
    assert!(
        error.to_string().contains("401"),
        "the open client was served: {error}"
    );
    let error = block_on(anonymous.plan_fetch(&[hash(&a)])).unwrap_err();
    assert!(
        error.to_string().contains("401"),
        "the plan was answered without a token: {error}"
    );

    // A wrong token is refused too, so the check is the credential and not
    // merely the presence of the header.
    let wrong = PackRepo::open(&locator).unwrap().with_token("nope");
    let error = block_on(wrong.get_object("stats")).unwrap_err();
    assert!(error.to_string().contains("401"), "{error}");

    // The right token gets the plan and the bytes, and the scrape counts it.
    let client = PackRepo::open(&locator).unwrap().with_token("s3cr3t");
    let plan = block_on(client.plan_fetch(&[hash(&a)])).unwrap();
    assert!(plan.missing.is_empty());
    let fetched = block_on(client.fetch_plan(&plan)).unwrap();
    assert_eq!(fetched[&hash(&a)], a);
    let body = block_on(client.get_object("stats"))
        .unwrap()
        .expect("the stats route answers with the token");
    let stats: serde_json::Value = serde_json::from_slice(&body).unwrap();
    // One chunk, one object read: the first range misses and fills.
    assert_eq!(stats["hits"], 0, "{stats}");
    assert_eq!(stats["misses"], 1, "{stats}");
    assert_eq!(stats["fills"], 1, "{stats}");
}

/// Binds the TLS front on a loopback port, serves it from a thread with its
/// own runtime, and returns the address plus the certificate a client must
/// trust. The certificate is a real self-signed one for `127.0.0.1`, so the
/// client's verification is a TLS check rather than a bypass.
fn serve_tls(proxy: Arc<RegionalProxy>, dir: &Path) -> (std::net::SocketAddr, PathBuf) {
    use rcgen::{CertifiedKey, generate_simple_self_signed};

    let _ = rustls::crypto::ring::default_provider().install_default();
    let CertifiedKey { cert, signing_key } =
        generate_simple_self_signed(vec!["localhost".to_string(), "127.0.0.1".to_string()])
            .unwrap();
    let certificate = dir.join("serve-cert.pem");
    let key = dir.join("serve-key.pem");
    std::fs::write(&certificate, cert.pem()).unwrap();
    std::fs::write(&key, signing_key.serialize_pem()).unwrap();

    let (server, addr) = RegionalServer::bind_tls("127.0.0.1:0", proxy, &certificate, &key).unwrap();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let _ = runtime.block_on(server.serve());
    });
    (addr, certificate)
}

/// TLS termination in front of the same routes: an `https://` client plans,
/// fetches its ranges and lists packs through the ring, and the port is not
/// an h2c port — a cleartext client is rejected, which is what makes this a
/// front rather than "TLS was configured somewhere".
#[test]
fn an_https_client_reaches_the_ring_through_the_tls_front() {
    let fleet = Fleet::new();
    let a = chunk("alpha");
    let b = chunk("beta");
    let pack = pack_of(&[&a, &b]);
    block_on(repo(&fleet.origin).put_pack(&pack)).unwrap();

    let proxy = Arc::new(fleet.proxy());
    let (addr, certificate) = serve_tls(proxy.clone(), fleet.root.path());
    let locator = format!("https://{addr}");

    // The certificate is load-bearing: a client that does not trust it must
    // not get a plan, or TLS would be decoration.
    let untrusted = PackRepo::open(&locator).unwrap();
    let error = block_on(untrusted.plan_fetch(&[hash(&a)])).unwrap_err();
    // reqwest reports the handshake failure at the transport level and does
    // not spell out `certificate` in its message, so what is asserted is that
    // no plan came back at all: a verified chain is required to get one.
    assert!(
        error.to_string().contains("error sending request"),
        "an untrusted certificate was accepted: {error}"
    );

    let client = PackRepo::open_with_ca(&locator, Some(&certificate)).unwrap();
    let hashes = [hash(&a), hash(&b)];
    let plan = block_on(client.plan_fetch(&hashes)).unwrap();
    assert!(plan.missing.is_empty());
    assert_eq!(plan.objects.len(), 1, "one pack holds both chunks");
    assert_eq!(plan.objects[0].ranges.len(), 2);

    let fetched = block_on(client.fetch_plan(&plan)).unwrap();
    assert_eq!(fetched[&hash(&a)], a);
    assert_eq!(fetched[&hash(&b)], b);
    let stats = proxy.stats();
    assert_eq!((stats.hits, stats.misses, stats.fills), (1, 1, 1), "{stats:?}");

    // The bytes are the ring's, not a pass-through: with the origin's packs
    // parked, the plan the client holds is still answered.
    std::fs::rename(
        fleet.origin.join("packs"),
        fleet.root.path().join("origin-packs-parked"),
    )
    .unwrap();
    let again = block_on(client.fetch_plan(&plan)).unwrap();
    assert_eq!(again[&hash(&a)], a);
    assert_eq!(again[&hash(&b)], b);
    let stats = proxy.stats();
    assert_eq!((stats.hits, stats.misses, stats.fills), (3, 1, 1), "{stats:?}");

    // The same port is TLS-only: h2c prior knowledge against it is a failed
    // handshake, so the front did not merely also accept cleartext.
    let cleartext = PackRepo::open(&format!("http2://{addr}")).unwrap();
    let error = block_on(cleartext.plan_fetch(&hashes)).unwrap_err();
    assert!(
        error.to_string().contains("error sending request")
            && !error.to_string().contains("HTTP 4"),
        "the cleartext client reached the routes instead of the handshake: {error}"
    );
}

#[test]
fn a_client_plans_and_fetches_through_the_served_ring() {
    let fleet = Fleet::new();
    let a = chunk("alpha");
    let b = chunk("beta");
    let pack = pack_of(&[&a, &b]);
    let id = block_on(repo(&fleet.origin).put_pack(&pack)).unwrap();

    let proxy = Arc::new(fleet.proxy());
    let (locator, connections) = serve(proxy.clone());
    let client = PackRepo::open(&locator).unwrap();
    let hashes = [hash(&a), hash(&b)];

    // The plan is the origin's (only it knows every object), spelled in the
    // wire shape the client parses.
    let plan = block_on(client.plan_fetch(&hashes)).unwrap();
    assert!(plan.missing.is_empty());
    assert_eq!(plan.objects.len(), 1, "one pack holds both chunks");
    assert_eq!(plan.objects[0].kind, ObjectKind::Pack);
    assert_eq!(plan.objects[0].uri, format!("packs/{}", pack_file_name(&id)));
    assert_eq!(plan.objects[0].ranges.len(), 2);

    // The bytes are the ring's: one object read answered both ranges (the
    // first misses and fills the owner, the second finds it warm).
    let first = block_on(client.fetch_plan(&plan)).unwrap();
    assert_eq!(first[&hash(&a)], a);
    assert_eq!(first[&hash(&b)], b);
    let stats = proxy.stats();
    assert_eq!((stats.hits, stats.misses, stats.fills), (1, 1, 1), "{stats:?}");

    let name = pack_file_name(&id);
    let uri = format!("packs/{name}");
    let owner = proxy.region_for(&uri).to_string();
    for (region, path) in &fleet.regions {
        let held = path.join("packs").join(&name).exists();
        assert_eq!(held, *region == owner, "region {region} holds the pack: {held}");
    }

    // The read-side routes a client uses to decide what to fetch.
    let ids = block_on(client.pack_ids()).unwrap();
    assert_eq!(ids.len(), 1);
    assert_eq!(ids[0].id, id);
    assert_eq!(ids[0].chunks, 2);
    let absent = hash(b"nothing holds this");
    let lookup = block_on(client.lookup(&[hash(&a), absent])).unwrap();
    assert_eq!(lookup.missing, vec![absent]);
    assert_eq!(lookup.packs, vec![id]);

    // Park the origin's packs. The plan could not be re-derived from here,
    // but the plan the client already has must still be answered — from the
    // ring, which is the whole point of serving through it.
    std::fs::rename(
        fleet.origin.join("packs"),
        fleet.root.path().join("origin-packs-parked"),
    )
    .unwrap();
    let again = block_on(client.fetch_plan(&plan)).unwrap();
    assert_eq!(again[&hash(&a)], a);
    assert_eq!(again[&hash(&b)], b);
    let stats = proxy.stats();
    assert_eq!((stats.hits, stats.misses, stats.fills), (3, 1, 1), "{stats:?}");
    assert_eq!(stats.hit_rate(), Some(0.75), "three region answers of four");

    // One client, one HTTP/2 connection: the listener reports what it took.
    assert_eq!(connections.accepted(), 1, "one client opened one connection");
    assert!(connections.open() <= 1, "open {} > accepted 1", connections.open());
}

/// `GET /stats` answers the same counters the request log names, as JSON a
/// scraper can read. A v1 front's counters are `null` until one is watched.
#[test]
fn the_stats_route_answers_the_ring_and_connection_counters() {
    let fleet = Fleet::new();
    let a = chunk("alpha");
    let b = chunk("beta");
    let pack = pack_of(&[&a, &b]);
    block_on(repo(&fleet.origin).put_pack(&pack)).unwrap();

    let proxy = Arc::new(fleet.proxy());
    let (locator, connections) = serve(proxy.clone());
    let client = PackRepo::open(&locator).unwrap();
    let plan = block_on(client.plan_fetch(&[hash(&a), hash(&b)])).unwrap();
    block_on(client.fetch_plan(&plan)).unwrap();

    // The front speaks h2c (and h2 behind TLS) only, so the scrape is the
    // same HTTP client a pack client uses, asking for `stats`.
    let body = block_on(client.get_object("stats"))
        .unwrap()
        .expect("the stats route answers");
    let stats: serde_json::Value = serde_json::from_slice(&body).unwrap();
    // The plan's first range missed and filled, the second was a hit.
    assert_eq!(stats["hits"], 1, "{stats}");
    assert_eq!(stats["misses"], 1, "{stats}");
    assert_eq!(stats["fills"], 1, "{stats}");
    assert_eq!(stats["lookups"], 2, "{stats}");
    assert_eq!(stats["hit_rate"], 0.5, "{stats}");
    // The scrape rode the client's one h2 connection.
    assert_eq!(stats["pack_connections"], 1, "{stats}");
    assert_eq!(stats["v1_connections"], serde_json::Value::Null, "{stats}");
    assert_eq!(connections.accepted(), 1, "one connection, scrape included");
}

#[test]
fn a_write_to_the_read_front_is_refused() {
    let fleet = Fleet::new();
    let (locator, _) = serve(Arc::new(fleet.proxy()));
    let client = PackRepo::open(&locator).unwrap();
    let pack = pack_of(&[b"alpha".as_slice()]);
    let error = block_on(client.put_pack(&pack)).unwrap_err();
    assert!(
        error.to_string().contains("405"),
        "the front accepted a write or failed for another reason: {error}"
    );
    let name = pack_file_name(&hash(&pack));
    for (region, path) in &fleet.regions {
        assert!(
            !path.join("packs").join(&name).exists(),
            "region {region} stored a pack the front refused"
        );
    }
}

#[test]
fn a_range_past_the_end_is_416_and_an_absent_object_is_404() {
    let fleet = Fleet::new();
    let pack = pack_of(&[b"alpha".as_slice()]);
    let id = block_on(repo(&fleet.origin).put_pack(&pack)).unwrap();
    let (locator, _) = serve(Arc::new(fleet.proxy()));
    let client = PackRepo::open(&locator).unwrap();

    let uri = format!("packs/{}", pack_file_name(&id));
    let span = ChunkSpan {
        offset: pack.len() as u64,
        stored_len: 4,
        raw_len: 4,
        codec: 0,
    };
    let error = block_on(client.get_range(&uri, &span)).unwrap_err();
    assert!(
        error.to_string().contains("416"),
        "a range past the end was not refused: {error}"
    );

    let absent = format!("packs/{}", "00".repeat(32));
    assert_eq!(block_on(client.get_object(&absent)).unwrap(), None);
}
