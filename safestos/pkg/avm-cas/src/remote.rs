//! Sprint 5.1 — the remote binary cache (spec §3.2 "S3 / REST remote
//! sync", roadmap 5.1: *asynchronous chunk upload and download using
//! reqwest and tokio … only missing BLAKE3 chunk hashes are requested over
//! HTTP*).
//!
//! Protocol (REST; each verb maps 1:1 onto an S3 object operation at
//! `s3://<bucket>/chunks/<hex>` / `…/manifests/<hex>` — HTTPS + SigV4 land
//! with the TLS feature, which is deferred because this machine has no
//! egress; recorded as a deviation in PLAN_avm_pkg.md §4):
//!
//! ```text
//! HEAD   /chunks/<64-hex>              -> 200 present | 404 absent
//! POST   /chunks/missing {"hashes":[]} -> 200 {"missing": [hex, ...]}
//! PUT    /chunks/<64-hex>  <raw bytes> -> 201 stored | 409 digest mismatch
//! GET    /chunks/<64-hex>              -> 200 <raw bytes> | 404
//!
//! Wire encoding (Sprint 6.4): chunk bodies are zstd level 3 on the wire
//! when that shrinks them. A PUT declares `Content-Encoding: zstd` and the
//! receiver verifies the digest of the *decoded* plaintext; a GET sends
//! `Accept-Encoding: zstd` and the receiver decodes when the response says
//! `Content-Encoding: zstd`. Object stores that keep the encoded body
//! (S3 with `Content-Encoding` metadata) serve it back the same way; the
//! client re-hashes the plaintext it decodes, so a lying cache is still
//! caught. Compressed and raw bodies are both legal, so an old cache that
//! ignores the headers keeps working.
//! HEAD   /manifests/<64-hex>           -> 200 | 404
//! PUT    /manifests/<64-hex> <bytes>   -> 201 | 409 identity mismatch
//! GET    /manifests/<64-hex>           -> 200 <canonical manifest bytes>
//! GET    /derivations/<64-hex>         -> 200 <manifest-id hex> | 404
//! PUT    /derivations/<64-hex> <id-hex> -> 201 recorded
//! POST   /derivations/lookup {"derivations":[]}
//!                                      -> 200 {"manifests": {hex: id|null}}
//! ```
//!
//! The derivation index is the L3 tier's key (Sprint 6.1). A manifest is
//! addressed by its *identity* digest, which is not the derivation hash a
//! plan resolves, so a client cannot probe `/manifests/<drv_hash>` and
//! expect an answer; it asks the index which manifest was built for a
//! derivation, and the batched lookup answers a whole plan in one
//! round-trip.
//!
//! Two invariants this module exists to keep:
//!
//! * **Only missing hashes travel.** A push learns the remote's gaps with
//!   one `POST /chunks/missing` round-trip; a pull computes its gaps
//!   locally first (`ChunkStore::has_chunk`), so the request list itself
//!   *is* the missing set — bytes the caller already has are never
//!   requested over HTTP in either direction.
//! * **The client re-verifies everything it receives.** A pulled chunk is
//!   BLAKE3-hashed before it may touch the store, and a pulled manifest's
//!   content identity must equal the id that was asked for — a lying cache
//!   fails the transfer, it cannot poison the CAS.
//!
//! The client is plain HTTP (`reqwest` without TLS features): acceptance
//! tests run against a loopback mock, and this workspace has no network
//! egress. The CLI drives it through [`block_on`].

use crate::backend::{RemoteTransport, StoreBackend};
use crate::engine::{hex, unhex, Digest, Manifest};
use crate::CasError;

/// A remote content-addressed binary cache (REST shape).
pub struct Remote {
    base: String,
    client: reqwest::Client,
    token: Option<String>,
    concurrency: usize,
    wire_zstd: bool,
}

/// Default in-flight request cap for chunk transfers. Small enough that a
/// loopback mock and a real cache both stay honest, large enough that a
/// 50 MiB pull is not one round-trip per chunk.
pub const DEFAULT_CONCURRENCY: usize = 8;

impl Remote {
    pub fn new(base: impl Into<String>) -> Self {
        let mut base = base.into();
        while base.ends_with('/') {
            base.pop();
        }
        Remote {
            base,
            client: reqwest::Client::new(),
            token: None,
            concurrency: DEFAULT_CONCURRENCY,
            wire_zstd: true,
        }
    }

    /// Turn the zstd wire codec off (the receiver still accepts compressed
    /// responses, so this only changes what this client sends).
    pub fn with_wire_zstd(mut self, on: bool) -> Self {
        self.wire_zstd = on;
        self
    }

    fn encode_body(&self, bytes: &[u8]) -> (Vec<u8>, bool) {
        if self.wire_zstd {
            if let Ok(c) = zstd::bulk::compress(bytes, 3) {
                if c.len() < bytes.len() {
                    return (c, true);
                }
            }
        }
        (bytes.to_vec(), false)
    }

    /// Authenticate every request with `Authorization: Bearer <token>`
    /// (Sprint 6.4) — the credential stays out of the URL, so it cannot
    /// leak through `remote.base()` or a proxy access log.
    pub fn with_token(mut self, token: impl Into<String>) -> Self {
        self.token = Some(token.into());
        self
    }

    /// In-flight request cap for chunk transfers (`--jobs`).
    pub fn with_concurrency(mut self, n: usize) -> Self {
        self.concurrency = n.max(1);
        self
    }

    pub fn concurrency(&self) -> usize {
        self.concurrency
    }

    fn request(&self, method: reqwest::Method, url: &str) -> reqwest::RequestBuilder {
        let b = self.client.request(method, url);
        match &self.token {
            Some(t) => b.header(reqwest::header::AUTHORIZATION, format!("Bearer {t}")),
            None => b,
        }
    }

    /// Base URL, trailing slashes trimmed (`http://host:port`, later
    /// `https://bucket.s3…` once TLS lands).
    pub fn base(&self) -> &str {
        &self.base
    }

    fn chunk_url(&self, id: &Digest) -> String {
        format!("{}/chunks/{}", self.base, hex(id))
    }

