//! The pack wire protocol served from a [`RegionalProxy`]
//! (`PLAN_avm_pkg.md` Sprint 8.3).
//!
//! A regional cache is only a cache if something answers over the protocol a
//! client already speaks. [`RegionalServer`] is that listener: it speaks the
//! same h2c wire protocol the origin daemon does — `POST /packs/plan`,
//! `POST /packs/lookup`, `GET /packs`, and `GET /packs/<hex>` /
//! `GET /covers/<hex>` with `Range` — but both the plan and every byte range
//! are answered through the ring:
//!
//! ```text
//! client ──http2──▶ RegionalServer ──▶ RegionalProxy ──▶ owning region
//!                                                         │ miss
//!                                                         ▼
//!                                                      origin (fill)
//! ```
//!
//! The plan comes from the origin because only the origin knows every object;
//! the *bytes* come from the region the ring picks, which is what makes the
//! second fetch of the same pack a region hit. A range is sliced out of the
//! object the ring returned, and concurrent ranges for one object are
//! serialised behind one object read (`ObjectLocks`), so a cold fan-out fills
//! the owner once instead of once per range — a plan fans out to one range
//! per chunk, and the parallel client would otherwise race a fill per chunk.
//!
//! The listener is **read-only**: `PUT`/`DELETE` are refused with `405` and a
//! message naming the origin, because a regional cache is a fetch front (a
//! fill is the proxy's own `put_object`, verified against the id in the uri),
//! not a second place to publish packs.
//!
//! Two routes exist for operating the front rather than for a pack client.
//! `GET /stats` answers the same counters the CLI logs (ring hits, misses,
//! fills and connection counts) as JSON, so a scraper can read them without
//! parsing stderr. And every request is logged as one line on stderr —
//! `avm serve: <peer> <METHOD> /<path> <status> <bytes>B <ms>ms` — because a
//! fetch front's traffic is the thing an operator wants per request, not
//! summarised later.
//!
//! `GET /manifests/<hex>` is answered from the origin: a manifest is
//! identity-addressed metadata, not a pack or cover, so it is not cached in a
//! region (`put_object` refuses it) and the ring would only miss. Serving it
//! here is what lets a full pull — manifest, plan, packs — go through this
//! front instead of reaching around it to the origin.
//!
//! It also terminates TLS itself ([`RegionalServer::bind_tls`]): the same
//! routes, the same ring, with rustls in front and ALPN `h2`, so an `https://`
//! client reaches the ring without a reverse proxy in the way. The protocol
//! does not change across that boundary — TLS is the transport, not a second
//! front — which is why the certificate and key are the only new input.
//!
//! A front can also be closed ([`RegionalServer::require_token`]): when a
//! bearer token is configured, **every** request — routes, ranges and
//! `GET /stats` alike — must carry `Authorization: Bearer <token>` or it is
//! answered `401` with `WWW-Authenticate: Bearer` before any ring work. The
//! v1 front takes the same setting ([`crate::legacy::LegacyServer::require_token`]),
//! so `--legacy-listen` is closed by the same credential rather than open
//! beside a closed listener. Without one the front is as before: it
//! authenticates nothing and needs a network boundary in front of it.

use std::collections::HashMap;
use std::net::{SocketAddr, TcpListener};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;
use std::sync::{Arc, Mutex};

use bytes::Bytes;
use futures::lock::Mutex as AsyncMutex;
use http::{Response, StatusCode};
use tokio::io::{AsyncRead, AsyncWrite};

use crate::engine::{hex, unhex, Digest};
use crate::pack_repo::FetchPlan;
use crate::regional::RegionalProxy;
use crate::CasError;

/// One wire answer: status, headers and body, transport-free.
///
/// Shared with the v1 front in [`crate::legacy`], which writes the same answer
/// over HTTP/1.1 — one reply shape, two transports.
pub(crate) struct Reply {
    pub(crate) status: u16,
    pub(crate) headers: Vec<(&'static str, String)>,
    pub(crate) body: Vec<u8>,
}

impl Reply {
    pub(crate) fn json(status: u16, value: serde_json::Value) -> Reply {
        Reply {
            status,
            headers: vec![("content-type", "application/json".to_string())],
            body: serde_json::to_vec(&value).expect("a JSON value serialises"),
        }
    }

