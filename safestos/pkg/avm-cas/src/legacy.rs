//! The legacy v1 transport over a pack repository (`PLAN_avm_pkg.md` §9.6).
//!
//! The v1 (`Remote`) protocol and the pack protocol store the same thing —
//! BLAKE3-addressed chunks and identity-addressed manifests — behind two
//! different wire shapes. `backend.rs` put the v1 transfer logic behind two
//! traits for exactly this substitution ([`StoreBackend`] for the local store,
//! [`RemoteTransport`] for the remote), so no transfer logic has to be
//! rewritten to move a cache onto packs:
//!
//! ```text
//! push_chunks(store, ids) ──lookup──▶ which ids no pack holds
//!                         ──PackWriter──▶ one L0 pack ──put_pack──▶ packs/<id>.pack
//! pull_chunks(store, ids) ──plan + Range──▶ chunks ──put_chunks──▶ the local store
//! ```
//!
//! The properties kept identical to [`crate::remote::Remote`], because the
//! transfer logic around the seam relies on them:
//!
//! * **Only missing chunks travel.** `push_chunks` asks the repository first,
//!   so pushing the same chunks twice uploads nothing the second time;
//!   `pull_chunks` filters against the local store, so the request list *is*
//!   the missing set.
//! * **Writes are one immutable pack.** A pack is the repository's write
//!   unit, so N chunks are one `put_pack` and one object (named by the digest
//!   of the pack's bytes) instead of N objects.
//! * **Reads verify.** `pull_chunks` reads through
//!   [`PackRepo::fetch_planned`], which decodes each planned range and
//!   re-hashes it against the digest it was planned for; a chunk no pack
//!   holds is an error rather than a silent gap.
//! * **Manifests are fail-closed**, as on the v1 path: a manifest is written
//!   only after its bytes reproduce the identity it is addressed by, a pull
//!   persists it only after that check, and `StoreBackend::put_manifest`
//!   refuses one whose chunks are still absent. `push_manifest` records the
//!   derivation-index entry *after* the manifest lands, so a half-finished
//!   push cannot advertise a derivation whose manifest is missing.
//!
//! `pull_chunks` needs a repository that can answer a plan (`fs:` or an HTTP
//! endpoint); `push_*` works on every backend, `s3:` included.
//!
//! # The wire half: `LegacyServer`
//!
//! The adapter above moves bytes for code that calls [`RemoteTransport`] in
//! process. An *old client process* still speaks the REST protocol over the
//! network, so [`LegacyServer`] is the same ring answering that protocol over
//! HTTP/1.1 (which is what [`crate::remote::Remote`] and every older avm-pkg
//! speaks):
//!
//! ```text
//! HEAD/PUT/GET /chunks/<hex>        read-through: plan + Range through the ring
//! POST /chunks/missing              (a miss fills the owning region)
//! HEAD/PUT/GET /manifests/<hex>     write-through: the origin, which holds
//! PUT/GET /derivations/<hex>        every manifest and index entry
//! POST /derivations/lookup
//! ```
//!
//! Reads are read-through: a chunk GET plans against the origin and reads the
//! range through the regions, so the first pull fills the owner and the next
//! one is a region hit — exactly what a `http2:` client of
//! [`crate::serve::RegionalServer`] gets. Writes are write-through to the
//! origin, because a region is a cache of what the origin holds: chunk PUTs
//! are **spooled** (the v1 protocol has no batch write, and one pack per chunk
//! would make every four-byte chunk an object) and written as one immutable
//! pack when the spool reaches [`FLUSH_CHUNKS`]/[`FLUSH_BYTES`] or when a
//! manifest is pushed — which is the moment a v1 push becomes complete, so an
//! acknowledged push cannot lose the chunks its manifest names. A push that
//! stops before its manifest may leave spooled chunks behind; the client's
//! missing-only retry finds them spooled (they are not reported missing) or
//! re-sends them after a restart, and a repeated PUT of a chunk already in a
//! pack is a `201` no-op.