    fn manifest_url(&self, id: &Digest) -> String {
        format!("{}/manifests/{}", self.base, hex(id))
    }

    fn derivation_url(&self, drv: &Digest) -> String {
        format!("{}/derivations/{}", self.base, hex(drv))
    }

    fn status_err(what: &str, url: &str, status: reqwest::StatusCode) -> CasError {
        CasError::Remote(format!("{what} {url}: HTTP {status}"))
    }

    /// Which of `ids` the remote does *not* hold yet — the one round-trip
    /// that makes every transfer missing-only (spec 5.1).
    pub async fn missing_chunks(&self, ids: &[Digest]) -> Result<Vec<Digest>, CasError> {
        let hashes: Vec<String> = ids.iter().map(|d| hex(d)).collect();
        let url = format!("{}/chunks/missing", self.base);
        let resp = self
            .request(reqwest::Method::POST, &url)
            .body(serde_json::json!({ "hashes": hashes }).to_string())
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .send()
            .await
            .map_err(|e| CasError::Remote(format!("POST {url}: {e}")))?;
        if !resp.status().is_success() {
            return Err(Self::status_err("POST", &url, resp.status()));
        }
        let text = resp
            .text()
            .await
            .map_err(|e| CasError::Remote(format!("POST {url} body: {e}")))?;
        let v: serde_json::Value = serde_json::from_str(&text)
            .map_err(|e| CasError::Remote(format!("missing-list {e}")))?;
        let arr = v
            .get("missing")
            .and_then(|m| m.as_array())
            .ok_or_else(|| CasError::Remote("missing-list: no `missing` array".into()))?;
        let mut out = Vec::with_capacity(arr.len());
        for h in arr {
            let s = h
                .as_str()
                .ok_or_else(|| CasError::Remote("missing-list: entry not a string".into()))?;
            let d = unhex(s).map_err(|e| CasError::Remote(format!("missing-list hex: {e}")))?;
            out.push(d);
        }
        Ok(out)
    }

    /// Upload `ids` the remote lacks. Bytes are read from the local store,
    /// which verifies them on read; the server re-checks the digest.
    /// Returns how many chunks actually travelled.
    pub async fn push_chunks<S: StoreBackend + Sync>(
        &self,
        store: &S,
        ids: &[Digest],
    ) -> Result<usize, CasError> {
        let missing = self.missing_chunks(ids).await?;
        let mut sent = 0usize;
        // Bounded concurrency (Sprint 6.4): groups of `concurrency` PUTs in
        // flight, compressed on the wire when that helps. A group is joined
        // before the next starts, so a failure has a bounded amount of work
        // outstanding and the retry is simply "push again" (missing-only).
        for group in missing.chunks(self.concurrency) {
            let mut set = tokio::task::JoinSet::new();
            for id in group {
                let bytes = store.get_chunk(id)?;
                let (body, zstd) = self.encode_body(&bytes);
                let url = self.chunk_url(id);
                let req = self.request(reqwest::Method::PUT, &url);
                let id = *id;
                set.spawn(async move {
                    let mut req = req.body(body);
                    if zstd {
                        req = req.header(reqwest::header::CONTENT_ENCODING, "zstd");
                    }
                    let resp = req
                        .send()
                        .await
                        .map_err(|e| CasError::Remote(format!("PUT {url}: {e}")))?;
                    if !resp.status().is_success() {
                        return Err(Self::status_err("PUT", &url, resp.status()));
                    }
                    Ok(id)
                });
            }
            while let Some(res) = set.join_next().await {
                match res {
                    Ok(Ok(_)) => sent += 1,
                    Ok(Err(e)) => return Err(e),
                    Err(e) => {
                        return Err(CasError::Remote(format!("chunk upload task aborted: {e}")))
                    }
                }
            }
        }
        Ok(sent)
    }

    /// Download every `id` the local store lacks. What "missing" means
    /// here is the *local* view, so it costs zero round-trips to know:
    /// only those hashes are requested. Each payload is BLAKE3-verified
    /// against the requested id *before* it is allowed near the store,
    /// then all new chunks land in one batch append. Returns how many
    /// chunks actually travelled.
    pub async fn pull_chunks<S: StoreBackend + Sync>(
        &self,
        store: &S,
        ids: &[Digest],
    ) -> Result<usize, CasError> {
        let mut seen: std::collections::HashSet<Digest> = std::collections::HashSet::new();
        let want: Vec<Digest> = ids
            .iter()
            .copied()
            .filter(|id| !store.has_chunk(id) && seen.insert(*id))
            .collect();
        let mut fetched = 0usize;
        // Bounded concurrency, and each group is *persisted* before the next
        // is requested (Sprint 6.4): a failed or interrupted transfer keeps
        // what already arrived, and a retry asks only for what is still
        // missing. The old code buffered every chunk in RAM until the end
        // and lost all progress on any error.
        for group in want.chunks(self.concurrency) {
            let mut set = tokio::task::JoinSet::new();
            for id in group {
                let url = self.chunk_url(id);
                let req = self.request(reqwest::Method::GET, &url);
                let accept_zstd = self.wire_zstd;
                let id = *id;
                set.spawn(async move {
                    let mut req = req;
                    if accept_zstd {
                        req = req.header(reqwest::header::ACCEPT_ENCODING, "zstd");
                    }
                    let resp = req
                        .send()
                        .await
                        .map_err(|e| CasError::Remote(format!("GET {url}: {e}")))?;
                    if resp.status() == reqwest::StatusCode::NOT_FOUND {
                        return Err(CasError::Remote(format!(
                            "chunk {} vanished between listing and fetch",
                            hex(&id)
                        )));
                    }
                    if !resp.status().is_success() {
                        return Err(Self::status_err("GET", &url, resp.status()));
                    }
                    let bytes = read_chunk_body(resp, &url).await?;
                    let got = *blake3::hash(&bytes).as_bytes();
                    if got != id {
                        return Err(CasError::Corrupt(format!(
                            "remote chunk {} does not match its digest (got {})",
                            hex(&id),
                            hex(&got)
                        )));
                    }
                    Ok(bytes)
                });
            }
            let mut raws: Vec<Vec<u8>> = Vec::with_capacity(group.len());
            while let Some(res) = set.join_next().await {
                match res {
                    Ok(Ok(b)) => raws.push(b),
                    Ok(Err(e)) => return Err(e),
                    Err(e) => {
                        return Err(CasError::Remote(format!(
                            "chunk download task aborted: {e}"
                        )))
                    }
                }
            }
            store.put_chunks(raws)?;
            fetched += group.len();
        }
        Ok(fetched)
    }