    pub(crate) fn text(status: u16, text: impl Into<String>) -> Reply {
        let mut body = text.into();
        if !body.ends_with('\n') {
            body.push('\n');
        }
        Reply {
            status,
            headers: vec![("content-type", "text/plain".to_string())],
            body: body.into_bytes(),
        }
    }

    /// A body the client consumes as bytes (a chunk, a manifest), not JSON.
    pub(crate) fn binary(status: u16, body: Vec<u8>) -> Reply {
        Reply {
            status,
            headers: vec![("content-type", "application/octet-stream".to_string())],
            body,
        }
    }

    fn without_body(mut self) -> Reply {
        self.body.clear();
        self
    }
}

/// What a listener counts about itself: connections accepted, and how many of
/// them are still open.
///
/// The ring's own counters ([`crate::ProxyStats`]) say whether the cache is
/// warm; these say how many clients are asking, which is the other half of
/// "is this front doing its job". Both are monotonic counters read without
/// locking, so a status line cannot stall the front.
#[derive(Default)]
pub struct ServerStats {
    accepted: AtomicU64,
    open: AtomicU64,
}

impl ServerStats {
    /// Connections accepted since the listener started.
    pub fn accepted(&self) -> u64 {
        self.accepted.load(Ordering::Relaxed)
    }

    /// Connections still open (accepted, not yet finished).
    pub fn open(&self) -> u64 {
        self.open.load(Ordering::Relaxed)
    }

    /// Counts one accepted connection until the returned guard is dropped, so
    /// both fronts (the h2 one and the v1 one) report the same way.
    pub(crate) fn connection(self: &Arc<Self>) -> ConnectionGuard {
        self.accepted.fetch_add(1, Ordering::Relaxed);
        self.open.fetch_add(1, Ordering::Relaxed);
        ConnectionGuard(self.clone())
    }
}

/// Counts a connection out when its task ends, however it ends — a clean
/// close, a protocol error or a failed TLS handshake all drop this guard.
pub(crate) struct ConnectionGuard(Arc<ServerStats>);

impl Drop for ConnectionGuard {
    fn drop(&mut self) {
        self.0.open.fetch_sub(1, Ordering::Relaxed);
    }
}

/// A listener that answers the pack wire protocol from a regional cache.
pub struct RegionalServer {
    listener: TcpListener,
    proxy: Arc<RegionalProxy>,
    locks: ObjectLocks,
    /// The server-side rustls configuration, when this listener is the TLS
    /// front. `None` is the h2c listener: same routes, no handshake.
    tls: Option<rustls::ServerConfig>,
    /// Connections accepted and still open, shared with whoever reports them.
    stats: Arc<ServerStats>,
    /// The v1 front's connection counters, when one runs beside this server:
    /// `GET /stats` reports both fronts so one scrape sees the whole process.
    v1: Option<Arc<ServerStats>>,
    /// The bearer token every request must carry; `None` leaves the front
    /// open, as it was before authentication existed.
    token: Option<String>,
}

impl RegionalServer {
    /// Binds `listen` (a `host:port`; port `0` lets the OS pick) and returns
    /// the server with the address it actually bound, so a caller can report
    /// the port a client should use before serving.
    ///
    /// The proxy is shared rather than taken by value so the caller keeps its
    /// [`crate::ProxyStats`] — a daemon's hit rate is read from the same
    /// object it serves from.
    pub fn bind(
        listen: &str,
        proxy: Arc<RegionalProxy>,
    ) -> Result<(RegionalServer, SocketAddr), CasError> {
        let addr: SocketAddr = listen
            .parse()
            .map_err(|e| CasError::Remote(format!("listen address `{listen}`: {e}")))?;
        let listener = TcpListener::bind(addr)?;
        // `serve` hands the socket to tokio, which needs it non-blocking.
        listener.set_nonblocking(true)?;
        let local = listener.local_addr()?;
        Ok((
            RegionalServer {
                listener,
                proxy,
                locks: ObjectLocks::default(),
                tls: None,
                stats: Arc::new(ServerStats::default()),
                v1: None,
                token: None,
            },
            local,
        ))
    }

