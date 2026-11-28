//! The cover reader and the planned byte-range fetch (PLAN_avm_pkg.md
//! Sprint 8.3), against a real HTTP/2 loopback server.
//!
//! Two halves, both measured rather than assumed:
//!
//! * `cover.rs` opens a `GAVMCV01` cover and locates each chunk's record;
//! * `PackRepo::plan_fetch` asks the server for a plan (`POST /packs/plan`)
//!   and `fetch_plan` reads exactly the ranges it names with `Range`
//!   requests, one per chunk, over h2c (`http2:` — HTTP/2 prior knowledge).
//!
//! The server here is a small in-memory repository: it plans from the covers
//! and packs it holds, exactly as the upload daemon does, so a client cannot
//! pass by trusting a client-computed plan. No egress.

mod support;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use avm_cas::cover::Cover;
use avm_cas::engine::{hex, unhex, Digest};
use avm_cas::pack::{Pack, PackWriter};
use avm_cas::pack_repo::{ObjectKind, PackRepo};
use avm_cas::remote::block_on;
use avm_cas::ChunkSpan;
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

/// Answers `POST /packs/plan` the way the daemon does: covers deepest-first,
/// then an L0 pack only for the hashes no cover holds.
fn plan_answer(body: &[u8], objects: &HashMap<String, Vec<u8>>) -> Vec<u8> {
    let request: serde_json::Value = serde_json::from_slice(body).unwrap();
    let wanted: Vec<Digest> = request["hashes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|value| unhex(value.as_str().unwrap_or_default()).ok())
        .collect();
    let mut answered: HashSet<Digest> = HashSet::new();
    let mut planned = Vec::new();

    let mut covers: Vec<(u8, String)> = objects
        .iter()
        .filter(|(uri, _)| uri.starts_with("covers/"))
        .map(|(uri, bytes)| {
            let cover = Cover::open(bytes).unwrap();
            (cover.level(), uri.clone())
        })
        .collect();
    covers.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    for (level, uri) in covers {
        let cover = Cover::open(&objects[&uri]).unwrap();
        let ranges = ranges_for(&wanted, &mut answered, |hash| cover.locate(hash));
        if !ranges.is_empty() {
            planned.push(object_json("cover", &uri, level, ranges));
        }
    }

    let mut packs: Vec<String> = objects
        .iter()
        .filter(|(uri, _)| uri.starts_with("packs/"))
        .map(|(uri, _)| uri.clone())
        .collect();
    packs.sort();
    for uri in packs {
        let pack = Pack::open(&objects[&uri]).unwrap();
        let ranges = ranges_for(&wanted, &mut answered, |hash| pack.locate(hash));
        if !ranges.is_empty() {
            planned.push(object_json("pack", &uri, 0, ranges));
        }
    }

    let missing: Vec<String> = wanted
        .iter()
        .filter(|hash| !answered.contains(*hash))
        .map(|hash| hex(hash))
        .collect();
    serde_json::to_vec(&serde_json::json!({ "objects": planned, "missing": missing })).unwrap()
}

fn ranges_for(
    wanted: &[Digest],
    answered: &mut HashSet<Digest>,
    locate: impl Fn(&Digest) -> Option<ChunkSpan>,
) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    for hash in wanted {
        if answered.contains(hash) {
            continue;
        }
        let Some(span) = locate(hash) else { continue };
        answered.insert(*hash);
        out.push(serde_json::json!({
            "hash": hex(hash),
            "offset": span.offset,
            "stored_len": span.stored_len,
            "raw_len": span.raw_len,
            "codec": span.codec,
        }));
    }
    out
}

fn object_json(
    kind: &str,
    uri: &str,
    level: u8,
    ranges: Vec<serde_json::Value>,
) -> serde_json::Value {
    let name = uri.rsplit('/').next().unwrap();
    let id = name.split('.').next().unwrap();
    serde_json::json!({ "kind": kind, "id": id, "level": level, "uri": uri, "ranges": ranges })
}

fn answer(
    path: &str,
    range: Option<&str>,
    body: &[u8],
    objects: &HashMap<String, Vec<u8>>,
    honour_range: bool,
) -> (StatusCode, Vec<(&'static str, String)>, Vec<u8>) {
    if path == "packs/plan" {
        return (StatusCode::OK, Vec::new(), plan_answer(body, objects));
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

/// Serves `objects` over h2c and returns the port.
fn serve_h2(objects: HashMap<String, Vec<u8>>, honour_range: bool) -> u16 {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    // Tokio takes over the socket, so it must be non-blocking first.
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let objects = Arc::new(objects);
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
                let objects = objects.clone();
                tokio::spawn(async move {
                    let _ = connection(socket, objects, honour_range).await;
                });
            }
        });
    });
    port
}

async fn connection(
    socket: tokio::net::TcpStream,
    objects: Arc<HashMap<String, Vec<u8>>>,
    honour_range: bool,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut connection = h2::server::handshake(socket).await?;
    while let Some(accepted) = connection.accept().await {
        let (request, mut respond) = accepted?;
        let objects = objects.clone();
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
            let mut response = Response::builder().status(status);
            for (name, value) in headers {
                response = response.header(name, value);
            }
            let Ok(response) = response.body(()) else {
                return;
            };
            let Ok(mut stream) = respond.send_response(response, payload.is_empty()) else {
                return;
            };
            if !payload.is_empty() {
                let _ = stream.send_data(Bytes::from(payload), true);
            }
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