use std::collections::HashSet;
use std::net::{SocketAddr, TcpListener};
use std::sync::{Arc, Mutex};

use bytes::Bytes;
use http::{Request, Response, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;

use crate::backend::{RemoteTransport, StoreBackend};
use crate::engine::{hex, unhex, Digest, Manifest};
use crate::pack::{PackHash, PackWriter};
use crate::pack_repo::PackRepo;
use crate::regional::RegionalProxy;
use crate::serve::{asked_hashes, authorized, unauthorized, Reply, ServerStats};
use crate::CasError;

/// Chunks a v1 push may spool before they are written to a pack.
const FLUSH_CHUNKS: usize = 64;
/// The same bound in bytes, so a few large chunks do not wait for 64.
const FLUSH_BYTES: usize = 8 * 1024 * 1024;

/// The legacy v1 sync paths, reading and writing through a pack repository.
pub struct LegacyAdapter {
    repo: PackRepo,
}

impl LegacyAdapter {
    pub fn new(repo: PackRepo) -> LegacyAdapter {
        LegacyAdapter { repo }
    }

    /// A `fs:`/`http:`/`http2:`/`h3:`/`s3:` pack repository by locator.
    pub fn open(spec: &str) -> Result<LegacyAdapter, CasError> {
        Ok(LegacyAdapter::new(PackRepo::open(spec)?))
    }

    pub fn repo(&self) -> &PackRepo {
        &self.repo
    }

    /// [`RemoteTransport::push_chunks`], plus the id of the pack it wrote (or
    /// `None` when nothing travelled). The trait only counts because the v1
    /// protocol has no pack ids to report; the CLI does report one.
    pub async fn push_chunks_reporting<S: StoreBackend + Sync>(
        &self,
        store: &S,
        ids: &[Digest],
    ) -> Result<(usize, Option<PackHash>), CasError> {
        let missing = self.repo.lookup(ids).await?.missing;
        let mut seen: HashSet<Digest> = HashSet::new();
        let mut writer = PackWriter::new();
        let mut carried = 0usize;
        for id in missing {
            if !seen.insert(id) {
                continue;
            }
            let raw = store.get_chunk(&id)?;
            if *blake3::hash(&raw).as_bytes() != id {
                return Err(CasError::Corrupt(format!(
                    "local chunk {} does not hash to its id",
                    hex(&id)
                )));
            }
            writer.add(&raw);
            carried += 1;
        }
        if carried == 0 {
            return Ok((0, None));
        }
        let pack = self.repo.put_pack(&writer.finish(None)).await?;
        Ok((carried, Some(pack)))
    }
}

impl RemoteTransport for LegacyAdapter {
    async fn has_chunk(&self, id: &Digest) -> Result<bool, CasError> {
        Ok(self.repo.lookup(std::slice::from_ref(id)).await?.missing.is_empty())
    }

    async fn missing_chunks(&self, ids: &[Digest]) -> Result<Vec<Digest>, CasError> {
        Ok(self.repo.lookup(ids).await?.missing)
    }

    /// Upload the chunks no pack holds, as one L0 pack.
    ///
    /// The repository decides what is missing (its packs are the index), and
    /// nothing is read out of `store` for a chunk it already holds. A chunk
    /// the local store returns that does not hash to its id is refused here:
    /// the pack would be named by its own bytes, so a corrupt chunk would
    /// otherwise travel under a name that vouches for it.
    async fn push_chunks<S: StoreBackend + Sync>(
        &self,
        store: &S,
        ids: &[Digest],
    ) -> Result<usize, CasError> {
        let (carried, _) = self.push_chunks_reporting(store, ids).await?;
        Ok(carried)
    }

    /// Download the chunks `store` lacks, in request order, in one batch
    /// insert per call.
    async fn pull_chunks<S: StoreBackend + Sync>(
        &self,
        store: &S,
        ids: &[Digest],
    ) -> Result<usize, CasError> {
        let mut seen: HashSet<Digest> = HashSet::new();
        let want: Vec<Digest> = ids
            .iter()
            .copied()
            .filter(|id| !store.has_chunk(id) && seen.insert(*id))
            .collect();
        if want.is_empty() {
            return Ok(0);
        }
        let (chunks, missing) = self.repo.fetch_planned(&want).await?;
        if let Some(id) = missing.first() {
            // The same refusal the v1 client makes when a chunk vanishes
            // between the lookup and the fetch: a half servable request is an
            // error, not a smaller success.
            return Err(CasError::Remote(format!(
                "chunk {} is in no pack",
                hex(id)
            )));
        }
        let mut raws = Vec::with_capacity(want.len());
        for id in &want {
            let raw = chunks
                .get(id)
                .cloned()
                .ok_or_else(|| CasError::Remote(format!("chunk {} was not fetched", hex(id))))?;
            raws.push(raw);
        }
        Ok(store.put_chunks(raws)?.len())
    }

    async fn push_manifest<S: StoreBackend + Sync>(
        &self,
        store: &S,
        id: &Digest,
    ) -> Result<(), CasError> {
        let manifest = store.get_manifest(id)?;
        self.repo.put_manifest(id, &manifest.to_bytes()).await?;
        // The index entry follows the manifest: a push that stopped here
        // would have an unreachable manifest rather than a dangling entry.
        if let Some(drv) = manifest.drv_hash {
            self.repo.put_derivation(&drv, id).await?;
        }
        Ok(())
    }

    async fn fetch_manifest(&self, id: &Digest) -> Result<Manifest, CasError> {
        let bytes = self.repo.get_manifest(id).await?;
        let manifest = Manifest::from_bytes(&bytes)
            .map_err(|e| CasError::Remote(format!("pack manifest {} undecodable: {e}", hex(id))))?;
        if manifest.identity_digest() != *id {
            return Err(CasError::Corrupt(format!(
                "pack manifest {} has identity {}",
                hex(id),
                hex(&manifest.identity_digest())
            )));
        }
        Ok(manifest)
    }

    async fn pull_manifest<S: StoreBackend + Sync>(
        &self,
        store: &S,
        id: &Digest,
    ) -> Result<(), CasError> {
        let manifest = self.fetch_manifest(id).await?;
        store.put_manifest(&manifest)?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// The wire front: the v1 REST protocol over HTTP/1.1, answered by the ring.
// ---------------------------------------------------------------------------

/// The v1 REST protocol served from a [`RegionalProxy`].
///
/// `bind` takes the proxy rather than a repository: reads must go through the
/// ring (that is what makes a repeated pull a region hit), and writes go to
/// the proxy's origin, the one repository every region is a cache of.
pub struct LegacyServer {
    listener: TcpListener,
    front: Arc<LegacyFront>,
    /// Connections accepted and still open, counted the way the h2 front
    /// counts them so one status line can report both.
    stats: Arc<ServerStats>,
}

struct LegacyFront {
    proxy: Arc<RegionalProxy>,
    /// Chunks acknowledged by `PUT /chunks/<hex>` and not yet in a pack.
    pending: Mutex<Pending>,
    /// The bearer token every request must carry; `None` leaves the front
    /// open, as the v1 front was before authentication existed.
    token: Option<String>,
}

/// The spool between a chunk PUT and the pack it lands in.
///
/// The v1 protocol writes one chunk per request, so without a spool a push
/// would be one pack per chunk. `ids` is the spool's own index: a chunk
/// already spooled is a repeated PUT (`201`, no-op), and the missing-chunk
/// probe must not report it as absent while it is here.
#[derive(Default)]
struct Pending {
    chunks: Vec<(Digest, Vec<u8>)>,
    bytes: usize,
}

impl Pending {
    fn holds(&self, id: &Digest) -> bool {
        self.chunks.iter().any(|(held, _)| held == id)
    }

    fn get(&self, id: &Digest) -> Option<&[u8]> {
        self.chunks
            .iter()
            .find(|(held, _)| held == id)
            .map(|(_, raw)| raw.as_slice())
    }
}

impl LegacyServer {
    /// Binds `listen` (a `host:port`; port `0` picks one) and returns the
    /// server with the address it actually bound.
    pub fn bind(
        listen: &str,
        proxy: Arc<RegionalProxy>,
    ) -> Result<(LegacyServer, SocketAddr), CasError> {
        let addr: SocketAddr = listen
            .parse()
            .map_err(|e| CasError::Remote(format!("listen address `{listen}`: {e}")))?;
        let listener = TcpListener::bind(addr)?;
        // `serve` hands the socket to tokio, which needs it non-blocking.
        listener.set_nonblocking(true)?;
        let local = listener.local_addr()?;
        Ok((
            LegacyServer {
                listener,
                front: Arc::new(LegacyFront {
                    proxy,
                    pending: Mutex::new(Pending::default()),
                    token: None,
                }),
                stats: Arc::new(ServerStats::default()),
            },
            local,
        ))
    }

    /// Closes the front: every request must then carry
    /// `Authorization: Bearer <token>`, exactly as on the pack front, so one
    /// credential covers both protocols served by `avm-pkg serve`.
    pub fn require_token(&mut self, token: impl Into<String>) {
        // The front is shared with the serving tasks, but they only start in
        // `serve`, which consumes the server — so this is the only owner of
        // the `Arc` here.
        let front = Arc::get_mut(&mut self.front)
            .expect("the front is configured before it is served");
        front.token = Some(token.into());
    }

    /// The connection counters, shared with the caller before [`Self::serve`]
    /// consumes the server — `avm-pkg serve` prints them with the pack
    /// front's so both protocols are visible in one line.
    pub fn stats(&self) -> Arc<ServerStats> {
        self.stats.clone()
    }

    pub fn local_addr(&self) -> Result<SocketAddr, CasError> {
        Ok(self.listener.local_addr()?)
    }

    /// Accepts connections until the process ends.
    pub async fn serve(self) -> Result<(), CasError> {
        let listener = tokio::net::TcpListener::from_std(self.listener)?;
        loop {
            let (stream, _) = listener.accept().await?;
            let front = self.front.clone();
            let counted = self.stats.connection();
            tokio::spawn(async move {
                let _counted = counted;
                let service = service_fn(move |request| {
                    let front = front.clone();
                    async move { Ok::<_, std::convert::Infallible>(front.respond(request).await) }
                });
                if let Err(error) = http1::Builder::new()
                    .serve_connection(TokioIo::new(stream), service)
                    .await
                {
                    eprintln!("avm v1: connection ended: {error}");
                }
            });
        }
    }
}

impl LegacyFront {
    async fn respond(&self, request: Request<Incoming>) -> Response<Full<Bytes>> {
        let started = std::time::Instant::now();
        let (parts, body) = request.into_parts();
        let authorization = parts
            .headers
            .get("authorization")
            .and_then(|value| value.to_str().ok());
        let zstd = parts
            .headers
            .get("content-encoding")
            .and_then(|value| value.to_str().ok())
            .map(|value| value.eq_ignore_ascii_case("zstd"))
            .unwrap_or(false);
        let method = parts.method.as_str().to_string();
        let path = parts.uri.path().trim_start_matches('/').to_string();
        let reply = if !authorized(self.token.as_deref(), authorization) {
            unauthorized()
        } else {
            match body.collect().await {
                Ok(collected) => self.route(&method, &path, zstd, collected.to_bytes().to_vec()).await,
                Err(error) => Reply::text(400, format!("request body: {error}")),
            }
        };
        // One line per request, the same shape the pack front logs, so a v1
        // client's traffic is visible where it is answered.
        eprintln!(
            "avm v1: {method} /{path} {} {}B {}ms",
            reply.status,
            reply.body.len(),
            started.elapsed().as_millis()
        );
        into_response(reply)
    }

    async fn route(&self, method: &str, path: &str, zstd: bool, body: Vec<u8>) -> Reply {
        let mut segments = path.split('/');
        let kind = segments.next().unwrap_or_default();
        let name = segments.next().unwrap_or_default();
        match (method, kind, name) {
            ("POST", "chunks", "missing") => self.missing_chunks(&body).await,
            ("PUT", "chunks", id) if !id.is_empty() => self.put_chunk(id, zstd, &body).await,
            ("GET", "chunks", id) if !id.is_empty() => self.get_chunk(id).await,
            ("HEAD", "chunks", id) if !id.is_empty() => self.has_chunk(id).await,
            ("PUT", "manifests", id) if !id.is_empty() => self.put_manifest(id, &body).await,
            ("GET", "manifests", id) if !id.is_empty() => self.get_manifest(id).await,
            ("HEAD", "manifests", id) if !id.is_empty() => self.has_manifest(id).await,
            ("PUT", "derivations", id) if !id.is_empty() => self.put_derivation(id, &body).await,
            ("GET", "derivations", id) if !id.is_empty() => self.get_derivation(id).await,
            ("POST", "derivations", "lookup") => self.lookup_derivations(&body).await,
            _ => Reply::text(
                404,
                format!("{method} /{path}: the v1 front serves chunks, manifests and derivations"),
            ),
        }
    }

    /// Which of `hashes` no pack holds — including the spool, so a chunk that
    /// was acknowledged but not yet packed is not requested again.
    async fn missing_chunks(&self, body: &[u8]) -> Reply {
        let hashes = match asked_hashes(body) {
            Ok(hashes) => hashes,
            Err(why) => return Reply::text(400, format!("bad request: {why}")),
        };
        let missing = match self.proxy.lookup(&hashes).await {
            Ok(lookup) => lookup.missing,
            Err(error) => return Reply::text(500, error.to_string()),
        };
        let pending = self.pending.lock().unwrap();
        let missing: Vec<String> = missing
            .iter()
            .filter(|id| !pending.holds(id))
            .map(|id| hex(id))
            .collect();
        Reply::json(200, serde_json::json!({ "missing": missing }))
    }

    async fn put_chunk(&self, hex_id: &str, zstd: bool, body: &[u8]) -> Reply {
        let id = match unhex(hex_id) {
            Ok(id) => id,
            Err(why) => return Reply::text(400, format!("bad chunk id: {why}")),
        };
        let raw = match decode_body(body, zstd) {
            Ok(raw) => raw,
            Err(error) => return Reply::text(400, error.to_string()),
        };
        // The name is the digest of the *decoded* plaintext, as on the v1
        // path: a wire codec cannot launder a chunk into a different id.
        if *blake3::hash(&raw).as_bytes() != id {
            return Reply::text(409, format!("chunk {hex_id}: body does not hash to its id"));
        }
        if self.pending.lock().unwrap().holds(&id) {
            return Reply::text(201, "stored");
        }
        // A chunk already in a pack is not spooled again: immutable objects
        // make a repeated PUT a no-op.
        match self.proxy.lookup(std::slice::from_ref(&id)).await {
            Ok(lookup) if lookup.missing.is_empty() => return Reply::text(201, "stored"),
            Ok(_) => {}
            Err(error) => return Reply::text(500, error.to_string()),
        }
        let flush = {
            let mut pending = self.pending.lock().unwrap();
            pending.bytes += raw.len();
            pending.chunks.push((id, raw));
            pending.chunks.len() >= FLUSH_CHUNKS || pending.bytes >= FLUSH_BYTES
        };
        if flush {
            if let Err(error) = self.flush().await {
                return Reply::text(500, error.to_string());
            }
        }
        Reply::text(201, "stored")
    }

    /// A chunk from the spool, or read through the ring (which fills the
    /// owning region from the origin on a miss).
    async fn get_chunk(&self, hex_id: &str) -> Reply {
        let id = match unhex(hex_id) {
            Ok(id) => id,
            Err(why) => return Reply::text(400, format!("bad chunk id: {why}")),
        };
        if let Some(raw) = self.pending.lock().unwrap().get(&id) {
            return Reply::binary(200, raw.to_vec());
        }
        match self.proxy.fetch_planned(std::slice::from_ref(&id)).await {
            Ok((chunks, _)) => match chunks.get(&id) {
                Some(raw) => Reply::binary(200, raw.clone()),
                None => Reply::text(404, format!("chunk {hex_id}: not in any pack")),
            },
            Err(CasError::NotFound(_)) => Reply::text(404, format!("chunk {hex_id}: not found")),
            Err(error) => Reply::text(500, error.to_string()),
        }
    }

    async fn has_chunk(&self, hex_id: &str) -> Reply {
        let id = match unhex(hex_id) {
            Ok(id) => id,
            Err(why) => return Reply::text(400, format!("bad chunk id: {why}")),
        };
        if self.pending.lock().unwrap().holds(&id) {
            return Reply::text(200, "");
        }
        match self.proxy.lookup(std::slice::from_ref(&id)).await {
            Ok(lookup) if lookup.missing.is_empty() => Reply::text(200, ""),
            Ok(_) => Reply::text(404, ""),
            Err(error) => Reply::text(500, error.to_string()),
        }
    }

    /// The manifest is the point at which a v1 push is complete, so the spool
    /// is written first: the manifest may only land naming chunks the origin
    /// now holds.
    async fn put_manifest(&self, hex_id: &str, body: &[u8]) -> Reply {
        let id = match unhex(hex_id) {
            Ok(id) => id,
            Err(why) => return Reply::text(400, format!("bad manifest id: {why}")),
        };
        if let Err(error) = self.flush().await {
            return Reply::text(500, error.to_string());
        }
        match self.proxy.origin().put_manifest(&id, body).await {
            Ok(()) => Reply::text(201, "stored"),
            Err(CasError::Corrupt(why)) => Reply::text(409, why),
            Err(error) => Reply::text(500, error.to_string()),
        }
    }

    async fn get_manifest(&self, hex_id: &str) -> Reply {
        let id = match unhex(hex_id) {
            Ok(id) => id,
            Err(why) => return Reply::text(400, format!("bad manifest id: {why}")),
        };
        match self.proxy.origin().get_manifest(&id).await {
            Ok(bytes) => Reply::binary(200, bytes),
            Err(CasError::NotFound(_)) => Reply::text(404, format!("manifest {hex_id}: not found")),
            Err(error) => Reply::text(500, error.to_string()),
        }
    }

    async fn has_manifest(&self, hex_id: &str) -> Reply {
        let id = match unhex(hex_id) {
            Ok(id) => id,
            Err(why) => return Reply::text(400, format!("bad manifest id: {why}")),
        };
        match self.proxy.origin().get_manifest(&id).await {
            Ok(_) => Reply::text(200, ""),
            Err(CasError::NotFound(_)) => Reply::text(404, ""),
            Err(error) => Reply::text(500, error.to_string()),
        }
    }

    async fn put_derivation(&self, hex_drv: &str, body: &[u8]) -> Reply {
        let drv = match unhex(hex_drv) {
            Ok(drv) => drv,
            Err(why) => return Reply::text(400, format!("bad derivation id: {why}")),
        };
        let manifest = match unhex(String::from_utf8_lossy(body).trim()) {
            Ok(manifest) => manifest,
            Err(why) => return Reply::text(400, format!("bad manifest id: {why}")),
        };
        match self.proxy.origin().put_derivation(&drv, &manifest).await {
            Ok(()) => Reply::text(201, "recorded"),
            Err(error) => Reply::text(500, error.to_string()),
        }
    }

    async fn get_derivation(&self, hex_drv: &str) -> Reply {
        let drv = match unhex(hex_drv) {
            Ok(drv) => drv,
            Err(why) => return Reply::text(400, format!("bad derivation id: {why}")),
        };
        match self.proxy.origin().lookup_derivations(&[drv]).await {
            Ok(found) => match found.get(&drv).copied().flatten() {
                Some(manifest) => Reply::text(200, hex(&manifest)),
                None => Reply::text(404, format!("derivation {hex_drv}: not found")),
            },
            Err(error) => Reply::text(500, error.to_string()),
        }
    }

    async fn lookup_derivations(&self, body: &[u8]) -> Reply {
        let value: serde_json::Value = match serde_json::from_slice(body) {
            Ok(value) => value,
            Err(error) => return Reply::text(400, format!("request body is not JSON: {error}")),
        };
        let Some(drvs) = value.get("derivations").and_then(|value| value.as_array()) else {
            return Reply::text(400, "request has no `derivations` array");
        };
        let mut wanted = Vec::with_capacity(drvs.len());
        for drv in drvs {
            match drv.as_str().and_then(|text| unhex(text).ok()) {
                Some(drv) => wanted.push(drv),
                None => return Reply::text(400, "a derivation id is not 64 hex chars"),
            }
        }
        match self.proxy.origin().lookup_derivations(&wanted).await {
            Ok(found) => {
                let mut manifests = serde_json::Map::new();
                for drv in &wanted {
                    let entry = match found.get(drv).copied().flatten() {
                        Some(manifest) => serde_json::Value::String(hex(&manifest)),
                        None => serde_json::Value::Null,
                    };
                    manifests.insert(hex(drv), entry);
                }
                Reply::json(
                    200,
                    serde_json::json!({ "manifests": serde_json::Value::Object(manifests) }),
                )
            }
            Err(error) => Reply::text(500, error.to_string()),
        }
    }

    /// Writes the spool as one immutable pack in the origin.
    ///
    /// On failure the chunks go back into the spool: the 201s this front has
    /// already sent describe chunks it owes, so a retried push must find them
    /// spooled rather than be acknowledged twice for the same bytes.
    async fn flush(&self) -> Result<(), CasError> {
        let chunks = {
            let mut pending = self.pending.lock().unwrap();
            if pending.chunks.is_empty() {
                return Ok(());
            }
            std::mem::take(&mut pending.chunks)
        };
        let mut writer = PackWriter::new();
        for (_, raw) in &chunks {
            writer.add(raw);
        }
        match self.proxy.origin().put_pack(&writer.finish(None)).await {
            Ok(_) => {
                let mut pending = self.pending.lock().unwrap();
                pending.bytes = 0;
                Ok(())
            }
            Err(error) => {
                let mut pending = self.pending.lock().unwrap();
                pending.chunks.extend(chunks);
                Err(error)
            }
        }
    }
}

/// A v1 chunk body: zstd when the client said so, raw otherwise.
fn decode_body(body: &[u8], zstd: bool) -> Result<Vec<u8>, CasError> {
    if !zstd {
        return Ok(body.to_vec());
    }
    zstd::stream::decode_all(body)
        .map_err(|e| CasError::Remote(format!("zstd body undecodable: {e}")))
}

fn into_response(reply: Reply) -> Response<Full<Bytes>> {
    let status = StatusCode::from_u16(reply.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let mut builder = Response::builder().status(status);
    for (name, value) in reply.headers {
        builder = builder.header(name, value);
    }
    builder
        .body(Full::new(Bytes::from(reply.body)))
        .unwrap_or_else(|_| {
            let mut response = Response::new(Full::new(Bytes::new()));
            *response.status_mut() = StatusCode::INTERNAL_SERVER_ERROR;
            response
        })
}