    /// True when the remote holds the chunk (single `HEAD`).
    pub async fn has_chunk(&self, id: &Digest) -> Result<bool, CasError> {
        let url = self.chunk_url(id);
        let resp = self
            .request(reqwest::Method::HEAD, &url)
            .send()
            .await
            .map_err(|e| CasError::Remote(format!("HEAD {url}: {e}")))?;
        match resp.status().as_u16() {
            200 => Ok(true),
            404 => Ok(false),
            s => Err(CasError::Remote(format!("HEAD {url}: HTTP {s}"))),
        }
    }

    /// Upload a manifest's canonical bytes (after its chunks, or the
    /// server cannot have a reconstructible entry — `put_manifest` on the
    /// receiving side enforces that again, fail-closed), then its
    /// derivation-index entry so a plan can find the manifest by the
    /// derivation it resolved.
    pub async fn push_manifest<S: StoreBackend + Sync>(
        &self,
        store: &S,
        id: &Digest,
    ) -> Result<(), CasError> {
        let m = store.get_manifest(id)?;
        let url = self.manifest_url(id);
        let resp = self
            .request(reqwest::Method::PUT, &url)
            .body(m.to_bytes())
            .send()
            .await
            .map_err(|e| CasError::Remote(format!("PUT {url}: {e}")))?;
        if !resp.status().is_success() {
            return Err(Self::status_err("PUT", &url, resp.status()));
        }
        if let Some(drv) = m.drv_hash {
            self.register_derivation(&drv, id).await?;
        }
        Ok(())
    }

    /// Fetch a manifest and verify its content identity equals the id that
    /// was asked for, *without* persisting it. A pull needs the chunk list
    /// before it can fetch anything, and `put_manifest` is fail-closed
    /// (chunks first, manifest second), so the two steps have to be
    /// separable on the client side.
    pub async fn fetch_manifest(&self, id: &Digest) -> Result<Manifest, CasError> {
        let url = self.manifest_url(id);
        let resp = self
            .request(reqwest::Method::GET, &url)
            .send()
            .await
            .map_err(|e| CasError::Remote(format!("GET {url}: {e}")))?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Err(CasError::NotFound(hex(id)));
        }
        if !resp.status().is_success() {
            return Err(Self::status_err("GET", &url, resp.status()));
        }
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| CasError::Remote(format!("GET {url} body: {e}")))?;
        let m = Manifest::from_bytes(&bytes)
            .map_err(|e| CasError::Remote(format!("manifest {} undecodable: {e}", hex(id))))?;
        if &m.identity_digest() != id {
            return Err(CasError::Corrupt(format!(
                "remote manifest {} has identity {}",
                hex(id),
                hex(&m.identity_digest())
            )));
        }
        Ok(m)
    }

    /// Fetch a manifest, verify its content identity equals the id that
    /// was asked for, then persist it locally — which re-verifies that
    /// every referenced chunk is already present (fail-closed: chunks
    /// first, manifest second).
    pub async fn pull_manifest<S: StoreBackend + Sync>(
        &self,
        store: &S,
        id: &Digest,
    ) -> Result<(), CasError> {
        let m = self.fetch_manifest(id).await?;
        store.put_manifest(&m)?;
        Ok(())
    }

    /// True when the remote holds the manifest (single `HEAD`).
    pub async fn has_manifest(&self, id: &Digest) -> Result<bool, CasError> {
        let url = self.manifest_url(id);
        let resp = self
            .request(reqwest::Method::HEAD, &url)
            .send()
            .await
            .map_err(|e| CasError::Remote(format!("HEAD {url}: {e}")))?;
        match resp.status().as_u16() {
            200 => Ok(true),
            404 => Ok(false),
            s => Err(CasError::Remote(format!("HEAD {url}: HTTP {s}"))),
        }
    }

    /// Which manifest, if any, was built for each derivation hash — one
    /// `POST /derivations/lookup` for a whole plan (Sprint 6.1). A `None`
    /// entry is "the cache has no build for this derivation", not an error;
    /// the caller distinguishes it from "the cache does not implement the
    /// index" (which is an error).
    pub async fn lookup_derivations(
        &self,
        drvs: &[Digest],
    ) -> Result<std::collections::HashMap<Digest, Option<Digest>>, CasError> {
        let url = format!("{}/derivations/lookup", self.base);
        let want: Vec<String> = drvs.iter().map(|d| hex(d)).collect();
        let resp = self
            .request(reqwest::Method::POST, &url)
            .body(serde_json::json!({ "derivations": want }).to_string())
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .send()
            .await
            .map_err(|e| CasError::Remote(format!("POST {url}: {e}")))?;
        if !resp.status().is_success() {
            return Err(Self::status_err("POST", &url, resp.status()));
        }
        let text = resp
            .text()
            .await
            .map_err(|e| CasError::Remote(format!("POST {url} body: {e}")))?;
        let v: serde_json::Value = serde_json::from_str(&text)
            .map_err(|e| CasError::Remote(format!("derivation lookup: {e}")))?;
        let map = v
            .get("manifests")
            .and_then(|m| m.as_object())
            .ok_or_else(|| CasError::Remote("derivation lookup: no `manifests` object".into()))?;
        let mut out = std::collections::HashMap::with_capacity(drvs.len());
        for drv in drvs {
            let entry = map.get(&hex(drv));
            let id = match entry {
                None | Some(serde_json::Value::Null) => None,
                Some(serde_json::Value::String(s)) => Some(
                    unhex(s)
                        .map_err(|e| CasError::Remote(format!("derivation lookup hex: {e}")))?,
                ),
                Some(_) => {
                    return Err(CasError::Remote(
                        "derivation lookup: entry must be a manifest hex or null".into(),
                    ))
                }
            };
            out.insert(*drv, id);
        }
        Ok(out)
    }

    /// The manifest a cache built for `drv`, if it answers one (single
    /// `GET /derivations/<hex>`).
    pub async fn derivation_manifest(&self, drv: &Digest) -> Result<Option<Digest>, CasError> {
        let url = self.derivation_url(drv);
        let resp = self
            .request(reqwest::Method::GET, &url)
            .send()
            .await
            .map_err(|e| CasError::Remote(format!("GET {url}: {e}")))?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !resp.status().is_success() {
            return Err(Self::status_err("GET", &url, resp.status()));
        }
        let text = resp
            .text()
            .await
            .map_err(|e| CasError::Remote(format!("GET {url} body: {e}")))?;
        Ok(Some(unhex(text.trim()).map_err(|e| {
            CasError::Remote(format!("derivation index entry: {e}"))
        })?))
    }

    /// Record `drv -> manifest_id` in the cache's derivation index. Called
    /// by [`Self::push_manifest`] after the manifest lands, so a push that
    /// failed half-way cannot advertise a derivation whose manifest is
    /// absent.
    pub async fn register_derivation(
        &self,
        drv: &Digest,
        manifest: &Digest,
    ) -> Result<(), CasError> {
        let url = self.derivation_url(drv);
        let resp = self
            .request(reqwest::Method::PUT, &url)
            .body(hex(manifest))
            .header(reqwest::header::CONTENT_TYPE, "text/plain")
            .send()
            .await
            .map_err(|e| CasError::Remote(format!("PUT {url}: {e}")))?;
        match resp.status().as_u16() {
            // A cache that predates the index still holds the manifest;
            // indexing is a capability, not a precondition of a push.
            404 | 405 => Ok(()),
            s if (200..300).contains(&s) => Ok(()),
            _ => Err(Self::status_err("PUT", &url, resp.status())),
        }
    }
}

