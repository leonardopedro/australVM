//! The `s3:` pack repository against a loopback S3-shaped server.
//!
//! The signer itself is pinned to AWS's published `GET Object` vector in
//! `avm-cas::sigv4`; this file checks the *backend*: that every object
//! operation carries a SigV4 authorization over a payload hash of the real
//! body, that the layout is `packs/<id>.pack` etc. under the locator's prefix,
//! and that a lookup reads a pack index through range requests instead of
//! downloading packs.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use avm_cas::engine::{hex, Digest, Manifest};
use avm_cas::pack::PackWriter;
use avm_cas::pack_repo::{PackRepo, S3Config};
use avm_cas::remote::block_on;

#[derive(Default)]
struct Mock {
    objects: HashMap<String, Vec<u8>>,
    auth: Vec<String>,
    /// `x-amz-content-sha256` per request, checked against the body.
    payload_hashes: Vec<String>,
    /// The `x-amz-security-token` header per request (empty when absent).
    tokens: Vec<String>,
    /// How many requests were answered with a partial body.
    partial: usize,
}

type WireRequest = (String, String, Vec<(String, String)>, Vec<u8>);

fn read_headers(io: &mut impl Read) -> Option<WireRequest> {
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

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(byte) = u8::from_str_radix(&value[i + 1..i + 3], 16) {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn query_param(query: &str, name: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        (percent_decode(key) == name).then(|| percent_decode(value))
    })
}

fn parse_range(spec: &str, len: usize) -> Option<(usize, usize)> {
    let rest = spec.strip_prefix("bytes=")?;
    let (start, end) = rest.split_once('-')?;
    if start.is_empty() {
        let n: usize = end.parse().ok()?;
        if n == 0 || n > len {
            return None;
        }
        return Some((len - n, len));
    }
    let start: usize = start.parse().ok()?;
    let end = if end.is_empty() { len } else { end.parse::<usize>().ok()? + 1 };
    if start >= len || end > len || end <= start {
        return None;
    }
    Some((start, end))
}

fn handle(
    io: &mut impl Write,
    state: &mut Mock,
    method: &str,
    path: &str,
    headers: &[(String, String)],
    body: &[u8],
) {
    let header = |name: &str| {
        headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.clone())
            .unwrap_or_default()
    };
    state.auth.push(header("authorization"));
    state.payload_hashes.push(header("x-amz-content-sha256"));
    state.tokens.push(header("x-amz-security-token"));

    let (path_only, query) = path.split_once('?').unwrap_or((path, ""));
    let key = path_only.trim_start_matches('/');
    // Path style: /<bucket>/<key>
    let (_bucket, key) = key.split_once('/').unwrap_or((key, ""));
    let key = key.to_string();

    if query_param(query, "list-type").as_deref() == Some("2") {
        let prefix = query_param(query, "prefix").unwrap_or_default();
        let mut entries = String::new();
        for (name, bytes) in &state.objects {
            if name.starts_with(&prefix) {
                entries.push_str(&format!(
                    "<Contents><Key>{name}</Key><Size>{}</Size></Contents>",
                    bytes.len()
                ));
            }
        }
        let xml = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><ListBucketResult>\
             <IsTruncated>false</IsTruncated>{entries}</ListBucketResult>"
        );
        respond(io, 200, xml.into_bytes(), &[]);
        return;
    }

    match method {
        "PUT" => {
            state.objects.insert(key, body.to_vec());
            respond(io, 200, Vec::new(), &[]);
        }
        "GET" | "HEAD" => match state.objects.get(&key).cloned() {
            None => respond(io, 404, b"<Error><Code>NoSuchKey</Code></Error>".to_vec(), &[]),
            Some(bytes) => {
                let range = header("range");
                let parsed = if range.is_empty() {
                    None
                } else {
                    parse_range(&range, bytes.len())
                };
                if let Some((start, end)) = parsed {
                    state.partial += 1;
                    let content_range =
                        format!("bytes {start}-{}/{total}", end - 1, total = bytes.len());
                    respond(
                        io,
                        206,
                        bytes[start..end].to_vec(),
                        &[("content-range", &content_range)],
                    );
                    return;
                }
                respond(io, 200, bytes, &[]);
            }
        },
        _ => respond(io, 405, Vec::new(), &[]),
    }
}

fn respond(io: &mut impl Write, status: u16, body: Vec<u8>, extra: &[(&str, &str)]) {
    let mut head = format!(
        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    for (name, value) in extra {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    let _ = io.write_all(head.as_bytes());
    let _ = io.write_all(&body);
    let _ = io.flush();
}

fn serve(listener: TcpListener, state: Arc<Mutex<Mock>>) {
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(10)));
            let Some((method, path, headers, body)) = read_headers(&mut stream) else {
                continue;
            };
            let mut state = state.lock().unwrap();
            handle(&mut stream, &mut state, &method, &path, &headers, &body);
        }
    });
}

