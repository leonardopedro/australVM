//! The cover reader and the planned byte-range fetch (PLAN_avm_pkg.md
//! Sprint 8.3), against a real HTTP/2 loopback server.
//!
//! Two halves, both measured rather than assumed:
//!
//! * `cover.rs` opens a `GAVMCV01` cover and locates each chunk's record;
//! * `PackRepo::plan_fetch` asks the server for a plan (`POST /packs/plan`)
//!   and `fetch_plan` reads exactly the ranges it names with `Range`
//!   requests, one per chunk, over h2c (`http2:` — HTTP/2 prior knowledge).
//!   Those requests are multiplexed: the last test here measures that the
//!   ranges are in flight together on the *one* connection the plan opened.
//!
//! The server here is a small in-memory repository: it plans from the covers
//! and packs it holds, exactly as the upload daemon does, so a client cannot
//! pass by trusting a client-computed plan. No egress.

mod support;

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use avm_cas::cover::Cover;
use avm_cas::engine::{hex, Digest};
use avm_cas::pack::PackWriter;
use avm_cas::pack_repo::{ObjectKind, PackRepo, RANGE_CONCURRENCY};
use avm_cas::remote::block_on;
use bytes::Bytes;
use http::{Response, StatusCode};

fn chunk(name: &str) -> Vec<u8> {
    // Repetitive enough that zstd actually shrinks it, so the cover's records
    // are compressed and the decoder is load-bearing.
    format!("{name}:{}", "payload-".repeat(64)).into_bytes()
}

fn digest(bytes: &[u8]) -> Digest {
    *blake3::hash(bytes).as_bytes()
}

fn pack_of(chunks: &[&[u8]]) -> Vec<u8> {
    let mut writer = PackWriter::new();
    for chunk in chunks {
        writer.add(chunk);
    }
    writer.finish(None)
}

// ---------------------------------------------------------------------------
// The server: an in-memory repository that plans over its own objects.
// ---------------------------------------------------------------------------

fn answer(
    path: &str,
    range: Option<&str>,
    body: &[u8],
    objects: &HashMap<String, Vec<u8>>,
    honour_range: bool,
) -> (StatusCode, Vec<(&'static str, String)>, Vec<u8>) {
    if path == "packs/plan" {
        return (
            StatusCode::OK,
            Vec::new(),
            support::plan_answer(body, objects),
        );
    }
    let Some(object) = objects.get(path) else {
        return (StatusCode::NOT_FOUND, Vec::new(), b"not found\n".to_vec());
    };
    let Some(range) = range.filter(|_| honour_range) else {
        return (
            StatusCode::OK,
            vec![("accept-ranges", "bytes".to_string())],
            object.clone(),
        );
    };
    let spec = range.strip_prefix("bytes=").expect("a range starts with bytes=");
    let (start, end) = spec.split_once('-').expect("a range has one dash");
    let start: usize = start.parse().unwrap();
    let end: usize = end.parse().unwrap();
    assert!(end < object.len(), "the test server slices a whole record");
    (
        StatusCode::PARTIAL_CONTENT,
        vec![(
            "content-range",
            format!("bytes {start}-{end}/{}", object.len()),
        )],
        object[start..=end].to_vec(),
    )
}

/// What the counted server saw: how many TCP connections the client opened,
/// and how many `Range` responses were being written at the same moment.
#[derive(Default)]
struct Counters {
    connections: AtomicUsize,
    in_flight: AtomicUsize,
    peak: AtomicUsize,
}

/// Serves `objects` over h2c and returns the port.
fn serve_h2(objects: HashMap<String, Vec<u8>>, honour_range: bool) -> u16 {
    serve_h2_counted(objects, honour_range, Duration::ZERO).0
}

/// Serves `objects` over h2c, holding every `Range` response open for `delay`
/// and counting the connections and the concurrent range reads.
fn serve_h2_counted(
    objects: HashMap<String, Vec<u8>>,
    honour_range: bool,
    delay: Duration,
) -> (u16, Arc<Counters>) {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    // Tokio takes over the socket, so it must be non-blocking first.
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let objects = Arc::new(objects);
    let counters = Arc::new(Counters::default());
    let counted = counters.clone();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async move {
            let listener = tokio::net::TcpListener::from_std(listener).unwrap();
            loop {
                let Ok((socket, _)) = listener.accept().await else {
                    break;
                };
                counted.connections.fetch_add(1, Ordering::SeqCst);
                let objects = objects.clone();
                let counted = counted.clone();
                tokio::spawn(async move {
                    let _ = connection(socket, objects, honour_range, counted, delay).await;
                });
            }
        });
    });
    (port, counters)
}