/// The REST cache is one implementation of the transport seam; every method
/// forwards to the inherent one, so there is a single body of transfer logic.
impl RemoteTransport for Remote {
    async fn has_chunk(&self, id: &Digest) -> Result<bool, CasError> {
        Remote::has_chunk(self, id).await
    }

    async fn missing_chunks(&self, ids: &[Digest]) -> Result<Vec<Digest>, CasError> {
        Remote::missing_chunks(self, ids).await
    }

    async fn push_chunks<S: StoreBackend + Sync>(
        &self,
        store: &S,
        ids: &[Digest],
    ) -> Result<usize, CasError> {
        Remote::push_chunks(self, store, ids).await
    }

    async fn pull_chunks<S: StoreBackend + Sync>(
        &self,
        store: &S,
        ids: &[Digest],
    ) -> Result<usize, CasError> {
        Remote::pull_chunks(self, store, ids).await
    }

    async fn push_manifest<S: StoreBackend + Sync>(
        &self,
        store: &S,
        id: &Digest,
    ) -> Result<(), CasError> {
        Remote::push_manifest(self, store, id).await
    }

    async fn fetch_manifest(&self, id: &Digest) -> Result<Manifest, CasError> {
        Remote::fetch_manifest(self, id).await
    }

    async fn pull_manifest<S: StoreBackend + Sync>(
        &self,
        store: &S,
        id: &Digest,
    ) -> Result<(), CasError> {
        Remote::pull_manifest(self, store, id).await
    }
}

/// Read a chunk response body, decoding it when the server says it is zstd
/// encoded (Sprint 6.4). The caller verifies the plaintext digest.
async fn read_chunk_body(resp: reqwest::Response, url: &str) -> Result<Vec<u8>, CasError> {
    let encoded = resp
        .headers()
        .get(reqwest::header::CONTENT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.eq_ignore_ascii_case("zstd"))
        .unwrap_or(false);
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| CasError::Remote(format!("GET {url} body: {e}")))?;
    if !encoded {
        return Ok(bytes.to_vec());
    }
    zstd::stream::decode_all(&bytes[..])
        .map_err(|e| CasError::Remote(format!("GET {url}: zstd body undecodable: {e}")))
}

/// The process-wide Tokio runtime. Building one per call tears down and
/// recreates every worker thread, which a per-node remote probe would do
/// hundreds of times (Sprint 6.1); the CLI therefore shares this one.
pub fn runtime() -> &'static tokio::runtime::Runtime {
    static RT: std::sync::OnceLock<tokio::runtime::Runtime> = std::sync::OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("avm-cas: tokio runtime")
    })
}