    /// The same listener behind TLS termination: an `https://` client reaches
    /// the ring with ALPN `h2`, and every route, range and ring answer is the
    /// one [`Self::bind`] serves — TLS is the transport, not a second front.
    ///
    /// `certificate` is a PEM chain (leaf first) and `key` a PEM private key
    /// (PKCS#8, PKCS#1 or SEC1 — whatever `rustls-pemfile` finds first). The
    /// pair is read once at bind time, so a missing or unreadable file is
    /// refused before a port is reported as ready.
    pub fn bind_tls(
        listen: &str,
        proxy: Arc<RegionalProxy>,
        certificate: &Path,
        key: &Path,
    ) -> Result<(RegionalServer, SocketAddr), CasError> {
        let (mut server, addr) = Self::bind(listen, proxy)?;
        server.tls = Some(tls_config(certificate, key)?);
        Ok((server, addr))
    }

    /// `https` when this listener terminates TLS, `http` otherwise — what a
    /// caller should put in front of the address it reports.
    pub fn scheme(&self) -> &'static str {
        if self.tls.is_some() {
            "https"
        } else {
            "http"
        }
    }

    /// The connection counters, shared with the listener that is about to own
    /// this server — take them before [`Self::serve`], which consumes it.
    pub fn stats(&self) -> Arc<ServerStats> {
        self.stats.clone()
    }

    /// Reports another front's connection counters on `GET /stats` too, so a
    /// scrape of this listener covers a v1 listener started beside it.
    pub fn watch_v1(&mut self, stats: Arc<ServerStats>) {
        self.v1 = Some(stats);
    }

    /// Closes the front: from now on every request must carry
    /// `Authorization: Bearer <token>`, and one that does not is refused with
    /// `401` before a route (including `GET /stats`) is reached.
    ///
    /// The comparison is on the whole header value, so a token sent with a
    /// different scheme or as a query parameter is not accepted.
    pub fn require_token(&mut self, token: impl Into<String>) {
        self.token = Some(token.into());
    }

    pub fn local_addr(&self) -> Result<SocketAddr, CasError> {
        Ok(self.listener.local_addr()?)
    }

    /// Accepts connections until the process ends.
    ///
    /// Each connection is one client's HTTP/2 session, and each client request
    /// is handled on its own task, so the ranges of one plan are answered
    /// concurrently — which is the point of serving over h2c.
    pub async fn serve(self) -> Result<(), CasError> {
        let listener = tokio::net::TcpListener::from_std(self.listener)?;
        let front = Arc::new(Front {
            proxy: self.proxy,
            locks: self.locks,
            stats: self.stats.clone(),
            v1: self.v1.clone(),
            token: self.token,
        });
        let acceptor = self
            .tls
            .map(|config| tokio_rustls::TlsAcceptor::from(Arc::new(config)));
        loop {
            let (socket, peer) = listener.accept().await?;
            let front = front.clone();
            // Counted at accept, not at first request: a client that fails
            // the handshake is still a connection this front took.
            let counted = front.stats.connection();
            let Some(acceptor) = acceptor.clone() else {
                tokio::spawn(async move {
                    let _counted = counted;
                    if let Err(error) = connection(socket, peer, front).await {
                        eprintln!("avm serve: connection ended: {error}");
                    }
                });
                continue;
            };
            tokio::spawn(async move {
                let _counted = counted;
                // A cleartext client on a TLS port fails here, which is the
                // point: the handshake is the front, and a failure to
                // negotiate is a rejected connection rather than a request
                // answered without it.
                match acceptor.accept(socket).await {
                    Ok(stream) => {
                        if let Err(error) = connection(stream, peer, front).await {
                            eprintln!("avm serve: connection ended: {error}");
                        }
                    }
                    Err(error) => eprintln!("avm serve: TLS handshake from {peer} failed: {error}"),
                }
            });
        }
    }
}