async fn connection(
    socket: tokio::net::TcpStream,
    objects: Arc<HashMap<String, Vec<u8>>>,
    honour_range: bool,
    counters: Arc<Counters>,
    delay: Duration,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut connection = h2::server::handshake(socket).await?;
    while let Some(accepted) = connection.accept().await {
        let (request, mut respond) = accepted?;
        let objects = objects.clone();
        let counters = counters.clone();
        tokio::spawn(async move {
            let (parts, mut body) = request.into_parts();
            let mut request_body = Vec::new();
            while let Some(chunk) = body.data().await {
                let Ok(chunk) = chunk else { return };
                request_body.extend_from_slice(&chunk);
            }
            let path = parts.uri.path().trim_start_matches('/').to_string();
            let range = parts
                .headers
                .get("range")
                .and_then(|value| value.to_str().ok())
                .map(str::to_string);
            let (status, headers, payload) = answer(
                &path,
                range.as_deref(),
                &request_body,
                &objects,
                honour_range,
            );
            let ranged = honour_range && range.is_some();
            if ranged {
                let now = counters.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                counters.peak.fetch_max(now, Ordering::SeqCst);
                tokio::time::sleep(delay).await;
            }
            let sent = (|| {
                let mut response = Response::builder().status(status);
                for (name, value) in headers {
                    response = response.header(name, value);
                }
                let response = response.body(()).ok()?;
                let mut stream = respond.send_response(response, payload.is_empty()).ok()?;
                if !payload.is_empty() {
                    let _ = stream.send_data(Bytes::from(payload), true);
                }
                Some(())
            })();
            if ranged {
                counters.in_flight.fetch_sub(1, Ordering::SeqCst);
            }
            let _ = sent;
        });
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// The reader.
// ---------------------------------------------------------------------------

#[test]
fn the_cover_reader_locates_and_decodes_every_record() {
    let a = chunk("alpha");
    let b = chunk("beta");
    let c = chunk("gamma");
    let bytes = support::cover::build(2, &[&a, &c, &b, &a]);

    let cover = Cover::open(&bytes).unwrap();
    assert_eq!(cover.level(), 2);
    assert_eq!(cover.len(), 3, "a duplicated chunk is stored once");
    assert_eq!(cover.id(), *blake3::hash(&bytes).as_bytes());

    let mut expected: Vec<Digest> = [&a, &b, &c].iter().map(|c| digest(c)).collect();
    expected.sort();
    assert_eq!(cover.hashes().collect::<Vec<_>>(), expected);
    let mut hasher = blake3::Hasher::new();
    for hash in &expected {
        hasher.update(hash);
    }
    assert_eq!(cover.coverage(), *hasher.finalize().as_bytes());

    for chunk in [&a, &b, &c] {
        let hash = digest(chunk);
        let span = cover.locate(&hash).expect("the reader locates its own chunk");
        let start = span.offset as usize;
        let stored = &bytes[start..start + span.stored_len as usize];
        assert_eq!(span.raw_len as usize, chunk.len());
        assert_eq!(span.decode(stored).unwrap(), *chunk);
        assert_eq!(cover.chunk(&hash).unwrap().unwrap().as_ref(), chunk.as_slice());
    }
    assert!(cover.locate(&digest(b"absent")).is_none());

    // A cover is defined by the bytes it points at: flipping one record byte
    // must fail to decode rather than return short data.
    let mut broken = bytes.clone();
    let at = cover.locate(&digest(&a)).unwrap().offset as usize + 2;
    broken[at] ^= 0xff;
    let cover = Cover::open(&broken).unwrap();
    let span = cover.locate(&digest(&a)).unwrap();
    let start = span.offset as usize;
    assert!(span.decode(&broken[start..start + span.stored_len as usize]).is_err());
}

// ---------------------------------------------------------------------------
// The planned range fetch, over HTTP/2.
// ---------------------------------------------------------------------------

#[test]
fn a_plan_over_http2_names_the_ranges_that_hold_each_chunk() {
    let a = chunk("alpha");
    let b = chunk("beta");
    let d = chunk("delta");
    let cover = support::cover::build(1, &[&a, &b]);
    let pack = pack_of(&[&d]);

    let mut objects = HashMap::new();
    objects.insert(
        format!("covers/{}", hex(&digest(&cover))),
        cover.clone(),
    );
    objects.insert(format!("packs/{}", hex(&digest(&pack))), pack.clone());
    let port = serve_h2(objects, true);

    let repo = PackRepo::open(&format!("http2://127.0.0.1:{port}")).unwrap();
    let absent = digest(b"nothing stores this");
    let plan = block_on(repo.plan_fetch(&[digest(&a), digest(&b), digest(&d), absent])).unwrap();

    assert_eq!(plan.missing, vec![absent]);
    assert_eq!(plan.objects.len(), 2, "one cover and one pack, no duplicates");
    assert_eq!(plan.objects[0].kind, ObjectKind::Cover);
    assert_eq!(plan.objects[0].level, 1);
    assert_eq!(plan.objects[0].ranges.len(), 2);
    assert_eq!(plan.objects[1].kind, ObjectKind::Pack);
    assert_eq!(plan.objects[1].level, 0);
    assert_eq!(plan.objects[1].ranges.len(), 1);

    // The plan's offsets are the cover's own index, not a guess.
    let opened = Cover::open(&cover).unwrap();
    let planned = plan.objects[0]
        .ranges
        .iter()
        .find(|range| range.hash == digest(&a))
        .expect("the cover's range for alpha");
    assert_eq!(Some(planned.span), opened.locate(&digest(&a)));

    let chunks = block_on(repo.fetch_plan(&plan)).unwrap();
    assert_eq!(chunks.len(), 3);
    assert_eq!(chunks[&digest(&a)], a);
    assert_eq!(chunks[&digest(&b)], b);
    assert_eq!(chunks[&digest(&d)], d);
    assert!(!chunks.contains_key(&absent));
}

#[test]
fn the_whole_range_path_plans_and_fetches_in_one_call() {
    let a = chunk("alpha");
    let b = chunk("beta");
    let cover = support::cover::build(3, &[&a, &b]);
    let mut objects = HashMap::new();
    objects.insert(format!("covers/{}", hex(&digest(&cover))), cover);
    let port = serve_h2(objects, true);

    let repo = PackRepo::open(&format!("http2://127.0.0.1:{port}"))
        .unwrap()
        .with_token("range-token");
    let absent = digest(b"absent");
    let (chunks, missing) = block_on(repo.fetch_planned(&[digest(&a), digest(&b), absent])).unwrap();

    assert_eq!(missing, vec![absent]);
    assert_eq!(chunks.len(), 2);
    assert_eq!(chunks[&digest(&a)], a);
    assert_eq!(chunks[&digest(&b)], b);
}

#[test]
fn planned_ranges_are_read_in_parallel_over_one_http2_connection() {
    let chunks: Vec<Vec<u8>> = (0..RANGE_CONCURRENCY)
        .map(|index| chunk(&format!("parallel-{index}")))
        .collect();
    let borrowed: Vec<&[u8]> = chunks.iter().map(|chunk| chunk.as_slice()).collect();
    let pack = pack_of(&borrowed);
    let mut objects = HashMap::new();
    objects.insert(format!("packs/{}", hex(&digest(&pack))), pack);

    // The server holds every range response for 100 ms, so a sequential
    // reader cannot overlap them by luck of scheduling.
    let (port, counters) = serve_h2_counted(objects.clone(), true, Duration::from_millis(100));
    let repo = PackRepo::open(&format!("http2://127.0.0.1:{port}")).unwrap();
    let hashes: Vec<Digest> = chunks.iter().map(|chunk| digest(chunk)).collect();
    let plan = block_on(repo.plan_fetch(&hashes)).unwrap();
    assert_eq!(plan.objects.len(), 1, "one pack holds every chunk");
    assert_eq!(plan.objects[0].ranges.len(), RANGE_CONCURRENCY);

    let fetched = block_on(repo.fetch_plan(&plan)).unwrap();
    for chunk in &chunks {
        assert_eq!(fetched[&digest(chunk)], *chunk);
    }

    // The two measurements. `peak` is the whole batch only when the ranges
    // were in flight together — `fetch_plan_with(plan, 1)` would peak at 1,
    // and a slow sequential read would lower it. `connections` is one only
    // when the ranges shared the connection `plan_fetch` already opened,
    // which is the multiplexing claim: parallelism without a connection per
    // range.
    assert_eq!(
        counters.peak.load(Ordering::SeqCst),
        RANGE_CONCURRENCY,
        "the ranges were not read in parallel"
    );
    assert_eq!(
        counters.connections.load(Ordering::SeqCst),
        1,
        "the ranges did not share the plan's HTTP/2 connection"
    );

    // The control for the counter: the same plan read one range at a time,
    // against the same server, must peak at 1 — otherwise `peak` is not
    // measuring overlap at all.
    let (port, sequential) = serve_h2_counted(objects, true, Duration::from_millis(100));
    let repo = PackRepo::open(&format!("http2://127.0.0.1:{port}")).unwrap();
    let plan = block_on(repo.plan_fetch(&hashes)).unwrap();
    let one_at_a_time = block_on(repo.fetch_plan_with(&plan, 1)).unwrap();
    assert_eq!(one_at_a_time.len(), RANGE_CONCURRENCY);
    assert_eq!(
        sequential.peak.load(Ordering::SeqCst),
        1,
        "the sequential control overlapped its ranges"
    );
    assert_eq!(sequential.connections.load(Ordering::SeqCst), 1);
}

#[test]
fn a_server_that_ignores_the_range_is_refused() {
    // The same plan, but the object endpoint answers 200 with the whole file:
    // the bytes would be the wrong ones for that offset, so this must fail
    // instead of storing a prefix as a chunk.
    let a = chunk("alpha");
    let b = chunk("beta");
    let cover = support::cover::build(1, &[&a, &b]);
    let mut objects = HashMap::new();
    objects.insert(format!("covers/{}", hex(&digest(&cover))), cover);
    let port = serve_h2(objects, false);

    let repo = PackRepo::open(&format!("http2://127.0.0.1:{port}")).unwrap();
    let plan = block_on(repo.plan_fetch(&[digest(&a)])).unwrap();
    let error = block_on(repo.fetch_plan(&plan)).unwrap_err();
    assert!(
        error.to_string().contains("want 206"),
        "unexpected error: {error}"
    );
}
