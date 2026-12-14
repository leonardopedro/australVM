//! The static HTTPS read mode (`https-static:`) against a loopback object
//! store (`../suzuri/PLAN_termux_avm_pkg.md` §3.4, Sprint 1 Task 1.3).
//!
//! A phone pulls from a public bucket with nothing behind it — no cache
//! daemon, no `/packs/plan`, no `/packs/lookup`. Everything this backend
//! answers must therefore come from objects that a publish step wrote: the
//! pack list at `packs/index.json` and each pack's own sorted index, read with
//! `Range`. The server below honours `Range` the way an object store does, so
//! the two-range walk is measured rather than assumed, and a write is refused
//! before it leaves the process.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use avm_cas::engine::Digest;
use avm_cas::pack::PackWriter;
use avm_cas::pack_repo::PackRepo;
use avm_cas::remote::block_on;

/// The objects the test bucket holds, and the requests it served.
#[derive(Default)]
struct Bucket {
    objects: Vec<(String, Vec<u8>)>,
    requests: Vec<(String, String, Option<String>)>,
}

impl Bucket {
    fn put(&mut self, path: &str, bytes: Vec<u8>) {
        self.objects.push((path.to_string(), bytes));
    }

    fn get(&self, path: &str) -> Option<&Vec<u8>> {
        self.objects
            .iter()
            .find(|(name, _)| name == path)
            .map(|(_, bytes)| bytes)
    }
}

fn read_request(io: &mut impl Read) -> Option<(String, String, Option<String>)> {
    let mut buf = Vec::new();
    let mut byte = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") {
        match io.read(&mut byte) {
            Ok(1) => buf.push(byte[0]),
            _ => return None,
        }
        if buf.len() > 64 * 1024 {
            return None;
        }
    }
    let text = String::from_utf8_lossy(&buf).to_string();
    let mut lines = text.split("\r\n");
    let mut parts = lines.next()?.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();
    let range = lines
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("range"))
        .map(|(_, value)| value.trim().to_string());
    Some((method, path, range))
}

/// `bytes=<start>-<end>` or `bytes=-<suffix>`, resolved against `len`.
fn resolve_range(header: &str, len: usize) -> Option<(usize, usize)> {
    let spec = header.strip_prefix("bytes=")?;
    let (start, end) = spec.split_once('-')?;
    if start.is_empty() {
        let suffix: usize = end.parse().ok()?;
        return Some((len.saturating_sub(suffix), len.saturating_sub(1)));
    }
    let start: usize = start.parse().ok()?;
    let end = if end.is_empty() {
        len.saturating_sub(1)
    } else {
        end.parse().ok()?
    };
    if start > end || end >= len {
        return None;
    }
    Some((start, end))
}