/// The server-side rustls configuration: the PEM pair plus ALPN `h2`.
///
/// `h2` is the only protocol offered because it is the only one these routes
/// have ever been served over — a TLS front that also negotiated HTTP/1.1
/// would hand the pack protocol to a client that cannot read it.
fn tls_config(certificate: &Path, key: &Path) -> Result<rustls::ServerConfig, CasError> {
    // rustls 0.23 needs a process-wide provider for the server half; this is
    // idempotent, so a caller (or another listener) that already installed one
    // keeps it.
    let _ = rustls::crypto::ring::default_provider().install_default();
    let read = |path: &Path| -> Result<std::io::BufReader<std::fs::File>, CasError> {
        let file = std::fs::File::open(path)
            .map_err(|e| CasError::Remote(format!("{}: {e}", path.display())))?;
        Ok(std::io::BufReader::new(file))
    };
    let certs = rustls_pemfile::certs(&mut read(certificate)?)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| CasError::Remote(format!("{}: {e}", certificate.display())))?;
    if certs.is_empty() {
        return Err(CasError::Remote(format!(
            "{}: no PEM certificate in the file",
            certificate.display()
        )));
    }
    let key = rustls_pemfile::private_key(&mut read(key)?)
        .map_err(|e| CasError::Remote(format!("{}: {e}", key.display())))?
        .ok_or_else(|| {
            CasError::Remote(format!("{}: no PEM private key in the file", key.display()))
        })?;
    let mut config = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|e| CasError::Remote(format!("TLS certificate and key do not match: {e}")))?;
    config.alpn_protocols = vec![b"h2".to_vec()];
    Ok(config)
}

/// What a served request is answered from.
struct Front {
    proxy: Arc<RegionalProxy>,
    locks: ObjectLocks,
    stats: Arc<ServerStats>,
    v1: Option<Arc<ServerStats>>,
    token: Option<String>,
}

/// One async lock per object uri.
///
/// Without it, a plan that names eight ranges of one cold pack would start
/// eight concurrent region reads, each miss and each fill the owner from the
/// origin — the fetch front would download the same object eight times to
/// answer one plan. Serialising reads of one object makes the second range a
/// region hit; reads of *different* objects still run in parallel.
#[derive(Default)]
struct ObjectLocks {
    locks: Mutex<HashMap<String, Arc<AsyncMutex<()>>>>,
}

impl ObjectLocks {
    fn get(&self, uri: &str) -> Arc<AsyncMutex<()>> {
        let mut locks = self.locks.lock().unwrap();
        locks
            .entry(uri.to_string())
            .or_insert_with(|| Arc::new(AsyncMutex::new(())))
            .clone()
    }

    /// Drops the entry once nobody is waiting on it, so the map is bounded by
    /// the objects currently being read rather than by every uri ever served.
    fn release(&self, uri: &str, lock: &Arc<AsyncMutex<()>>) {
        let mut locks = self.locks.lock().unwrap();
        let last = locks
            .get(uri)
            .is_some_and(|held| Arc::strong_count(held) == 1 && Arc::ptr_eq(held, lock));
        if last {
            locks.remove(uri);
        }
    }
}

