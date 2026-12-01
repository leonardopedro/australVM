//! `quic:`/`h3:` pack repositories against a loopback HTTP/3 server.
//!
//! The HTTP/1.1 and TLS tests cover the request builder; this covers the part
//! that is actually different code (`HttpStore::h3_request`): a QUIC
//! handshake, an h3 request stream, the body of a PUT across it, and the
//! `--ca-file` root that makes the self-signed certificate acceptable. No
//! egress, like the other transport tests.

mod support;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use avm_cas::engine::{hex, Digest, Manifest};
use avm_cas::pack::PackWriter;
use avm_cas::pack_repo::{ObjectKind, PackRepo, RANGE_CONCURRENCY};
use avm_cas::remote::block_on;
use bytes::Buf;
use http::{Request, Response, StatusCode};
use support::Mock;

/// What the h3 server saw: how many QUIC connections the client opened, and
/// how many `Range` responses were being written at the same moment.
#[derive(Default)]
struct Counters {
    connections: AtomicUsize,
    in_flight: AtomicUsize,
    peak: AtomicUsize,
}

/// Starts an HTTP/3 pack repository on a loopback QUIC endpoint, writing its
/// self-signed certificate to `ca` (the client's `--ca-file`), and returns the
/// port it listens on.
fn serve_h3(state: Arc<Mutex<Mock>>, ca: std::path::PathBuf) -> u16 {
    serve_h3_counted(state, ca, Duration::ZERO).0
}

/// The same server, holding every range response for `delay` and counting the
/// QUIC connections and concurrent range reads.
fn serve_h3_counted(
    state: Arc<Mutex<Mock>>,
    ca: std::path::PathBuf,
    delay: Duration,
) -> (u16, Arc<Counters>) {
    use rcgen::{CertifiedKey, generate_simple_self_signed};

    // rustls 0.23 needs a process-wide provider for the server half.
    let _ = rustls::crypto::ring::default_provider().install_default();

    let CertifiedKey { cert, signing_key } =
        generate_simple_self_signed(vec!["localhost".to_string(), "127.0.0.1".to_string()])
            .unwrap();
    std::fs::write(&ca, cert.pem()).unwrap();
    let key = rustls::pki_types::PrivateKeyDer::Pkcs8(
        rustls::pki_types::PrivatePkcs8KeyDer::from(signing_key.serialize_der()),
    );
    let mut tls = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(vec![cert.der().clone()], key)
        .unwrap();
    tls.alpn_protocols = vec![b"h3".to_vec()];
    let quic = quinn::crypto::rustls::QuicServerConfig::try_from(tls).unwrap();
    let server_config = quinn::ServerConfig::with_crypto(Arc::new(quic));

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let endpoint = runtime
        .block_on(async move { quinn::Endpoint::server(server_config, ([127, 0, 0, 1], 0).into()) })
        .unwrap();
    let port = endpoint.local_addr().unwrap().port();
    let counters = Arc::new(Counters::default());
    let counted = counters.clone();

    std::thread::spawn(move || {
        runtime.block_on(async move {
            while let Some(incoming) = endpoint.accept().await {
                counted.connections.fetch_add(1, Ordering::SeqCst);
                let state = state.clone();
                let counted = counted.clone();
                tokio::spawn(async move {
                    let Ok(connection) = incoming.await else { return };
                    let Ok(mut server) =
                        h3::server::Connection::<_, bytes::Bytes>::new(h3_quinn::Connection::new(
                            connection,
                        ))
                        .await
                    else {
                        return;
                    };
                    while let Ok(Some(request)) = server.accept().await {
                        let state = state.clone();
                        let counted = counted.clone();
                        tokio::spawn(async move {
                            let Ok((request, mut stream)) = request.resolve_request().await else {
                                return;
                            };
                            let _ = respond(state, request, &mut stream, counted, delay).await;
                        });
                    }
                });
            }
        });
    });
    (port, counters)
}

