//! The pack repository's HTTP wire protocol (PLAN_avm_pkg.md Sprint 7.3),
//! against a real loopback server.
//!
//! The `fs:` locator is unit-tested next to the implementation; this file
//! closes the other half of the routing table: the same `PackRepo` calls over
//! `http://` (real sockets, bearer auth) and over `https://` with a
//! self-signed certificate passed as `--ca-file`, which is the only way to
//! show the CA argument is load-bearing rather than decorative. No egress.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use avm_cas::engine::{hex, Digest, Manifest};
use avm_cas::pack::{Pack, PackWriter};
use avm_cas::pack_repo::PackRepo;
use avm_cas::remote::block_on;

#[derive(Default)]
struct Mock {
    packs: HashMap<String, Vec<u8>>,
    manifests: HashMap<String, Vec<u8>>,
    derivations: HashMap<String, String>,
    /// `Authorization` header value per request, in arrival order.
    auth: Vec<String>,
}

type WireRequest = (String, String, Vec<(String, String)>, Vec<u8>);

fn read_request(io: &mut impl Read) -> Option<WireRequest> {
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
    let request = lines.next()?;
    let mut parts = request.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();

    let mut headers = Vec::new();
    let mut len = 0usize;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else { continue };
        let name = name.trim().to_ascii_lowercase();
        let value = value.trim().to_string();
        if name == "content-length" {
            len = value.parse().unwrap_or(0);
        }
        headers.push((name, value));
    }
    let mut body = vec![0u8; len];
    if len > 0 && io.read_exact(&mut body).is_err() {
        return None;
    }
    Some((method, path, headers, body))
}

fn handle(
    state: &mut Mock,
    method: &str,
    path: &str,
    body: &[u8],
) -> (u16, Vec<u8>) {
    let path = path.trim_start_matches('/');
    let mut parts = path.split('/');
    let kind = parts.next().unwrap_or_default();
    let id = parts.next().unwrap_or_default();
    match (method, kind, id) {
        ("PUT", "packs", id) => match Pack::open(body) {
            // The name is the digest of the bytes, so storing is a no-op for
            // an id already present (immutable) and a mismatch is refused.
            Ok(pack) if hex(&pack.id()) == id => {
                state.packs.insert(id.to_string(), body.to_vec());
                (201, b"stored\n".to_vec())
            }
            _ => (409, b"bad pack\n".to_vec()),
        },
        ("GET", "packs", id) if !id.is_empty() => match state.packs.get(id) {
            Some(bytes) => (200, bytes.clone()),
            None => (404, b"not found\n".to_vec()),
        },
        ("GET", "packs", "") => {
            let packs: Vec<serde_json::Value> = state
                .packs
                .iter()
                .filter_map(|(id, bytes)| {
                    let pack = Pack::open(bytes).ok()?;
                    Some(serde_json::json!({ "id": id, "chunks": pack.len() }))
                })
                .collect();
            (
                200,
                serde_json::to_vec(&serde_json::json!({ "packs": packs })).unwrap(),
            )
        }
        ("POST", "packs", "lookup") => {
            let value: serde_json::Value = serde_json::from_slice(body).unwrap();
            let wanted: Vec<String> = value["hashes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_string())
                .collect();
            let mut covered = std::collections::HashSet::new();
            let mut packs = std::collections::BTreeSet::new();
            for (id, bytes) in &state.packs {
                let Ok(pack) = Pack::open(bytes) else { continue };
                for hash in pack.hashes() {
                    let hash = hex(&hash);
                    if wanted.contains(&hash) {
                        covered.insert(hash);
                        packs.insert(id.clone());
                    }
                }
            }
            let missing: Vec<&String> = wanted.iter().filter(|h| !covered.contains(*h)).collect();
            (
                200,
                serde_json::to_vec(&serde_json::json!({ "missing": missing, "packs": packs }))
                    .unwrap(),
            )
        }
        ("PUT", "manifests", id) => {
            state.manifests.insert(id.to_string(), body.to_vec());
            (201, b"stored\n".to_vec())
        }
        ("GET", "manifests", id) => match state.manifests.get(id) {
            Some(bytes) => (200, bytes.clone()),
            None => (404, b"not found\n".to_vec()),
        },
        ("PUT", "derivations", id) => {
            state
                .derivations
                .insert(id.to_string(), String::from_utf8_lossy(body).to_string());
            (201, b"stored\n".to_vec())
        }
        ("POST", "derivations", "lookup") => {
            let value: serde_json::Value = serde_json::from_slice(body).unwrap();
            let mut manifests = serde_json::Map::new();
            for drv in value["derivations"].as_array().unwrap() {
                let drv = drv.as_str().unwrap();
                let entry = state
                    .derivations
                    .get(drv)
                    .map_or(serde_json::Value::Null, |id| {
                        serde_json::Value::String(id.clone())
                    });
                manifests.insert(drv.to_string(), entry);
            }
            (
                200,
                serde_json::to_vec(&serde_json::json!({ "manifests": manifests })).unwrap(),
            )
        }
        _ => (404, b"not found\n".to_vec()),
    }
}

fn serve(io: &mut (impl Read + Write), state: &Arc<Mutex<Mock>>) -> bool {
    let Some((method, path, headers, body)) = read_request(io) else {
        return false;
    };
    let (status, body) = {
        let mut state = state.lock().unwrap();
        state.auth.push(
            headers
                .iter()
                .find(|(name, _)| name == "authorization")
                .map(|(_, value)| value.clone())
                .unwrap_or_default(),
        );
        handle(&mut state, &method, &path, &body)
    };
    let head = format!(
        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = io.write_all(head.as_bytes());
    let _ = io.write_all(&body);
    let _ = io.flush();
    true
}

fn serve_plain(listener: TcpListener, state: Arc<Mutex<Mock>>) {
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(10)));
            let _ = serve(&mut stream, &state);
        }
    });
}