async fn connection<S>(
    stream: S,
    peer: SocketAddr,
    front: Arc<Front>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let mut connection = h2::server::handshake(stream).await?;
    while let Some(accepted) = connection.accept().await {
        let (request, mut respond) = accepted?;
        let front = front.clone();
        tokio::spawn(async move {
            let started = Instant::now();
            let (parts, mut body) = request.into_parts();
            let mut request_body = Vec::new();
            while let Some(chunk) = body.data().await {
                let Ok(chunk) = chunk else { return };
                request_body.extend_from_slice(&chunk);
            }
            let range = parts
                .headers
                .get("range")
                .and_then(|value| value.to_str().ok())
                .map(str::to_string);
            let authorization = parts
                .headers
                .get("authorization")
                .and_then(|value| value.to_str().ok());
            let reply = route(
                &front,
                parts.method.as_str(),
                parts.uri.path(),
                range.as_deref(),
                authorization,
                &request_body,
            )
            .await;
            // One line per request, before the reply is taken apart: the
            // status and size are the two things a line must not lose.
            eprintln!(
                "avm serve: {peer} {} /{} {} {}B {}ms",
                parts.method,
                parts.uri.path().trim_start_matches('/'),
                reply.status,
                reply.body.len(),
                started.elapsed().as_millis()
            );
            let status = StatusCode::from_u16(reply.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
            let mut response = Response::builder().status(status);
            for (name, value) in reply.headers {
                response = response.header(name, value);
            }
            let Ok(response) = response.body(()) else { return };
            let empty = reply.body.is_empty();
            let Ok(mut stream) = respond.send_response(response, empty) else {
                return;
            };
            if !empty {
                let _ = stream.send_data(Bytes::from(reply.body), true);
            }
        });
    }
    Ok(())
}

/// The router: the same routes the origin daemon serves, answered from the
/// ring and the origin behind it.
async fn route(
    front: &Front,
    method: &str,
    path: &str,
    range: Option<&str>,
    authorization: Option<&str>,
    body: &[u8],
) -> Reply {
    if !authorized(front.token.as_deref(), authorization) {
        return unauthorized();
    }
    let path = path.trim_start_matches('/');
    match (method, path) {
        ("POST", "packs/plan") => {
            let hashes = match asked_hashes(body) {
                Ok(hashes) => hashes,
                Err(why) => return Reply::text(400, format!("bad request: {why}")),
            };
            match front.proxy.plan_fetch(&hashes).await {
                Ok(plan) => Reply::json(200, plan_json(&plan)),
                Err(error) => Reply::text(500, error.to_string()),
            }
        }
        ("POST", "packs/lookup") => {
            let hashes = match asked_hashes(body) {
                Ok(hashes) => hashes,
                Err(why) => return Reply::text(400, format!("bad request: {why}")),
            };
            match front.proxy.lookup(&hashes).await {
                Ok(lookup) => Reply::json(
                    200,
                    serde_json::json!({
                        "missing": lookup.missing.iter().map(|hash| hex(hash)).collect::<Vec<_>>(),
                        "packs": lookup.packs.iter().map(|id| hex(id)).collect::<Vec<_>>(),
                    }),
                ),
                Err(error) => Reply::text(500, error.to_string()),
            }
        }
        ("GET", "stats") | ("HEAD", "stats") => {
            let reply = Reply::json(200, stats_json(front));
            if method == "HEAD" {
                reply.without_body()
            } else {
                reply
            }
        }
        ("GET", "packs") | ("HEAD", "packs") => {
            let listing = match front.proxy.pack_ids().await {
                Ok(ids) => serde_json::json!({
                    "packs": ids
                        .iter()
                        .map(|info| serde_json::json!({
                            "id": hex(&info.id),
                            "chunks": info.chunks,
                        }))
                        .collect::<Vec<_>>(),
                }),
                Err(error) => return Reply::text(500, error.to_string()),
            };
            let reply = Reply::json(200, listing);
            if method == "HEAD" {
                reply.without_body()
            } else {
                reply
            }
        }
        ("GET", _) | ("HEAD", _) => {
            let reply = read_object(front, path, range).await;
            if method == "HEAD" {
                reply.without_body()
            } else {
                reply
            }
        }
        (_, _) => Reply::text(
            405,
            format!(
                "{method} /{path}: a regional cache is a read front; push packs to the origin"
            ),
        ),
    }
}

/// Whether a request may be served: an open front accepts everything, a
/// closed one accepts exactly `Authorization: Bearer <token>`.
pub(crate) fn authorized(token: Option<&str>, authorization: Option<&str>) -> bool {
    match token {
        None => true,
        Some(token) => authorization == Some(&format!("Bearer {token}")[..]),
    }
}

/// The refusal a closed front gives: `401`, and `WWW-Authenticate` so a client
/// knows the credential is a bearer token. The token itself is never echoed.
pub(crate) fn unauthorized() -> Reply {
    let mut reply = Reply::text(401, "unauthorized: this front requires a bearer token");
    reply.headers.push(("www-authenticate", "Bearer".to_string()));
    reply
}

/// The counters of the whole process, in the names the CLI's log line uses:
/// the ring's answers plus each front's connections. `hit_rate` is a fraction
/// (`null` before the first lookup) because a scrape consumer wants a number,
/// not the formatted percentage.
fn stats_json(front: &Front) -> serde_json::Value {
    let ring = front.proxy.stats();
    let (v1_connections, v1_open) = match &front.v1 {
        Some(stats) => (
            serde_json::json!(stats.accepted()),
            serde_json::json!(stats.open()),
        ),
        None => (serde_json::Value::Null, serde_json::Value::Null),
    };
    serde_json::json!({
        "hits": ring.hits,
        "fallbacks": ring.fallbacks,
        "misses": ring.misses,
        "fills": ring.fills,
        "fill_failures": ring.fill_failures,
        "lookups": ring.lookups(),
        "hit_rate": ring.hit_rate(),
        "pack_connections": front.stats.accepted(),
        "pack_open": front.stats.open(),
        "v1_connections": v1_connections,
        "v1_open": v1_open,
    })
}

/// `GET packs/<hex>` / `GET covers/<hex>` from the ring, and
/// `GET manifests/<hex>` from the origin (regions cache only packs and
/// covers, so a ring lookup for a manifest could only miss).
async fn read_object(front: &Front, uri: &str, range: Option<&str>) -> Reply {
    let valid = matches!(
        uri.split_once('/'),
        Some((kind, name))
            if matches!(kind, "packs" | "covers" | "manifests")
                && !name.is_empty()
                && !name.contains('/')
    );
    if !valid {
        return Reply::text(404, format!("/{uri}: no such object route"));
    }
    // The wire names a pack `packs/<id>` and a cover `covers/<id>` (the
    // documented `GET /packs/<64-hex>`, which is what a client's whole-pack
    // read asks for); the repository stores them with their extension, and a
    // plan's ranges already name that stored form. Both are the same object,
    // so the stored path is derived here rather than guessed at twice.
    let stored = match uri.split_once('/') {
        Some((kind @ ("packs" | "covers"), name)) => {
            let extension = if kind == "packs" { ".pack" } else { ".cover" };
            if name.ends_with(extension) {
                uri.to_string()
            } else {
                format!("{kind}/{name}{extension}")
            }
        }
        _ => uri.to_string(),
    };
    if stored.starts_with("manifests/") {
        return match front.proxy.origin().get_object(&stored).await {
            Ok(Some(bytes)) => sliced(&bytes, range),
            Ok(None) => Reply::text(404, format!("{uri}: the origin does not hold this manifest")),
            Err(error) => Reply::text(502, error.to_string()),
        };
    }
    let lock = front.locks.get(&stored);
    let guard = lock.lock().await;
    let object = front.proxy.get_object(&stored).await;
    drop(guard);
    front.locks.release(&stored, &lock);
    match object {
        Ok(object) => sliced(&object, range),
        Err(CasError::NotFound(_)) => Reply::text(404, format!("{uri}: not in any region or the origin")),
        Err(error) => Reply::text(502, error.to_string()),
    }
}

/// The `Range` answer for one object: `206` with `Content-Range` for a
/// satisfiable single range, `200` with the whole object otherwise.
///
/// The forms follow RFC 7233 the way the origin daemon does: a last byte past
/// the end is clamped (a client may ask for more than exists), a first byte
/// past the end is `416` with `Content-Range: bytes */<len>`, and a range
/// syntax this server does not implement — a multi-range list, or a unit that
/// is not `bytes` — is *ignored* (`200`, the whole object) rather than
/// answered wrongly.
fn sliced(object: &[u8], range: Option<&str>) -> Reply {
    let whole = || Reply {
        status: 200,
        headers: vec![("accept-ranges", "bytes".to_string())],
        body: object.to_vec(),
    };
    let Some((first, last)) = range.and_then(single_range) else {
        return whole();
    };
    let len = object.len() as u64;
    if first >= len || last < first {
        return Reply {
            status: 416,
            headers: vec![("content-range", format!("bytes */{len}"))],
            body: Vec::new(),
        };
    }
    let last = last.min(len - 1);
    Reply {
        status: 206,
        headers: vec![("content-range", format!("bytes {first}-{last}/{len}"))],
        body: object[first as usize..=last as usize].to_vec(),
    }
}

/// The one range a `Range` header asks for, or `None` when this server does
/// not implement that form (and must therefore ignore the header).
fn single_range(header: &str) -> Option<(u64, u64)> {
    let spec = header.trim().strip_prefix("bytes=")?;
    let (first, last) = spec.split_once('-')?;
    let first: u64 = first.trim().parse().ok()?;
    let last = if last.trim().is_empty() {
        u64::MAX
    } else {
        last.trim().parse::<u64>().ok()?
    };
    Some((first, last))
}

/// The `hashes` array a `POST /packs/{plan,lookup}` carries (the v1 front's
/// `POST /chunks/missing` carries the same shape).
pub(crate) fn asked_hashes(body: &[u8]) -> Result<Vec<Digest>, String> {
    let value: serde_json::Value = serde_json::from_slice(body)
        .map_err(|error| format!("request body is not JSON: {error}"))?;
    let hashes = value
        .get("hashes")
        .and_then(|value| value.as_array())
        .ok_or("request has no `hashes` array")?;
    hashes
        .iter()
        .map(|value| {
            let text = value.as_str().ok_or("a hash is not a string")?;
            unhex(text).map_err(|error| format!("{text}: {error}"))
        })
        .collect()
}

/// A plan in the wire shape the client parses ([`crate::pack_repo::FetchPlan`]
/// is built from exactly these fields).
fn plan_json(plan: &FetchPlan) -> serde_json::Value {
    let objects: Vec<serde_json::Value> = plan
        .objects
        .iter()
        .map(|object| {
            serde_json::json!({
                "kind": object.kind.as_str(),
                "id": hex(&object.id),
                "level": object.level,
                "uri": object.uri,
                "ranges": object
                    .ranges
                    .iter()
                    .map(|range| serde_json::json!({
                        "hash": hex(&range.hash),
                        "offset": range.span.offset,
                        "stored_len": range.span.stored_len,
                        "raw_len": range.span.raw_len,
                        "codec": range.span.codec,
                    }))
                    .collect::<Vec<_>>(),
            })
        })
        .collect();
    serde_json::json!({
        "objects": objects,
        "missing": plan.missing.iter().map(|hash| hex(hash)).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::{single_range, sliced};

    #[test]
    fn a_single_range_is_parsed_and_every_other_form_is_left_to_the_whole_object() {
        assert_eq!(single_range("bytes=0-3"), Some((0, 3)));
        assert_eq!(single_range("bytes=5-"), Some((5, u64::MAX)));
        assert_eq!(single_range("bytes= 7 - 9 "), Some((7, 9)));
        // Forms this server does not implement are None (and therefore 200).
        assert_eq!(single_range("items=0-3"), None);
        assert_eq!(single_range("bytes=0-1,4-5"), None);
        assert_eq!(single_range("bytes=-"), None);
        assert_eq!(single_range("bytes=0"), None);
        assert_eq!(single_range("bytes=zero-3"), None);
    }

    #[test]
    fn a_satisfiable_range_is_206_and_the_whole_object_is_the_fallback() {
        let object = b"0123456789";

        let whole = sliced(object, None);
        assert_eq!(whole.status, 200);
        assert_eq!(whole.body, object);
        assert_eq!(whole.headers, vec![("accept-ranges", "bytes".to_string())]);

        let part = sliced(object, Some("bytes=2-4"));
        assert_eq!(part.status, 206);
        assert_eq!(part.body, b"234");
        assert_eq!(part.headers, vec![("content-range", "bytes 2-4/10".to_string())]);

        // Open-ended: the last byte the object has.
        assert_eq!(sliced(object, Some("bytes=7-")).body, b"789");

        // A last byte past the end is clamped, as RFC 7233 allows.
        let clamped = sliced(object, Some("bytes=8-99"));
        assert_eq!(clamped.body, b"89");
        assert_eq!(clamped.headers[0].1, "bytes 8-9/10");

        // A first byte past the end, and a backwards range, are 416 — not an
        // empty 206.
        let past = sliced(object, Some("bytes=10-"));
        assert_eq!(past.status, 416);
        assert_eq!(past.headers[0].1, "bytes */10");
        assert!(past.body.is_empty());
        assert_eq!(sliced(object, Some("bytes=5-2")).status, 416);

        // An unimplemented form is ignored rather than answered wrongly.
        assert_eq!(sliced(object, Some("bytes=0-1,4-5")).status, 200);
        assert_eq!(sliced(object, Some("bytes=0-1,4-5")).body, object);
    }
}