async fn respond<C, B>(
    state: Arc<Mutex<Mock>>,
    request: Request<()>,
    stream: &mut h3::server::RequestStream<C, B>,
    counters: Arc<Counters>,
    delay: Duration,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>>
where
    C: h3::quic::BidiStream<B>,
    B: Buf + From<Vec<u8>>,
{
    let method = request.method().as_str().to_string();
    let path = request.uri().path().to_string();
    let range = request
        .headers()
        .get("range")
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    let mut body = Vec::new();
    while let Some(mut chunk) = stream.recv_data().await? {
        let bytes = chunk.copy_to_bytes(chunk.remaining());
        body.extend_from_slice(&bytes);
    }

    let (status, headers, response_body) = {
        let mut state = state.lock().unwrap();
        state.auth.push(
            request
                .headers()
                .get("authorization")
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default()
                .to_string(),
        );
        support::handle_ranged(&mut state, &method, &path, range.as_deref(), &body)
    };

    let ranged = range.is_some();
    if ranged {
        let now = counters.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
        counters.peak.fetch_max(now, Ordering::SeqCst);
        tokio::time::sleep(delay).await;
    }
    let mut response = Response::builder().status(StatusCode::from_u16(status)?);
    for (name, value) in headers {
        response = response.header(name, value);
    }
    let response = response.body(())?;
    let sent = async {
        stream.send_response(response).await?;
        stream.send_data(B::from(response_body)).await?;
        stream.finish().await?;
        Ok::<(), Box<dyn std::error::Error + Send + Sync>>(())
    }
    .await;
    if ranged {
        counters.in_flight.fetch_sub(1, Ordering::SeqCst);
    }
    sent
}

#[test]
fn h3_pack_repository_round_trips_over_quic() {
    let dir = tempfile::tempdir().unwrap();
    let ca = dir.path().join("ca.pem");
    let state = Arc::new(Mutex::new(Mock::default()));
    let port = serve_h3(state.clone(), ca.clone());

    // Like the HTTPS test: the CA is what makes the certificate acceptable.
    let untrusted = PackRepo::open(&format!("h3://127.0.0.1:{port}")).unwrap();
    assert!(
        block_on(untrusted.pack_ids()).is_err(),
        "a self-signed QUIC endpoint must fail without --ca-file"
    );

    let repo = PackRepo::open_with_ca(&format!("h3://127.0.0.1:{port}"), Some(&ca))
        .unwrap()
        .with_token("h3-token");

    let mut writer = PackWriter::new();
    let chunk_hash = writer.add(b"h3 payload").0;
    let bytes = writer.finish(None);
    let pack_id = block_on(repo.put_pack(&bytes)).unwrap();
    assert_eq!(
        block_on(repo.get_pack(&pack_id)).unwrap(),
        bytes,
        "a PUT body survives the request stream and reads back"
    );
    assert_eq!(block_on(repo.pack_ids()).unwrap().len(), 1);

    let absent = [5u8; 32];
    let lookup = block_on(repo.lookup(&[chunk_hash, absent])).unwrap();
    assert_eq!(lookup.missing, vec![absent]);
    assert_eq!(lookup.packs, vec![pack_id]);

    let manifest = Manifest::new("h3-demo", "1.0");
    let manifest_bytes = manifest.to_bytes();
    let manifest_id = manifest.identity_digest();
    block_on(repo.put_manifest(&manifest_id, &manifest_bytes)).unwrap();
    assert_eq!(
        block_on(repo.get_manifest(&manifest_id)).unwrap(),
        manifest_bytes
    );
    let drv: Digest = [6u8; 32];
    block_on(repo.put_derivation(&drv, &manifest_id)).unwrap();
    let found = block_on(repo.lookup_derivations(&[drv])).unwrap();
    assert_eq!(found[&drv], Some(manifest_id));

    let auth = state.lock().unwrap().auth.clone();
    assert!(!auth.is_empty());
    assert!(
        auth.iter().all(|value| value == "Bearer h3-token"),
        "{auth:?}"
    );
}

/// A pack cover planned and then read range by range over HTTP/3. The h3
/// server answers `/packs/plan` and honours `Range` from the same `Mock` the
/// HTTP/1.1 and h2c tests use, so this measures the transport rather than a
/// second repository implementation.
#[test]
fn a_plan_and_its_ranges_are_served_over_http3() {
    let dir = tempfile::tempdir().unwrap();
    let ca = dir.path().join("ca.pem");

    // Repetitive payloads, so the cover's records are zstd-compressed and the
    // range fetch has to decode rather than return the stored bytes.
    let a = format!("h3-alpha:{}", "payload-".repeat(48)).into_bytes();
    let b = format!("h3-beta:{}", "payload-".repeat(48)).into_bytes();
    let cover = support::cover::build(2, &[&a, &b]);

    let state = Arc::new(Mutex::new(Mock::default()));
    state
        .lock()
        .unwrap()
        .covers
        .insert(hex(blake3::hash(&cover).as_bytes().as_slice()), cover);
    let port = serve_h3(state.clone(), ca.clone());

    let repo = PackRepo::open_with_ca(&format!("h3://127.0.0.1:{port}"), Some(&ca))
        .unwrap()
        .with_token("h3-token");

    let absent: Digest = [7u8; 32];
    let plan = block_on(repo.plan_fetch(&[digest(&a), digest(&b), absent])).unwrap();
    assert_eq!(plan.missing, vec![absent]);
    assert_eq!(plan.objects.len(), 1, "one cover holds both chunks");
    assert_eq!(plan.objects[0].kind, ObjectKind::Cover);
    assert_eq!(plan.objects[0].level, 2);
    assert_eq!(plan.objects[0].ranges.len(), 2);

    let chunks = block_on(repo.fetch_plan(&plan)).unwrap();
    assert_eq!(chunks.len(), 2);
    assert_eq!(chunks[&digest(&a)], a, "the ranged bytes decode to the chunk");
    assert_eq!(chunks[&digest(&b)], b);

    // The plan and the ranged GETs are two requests over the same h3
    // connection, both authenticated like the rest.
    let auth = state.lock().unwrap().auth.clone();
    assert!(auth.len() >= 3, "{auth:?}");
    assert!(
        auth.iter().all(|value| value == "Bearer h3-token"),
        "{auth:?}"
    );
}

/// One plan, fetched over HTTP/3, measured at the transport: every range is a
/// stream on the *same* QUIC connection, so the plan does not pay a handshake
/// per chunk and the ranges overlap instead of queueing.
#[test]
fn planned_ranges_are_streamed_over_one_http3_connection() {
    let dir = tempfile::tempdir().unwrap();
    let ca = dir.path().join("ca.pem");

    let chunks: Vec<Vec<u8>> = (0..RANGE_CONCURRENCY)
        .map(|index| format!("h3-parallel-{index}:{}", "payload-".repeat(48)).into_bytes())
        .collect();
    let mut writer = PackWriter::new();
    for chunk in &chunks {
        writer.add(chunk);
    }
    let pack = writer.finish(None);

    let state = Arc::new(Mutex::new(Mock::default()));
    let pack_id = hex(blake3::hash(&pack).as_bytes().as_slice());
    state.lock().unwrap().packs.insert(pack_id, pack);

    // The server holds every range response for 100 ms, so a sequential
    // reader cannot overlap them by luck of scheduling.
    let (port, counters) = serve_h3_counted(state, ca.clone(), Duration::from_millis(100));
    let repo = PackRepo::open_with_ca(&format!("h3://127.0.0.1:{port}"), Some(&ca)).unwrap();

    let hashes: Vec<Digest> = chunks.iter().map(|chunk| digest(chunk)).collect();
    let plan = block_on(repo.plan_fetch(&hashes)).unwrap();
    assert_eq!(plan.objects.len(), 1, "one pack holds every chunk");
    assert_eq!(plan.objects[0].ranges.len(), RANGE_CONCURRENCY);

    let fetched = block_on(repo.fetch_plan(&plan)).unwrap();
    for chunk in &chunks {
        assert_eq!(fetched[&digest(chunk)], *chunk);
    }

    // The two measurements: `peak` is the whole batch only if the ranges were
    // in flight together, and `connections` is one only if they shared the
    // session — which is the multiplexing claim, not just parallelism.
    assert_eq!(
        counters.peak.load(Ordering::SeqCst),
        RANGE_CONCURRENCY,
        "the ranges were not in flight together"
    );
    assert_eq!(
        counters.connections.load(Ordering::SeqCst),
        1,
        "the ranges did not share one QUIC connection"
    );
}

fn digest(bytes: &[u8]) -> Digest {
    *blake3::hash(bytes).as_bytes()
}