#[test]
fn http_pack_repository_round_trips_the_wire_protocol_with_bearer_auth() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let state = Arc::new(Mutex::new(Mock::default()));
    serve_plain(listener, state.clone());

    let repo = PackRepo::open(&format!("http://{addr}"))
        .unwrap()
        .with_token("secret-token");
    assert_eq!(repo.label(), format!("http://{addr}"));

    let mut writer = PackWriter::new();
    let chunk_hash = writer.add(b"wire payload").0;
    let bytes = writer.finish(None);
    let pack_id = block_on(repo.put_pack(&bytes)).unwrap();
    assert_eq!(
        block_on(repo.get_pack(&pack_id)).unwrap(),
        bytes,
        "a stored pack reads back byte for byte"
    );
    assert_eq!(block_on(repo.pack_ids()).unwrap().len(), 1);

    let absent = [7u8; 32];
    let lookup = block_on(repo.lookup(&[chunk_hash, absent])).unwrap();
    assert_eq!(lookup.missing, vec![absent]);
    assert_eq!(lookup.packs, vec![pack_id]);

    let manifest = Manifest::new("demo", "1.0");
    let manifest_bytes = manifest.to_bytes();
    let manifest_id = manifest.identity_digest();
    block_on(repo.put_manifest(&manifest_id, &manifest_bytes)).unwrap();
    assert_eq!(
        block_on(repo.get_manifest(&manifest_id)).unwrap(),
        manifest_bytes
    );

    let drv: Digest = [3u8; 32];
    block_on(repo.put_derivation(&drv, &manifest_id)).unwrap();
    let answers = block_on(repo.lookup_derivations(&[drv, absent])).unwrap();
    assert_eq!(answers[&drv], Some(manifest_id));
    assert_eq!(answers[&absent], None);

    // Every request carried the bearer token, never a URL credential.
    let auth = state.lock().unwrap().auth.clone();
    assert!(!auth.is_empty());
    assert!(auth.iter().all(|value| value == "Bearer secret-token"), "{auth:?}");
}

#[test]
fn https_needs_the_ca_file_and_accepts_it() {
    use rcgen::{CertifiedKey, generate_simple_self_signed};

    // rustls 0.23 needs a process-wide crypto provider for the server half.
    let _ = rustls::crypto::ring::default_provider().install_default();

    let CertifiedKey { cert, signing_key } =
        generate_simple_self_signed(vec!["localhost".to_string(), "127.0.0.1".to_string()]).unwrap();
    let ca = tempfile::tempdir().unwrap();
    let ca_path = ca.path().join("ca.pem");
    std::fs::write(&ca_path, cert.pem()).unwrap();

    let key = rustls::pki_types::PrivateKeyDer::Pkcs8(
        rustls::pki_types::PrivatePkcs8KeyDer::from(signing_key.serialize_der()),
    );
    let config = Arc::new(
        rustls::ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(vec![cert.der().clone()], key)
            .unwrap(),
    );

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let state = Arc::new(Mutex::new(Mock::default()));
    {
        let state = state.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                let Ok(connection) = rustls::ServerConnection::new(config.clone()) else {
                    continue;
                };
                let mut tls = rustls::StreamOwned::new(connection, stream);
                let _ = serve(&mut tls, &state);
            }
        });
    }

    // Without the CA the self-signed certificate is refused before any pack
    // is served — which is what makes the flag load-bearing.
    let untrusted = PackRepo::open(&format!("https://127.0.0.1:{port}")).unwrap();
    assert!(
        block_on(untrusted.pack_ids()).is_err(),
        "a self-signed repository must fail without --ca-file"
    );

    let repo =
        PackRepo::open_with_ca(&format!("https://127.0.0.1:{port}"), Some(&ca_path)).unwrap();
    let mut writer = PackWriter::new();
    writer.add(b"tls payload");
    let id = block_on(repo.put_pack(&writer.finish(None))).unwrap();
    let listed = block_on(repo.pack_ids()).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, id);
}
