//! The pack repository's HTTP wire protocol (PLAN_avm_pkg.md Sprint 7.3),
//! against a real loopback server.
//!
//! The `fs:` locator is unit-tested next to the implementation; this file
//! closes the other half of the routing table: the same `PackRepo` calls over
//! `http://` (real sockets, bearer auth) and over `https://` with a
//! self-signed certificate passed as `--ca-file`, which is the only way to
//! show the CA argument is load-bearing rather than decorative. No egress.

mod support;

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use avm_cas::engine::{Digest, Manifest};
use avm_cas::pack::PackWriter;
use avm_cas::pack_repo::PackRepo;
use avm_cas::remote::block_on;
use support::Mock;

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
        support::handle(&mut state, &method, &path, &body)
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
fn http_name_index_publishes_and_lists_manifests() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let state = Arc::new(Mutex::new(Mock::default()));
    serve_plain(listener, state.clone());
    let repo = PackRepo::open(&format!("http://{addr}")).unwrap();

    // One empty object per entry: publishing the same id twice is a no-op,
    // and a second version is a list rather than a replacement.
    let older: Digest = [2u8; 32];
    let newer: Digest = [1u8; 32];
    block_on(repo.put_name_index("openssl", &older)).unwrap();
    block_on(repo.put_name_index("openssl", &newer)).unwrap();
    block_on(repo.put_name_index("openssl", &older)).unwrap();
    assert_eq!(
        block_on(repo.lookup_name("openssl")).unwrap(),
        vec![newer, older],
        "a name lists every published manifest, sorted and deduplicated"
    );
    assert!(
        block_on(repo.lookup_name("absent")).unwrap().is_empty(),
        "an absent name is an empty list, not an error"
    );

    let state = state.lock().unwrap();
    assert_eq!(state.index["openssl"].len(), 2);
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