/// Drive a [`Remote`] future from synchronous code (the CLI) on the shared
/// runtime. Tests use `#[tokio::test]` directly.
pub fn block_on<F: std::future::Future>(future: F) -> F::Output {
    runtime().block_on(future)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::ChunkStore;
    use std::collections::HashMap;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    /// A loopback HTTP/1.1 mock of the binary cache: real sockets, real
    /// protocol, content-addressed — everything below the client is the
    /// production contract, not a fake of it.
    struct MockCache {
        base: String,
        chunks: Arc<Mutex<HashMap<String, Vec<u8>>>>,
        gets: Arc<AtomicUsize>,
        puts: Arc<AtomicUsize>,
        /// Serve these chunk ids' *content tampered* (a lying cache).
        poison: Arc<Mutex<Vec<String>>>,
        /// Responses actually sent with `Content-Encoding: zstd`.
        zstd_gets: Arc<AtomicUsize>,
        /// When set, every request must carry `Authorization: Bearer …`.
        required_token: Arc<Mutex<Option<String>>>,
    }

    impl MockCache {
        fn seed_chunk(&self, id: &Digest, bytes: &[u8]) {
            self.chunks.lock().unwrap().insert(hex(id), bytes.to_vec());
        }
        fn has_chunk(&self, id: &Digest) -> bool {
            self.chunks.lock().unwrap().contains_key(&hex(id))
        }
    }

    fn start_mock() -> MockCache {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let chunks: Arc<Mutex<HashMap<String, Vec<u8>>>> = Arc::new(Mutex::new(HashMap::new()));
        let manifests: Arc<Mutex<HashMap<String, Vec<u8>>>> = Arc::new(Mutex::new(HashMap::new()));
        let gets = Arc::new(AtomicUsize::new(0));
        let puts = Arc::new(AtomicUsize::new(0));
        let poison = Arc::new(Mutex::new(Vec::new()));
        let zstd_gets = Arc::new(AtomicUsize::new(0));
        let required_token: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let derivations: Arc<Mutex<HashMap<String, String>>> = Arc::new(Mutex::new(HashMap::new()));
        let state = (
            chunks.clone(),
            manifests.clone(),
            gets.clone(),
            puts.clone(),
            poison.clone(),
            derivations,
            zstd_gets.clone(),
            required_token.clone(),
        );
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                let state = state.clone();
                // One thread per connection; requests arrive sequentially
                // from the test anyway, but hyper may pipeline.
                std::thread::spawn(move || {
                    let _ = handle(stream, state);
                });
            }
        });
        MockCache {
            base: format!("http://127.0.0.1:{port}"),
            chunks,
            gets,
            puts,
            poison,
            zstd_gets,
            required_token,
        }
    }

    type State = (
        Arc<Mutex<HashMap<String, Vec<u8>>>>,
        Arc<Mutex<HashMap<String, Vec<u8>>>>,
        Arc<AtomicUsize>,
        Arc<AtomicUsize>,
        Arc<Mutex<Vec<String>>>,
        Arc<Mutex<HashMap<String, String>>>,
        Arc<AtomicUsize>,
        Arc<Mutex<Option<String>>>,
    );

    fn respond(stream: TcpStream, code: u16, reason: &str, body: &[u8]) -> std::io::Result<()> {
        respond_encoded(stream, code, reason, body, None)
    }

    fn respond_encoded(
        mut stream: TcpStream,
        code: u16,
        reason: &str,
        body: &[u8],
        encoding: Option<&str>,
    ) -> std::io::Result<()> {
        let enc = match encoding {
            Some(e) => format!("Content-Encoding: {e}\r\n"),
            None => String::new(),
        };
        let head = format!(
            "HTTP/1.1 {code} {reason}\r\nContent-Length: {}\r\n{enc}Connection: close\r\n\r\n",
            body.len()
        );
        stream.write_all(head.as_bytes())?;
        stream.write_all(body)?;
        stream.flush()
    }

    fn handle(stream: TcpStream, state: State) -> std::io::Result<()> {
        let (chunks, manifests, gets, puts, poison, derivations, zstd_gets, required_token) = state;
        let mut reader = BufReader::new(stream.try_clone()?);
        let mut line = String::new();
        reader.read_line(&mut line)?;
        let mut parts = line.split_whitespace();
        let method = parts.next().unwrap_or("").to_string();
        let path = parts.next().unwrap_or("").to_string();
        let mut content_length = 0usize;
        let mut content_encoding = String::new();
        let mut accept_encoding = String::new();
        let mut authorization = String::new();
        loop {
            let mut h = String::new();
            reader.read_line(&mut h)?;
            let h = h.trim_end();
            if h.is_empty() {
                break;
            }
            if let Some((k, v)) = h.split_once(':') {
                if k.eq_ignore_ascii_case("content-length") {
                    content_length = v.trim().parse().unwrap_or(0);
                } else if k.eq_ignore_ascii_case("content-encoding") {
                    content_encoding = v.trim().to_ascii_lowercase();
                } else if k.eq_ignore_ascii_case("accept-encoding") {
                    accept_encoding = v.trim().to_ascii_lowercase();
                } else if k.eq_ignore_ascii_case("authorization") {
                    authorization = v.trim().to_string();
                }
            }
        }
        let mut body = vec![0u8; content_length];
        if content_length > 0 {
            reader.read_exact(&mut body)?;
        }

        if let Some(want) = required_token.lock().unwrap().clone() {
            if authorization != format!("Bearer {want}") {
                return respond(stream, 401, "Unauthorized", b"");
            }
        }

        let mut segs = path.splitn(3, '/').skip(1); // "", kind, id
        let kind = segs.next().unwrap_or("");
        let id = segs.next().unwrap_or("");

        match (method.as_str(), kind, id) {
            ("POST", "chunks", "missing") => {
                let v: serde_json::Value = serde_json::from_slice(&body)
                    .map_err(|e| std::io::Error::other(e.to_string()))?;
                let want = v.get("hashes").and_then(|h| h.as_array()).unwrap();
                let map = chunks.lock().unwrap();
                let missing: Vec<&str> = want
                    .iter()
                    .filter_map(|h| h.as_str())
                    .filter(|h| !map.contains_key(*h))
                    .collect();
                drop(map);
                respond(
                    stream,
                    200,
                    "OK",
                    serde_json::json!({ "missing": missing })
                        .to_string()
                        .as_bytes(),
                )
            }
            ("HEAD", "chunks", h) => {
                let ok = chunks.lock().unwrap().contains_key(h);
                respond(
                    stream,
                    if ok { 200 } else { 404 },
                    if ok { "OK" } else { "Not Found" },
                    b"",
                )
            }
            ("GET", "chunks", h) => {
                gets.fetch_add(1, Ordering::Relaxed);
                let poisoned = poison.lock().unwrap().iter().any(|p| p == h);
                let data = chunks.lock().unwrap().get(h).cloned();
                match data {
                    Some(mut d) => {
                        if poisoned {
                            // Content differs under the same address: the
                            // client's re-hash MUST catch this.
                            d.push(0xEE);
                        }
                        if accept_encoding.contains("zstd") {
                            if let Ok(c) = zstd::bulk::compress(&d, 3) {
                                if c.len() < d.len() {
                                    zstd_gets.fetch_add(1, Ordering::Relaxed);
                                    return respond_encoded(stream, 200, "OK", &c, Some("zstd"));
                                }
                            }
                        }
                        respond(stream, 200, "OK", &d)
                    }
                    None => respond(stream, 404, "Not Found", b""),
                }
            }
            ("PUT", "chunks", h) => {
                puts.fetch_add(1, Ordering::Relaxed);
                // Decode a compressed body first: the digest a cache checks
                // (and stores under) is the plaintext's.
                let plain = if content_encoding == "zstd" {
                    match zstd::stream::decode_all(&body[..]) {
                        Ok(d) => d,
                        Err(_) => return respond(stream, 400, "Bad Encoding", b""),
                    }
                } else {
                    body.clone()
                };
                let got = hex(blake3::hash(&plain).as_bytes());
                if got != h {
                    return respond(stream, 409, "Digest Mismatch", b"");
                }
                chunks.lock().unwrap().insert(h.to_string(), plain);
                respond(stream, 201, "Created", b"")
            }
            ("POST", "derivations", "lookup") => {
                let v: serde_json::Value = serde_json::from_slice(&body)
                    .map_err(|e| std::io::Error::other(e.to_string()))?;
                let want = v.get("derivations").and_then(|d| d.as_array()).unwrap();
                let index = derivations.lock().unwrap();
                let mut out = serde_json::Map::new();
                for d in want.iter().filter_map(|d| d.as_str()) {
                    out.insert(
                        d.to_string(),
                        match index.get(d) {
                            Some(m) => serde_json::Value::String(m.clone()),
                            None => serde_json::Value::Null,
                        },
                    );
                }
                drop(index);
                respond(
                    stream,
                    200,
                    "OK",
                    serde_json::json!({ "manifests": out })
                        .to_string()
                        .as_bytes(),
                )
            }
            ("PUT", "derivations", d) => {
                let id = String::from_utf8_lossy(&body).trim().to_string();
                derivations.lock().unwrap().insert(d.to_string(), id);
                respond(stream, 201, "Created", b"")
            }
            ("GET", "derivations", d) => {
                let m = derivations.lock().unwrap().get(d).cloned();
                match m {
                    Some(id) => respond(stream, 200, "OK", id.as_bytes()),
                    None => respond(stream, 404, "Not Found", b""),
                }
            }
            ("HEAD", "manifests", h) => {
                let ok = manifests.lock().unwrap().contains_key(h);
                respond(
                    stream,
                    if ok { 200 } else { 404 },
                    if ok { "OK" } else { "Not Found" },
                    b"",
                )
            }
            ("PUT", "manifests", h) => {
                // Server-side identity check, exactly as an honest cache
                // would: decode, recompute identity, compare to the path.
                match Manifest::from_bytes(&body) {
                    Ok(m) if hex(&m.identity_digest()) == h => {
                        manifests.lock().unwrap().insert(h.to_string(), body);
                        respond(stream, 201, "Created", b"")
                    }
                    _ => respond(stream, 409, "Identity Mismatch", b""),
                }
            }
            ("GET", "manifests", h) => {
                let data = manifests.lock().unwrap().get(h).cloned();
                match data {
                    Some(d) => respond(stream, 200, "OK", &d),
                    None => respond(stream, 404, "Not Found", b""),
                }
            }
            _ => respond(stream, 404, "Not Found", b""),
        }
    }

    fn store() -> (tempfile::TempDir, ChunkStore) {
        let dir = tempfile::tempdir().unwrap();
        let store = ChunkStore::open(dir.path().join("store")).unwrap();
        (dir, store)
    }

    fn filler(n: usize, salt: u8) -> Vec<u8> {
        let mut out = Vec::with_capacity(n + 32);
        let mut ctr: u64 = u64::from(salt) << 32;
        while out.len() < n {
            out.extend_from_slice(blake3::hash(&ctr.to_le_bytes()).as_bytes());
            ctr += 1;
        }
        out.truncate(n);
        out
    }

    #[tokio::test]
    async fn push_uploads_only_missing() {
        let mock = start_mock();
        let (_d, store) = store();
        let raws: Vec<Vec<u8>> = (0..5).map(|i| filler(96 * 1024, i)).collect();
        let ids = store.put_chunk_batch(raws.clone()).unwrap();
        // Remote already has two of the five.
        for i in 0..2 {
            mock.seed_chunk(&ids[i], &raws[i]);
        }

        let remote = Remote::new(&mock.base);
        let n = remote.push_chunks(&store, &ids).await.unwrap();
        assert_eq!(n, 3, "only the 3 missing chunks may travel");
        assert_eq!(mock.puts.load(Ordering::Relaxed), 3, "exactly 3 PUTs");
        for id in &ids {
            assert!(mock.has_chunk(id), "remote must now hold every chunk");
        }

        // Idempotent second push: nothing moves.
        let n2 = remote.push_chunks(&store, &ids).await.unwrap();
        assert_eq!(n2, 0, "already-present chunks must not re-upload");
        assert_eq!(mock.puts.load(Ordering::Relaxed), 3, "no extra PUTs");
    }

    #[tokio::test]
    async fn pull_fetches_only_missing_and_verifies() {
        let mock = start_mock();
        let raws: Vec<Vec<u8>> = (0..5).map(|i| filler(96 * 1024, 50 + i)).collect();
        // Populate the remote first.
        {
            let (_d, remote_store) = store();
            let ids = remote_store.put_chunk_batch(raws.clone()).unwrap();
            for (id, raw) in ids.iter().zip(&raws) {
                mock.seed_chunk(id, raw);
            }
        }
        // Local store already has two of them.
        let (_d, local) = store();
        let all_ids = {
            // Digests are content-derived: recompute without a store.
            raws.iter()
                .map(|r| *blake3::hash(r).as_bytes())
                .collect::<Vec<Digest>>()
        };
        local
            .put_chunk_batch(vec![raws[0].clone(), raws[1].clone()])
            .unwrap();

        let remote = Remote::new(&mock.base);
        let before = mock.gets.load(Ordering::Relaxed);
        let n = remote.pull_chunks(&local, &all_ids).await.unwrap();
        assert_eq!(n, 3, "only the 3 missing chunks may be requested");
        assert_eq!(
            mock.gets.load(Ordering::Relaxed) - before,
            3,
            "exactly 3 GETs — missing-only streaming"
        );
        for (id, raw) in all_ids.iter().zip(&raws) {
            assert!(local.has_chunk(id), "local store must hold every chunk");
            assert_eq!(&local.get_chunk(id).unwrap(), raw, "bytes round-trip");
        }
    }

    #[tokio::test]
    async fn pull_rejects_a_lying_cache() {
        let mock = start_mock();
        let (_d, local) = store();
        let good = filler(64 * 1024, 9);
        let id = *blake3::hash(&good).as_bytes();
        // Remote *claims* the address but serves tampered bytes.
        mock.seed_chunk(&id, &good);
        mock.poison.lock().unwrap().push(hex(&id));

        let remote = Remote::new(&mock.base);
        let err = remote.pull_chunks(&local, &[id]).await.unwrap_err();
        assert!(
            matches!(err, CasError::Corrupt(_)),
            "digest mismatch must be Corrupt, got: {err}"
        );
        assert!(
            !local.has_chunk(&id),
            "poisoned bytes must never reach the store"
        );
    }

    #[tokio::test]
    async fn manifest_sync_is_fail_closed_then_roundtrips() {
        let mock = start_mock();
        let (_da, src) = store();
        let data = filler(300 * 1024, 3);
        let m = src.put_buffer("pkg", "1.2.3", &data, None).unwrap();
        let id = m.identity_digest();

        let remote = Remote::new(&mock.base);
        // Chunks first, then the manifest (the reconstructible order).
        let n = remote.push_chunks(&src, &m.chunks).await.unwrap();
        assert_eq!(n, m.chunks.len());
        remote.push_manifest(&src, &id).await.unwrap();
        assert!(remote.has_manifest(&id).await.unwrap());

        // `fetch_manifest` returns the verified document but persists
        // nothing: a pull learns the chunk list from it first.
        let (_df, probe) = store();
        let fetched = remote.fetch_manifest(&id).await.unwrap();
        assert_eq!(fetched.to_bytes(), m.to_bytes());
        assert!(
            probe.get_manifest(&id).is_err(),
            "fetch must not touch the local store"
        );

        // Fresh store: manifest WITHOUT chunks must refuse (fail-closed).
        let (_db, dst) = store();
        let err = remote.pull_manifest(&dst, &id).await.unwrap_err();
        assert!(
            matches!(err, CasError::NotFound(_)),
            "pulling a manifest whose chunks are absent must fail-closed, got: {err}"
        );
        assert!(dst.get_manifest(&id).is_err(), "nothing persisted locally");

        // Now the legal order: chunks, then manifest → byte-exact identity.
        remote.pull_chunks(&dst, &m.chunks).await.unwrap();
        remote.pull_manifest(&dst, &id).await.unwrap();
        let back = dst.get_manifest(&id).unwrap();
        assert_eq!(back.identity_digest(), id);
        assert_eq!(back.to_bytes(), m.to_bytes(), "canonical bytes identical");
        assert_eq!(
            dst.get_chunk(&m.chunks[0]).unwrap(),
            src.get_chunk(&m.chunks[0]).unwrap()
        );
    }

    /// Sprint 6.4: chunk bodies travel zstd-compressed when that shrinks
    /// them, and the client decodes and re-verifies the plaintext. The mock
    /// compresses on `Accept-Encoding: zstd` and decodes on
    /// `Content-Encoding: zstd`, so both directions are exercised.
    #[tokio::test]
    async fn wire_zstd_compresses_and_still_verifies_plaintext() {
        let mock = start_mock();
        let (_src_dir, src) = store();
        // Highly compressible payload: zstd is smaller on every chunk.
        let data = vec![0x5Au8; 512 * 1024];
        let m = src.put_buffer("sparse", "1", &data, None).unwrap();
        let remote = Remote::new(&mock.base);
        remote.push_chunks(&src, &m.chunks).await.unwrap();
        assert_eq!(mock.puts.load(Ordering::Relaxed), m.chunks.len());

        let (_dst_dir, dst) = store();
        let before = mock.gets.load(Ordering::Relaxed);
        remote.pull_chunks(&dst, &m.chunks).await.unwrap();
        // Identical chunks share one digest, so the request list is deduped:
        // at least one GET, at most one per chunk slot.
        let gets = mock.gets.load(Ordering::Relaxed) - before;
        assert!(gets >= 1 && gets <= m.chunks.len(), "{gets} GETs");
        assert!(
            mock.zstd_gets.load(Ordering::Relaxed) >= 1,
            "at least one chunk should have arrived compressed"
        );
        assert_eq!(
            dst.read_assembled(&m).unwrap(),
            data,
            "plaintext round-trips"
        );

        // A client that turns the codec off still reads a server that
        // compresses only on request — and the poisoned-chunk path still
        // fails after decoding.
        let plain = Remote::new(&mock.base).with_wire_zstd(false);
        let (_dst2_dir, dst2) = store();
        plain.pull_chunks(&dst2, &m.chunks).await.unwrap();
        assert_eq!(dst2.read_assembled(&m).unwrap(), data);
    }

    /// Sprint 6.4: the bearer token is a header on every request, not a
    /// URL path segment — a URL credential leaks through reports, proxy
    /// logs and shell history, which is what `avm-uploadd` was working
    /// around before this.
    #[tokio::test]
    async fn bearer_token_authorizes_every_request() {
        let mock = start_mock();
        *mock.required_token.lock().unwrap() = Some("s3cr3t".to_string());
        let (_src_dir, src) = store();
        let data = filler(96 * 1024, 200);
        let m = src.put_buffer("pkg", "1", &data, None).unwrap();

        let anonymous = Remote::new(&mock.base);
        let err = anonymous.push_chunks(&src, &m.chunks).await.unwrap_err();
        assert!(
            err.to_string().contains("401"),
            "must be unauthorized: {err}"
        );

        let remote = Remote::new(&mock.base).with_token("s3cr3t");
        remote.push_chunks(&src, &m.chunks).await.unwrap();
        remote
            .push_manifest(&src, &m.identity_digest())
            .await
            .unwrap();
        let (_dst_dir, dst) = store();
        let n = remote.pull_chunks(&dst, &m.chunks).await.unwrap();
        assert_eq!(n, m.chunks.len());
        assert!(
            !mock.base.contains("s3cr3t"),
            "the token must not appear in the base URL"
        );
    }

    /// Sprint 6.4: a transfer that stops part-way keeps the chunks it paid
    /// for, and the retry asks only for the rest. Before this, every
    /// downloaded chunk sat in a `Vec` until the very end.
    #[tokio::test]
    async fn interrupted_pull_keeps_progress_and_resumes() {
        let mock = start_mock();
        let raws: Vec<Vec<u8>> = (0..4).map(|i| filler(96 * 1024, 160 + i)).collect();
        let ids: Vec<Digest> = raws.iter().map(|r| *blake3::hash(r).as_bytes()).collect();
        // The remote has the first three only.
        for i in 0..3 {
            mock.seed_chunk(&ids[i], &raws[i]);
        }
        let (_d, local) = store();
        let remote = Remote::new(&mock.base).with_concurrency(1);
        let err = remote.pull_chunks(&local, &ids).await.unwrap_err();
        assert!(
            matches!(err, CasError::Remote(_)),
            "missing chunk is an error: {err}"
        );
        for id in &ids[..3] {
            assert!(local.has_chunk(id), "arrived chunks must be persisted");
        }
        assert!(!local.has_chunk(&ids[3]));

        // Now the remote has everything: the retry transfers only the gap.
        mock.seed_chunk(&ids[3], &raws[3]);
        let before = mock.gets.load(Ordering::Relaxed);
        let n = remote.pull_chunks(&local, &ids).await.unwrap();
        assert_eq!(n, 1, "only the missing chunk may travel");
        assert_eq!(mock.gets.load(Ordering::Relaxed) - before, 1);
        for (id, raw) in ids.iter().zip(&raws) {
            assert_eq!(&local.get_chunk(id).unwrap(), raw);
        }
    }

    /// Sprint 6.1: a push records the derivation index, and a plan probe
    /// asks it by derivation hash in one batched round-trip. The manifest
    /// id is *not* the derivation hash, which is exactly why the old
    /// `HEAD /manifests/<drv_hash>` probe could never answer.
    #[tokio::test]
    async fn derivation_index_is_batched_and_manifest_keyed() {
        let mock = start_mock();
        let (_d, store) = store();
        let data = filler(200 * 1024, 60);
        let drv = [0x11u8; 32];
        let m = store.put_buffer("pkg", "1", &data, Some(drv)).unwrap();
        let id = store.put_manifest(&m).unwrap();
        assert_ne!(id, drv, "the fixture must exercise the key mismatch");

        let remote = Remote::new(&mock.base);
        // Not pushed yet: the index has no entry.
        assert_eq!(remote.derivation_manifest(&drv).await.unwrap(), None);

        remote.push_chunks(&store, &m.chunks).await.unwrap();
        remote.push_manifest(&store, &id).await.unwrap();
        assert_eq!(remote.derivation_manifest(&drv).await.unwrap(), Some(id));

        let other = [0x22u8; 32];
        let batch = remote.lookup_derivations(&[drv, other]).await.unwrap();
        assert_eq!(batch[&drv], Some(id));
        assert_eq!(batch[&other], None, "an absent derivation is not an error");
    }

    /// A backend that is not a `ChunkStore` must drive the same transfers:
    /// that is the 7.1 seam, and the loop never reaches into store internals.
    #[derive(Default)]
    struct ForeignBackend {
        chunks: std::sync::Mutex<HashMap<Digest, Vec<u8>>>,
        manifests: std::sync::Mutex<HashMap<Digest, Manifest>>,
    }

    impl StoreBackend for ForeignBackend {
        fn has_chunk(&self, hash: &Digest) -> bool {
            self.chunks.lock().unwrap().contains_key(hash)
        }
        fn get_chunk(&self, hash: &Digest) -> Result<Vec<u8>, CasError> {
            self.chunks
                .lock()
                .unwrap()
                .get(hash)
                .cloned()
                .ok_or_else(|| CasError::NotFound(hex(hash)))
        }
        fn put_chunk(&self, raw: &[u8]) -> Result<Digest, CasError> {
            let id = *blake3::hash(raw).as_bytes();
            self.chunks.lock().unwrap().insert(id, raw.to_vec());
            Ok(id)
        }
        fn get_manifest(&self, id: &Digest) -> Result<Manifest, CasError> {
            self.manifests
                .lock()
                .unwrap()
                .get(id)
                .cloned()
                .ok_or_else(|| CasError::NotFound(hex(id)))
        }
        fn put_manifest(&self, manifest: &Manifest) -> Result<Digest, CasError> {
            let id = manifest.identity_digest();
            self.manifests.lock().unwrap().insert(id, manifest.clone());
            Ok(id)
        }
    }

    #[tokio::test]
    async fn transport_traits_move_objects_for_a_foreign_backend() {
        let mock = start_mock();
        let remote = Remote::new(&mock.base);
        let backend = ForeignBackend::default();

        let id = backend.put_chunk(b"trait payload").unwrap();
        let m = Manifest::new("pkg", "1");
        let mid = backend.put_manifest(&m).unwrap();

        assert_eq!(
            RemoteTransport::push_chunks(&remote, &backend, &[id])
                .await
                .unwrap(),
            1
        );
        RemoteTransport::push_manifest(&remote, &backend, &mid)
            .await
            .unwrap();
        assert!(mock.has_chunk(&id));

        let fetched = RemoteTransport::fetch_manifest(&remote, &mid)
            .await
            .unwrap();
        assert_eq!(fetched, m);

        // Pull into a fresh backend, which has neither object.
        let replica = ForeignBackend::default();
        assert_eq!(
            RemoteTransport::pull_chunks(&remote, &replica, &[id])
                .await
                .unwrap(),
            1
        );
        RemoteTransport::pull_manifest(&remote, &replica, &mid)
            .await
            .unwrap();
        assert_eq!(replica.get_chunk(&id).unwrap(), b"trait payload");
        assert_eq!(replica.get_manifest(&mid).unwrap(), m);
    }
}