fn serve(io: &mut (impl Read + Write), bucket: &Arc<Mutex<Bucket>>) -> bool {
    let Some((method, path, range)) = read_request(io) else {
        return false;
    };
    let path = path.trim_start_matches('/').to_string();
    let (status, head, body) = {
        let mut bucket = bucket.lock().unwrap();
        bucket
            .requests
            .push((method.clone(), path.clone(), range.clone()));
        if method != "GET" {
            (405, String::new(), Vec::new())
        } else {
            match bucket.get(&path) {
                None => (404, String::new(), Vec::new()),
                Some(bytes) => match range.as_deref().and_then(|h| resolve_range(h, bytes.len())) {
                    Some((start, end)) => (
                        206,
                        format!("Content-Range: bytes {start}-{end}/{}\r\n", bytes.len()),
                        bytes[start..=end].to_vec(),
                    ),
                    None => (200, String::new(), bytes.clone()),
                },
            }
        }
    };
    let response = format!(
        "HTTP/1.1 {status} X\r\n{head}Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = io.write_all(response.as_bytes());
    let _ = io.write_all(&body);
    let _ = io.flush();
    true
}

/// A loopback bucket behind TLS, because `https-static:` is an HTTPS mode:
/// a public R2 bucket, never a cleartext one. Returns the port and the CA the
/// caller must pass to [`PackRepo::open_with_ca`].
fn serve_tls(listener: TcpListener, bucket: Arc<Mutex<Bucket>>) -> std::path::PathBuf {
    use rcgen::{generate_simple_self_signed, CertifiedKey};

    let CertifiedKey { cert, signing_key } =
        generate_simple_self_signed(vec!["localhost".to_string(), "127.0.0.1".to_string()])
            .unwrap();
    let dir = tempfile::tempdir().unwrap().keep();
    let ca_path = dir.join("ca.pem");
    std::fs::write(&ca_path, cert.pem()).unwrap();
    let key = rustls::pki_types::PrivateKeyDer::Pkcs8(rustls::pki_types::PrivatePkcs8KeyDer::from(
        signing_key.serialize_der(),
    ));
    let config = Arc::new(
        rustls::ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(vec![cert.der().clone()], key)
            .unwrap(),
    );
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            let Ok(connection) = rustls::ServerConnection::new(config.clone()) else {
                continue;
            };
            let mut tls = rustls::StreamOwned::new(connection, stream);
            let _ = serve(&mut tls, &bucket);
        }
    });
    ca_path
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn a_static_bucket_answers_a_lookup_from_its_own_objects() {
    let mut writer = PackWriter::new();
    let chunk = writer.add(b"static payload").0;
    let pack = writer.finish(None);
    let pack_id = *blake3::hash(&pack).as_bytes();

    let mut bucket = Bucket::default();
    bucket.put(&format!("packs/{}.pack", hex(&pack_id)), pack.clone());
    bucket.put(
        "packs/index.json",
        format!("{{\"packs\":[{{\"id\":\"{}\"}}]}}", hex(&pack_id)).into_bytes(),
    );
    let bucket = Arc::new(Mutex::new(bucket));

    let _ = rustls::crypto::ring::default_provider().install_default();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let ca = serve_tls(listener, bucket.clone());

    let repo = PackRepo::open_with_ca(&format!("https-static://{addr}"), Some(&ca)).unwrap();
    assert_eq!(repo.label(), format!("https-static:https://{addr}"));

    let absent: Digest = [7u8; 32];
    let lookup = block_on(repo.lookup(&[chunk, absent])).unwrap();
    assert_eq!(lookup.missing, vec![absent]);
    assert_eq!(lookup.packs, vec![pack_id]);

    // The walk really was two ranges (trailer, then index): the pack body was
    // never downloaded, and both reads asked for bytes.
    let pack_path = format!("packs/{}.pack", hex(&pack_id));
    let reads: Vec<_> = bucket
        .lock()
        .unwrap()
        .requests
        .iter()
        .filter(|(_, path, _)| path == &pack_path)
        .cloned()
        .collect();
    assert_eq!(reads.len(), 2, "{reads:?}");
    assert!(reads
        .iter()
        .all(|(method, _, range)| method == "GET" && range.is_some()));
    assert!(
        reads[0]
            .2
            .as_deref()
            .is_some_and(|h| h.starts_with("bytes=-")),
        "the first read must be the suffix trailer range: {reads:?}"
    );

    // No daemon: a plan and a write are refused by name rather than by a
    // confusing 405 from the object store.
    let plan = block_on(repo.plan_fetch(&[chunk]));
    assert!(
        format!("{}", plan.unwrap_err()).contains("no /packs/plan"),
        "a static repository must name the missing plan endpoint"
    );
    let written = block_on(repo.put_pack(&pack));
    assert!(
        format!("{}", written.unwrap_err()).contains("read-only"),
        "a static repository must refuse a write in its own words"
    );
}

#[test]
fn a_static_bucket_without_a_pack_list_says_so() {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let bucket = Arc::new(Mutex::new(Bucket::default()));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let ca = serve_tls(listener, bucket.clone());

    let repo = PackRepo::open_with_ca(&format!("https-static://{addr}"), Some(&ca)).unwrap();
    let error = block_on(repo.pack_ids()).unwrap_err();
    assert!(
        format!("{error}").contains("index.json"),
        "a missing published pack list must name itself: {error}"
    );
}

/// A published bucket names a pack `<id>.pack`, so the read must ask for that
/// file. The cache daemon names the same pack `<id>` and appends the extension
/// itself; asking a static bucket that way is a 404 for a pack that is there.
#[test]
fn a_static_bucket_serves_a_pack_by_the_file_name_it_publishes() {
    let mut writer = PackWriter::new();
    let chunk = writer.add(b"published pack body").0;
    let pack = writer.finish(None);
    let pack_id = *blake3::hash(&pack).as_bytes();

    let mut bucket = Bucket::default();
    bucket.put(&format!("packs/{}.pack", hex(&pack_id)), pack.clone());
    bucket.put(
        "packs/index.json",
        format!("{{\"packs\":[{{\"id\":\"{}\"}}]}}", hex(&pack_id)).into_bytes(),
    );
    let bucket = Arc::new(Mutex::new(bucket));

    let _ = rustls::crypto::ring::default_provider().install_default();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let ca = serve_tls(listener, bucket.clone());

    let repo = PackRepo::open_with_ca(&format!("https-static://{addr}"), Some(&ca)).unwrap();
    let lookup = block_on(repo.lookup(&[chunk])).unwrap();
    assert!(lookup.missing.is_empty(), "{lookup:?}");
    assert_eq!(block_on(repo.get_pack(&pack_id)).unwrap(), pack);

    let requested: Vec<String> = bucket
        .lock()
        .unwrap()
        .requests
        .iter()
        .map(|(_, path, _)| path.clone())
        .collect();
    assert!(
        requested.contains(&format!("packs/{}.pack", hex(&pack_id))),
        "{requested:?}"
    );
    assert!(
        !requested.contains(&format!("packs/{}", hex(&pack_id))),
        "the pack must be read by the name the bucket publishes: {requested:?}"
    );
}