fn repo(addr: std::net::SocketAddr) -> PackRepo {
    let config = S3Config {
        bucket: "bucket".into(),
        prefix: "avm".into(),
        region: "eu-test-1".into(),
        endpoint: Some(format!("http://{addr}")),
        path_style: true,
        access_key: "AKIATEST".into(),
        secret_key: "secret".into(),
        session_token: None,
    };
    PackRepo::s3(config, None).unwrap()
}

#[test]
fn s3_round_trips_objects_with_a_signed_request_per_operation() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let state = Arc::new(Mutex::new(Mock::default()));
    serve(listener, state.clone());
    let repo = repo(addr);
    assert!(repo.is_s3());
    assert_eq!(repo.label(), "s3://bucket/avm");

    let mut writer = PackWriter::new();
    let chunk_hash = writer.add(b"s3 payload").0;
    let bytes = writer.finish(None);
    let pack_id = block_on(repo.put_pack(&bytes)).unwrap();
    assert_eq!(
        state
            .lock()
            .unwrap()
            .objects
            .get(&format!("avm/packs/{}.pack", hex(&pack_id)))
            .map(Vec::as_slice),
        Some(bytes.as_slice())
    );
    assert_eq!(block_on(repo.get_pack(&pack_id)).unwrap(), bytes);
    assert_eq!(
        block_on(repo.pack_ids()).unwrap(),
        [avm_cas::pack_repo::PackInfo { id: pack_id, chunks: 1 }]
    );

    let absent = [9u8; 32];
    let lookup = block_on(repo.lookup(&[chunk_hash, absent])).unwrap();
    assert_eq!(lookup.missing, vec![absent]);
    assert_eq!(lookup.packs, vec![pack_id]);
    assert!(
        state.lock().unwrap().partial > 0,
        "the lookup read the index by range, not the whole pack"
    );

    let manifest = Manifest::new("demo", "1.0");
    let manifest_bytes = manifest.to_bytes();
    let manifest_id = manifest.identity_digest();
    block_on(repo.put_manifest(&manifest_id, &manifest_bytes)).unwrap();
    assert_eq!(
        block_on(repo.get_manifest(&manifest_id)).unwrap(),
        manifest_bytes
    );
    let drv: Digest = [4u8; 32];
    block_on(repo.put_derivation(&drv, &manifest_id)).unwrap();
    let found = block_on(repo.lookup_derivations(&[drv, absent])).unwrap();
    assert_eq!(found[&drv], Some(manifest_id));
    assert_eq!(found[&absent], None);

    let state = state.lock().unwrap();
    assert!(!state.auth.is_empty());
    for ((auth, payload), token) in state
        .auth
        .iter()
        .zip(&state.payload_hashes)
        .zip(&state.tokens)
    {
        assert!(
            auth.starts_with("AWS4-HMAC-SHA256 Credential=AKIATEST/"),
            "{auth}"
        );
        assert!(auth.contains("/eu-test-1/s3/aws4_request"), "{auth}");
        assert!(auth.contains("SignedHeaders=host;"), "{auth}");
        assert!(auth.contains("x-amz-date"), "{auth}");
        assert!(payload.len() == 64, "{payload}");
        assert!(token.is_empty(), "no session token configured, none sent");
    }
}

#[test]
fn s3_name_index_lists_every_published_manifest() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let state = Arc::new(Mutex::new(Mock::default()));
    serve(listener, state.clone());
    let repo = repo(addr);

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

    // The entry is its own empty object under the locator's prefix, which is
    // what lets a static bucket serve the same index.
    let state = state.lock().unwrap();
    assert_eq!(
        state.objects.get(&format!("avm/index/openssl/{}", hex(&newer))),
        Some(&Vec::new())
    );
}

#[test]
fn a_payload_hash_covers_the_body_not_a_constant() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let state = Arc::new(Mutex::new(Mock::default()));
    serve(listener, state.clone());
    let repo = repo(addr);

    let mut writer = PackWriter::new();
    writer.add(b"a body whose hash is not the empty digest");
    let bytes = writer.finish(None);
    block_on(repo.put_pack(&bytes)).unwrap();

    let state = state.lock().unwrap();
    let put_hash = &state.payload_hashes[0];
    assert_eq!(*put_hash, avm_cas::sigv4::sha256_hex(&bytes));
    assert_ne!(*put_hash, avm_cas::sigv4::EMPTY_SHA256);
}

#[test]
fn a_missing_object_reads_as_absent_but_a_forbidden_one_does_not() {
    // 404 -> None is exercised above (lookup_derivations for `absent`). The
    // 403 half is a policy answer, and must surface as an error.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let _ = read_headers(&mut stream);
            let _ = stream.write_all(
                b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
        }
    });
    let repo = PackRepo::s3(
        S3Config {
            bucket: "bucket".into(),
            prefix: "avm".into(),
            region: "eu-test-1".into(),
            endpoint: Some(format!("http://{addr}")),
            path_style: true,
            access_key: "AKIATEST".into(),
            secret_key: "secret".into(),
            session_token: None,
        },
        None,
    )
    .unwrap();
    let err = block_on(repo.get_manifest(&[1u8; 32])).unwrap_err();
    assert!(err.to_string().contains("403"), "unexpected {err}");
}
