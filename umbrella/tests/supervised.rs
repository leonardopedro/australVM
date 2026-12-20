//! U23 — the driver's supervised run path.
//!
//! `--supervised` hands the entry's CPS to `umbrella_worker` instead of
//! compiling and executing it in the driver's own process. These cases start
//! the real `umbrella` binary against a script front end that writes a
//! hand-built CPS buffer, so the module source is irrelevant and the declared
//! behaviour is the caller's variable:
//!
//! - a plain entry is executed in the worker, and `RESULT 7` can only appear
//!   after a real invocation;
//! - an infinite loop is stopped by the deadline (the driver returns, the
//!   worker's process group dies);
//! - a deadline without `--supervised` is a usage error rather than a bound
//!   that silently does not apply.
//!
//! The in-process marker `entry ... compiled, executing` must be absent from a
//! supervised run: the driver never compiles the entry itself.

mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("umbrella-supervised-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir");
    support::cleanup_on_exit("umbrella-supervised");
    dir
}

fn executable(path: &Path, body: &str) {
    std::fs::write(path, body).expect("write script");
    let mut perm = std::fs::metadata(path).expect("meta").permissions();
    perm.set_mode(0o755);
    std::fs::set_permissions(path, perm).expect("chmod");
}

/// A one-function CPS v1 module whose body is `body`.
fn cps(entry: &str, body: Vec<u8>) -> Vec<u8> {
    let mut buf = Vec::new();
    buf.extend_from_slice(&0x43505331u32.to_le_bytes()); // magic v1
    buf.extend_from_slice(&1u32.to_le_bytes()); // one function
    buf.extend_from_slice(&(entry.len() as u32).to_le_bytes());
    buf.extend_from_slice(entry.as_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes()); // no parameters
    buf.push(0x01); // Int64 return
    buf.extend_from_slice(&(body.len() as u32).to_le_bytes());
    buf.extend_from_slice(&body);
    buf
}

/// `return <value>`.
fn returns(value: i64) -> Vec<u8> {
    let mut body = vec![0x07, 0x01]; // Return, Int_lit
    body.extend_from_slice(&value.to_le_bytes());
    body
}

/// `while (1) {}` then `return 0`: native code the deadline has to stop.
fn infinite_loop() -> Vec<u8> {
    let mut body = vec![0x09, 0x01]; // While, Int_lit
    body.extend_from_slice(&1i64.to_le_bytes());
    body.extend_from_slice(&0u32.to_le_bytes()); // empty body
    body.extend(returns(0));
    body
}

/// A CPS v1 module with two functions: `helper` returning `helper_body` and
/// `entry` returning `entry_body`. This is the shape U17's `--emit-cps-bundle`
/// writes when more than one source module is lowered into one artifact.
fn two_function_cps(
    helper: &str,
    helper_body: Vec<u8>,
    entry: &str,
    entry_body: Vec<u8>,
) -> Vec<u8> {
    let mut buf = Vec::new();
    buf.extend_from_slice(&0x43505331u32.to_le_bytes()); // magic v1
    buf.extend_from_slice(&2u32.to_le_bytes()); // two functions
    for (name, body) in [(helper, helper_body), (entry, entry_body)] {
        buf.extend_from_slice(&(name.len() as u32).to_le_bytes());
        buf.extend_from_slice(name.as_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes()); // no parameters
        buf.push(0x01); // Int64 return
        buf.extend_from_slice(&(body.len() as u32).to_le_bytes());
        buf.extend_from_slice(&body);
    }
    buf
}

/// `return <callee>()`: a tail `App` with no arguments, which is how a
/// bundled module calls a function lowered from another source module.
fn calls_no_args(callee: &str) -> Vec<u8> {
    let mut body = vec![0x07, 0x04]; // Return, App
    body.extend_from_slice(&(callee.len() as u32).to_le_bytes());
    body.extend_from_slice(callee.as_bytes());
    body.extend_from_slice(&0u32.to_le_bytes()); // no arguments
    body
}

/// `return <callee>(<arg>)`: a tail `App` expression, which is how the lowered
/// module names a mediated `rs_*` call.
fn calls(callee: &str, arg: i64) -> Vec<u8> {
    let mut body = vec![0x07, 0x04]; // Return, App
    body.extend_from_slice(&(callee.len() as u32).to_le_bytes());
    body.extend_from_slice(callee.as_bytes());
    body.extend_from_slice(&1u32.to_le_bytes()); // one argument
    body.push(0x01); // Int_lit
    body.extend_from_slice(&arg.to_le_bytes());
    body
}

/// `return <callee>(<a>, <b>)`: two Int64 arguments, the shape a word-native
/// provider call lowers to.
fn calls_two(callee: &str, a: i64, b: i64) -> Vec<u8> {
    let mut body = vec![0x07, 0x04]; // Return, App
    body.extend_from_slice(&(callee.len() as u32).to_le_bytes());
    body.extend_from_slice(callee.as_bytes());
    body.extend_from_slice(&2u32.to_le_bytes());
    for value in [a, b] {
        body.push(0x01); // Int_lit
        body.extend_from_slice(&value.to_le_bytes());
    }
    body
}

/// A cdylib provider built with `rustc` outside cargo, so a project document
/// can admit it by path without a build authorization.
fn provider_library(dir: &Path, name: &str, source: &str) -> PathBuf {
    let src = dir.join(format!("{name}.rs"));
    std::fs::write(&src, source).expect("write provider source");
    let out = dir.join(format!("lib{name}.so"));
    let output = Command::new("rustc")
        .arg("--crate-type=cdylib")
        .arg("--edition=2021")
        .arg(&src)
        .arg("-o")
        .arg(&out)
        .output()
        .expect("spawn rustc for the provider");
    assert!(
        output.status.success(),
        "provider rustc: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    out
}

/// A project document that admits `provider` by its exact bytes, grants `grants`
/// and states one capability set rooted at `state`.
fn project_document(
    dir: &Path,
    module: &str,
    provider: &Path,
    grants: &[&str],
    exports: &[&str],
    rights: &str,
) -> PathBuf {
    let digest = umbrella::trust::sha256_file(provider).expect("hash the provider");
    let path = dir.join("project.json");
    let document = serde_json::json!({
        "schema": 1,
        "profile": "dev",
        "module": {"name": module, "sources": ["unused.aum"]},
        "build": {"allowed": false},
        "load": {"allowed": true, "providers": [provider]},
        "grants": grants.iter().map(|s| serde_json::json!({"symbol": s})).collect::<Vec<_>>(),
        "trusted": {
            "lock_sha256": "0".repeat(64),
            "features": [],
            "library_sha256": digest,
            "exports": exports,
        },
        "capabilities": {"state_dir": "state", "rights": rights, "quota_bytes": 4096},
    });
    std::fs::write(&path, document.to_string()).expect("write project document");
    path
}

/// Add a network grant whose trust anchor does not exist. The document parses
/// (so the driver's preflight accepts it); resolving the anchor is part of
/// constructing the capability set, which a supervised run does in the worker.
/// Remove the `capabilities` block: a document that grants the capability verbs
/// themselves but installs no capability set.
fn project_without_capabilities(path: &Path) -> PathBuf {
    let text = std::fs::read_to_string(path).expect("read project document");
    let mut document: serde_json::Value = serde_json::from_str(&text).expect("parse document");
    document
        .as_object_mut()
        .expect("object document")
        .remove("capabilities");
    std::fs::write(path, document.to_string()).expect("rewrite project document");
    path.to_path_buf()
}

/// State one extra root, relative to the document's directory, with its own
/// rights. Index 0 stays the instance state directory, so this root is index 1.
fn project_with_root(path: &Path, root: &str, rights: &str) -> PathBuf {
    let text = std::fs::read_to_string(path).expect("read project document");
    let mut document: serde_json::Value = serde_json::from_str(&text).expect("parse document");
    document["capabilities"]["roots"] =
        serde_json::json!([{"path": root, "rights": rights}]);
    std::fs::write(path, document.to_string()).expect("rewrite project document");
    path.to_path_buf()
}

/// Grant one loopback endpoint. The document's `network` block is the whole
/// dial authority: without it the net verbs refuse even when every symbol is
/// granted.
fn project_with_network(path: &Path, port: u16) -> PathBuf {
    let text = std::fs::read_to_string(path).expect("read project document");
    let mut document: serde_json::Value = serde_json::from_str(&text).expect("parse document");
    document["capabilities"]["network"] = serde_json::json!({
        "endpoints": [format!("127.0.0.1:{port}")],
        "allow_ips": ["127.0.0.1"],
        "timeout_ms": 2000,
    });
    std::fs::write(path, document.to_string()).expect("rewrite project document");
    path.to_path_buf()
}

/// Remove the network block while keeping the capability set: the policy is what
/// `rs_cap_net_unsupported` consults, so this is the "no policy" control.
fn project_without_network(path: &Path) -> PathBuf {
    let text = std::fs::read_to_string(path).expect("read project document");
    let mut document: serde_json::Value = serde_json::from_str(&text).expect("parse document");
    let capabilities = document["capabilities"]
        .as_object_mut()
        .expect("capabilities object");
    capabilities.remove("network");
    std::fs::write(path, document.to_string()).expect("rewrite project document");
    path.to_path_buf()
}

/// Replace the capability set's cumulative write quota. The bridge charges every
/// accepted write against it and refuses before opening the descriptor, so the
/// value is the only difference between "the second write lands" and
/// `CAP_ERR_TOO_LONG`.
fn project_with_quota(path: &Path, quota_bytes: u64) -> PathBuf {
    let text = std::fs::read_to_string(path).expect("read project document");
    let mut document: serde_json::Value = serde_json::from_str(&text).expect("parse document");
    document["capabilities"]["quota_bytes"] = serde_json::json!(quota_bytes);
    std::fs::write(path, document.to_string()).expect("rewrite project document");
    path.to_path_buf()
}

/// Replace the network block's per-operation deadline. The dial and every read
/// and write share this value, so it is the only knob between "a silent peer
/// blocks the worker" and `CAP_ERR_TIMEOUT`.
fn project_with_timeout(path: &Path, timeout_ms: u64) -> PathBuf {
    let text = std::fs::read_to_string(path).expect("read project document");
    let mut document: serde_json::Value = serde_json::from_str(&text).expect("parse document");
    document["capabilities"]["network"]["timeout_ms"] = serde_json::json!(timeout_ms);
    std::fs::write(path, document.to_string()).expect("rewrite project document");
    path.to_path_buf()
}

/// State exactly the peer ids the instance may address. `send` refuses any
/// other string at the boundary, so this list is the whole peer authority.
fn project_with_peers(path: &Path, peers: &[&str]) -> PathBuf {
    let text = std::fs::read_to_string(path).expect("read project document");
    let mut document: serde_json::Value = serde_json::from_str(&text).expect("parse document");
    document["capabilities"]["peers"] = serde_json::json!(peers);
    std::fs::write(path, document.to_string()).expect("rewrite project document");
    path.to_path_buf()
}

/// Replace the address ranges every resolved dial target must fall inside.
/// The endpoint approval and the range approval are separate: this changes
/// only the ranges, so a refusal after it is the resolved address rather than
/// the endpoint.
fn project_with_allow_ips(path: &Path, ranges: &[&str]) -> PathBuf {
    let text = std::fs::read_to_string(path).expect("read project document");
    let mut document: serde_json::Value = serde_json::from_str(&text).expect("parse document");
    document["capabilities"]["network"]["allow_ips"] = serde_json::json!(ranges);
    std::fs::write(path, document.to_string()).expect("rewrite project document");
    path.to_path_buf()
}

/// Point the network grant at a trust anchor, relative to the document. The
/// anchor is what makes `tls = 1` a verified connection instead of the refusal
/// a missing anchor produces.
fn project_with_ca(path: &Path, ca: &str) -> PathBuf {
    let text = std::fs::read_to_string(path).expect("read project document");
    let mut document: serde_json::Value = serde_json::from_str(&text).expect("parse document");
    document["capabilities"]["network"]["ca"] = serde_json::json!(ca);
    std::fs::write(path, document.to_string()).expect("rewrite project document");
    path.to_path_buf()
}

/// Add the U23 client identity pair to the network block, relative to the
/// document, so a peer that requests client authentication receives it.
fn project_with_client_identity(path: &Path, cert: &str, key: &str) -> PathBuf {
    let text = std::fs::read_to_string(path).expect("read project document");
    let mut document: serde_json::Value = serde_json::from_str(&text).expect("parse document");
    document["capabilities"]["network"]["client_cert"] = serde_json::json!(cert);
    document["capabilities"]["network"]["client_key"] = serde_json::json!(key);
    std::fs::write(path, document.to_string()).expect("rewrite project document");
    path.to_path_buf()
}

/// A fresh CA plus one server certificate whose only SAN is `san`, written as
/// the anchor the document trusts. Returns the anchor's path and the server's
/// TLS config, so the test's listener is the independent TLS peer. `san` is the
/// variable a name-mismatch case needs: the certificate is still CA-signed, so
/// only hostname verification can refuse it.
fn tls_identity(dir: &Path, san: std::net::IpAddr) -> (PathBuf, Arc<rustls::ServerConfig>) {
    tls_identity_with(dir, san, false)
}

/// As [`tls_identity`], optionally with a server certificate that expired in
/// 2020. The CA stays valid (2019–2031) so the only thing wrong with an
/// `expired` chain is the leaf's validity window, and the module dialing now
/// must refuse it even though the certificate's name matches.
fn tls_identity_with(
    dir: &Path,
    san: std::net::IpAddr,
    expired: bool,
) -> (PathBuf, Arc<rustls::ServerConfig>) {
    use rcgen::{
        date_time_ymd, BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa,
        KeyPair, KeyUsagePurpose, SanType,
    };
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};

    // `install_default` fails only if this process already installed one.
    let _ = rustls::crypto::ring::default_provider().install_default();
    let ca_key = KeyPair::generate().expect("CA key");
    let mut ca_params = CertificateParams::new(Vec::<String>::new()).expect("CA params");
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    ca_params
        .distinguished_name
        .push(DnType::CommonName, "U23 TLS test CA");
    ca_params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    if expired {
        ca_params.not_before = date_time_ymd(2019, 1, 1);
        ca_params.not_after = date_time_ymd(2031, 1, 1);
    }
    let ca = ca_params.self_signed(&ca_key).expect("CA cert");

    let server_key = KeyPair::generate().expect("server key");
    let mut params = CertificateParams::new(Vec::<String>::new()).expect("server params");
    params
        .distinguished_name
        .push(DnType::CommonName, "U23 TLS peer");
    params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    params.subject_alt_names = vec![SanType::IpAddress(san)];
    if expired {
        params.not_before = date_time_ymd(2020, 1, 1);
        params.not_after = date_time_ymd(2020, 12, 31);
    }
    let server = params
        .signed_by(&server_key, &ca, &ca_key)
        .expect("server cert");

    // DER is accepted (`certs_from_pem` treats a block without a `BEGIN`
    // marker as one DER certificate), and rcgen here has no PEM feature.
    let anchor = dir.join("tls-ca.der");
    std::fs::write(&anchor, ca.der().as_ref()).expect("write CA");

    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .expect("protocol versions")
    .with_no_client_auth()
    .with_single_cert(
        vec![CertificateDer::from(server.der().to_vec())],
        PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(server_key.serialize_der())),
    )
    .expect("server TLS config");
    (anchor, Arc::new(config))
}

/// A fresh CA, a server certificate for `127.0.0.1`, and a client certificate
/// signed by the same CA. The server config demands a client certificate from
/// that CA, so a dial succeeds only when the client presents the identity.
/// Returns the anchor, the demanding server config and the client DER files.
fn mtls_identity(dir: &Path) -> (PathBuf, Arc<rustls::ServerConfig>, PathBuf, PathBuf) {
    use rcgen::{
        BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, KeyPair,
        KeyUsagePurpose, SanType,
    };
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};

    let _ = rustls::crypto::ring::default_provider().install_default();
    let ca_key = KeyPair::generate().expect("CA key");
    let mut ca_params = CertificateParams::new(Vec::<String>::new()).expect("CA params");
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    ca_params
        .distinguished_name
        .push(DnType::CommonName, "U23 mTLS test CA");
    ca_params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    let ca = ca_params.self_signed(&ca_key).expect("CA cert");

    let server_key = KeyPair::generate().expect("server key");
    let mut server_params = CertificateParams::new(Vec::<String>::new()).expect("server params");
    server_params
        .distinguished_name
        .push(DnType::CommonName, "U23 mTLS server");
    server_params.subject_alt_names = vec![SanType::IpAddress(std::net::IpAddr::V4(
        std::net::Ipv4Addr::LOCALHOST,
    ))];
    server_params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    server_params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    let server = server_params
        .signed_by(&server_key, &ca, &ca_key)
        .expect("server cert");

    let client_key = KeyPair::generate().expect("client key");
    let mut client_params = CertificateParams::new(Vec::<String>::new()).expect("client params");
    client_params
        .distinguished_name
        .push(DnType::CommonName, "U23 mTLS client");
    client_params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    client_params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ClientAuth];
    let client = client_params
        .signed_by(&client_key, &ca, &ca_key)
        .expect("client cert");

    let anchor = dir.join("mtls-ca.der");
    std::fs::write(&anchor, ca.der().as_ref()).expect("write CA");
    let client_cert = dir.join("mtls-client.der");
    std::fs::write(&client_cert, client.der().as_ref()).expect("write client cert");
    let client_key_path = dir.join("mtls-client.key");
    std::fs::write(&client_key_path, client_key.serialize_der()).expect("write client key");

    let mut roots = rustls::RootCertStore::empty();
    roots
        .add(CertificateDer::from(ca.der().as_ref().to_vec()))
        .expect("trust client CA");
    let verifier = rustls::server::WebPkiClientVerifier::builder(Arc::new(roots))
        .build()
        .expect("client verifier");
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .expect("protocol versions")
    .with_client_cert_verifier(verifier)
    .with_single_cert(
        vec![CertificateDer::from(server.der().to_vec())],
        PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(server_key.serialize_der())),
    )
    .expect("server TLS config");
    (anchor, Arc::new(config), client_cert, client_key_path)
}

fn project_with_missing_ca(path: &Path) -> PathBuf {
    let text = std::fs::read_to_string(path).expect("read project document");
    let mut document: serde_json::Value = serde_json::from_str(&text).expect("parse document");
    document["capabilities"]["network"] = serde_json::json!({
        "endpoints": ["example.com:443"],
        "allow_ips": ["127.0.0.1/32"],
        "ca": "missing-anchor.pem",
    });
    std::fs::write(path, document.to_string()).expect("rewrite project document");
    path.to_path_buf()
}

/// One expression: an `App` with already-encoded arguments.
fn app(callee: &str, args: &[Vec<u8>]) -> Vec<u8> {
    let mut out = vec![0x04];
    out.extend_from_slice(&(callee.len() as u32).to_le_bytes());
    out.extend_from_slice(callee.as_bytes());
    out.extend_from_slice(&(args.len() as u32).to_le_bytes());
    for arg in args {
        out.extend_from_slice(arg);
    }
    out
}

fn var(name: &str) -> Vec<u8> {
    let mut out = vec![0x02];
    out.extend_from_slice(&(name.len() as u32).to_le_bytes());
    out.extend_from_slice(name.as_bytes());
    out
}

/// `{ let h = rs_cap_dir_open(); return rs_cap_close(h); }`: two filesystem
/// capability verbs, no buffers. `0` means the open returned a live handle and
/// the close accepted it, which is only possible with the instance's capability
/// set installed in the process that runs the code.
fn open_and_close_capability() -> Vec<u8> {
    let mut body = vec![0x03]; // Let
    body.extend_from_slice(&1u32.to_le_bytes());
    body.push(b'h');
    body.extend(app("rs_cap_dir_open", &[]));
    body.push(0x07); // Return
    body.extend(app("rs_cap_close", &[var("h")]));
    body
}

/// A statement: `let <name> = <expr>`.
fn let_var(body: &mut Vec<u8>, name: &str, expr: Vec<u8>) {
    body.push(0x03); // Let
    body.extend_from_slice(&(name.len() as u32).to_le_bytes());
    body.extend_from_slice(name.as_bytes());
    body.extend_from_slice(&expr);
}

/// An expression: a byte/string constant. The JIT embeds the bytes and yields
/// the `Span` value (a heap `{data, size}` pair), exactly as the lowering does
/// for `Span[Nat8, Static]`.
fn string_lit(text: &str) -> Vec<u8> {
    let mut out = vec![0x21]; // String_lit
    out.extend_from_slice(&(text.len() as u32).to_le_bytes());
    out.extend_from_slice(text.as_bytes());
    out
}

/// A statement: `*(<ptr>) = <value>`, one 64-bit store.
fn store(body: &mut Vec<u8>, ptr: Vec<u8>, value: Vec<u8>) {
    body.push(0x30); // Store
    body.extend_from_slice(&ptr);
    body.extend_from_slice(&value);
}

/// `{ let h = rs_cap_dir_open();
///    let p = "note.txt"; store the word in a fresh buffer; write 8 bytes;
///    read them back into a second buffer; return its first word; }`.
///
/// The returned word is the file's *content after a read*, so it can only be
/// the value written if both verbs reached the capability set installed in the
/// worker; the test also checks the bytes on disk independently.
fn write_and_read_capability(word: i64, opener: Vec<u8>) -> Vec<u8> {
    let mut body = Vec::new();
    let_var(&mut body, "h", opener);
    let_var(&mut body, "s", string_lit("note.txt"));
    let_var(&mut body, "p", app("__slot_get", &[var("s"), int_lit(0)]));
    let_var(&mut body, "n", app("__slot_get", &[var("s"), int_lit(8)]));
    let_var(&mut body, "b", app("au_calloc", &[int_lit(1), int_lit(64)]));
    store(&mut body, var("b"), int_lit(word));
    let_var(
        &mut body,
        "w",
        app(
            "rs_cap_write",
            &[var("h"), var("p"), var("n"), var("b"), int_lit(8)],
        ),
    );
    let_var(&mut body, "b2", app("au_calloc", &[int_lit(1), int_lit(64)]));
    let_var(
        &mut body,
        "r",
        app(
            "rs_cap_read",
            &[var("h"), var("p"), var("n"), var("b2"), int_lit(64)],
        ),
    );
    body.push(0x07); // Return
    body.extend(app("__deref", &[var("b2")]));
    body
}

/// `{ return rs_cap_net_unsupported("<op>"); }` — the answer for a network
/// operation the capability does not provide.
fn unsupported_verb(op: &str) -> Vec<u8> {
    let mut body = Vec::new();
    let_var(&mut body, "s", string_lit(op));
    let_var(&mut body, "p", app("__slot_get", &[var("s"), int_lit(0)]));
    let_var(&mut body, "n", app("__slot_get", &[var("s"), int_lit(8)]));
    let_var(
        &mut body,
        "u",
        app("rs_cap_net_unsupported", &[var("p"), var("n")]),
    );
    body.push(0x07); // Return
    body.extend(var("u"));
    body
}

/// `{ let h = <opener>; write note.txt; delete note.txt; read note.txt;
///    return the read's code; }`.
///
/// The read names a path the same handle has just deleted, so its answer is
/// `-7` (`CAP_ERR_NOT_FOUND`, the code `FsError::NotFound` maps to). Both the
/// write and the delete must have succeeded for the module itself to have
/// removed the file, which is why the answer is paired with a control that
/// skips only the delete and reads the word back.
fn write_delete_read(word: i64, opener: Vec<u8>) -> Vec<u8> {
    let mut body = Vec::new();
    let_var(&mut body, "h", opener);
    let_var(&mut body, "s", string_lit("note.txt"));
    let_var(&mut body, "p", app("__slot_get", &[var("s"), int_lit(0)]));
    let_var(&mut body, "n", app("__slot_get", &[var("s"), int_lit(8)]));
    let_var(&mut body, "b", app("au_calloc", &[int_lit(1), int_lit(64)]));
    store(&mut body, var("b"), int_lit(word));
    let_var(
        &mut body,
        "w",
        app(
            "rs_cap_write",
            &[var("h"), var("p"), var("n"), var("b"), int_lit(8)],
        ),
    );
    let_var(
        &mut body,
        "d",
        app("rs_cap_delete", &[var("h"), var("p"), var("n")]),
    );
    let_var(&mut body, "b2", app("au_calloc", &[int_lit(1), int_lit(64)]));
    let_var(
        &mut body,
        "r",
        app(
            "rs_cap_read",
            &[var("h"), var("p"), var("n"), var("b2"), int_lit(64)],
        ),
    );
    body.push(0x07); // Return
    body.extend(var("r"));
    body
}

/// `{ let h = <opener>; let p = "<name>"; store the word in a fresh buffer;
///    write 8 bytes; return the write's code; }`.
///
/// The path is a module-supplied literal, so a name that leaves the root
/// (`../escaped.txt`) is the confinement check: the code is the answer, and
/// whether a file appeared outside the root is the independent oracle.
fn write_named(name: &str, word: i64, opener: Vec<u8>) -> Vec<u8> {
    let mut body = Vec::new();
    let_var(&mut body, "h", opener);
    let_var(&mut body, "s", string_lit(name));
    let_var(&mut body, "p", app("__slot_get", &[var("s"), int_lit(0)]));
    let_var(&mut body, "n", app("__slot_get", &[var("s"), int_lit(8)]));
    let_var(&mut body, "b", app("au_calloc", &[int_lit(1), int_lit(64)]));
    store(&mut body, var("b"), int_lit(word));
    let_var(
        &mut body,
        "w",
        app(
            "rs_cap_write",
            &[var("h"), var("p"), var("n"), var("b"), int_lit(8)],
        ),
    );
    body.push(0x07); // Return
    body.extend(var("w"));
    body
}

/// `{ let h = <opener>; write note.txt; rename note.txt to moved.txt; read
///    moved.txt back; return its first word; }`.
///
/// The name the module reads was never written under: it only exists if the
/// rename moved the file, so a word there is the verb's own effect. `note.txt`
/// must be gone afterwards, which `std::fs` checks independently of the module.
fn rename_and_read(word: i64, opener: Vec<u8>) -> Vec<u8> {
    let mut body = Vec::new();
    let_var(&mut body, "h", opener);
    let_var(&mut body, "s", string_lit("note.txt"));
    let_var(&mut body, "p", app("__slot_get", &[var("s"), int_lit(0)]));
    let_var(&mut body, "n", app("__slot_get", &[var("s"), int_lit(8)]));
    let_var(&mut body, "b", app("au_calloc", &[int_lit(1), int_lit(64)]));
    store(&mut body, var("b"), int_lit(word));
    let_var(
        &mut body,
        "w",
        app(
            "rs_cap_write",
            &[var("h"), var("p"), var("n"), var("b"), int_lit(8)],
        ),
    );
    let_var(&mut body, "t", string_lit("moved.txt"));
    let_var(&mut body, "tp", app("__slot_get", &[var("t"), int_lit(0)]));
    let_var(&mut body, "tn", app("__slot_get", &[var("t"), int_lit(8)]));
    let_var(
        &mut body,
        "rv",
        app("rs_cap_rename", &[var("h"), var("p"), var("n"), var("tp"), var("tn")]),
    );
    let_var(&mut body, "b2", app("au_calloc", &[int_lit(1), int_lit(64)]));
    let_var(
        &mut body,
        "r",
        app(
            "rs_cap_read",
            &[var("h"), var("tp"), var("tn"), var("b2"), int_lit(64)],
        ),
    );
    body.push(0x07); // Return
    body.extend(app("__deref", &[var("b2")]));
    body
}

/// `{ let h = <opener>; return rs_cap_rename("<from>", "<to>"); }` — the
/// rename of a name the capability does not hold.
fn rename_missing(from: &str, to: &str, opener: Vec<u8>) -> Vec<u8> {
    let mut body = Vec::new();
    let_var(&mut body, "h", opener);
    let_var(&mut body, "s", string_lit(from));
    let_var(&mut body, "p", app("__slot_get", &[var("s"), int_lit(0)]));
    let_var(&mut body, "n", app("__slot_get", &[var("s"), int_lit(8)]));
    let_var(&mut body, "t", string_lit(to));
    let_var(&mut body, "tp", app("__slot_get", &[var("t"), int_lit(0)]));
    let_var(&mut body, "tn", app("__slot_get", &[var("t"), int_lit(8)]));
    let_var(
        &mut body,
        "rv",
        app("rs_cap_rename", &[var("h"), var("p"), var("n"), var("tp"), var("tn")]),
    );
    body.push(0x07); // Return
    body.extend(var("rv"));
    body
}

/// `{ let h = <opener>; let p = "note.txt"; store the word in a fresh buffer;
///    write 8 bytes twice to the same path; return the second write's code; }`.
///
/// The quota is charged per write, not per file, so the answer is the second
/// write's code: the first one is charged and lands, and the second is either
/// admitted (`8`, the bytes written) or refused (`-6`).
fn write_twice(word: i64, opener: Vec<u8>) -> Vec<u8> {
    let mut body = Vec::new();
    let_var(&mut body, "h", opener);
    let_var(&mut body, "s", string_lit("note.txt"));
    let_var(&mut body, "p", app("__slot_get", &[var("s"), int_lit(0)]));
    let_var(&mut body, "n", app("__slot_get", &[var("s"), int_lit(8)]));
    let_var(&mut body, "b", app("au_calloc", &[int_lit(1), int_lit(64)]));
    store(&mut body, var("b"), int_lit(word));
    let_var(
        &mut body,
        "w1",
        app(
            "rs_cap_write",
            &[var("h"), var("p"), var("n"), var("b"), int_lit(8)],
        ),
    );
    let_var(
        &mut body,
        "w2",
        app(
            "rs_cap_write",
            &[var("h"), var("p"), var("n"), var("b"), int_lit(8)],
        ),
    );
    body.push(0x07); // Return
    body.extend(var("w2"));
    body
}

/// `{ let h = <opener>; write note.txt once; revoke h; write note.txt again;
///    return the second write's code; }`.
///
/// The first write proves the handle worked, the revoke withdraws it, and the
/// second write is the answer: `-8` (`CAP_ERR_REVOKED`) if the withdrawal holds,
/// the byte count if the handle still works. Revocation is not deletion, so the
/// first write's bytes stay on disk.
fn write_revoke_write(word: i64, opener: Vec<u8>) -> Vec<u8> {
    let mut body = Vec::new();
    let_var(&mut body, "h", opener);
    let_var(&mut body, "s", string_lit("note.txt"));
    let_var(&mut body, "p", app("__slot_get", &[var("s"), int_lit(0)]));
    let_var(&mut body, "n", app("__slot_get", &[var("s"), int_lit(8)]));
    let_var(&mut body, "b", app("au_calloc", &[int_lit(1), int_lit(64)]));
    store(&mut body, var("b"), int_lit(word));
    let_var(
        &mut body,
        "w1",
        app(
            "rs_cap_write",
            &[var("h"), var("p"), var("n"), var("b"), int_lit(8)],
        ),
    );
    let_var(&mut body, "rv", app("rs_cap_revoke", &[var("h")]));
    let_var(
        &mut body,
        "w2",
        app(
            "rs_cap_write",
            &[var("h"), var("p"), var("n"), var("b"), int_lit(8)],
        ),
    );
    body.push(0x07); // Return
    body.extend(var("w2"));
    body
}

/// `{ let h = <opener>; write note.txt once; rs_cap_revoke_all(); write again;
///    return the second write's code; }`.
///
/// Unlike `rs_cap_revoke(handle)`, the second write does not name a revoked
/// handle: the whole capability set is withdrawn, so the same handle is
/// refused with `-8` (`CAP_ERR_REVOKED`).
fn write_revoke_all_write(word: i64, opener: Vec<u8>) -> Vec<u8> {
    let mut body = Vec::new();
    let_var(&mut body, "h", opener);
    let_var(&mut body, "s", string_lit("note.txt"));
    let_var(&mut body, "p", app("__slot_get", &[var("s"), int_lit(0)]));
    let_var(&mut body, "n", app("__slot_get", &[var("s"), int_lit(8)]));
    let_var(&mut body, "b", app("au_calloc", &[int_lit(1), int_lit(64)]));
    store(&mut body, var("b"), int_lit(word));
    let_var(
        &mut body,
        "w1",
        app(
            "rs_cap_write",
            &[var("h"), var("p"), var("n"), var("b"), int_lit(8)],
        ),
    );
    let_var(&mut body, "rv", app("rs_cap_revoke_all", &[]));
    let_var(
        &mut body,
        "w2",
        app(
            "rs_cap_write",
            &[var("h"), var("p"), var("n"), var("b"), int_lit(8)],
        ),
    );
    body.push(0x07); // Return
    body.extend(var("w2"));
    body
}

/// `{ let h = <opener>; write note.txt once; rs_cap_revoke_all();
///    return rs_cap_dir_open(); }`.
///
/// A new open after the set is revoked must be refused (`rs_cap_dir_open`
/// maps any open error to `-5`, `CAP_ERR_REFUSED`), so the revocation is of
/// the whole set and not only of the handle that was open.
fn write_revoke_all_open(word: i64, opener: Vec<u8>) -> Vec<u8> {
    let mut body = Vec::new();
    let_var(&mut body, "h", opener);
    let_var(&mut body, "s", string_lit("note.txt"));
    let_var(&mut body, "p", app("__slot_get", &[var("s"), int_lit(0)]));
    let_var(&mut body, "n", app("__slot_get", &[var("s"), int_lit(8)]));
    let_var(&mut body, "b", app("au_calloc", &[int_lit(1), int_lit(64)]));
    store(&mut body, var("b"), int_lit(word));
    let_var(
        &mut body,
        "w1",
        app(
            "rs_cap_write",
            &[var("h"), var("p"), var("n"), var("b"), int_lit(8)],
        ),
    );
    let_var(&mut body, "rv", app("rs_cap_revoke_all", &[]));
    let_var(&mut body, "h2", app("rs_cap_dir_open", &[]));
    body.push(0x07); // Return
    body.extend(var("h2"));
    body
}

/// `{ let net = rs_cap_net_open(); dial 127.0.0.1:<port> (with `tls`);
///    write "PING"; read into a buffer; shut down; return the reply length; }`.
fn ping_loopback(port: u16, tls: i64) -> Vec<u8> {
    let mut body = Vec::new();
    let_var(&mut body, "net", app("rs_cap_net_open", &[]));
    let_var(&mut body, "hs", string_lit("127.0.0.1"));
    let_var(&mut body, "hp", app("__slot_get", &[var("hs"), int_lit(0)]));
    let_var(&mut body, "hn", app("__slot_get", &[var("hs"), int_lit(8)]));
    let_var(
        &mut body,
        "d",
        app(
            "rs_cap_net_dial",
            &[var("net"), var("hp"), var("hn"), int_lit(port as i64), int_lit(tls)],
        ),
    );
    let_var(&mut body, "rs", string_lit("PING"));
    let_var(&mut body, "rp", app("__slot_get", &[var("rs"), int_lit(0)]));
    let_var(&mut body, "rn", app("__slot_get", &[var("rs"), int_lit(8)]));
    let_var(
        &mut body,
        "w",
        app("rs_cap_net_write", &[var("net"), var("rp"), var("rn")]),
    );
    let_var(&mut body, "b", app("au_calloc", &[int_lit(1), int_lit(16)]));
    let_var(
        &mut body,
        "r",
        app("rs_cap_net_read", &[var("net"), var("b"), int_lit(16)]),
    );
    let_var(&mut body, "sh", app("rs_cap_net_shutdown", &[var("net")]));
    body.push(0x07); // Return
    body.extend(var("r"));
    body
}

/// `{ let net = rs_cap_net_open(); let id = rs_cap_send(net, "<peer>",
///    "PING"); ... }`. Plain, the answer is the request id `send` assigned;
/// with `query`, the answer is `rs_cap_query(net, id, 0, 0)` instead, so the
/// run reports the request's state (0 while it is pending) rather than its id.
/// No transport in a supervised worker settles a request, so a pending answer
/// is the expected state and the sink stays unwritten.
fn send_to_peer(peer: &str, query: bool) -> Vec<u8> {
    let mut body = Vec::new();
    let_var(&mut body, "net", app("rs_cap_net_open", &[]));
    let_var(&mut body, "ps", string_lit(peer));
    let_var(&mut body, "pp", app("__slot_get", &[var("ps"), int_lit(0)]));
    let_var(&mut body, "pn", app("__slot_get", &[var("ps"), int_lit(8)]));
    let_var(&mut body, "ds", string_lit("PING"));
    let_var(&mut body, "dp", app("__slot_get", &[var("ds"), int_lit(0)]));
    let_var(&mut body, "dn", app("__slot_get", &[var("ds"), int_lit(8)]));
    let_var(
        &mut body,
        "id",
        app(
            "rs_cap_send",
            &[var("net"), var("pp"), var("pn"), var("dp"), var("dn")],
        ),
    );
    body.push(0x07); // Return
    if query {
        body.extend(app(
            "rs_cap_query",
            &[var("net"), var("id"), int_lit(0), int_lit(0)],
        ));
    } else {
        body.extend(var("id"));
    }
    body
}

/// `{ let net = rs_cap_net_open(); return rs_cap_net_dial(net, "127.0.0.1",
///    <port>, <tls>); }` — the dial's own ABI code, which a full ping would
/// mask behind the refused read.
fn dial_only(port: u16, tls: i64) -> Vec<u8> {
    let mut body = Vec::new();
    let_var(&mut body, "net", app("rs_cap_net_open", &[]));
    let_var(&mut body, "hs", string_lit("127.0.0.1"));
    let_var(&mut body, "hp", app("__slot_get", &[var("hs"), int_lit(0)]));
    let_var(&mut body, "hn", app("__slot_get", &[var("hs"), int_lit(8)]));
    body.push(0x07); // Return
    body.extend(app(
        "rs_cap_net_dial",
        &[var("net"), var("hp"), var("hn"), int_lit(port as i64), int_lit(tls)],
    ));
    body
}

/// `{ let b = au_calloc(1, <bytes>); return __deref(b); }` — a generation whose
/// only job is to map memory and read its first word. With a small enough
/// address-space cap the allocation fails and the null read faults; unbound it
/// returns 0.
fn allocate_and_deref(bytes: i64) -> Vec<u8> {
    let mut body = Vec::new();
    let_var(
        &mut body,
        "b",
        app("au_calloc", &[int_lit(1), int_lit(bytes)]),
    );
    let_var(&mut body, "d", app("__deref", &[var("b")]));
    body.push(0x07); // Return
    body.extend(var("d"));
    body
}

fn int_lit(value: i64) -> Vec<u8> {
    let mut out = vec![0x01];
    out.extend_from_slice(&value.to_le_bytes());
    out
}

/// POSIX `printf` octal escapes keep the script free of a base64 dependency.
fn octal(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:03o}")).collect()
}

fn fake_front_end(dir: &Path, buffer: &[u8]) -> PathBuf {
    fake_front_end_with(dir, buffer, b"")
}

/// A fake front end that also writes `descriptor` to its `--emit-adapters`
/// destination, so the driver's descriptor parsing and wrapper generation are
/// exercised without the real compiler.
fn fake_front_end_with(dir: &Path, buffer: &[u8], descriptor: &[u8]) -> PathBuf {
    let path = dir.join("fake-austral");
    executable(
        &path,
        &format!(
            "#!/bin/sh\n\
             for a in \"$@\"; do\n\
               case \"$a\" in\n\
                 --emit-cps=*) out=\"${{a#--emit-cps=}}\" ;;\n\
                 --emit-adapters=*) adapters=\"${{a#--emit-adapters=}}\" ;;\n\
               esac\n\
             done\n\
             [ -n \"$out\" ] && [ -n \"$adapters\" ] || exit 9\n\
             printf '%b' '{}' > \"$out\"\n\
             printf '%b' '{}' > \"$adapters\"\n\
             printf 'CPS JIT: module Entry\\nCPS JIT: Generated 1 functions ({} bytes)\\nCPS JIT: export\\tcompute\\t\\tInt64\\nCPS JIT: Emitted CPS binary to %s\\n' \"$out\" >&2\n\
             exit 0\n",
            octal(buffer),
            octal(descriptor),
            buffer.len()
        ),
    );
    path
}

/// One module run against the fake front end, with no project document (a
/// project's capabilities are installed in-process and are refused).
fn run(dir: &Path, buffer: &[u8], extra: &[&str]) -> Output {
    run_script(dir, &fake_front_end(dir, buffer), extra)
}

fn run_script(dir: &Path, austral: &Path, extra: &[&str]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_umbrella"));
    cmd.args(extra)
        .arg("--austral")
        .arg(austral)
        .arg("--entry")
        .arg("compute")
        .arg("--")
        .arg(dir.join("M.aum"));
    cmd.output().expect("run umbrella")
}

#[test]
fn a_supervised_run_executes_the_entry_in_a_worker() {
    let dir = scratch("pass");
    let out = run(
        &dir,
        &cps("compute", returns(7)),
        &["--supervised", "--deadline-ms", "5000", "--expect", "7"],
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "stdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(stdout.contains("RESULT 7"), "stdout was {stdout:?}");
    assert!(
        stderr.contains("runs in a supervised worker"),
        "the supervised path must be the one taken: {stderr:?}"
    );
    assert!(
        !stderr.contains("compiled, executing"),
        "the driver must not execute the entry in-process: {stderr:?}"
    );
}

#[test]
fn the_os_sandbox_env_wraps_the_supervised_worker() {
    if !austral_cranelift_bridge::sandbox::supported() {
        eprintln!("[gap] worker OS sandbox needs unprivileged user namespaces on this host");
        return;
    }
    let dir = scratch("sandbox");
    let austral = fake_front_end(&dir, &cps("compute", returns(7)));
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_umbrella"));
    cmd.env("AUSTRALVM_UMBRELLA_WORKER_OS_SANDBOX", "1")
        .args(["--supervised", "--deadline-ms", "5000", "--expect", "7"])
        .arg("--austral")
        .arg(&austral)
        .arg("--entry")
        .arg("compute")
        .arg("--")
        .arg(dir.join("M.aum"));
    let out = cmd.output().expect("run umbrella");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "stdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(stdout.contains("RESULT 7"), "stdout was {stdout:?}");
}

#[test]
fn a_supervised_run_executes_a_multi_module_bundle_in_one_worker_generation() {
    let dir = scratch("bundle");
    std::fs::write(
        dir.join("Producer.aum"),
        "module body Producer is\nend module body.\n",
    )
    .expect("write producer source");
    std::fs::write(
        dir.join("Consumer.aum"),
        "import Producer (helper);\nmodule body Consumer is\nend module body.\n",
    )
    .expect("write consumer source");
    // One bundled CPS holding both modules' functions: `compute` calls
    // `helper`, which was lowered from the other source module. The consumer
    // is listed first so the driver's dependency sort has to order the pair.
    let bundle = two_function_cps("helper", returns(42), "compute", calls_no_args("helper"));
    let austral = fake_front_end(&dir, &bundle);
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_umbrella"));
    cmd.args(["--supervised", "--deadline-ms", "5000", "--expect", "42"])
        .arg("--austral")
        .arg(&austral)
        .arg("--entry")
        .arg("compute")
        .arg("--")
        .arg(dir.join("Consumer.aum"))
        .arg(dir.join("Producer.aum"));
    let out = cmd.output().expect("run umbrella");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "stdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(stdout.contains("RESULT 42"), "stdout was {stdout:?}");
    assert!(
        stderr.contains("runs in a supervised worker"),
        "the supervised path must be the one taken: {stderr:?}"
    );
    assert!(
        !stderr.contains("compiled, executing"),
        "the driver must not execute the bundle in-process: {stderr:?}"
    );
}

#[test]
fn a_supervised_infinite_loop_is_stopped_by_the_deadline() {
    let dir = scratch("loop");
    let start = Instant::now();
    let out = run(
        &dir,
        &cps("compute", infinite_loop()),
        &["--supervised", "--deadline-ms", "300"],
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "a hung worker is not success");
    assert!(
        stderr.contains("did not reply within") && stderr.contains("entering its generation"),
        "the refusal must name the deadline and the entry: {stderr:?}"
    );
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "the driver must return at the deadline: {:?}",
        start.elapsed()
    );
}

/// A crate with one non-word-native export, the same shape
/// `scalar_roundtrip.rs` builds: `rs_narrow(i32) -> i64` needs a wrapper, so
/// the front end names `rs_narrow__adapter`.
fn provider_crate(dir: &Path) -> PathBuf {
    let krate = dir.join("provider");
    std::fs::create_dir_all(krate.join("src")).expect("provider src");
    std::fs::write(
        krate.join("Cargo.toml"),
        "[package]\n\
         name = \"supervised_provider\"\n\
         version = \"0.1.0\"\n\
         edition = \"2021\"\n\n\
         [lib]\n\
         crate-type = [\"cdylib\"]\n",
    )
    .expect("provider manifest");
    std::fs::write(
        krate.join("src/lib.rs"),
        "#[no_mangle]\n\
         pub extern \"C\" fn rs_narrow(width: i32) -> i64 { width as i64 }\n",
    )
    .expect("provider source");
    krate
}

const NARROW_DESCRIPTOR: &str = "schema 1\n\
     abi scalar 1\n\
     symbol rs_narrow__adapter\n\
     target rs_narrow\n\
     params Int32\n\
     returns Int64\n";

/// A supervised run whose only call is mediated: the driver builds the wrapper
/// crate, the worker maps it, and the manifest decides the call. `RESULT 7` can
/// only appear if every one of those crossed the process boundary — a driver
/// that loaded the adapter itself and ran the entry in-process is excluded by
/// the stderr checks below.
#[test]
fn a_supervised_run_maps_the_adapter_in_the_worker_and_honours_the_manifest() {
    let dir = scratch("adapter-pass");
    let krate = provider_crate(&dir);
    let manifest = dir.join("module.toml");
    std::fs::write(
        &manifest,
        "[module]\n\
         name = \"AdapterSupervised\"\n\n\
         [grants]\n\
         kernel = [\"rs_narrow__adapter\"]\n",
    )
    .expect("manifest");
    let austral = fake_front_end_with(
        &dir,
        &cps("compute", calls("rs_narrow__adapter", 7)),
        NARROW_DESCRIPTOR.as_bytes(),
    );
    let out = run_script(
        &dir,
        &austral,
        &[
            "--supervised",
            "--deadline-ms",
            "30000",
            "--offline",
            "--manifest",
            manifest.to_str().expect("manifest path"),
            "--cratedir",
            krate.to_str().expect("crate path"),
            "--expect",
            "7",
        ],
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "stdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(stdout.contains("RESULT 7"), "stdout was {stdout:?}");
    assert!(
        stderr.contains("the supervised worker maps them"),
        "the adapter belongs to the worker, not the driver: {stderr:?}"
    );
    assert!(
        !stderr.contains("built and loaded"),
        "the driver must not map the adapter in-process: {stderr:?}"
    );
    assert!(
        stderr.contains("worker generation identity entry=compute cps=")
            && !stderr.contains("adapters=none"),
        "the admitted identity must name the built adapter's digest: {stderr:?}"
    );
}

/// The same run with a manifest that grants a different symbol. The wrapper is
/// still built and mapped, so this fails only if the worker enforced the
/// manifest it was handed instead of running under an absent (AllowAll) gate.
#[test]
fn a_supervised_adapter_call_the_manifest_does_not_grant_is_refused() {
    let dir = scratch("adapter-deny");
    let krate = provider_crate(&dir);
    let manifest = dir.join("module.toml");
    std::fs::write(
        &manifest,
        "[module]\n\
         name = \"AdapterSupervised\"\n\n\
         [grants]\n\
         kernel = [\"rs_other__adapter\"]\n",
    )
    .expect("manifest");
    let austral = fake_front_end_with(
        &dir,
        &cps("compute", calls("rs_narrow__adapter", 7)),
        NARROW_DESCRIPTOR.as_bytes(),
    );
    let out = run_script(
        &dir,
        &austral,
        &[
            "--supervised",
            "--deadline-ms",
            "30000",
            "--offline",
            "--manifest",
            manifest.to_str().expect("manifest path"),
            "--cratedir",
            krate.to_str().expect("crate path"),
        ],
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "an ungranted call is not success");
    assert!(
        stderr.contains("UK-4001") && stderr.contains("rs_narrow__adapter"),
        "the worker's own gate must refuse it: {stderr:?}"
    );
}

/// A project run in a worker: the document's grants decide the call, its
/// provider is mapped and bound by the worker, and its capability set is
/// installed there. `RESULT 7` can only appear if the worker resolved `rs_add`
/// from the admitted image under the document's module principal, and the state
/// directory exists only because `install_capabilities` ran in the worker.
#[test]
fn a_supervised_project_run_installs_capabilities_and_maps_the_provider() {
    let dir = scratch("project-pass");
    let provider = provider_library(
        &dir,
        "add",
        "#[no_mangle]\n\
         pub extern \"C\" fn rs_add(a: i64, b: i64) -> i64 { a + b }\n",
    );
    let project = project_document(
        &dir,
        "SupervisedProject",
        &provider,
        &["rs_add"],
        &["rs_add"],
        "read,write",
    );
    let austral = fake_front_end(&dir, &cps("compute", calls_two("rs_add", 3, 4)));
    let out = run_script(
        &dir,
        &austral,
        &[
            "--supervised",
            "--deadline-ms",
            "30000",
            "--project",
            project.to_str().expect("project path"),
        ],
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "stdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(stdout.contains("RESULT 7"), "stdout was {stdout:?}");
    assert!(
        stderr.contains("supervised worker for module `SupervisedProject`"),
        "the project path must be the one taken: {stderr:?}"
    );
    assert!(
        !stderr.contains("compiled, executing"),
        "the driver must not execute the entry in-process: {stderr:?}"
    );
    assert!(
        dir.join("state").is_dir(),
        "the worker must install the document's capability set, creating its state dir"
    );
    let provider_sha = umbrella::trust::sha256_file(&provider).expect("hash provider");
    assert!(
        stderr.contains(&format!("worker generation identity entry=compute cps="))
            && stderr.contains(&format!("provider={provider_sha} adapters=none")),
        "the admitted identity must name the provider digest: {stderr:?}"
    );
}

#[test]
fn the_os_sandbox_env_keeps_a_project_capability_run_working() {
    if !austral_cranelift_bridge::sandbox::supported() {
        eprintln!("[gap] worker OS sandbox needs unprivileged user namespaces on this host");
        return;
    }
    let dir = scratch("sandbox-project");
    let provider = provider_library(
        &dir,
        "sandboxadd",
        "#[no_mangle]\n\
         pub extern \"C\" fn rs_add(a: i64, b: i64) -> i64 { a + b }\n",
    );
    let project = project_document(
        &dir,
        "SandboxProject",
        &provider,
        &["rs_add"],
        &["rs_add"],
        "read,write",
    );
    let austral = fake_front_end(&dir, &cps("compute", calls_two("rs_add", 3, 4)));
    let out = Command::new(env!("CARGO_BIN_EXE_umbrella"))
        .env("AUSTRALVM_UMBRELLA_WORKER_OS_SANDBOX", "1")
        .args(["--supervised", "--deadline-ms", "30000"])
        .arg("--project")
        .arg(&project)
        .arg("--austral")
        .arg(&austral)
        .arg("--entry")
        .arg("compute")
        .arg("--")
        .arg(dir.join("M.aum"))
        .output()
        .expect("run umbrella");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "stdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(stdout.contains("RESULT 7"), "stdout was {stdout:?}");
}

/// The worker's pin begins where the driver's ends: only the provider's path
/// crosses the process boundary, so the worker opens the image once and maps
/// that descriptor (`PinnedImage::open` + `load_pinned`). Its admission line
/// reports the descriptor count, and the worker's stderr is surfaced when it
/// exits — so the call below is deliberately one the document does not grant:
/// the run must fail *after* admission, which is what makes the line readable
/// from outside the process.
#[test]
fn the_supervised_worker_maps_the_provider_through_its_own_held_descriptor() {
    let dir = scratch("provider-held");
    let provider = provider_library(
        &dir,
        "held",
        "#[no_mangle]\n\
         pub extern \"C\" fn rs_add(a: i64, b: i64) -> i64 { a + b }\n",
    );
    let project = project_document(
        &dir,
        "HeldProvider",
        &provider,
        &["rs_add"],
        &["rs_add"],
        "read,write",
    );
    let austral = fake_front_end(&dir, &cps("compute", calls("rs_other", 7)));
    let out = run_script(
        &dir,
        &austral,
        &[
            "--supervised",
            "--deadline-ms",
            "30000",
            "--project",
            project.to_str().expect("project path"),
        ],
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success(),
        "an ungranted call is not success: {stderr}"
    );
    assert!(
        stderr.contains("umbrella_worker: admitted provider")
            && stderr.contains("(mapped through 1 held descriptor(s))"),
        "the worker must open the provider once and map that descriptor: {stderr}"
    );
}

/// A supervised project run that performs a real capability operation: the
/// module opens and closes its directory capability. The capability table
/// belongs to the worker process, so `RESULT 0` cannot be produced by a driver
/// install — and the same CPS without a capability set returns a negative code
/// instead of a handle.
#[test]
fn a_supervised_project_run_exercises_a_capability_verb() {
    let dir = scratch("capability-verb");
    let provider = provider_library(
        &dir,
        "add",
        "#[no_mangle]\n\
         pub extern \"C\" fn rs_add(a: i64, b: i64) -> i64 { a + b }\n",
    );
    let project = project_document(
        &dir,
        "SupervisedProject",
        &provider,
        // The grant list is the call ABI the worker binds; `rs_add` is only the
        // trusted artifact pin here. Since no granted symbol is provided by the
        // library, the worker maps it without binding anything.
        &["rs_cap_dir_open", "rs_cap_close"],
        &["rs_add"],
        "read,write",
    );
    let austral = fake_front_end(&dir, &cps("compute", open_and_close_capability()));
    let run = |project: &Path| -> Output {
        run_script(
            &dir,
            &austral,
            &[
                "--supervised",
                "--deadline-ms",
                "30000",
                "--project",
                project.to_str().expect("project path"),
            ],
        )
    };
    let out = run(&project);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "stdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stdout.contains("RESULT 0"),
        "open then close must succeed only with the installed set: {stdout:?}"
    );
    // The control: the same CPS under a document with no capabilities. It
    // parses and the grants still authorize the calls, so the negative answer
    // is the missing table, not a denied symbol.
    let without = project_without_capabilities(&project);
    let control = run(&without);
    let control_out = String::from_utf8_lossy(&control.stdout);
    let value = control_out
        .trim()
        .strip_prefix("RESULT ")
        .and_then(|n| n.parse::<i64>().ok())
        .unwrap_or_else(|| panic!("no RESULT in {control_out:?}"));
    assert!(
        value < 0,
        "without an installed capability set the verbs must fail: {control_out:?}"
    );
    assert!(!control_out.contains("RESULT 0"), "{control_out:?}");
}

/// A supervised project run that writes and reads a file through the capability
/// verbs with real path and data buffers. The module builds the path as a
/// `Span` constant, decomposes it with `__slot_get`, and hands both the path and
/// a heap buffer to `rs_cap_write`; it then reads the file back into a second
/// buffer and returns its first word. The value can only survive the round trip
/// if the worker's installed set performed both operations, and the test also
/// checks the bytes on disk with `std::fs` rather than trusting the module.
#[test]
fn a_supervised_project_run_writes_and_reads_through_a_capability() {
    let dir = scratch("capability-write-read");
    let word: i64 = 0x0102_0304_0506_0708;
    let provider = provider_library(
        &dir,
        "add",
        "#[no_mangle]\n\
         pub extern \"C\" fn rs_add(a: i64, b: i64) -> i64 { a + b }\n",
    );
    let project = project_document(
        &dir,
        "SupervisedProject",
        &provider,
        // The worker binds the provider ABI from these grants; no provider
        // symbol is provided here, so the library is mapped without binding.
        &["rs_cap_dir_open", "rs_cap_write", "rs_cap_read"],
        &["rs_add"],
        "create,read,write",
    );
    let austral = fake_front_end(
        &dir,
        &cps(
            "compute",
            write_and_read_capability(word, app("rs_cap_dir_open", &[])),
        ),
    );
    let run = |project: &Path| -> Output {
        run_script(
            &dir,
            &austral,
            &[
                "--supervised",
                "--deadline-ms",
                "30000",
                "--project",
                project.to_str().expect("project path"),
            ],
        )
    };
    let out = run(&project);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "stdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert_eq!(
        stdout.trim(),
        format!("RESULT {word}"),
        "the read-back word must be the one written: {stdout:?} stderr {stderr:?}"
    );
    let written = dir.join("state").join("note.txt");
    let bytes = std::fs::read(&written).unwrap_or_else(|e| {
        panic!("the module's write must reach {}: {e}", written.display())
    });
    assert_eq!(
        bytes,
        word.to_le_bytes(),
        "the file bytes are the independent oracle for the write"
    );

    // The control: the same CPS under a document with no capability set. The
    // grants still authorize every call, so a non-negative answer would mean
    // the verbs did not need the installed table.
    std::fs::remove_file(&written).expect("clear the first run's file");
    let without = project_without_capabilities(&project);
    let control = run(&without);
    let control_out = String::from_utf8_lossy(&control.stdout);
    let value = control_out
        .trim()
        .strip_prefix("RESULT ")
        .and_then(|n| n.parse::<i64>().ok())
        .unwrap_or_else(|| panic!("no RESULT in {control_out:?}"));
    assert_ne!(value, word, "without capabilities the call cannot succeed: {control_out:?}");
    assert!(
        !written.exists(),
        "the refusing run must not create the file: {control_out:?}"
    );
}

/// A network operation the capability does not provide is answered with its own
/// code (`-11`, `CAP_ERR_UNSUPPORTED`) rather than falling through to a library
/// default. The same CPS distinguishes the three answers a caller can get: `udp`
/// is a named-but-unprovided operation (`-11`), an unknown word (`smtp`) is not a
/// network operation at all (`-5`), and with no `network` block the capability
/// has no policy (`-5`), which is what makes the first answer a policy decision
/// and not a blanket refusal.
#[test]
fn a_supervised_project_run_answers_an_unprovided_network_operation() {
    let dir = scratch("capability-net-unsupported");
    let provider = provider_library(
        &dir,
        "add",
        "#[no_mangle]\n\
         pub extern \"C\" fn rs_add(a: i64, b: i64) -> i64 { a + b }\n",
    );
    let project = project_with_network(
        &project_document(
            &dir,
            "SupervisedProject",
            &provider,
            &["rs_cap_net_unsupported"],
            &["rs_add"],
            "read",
        ),
        9,
    );
    let austral = fake_front_end(&dir, &cps("compute", unsupported_verb("udp")));
    let run = |project: &Path| -> String {
        let out = run_script(
            &dir,
            &austral,
            &[
                "--supervised",
                "--deadline-ms",
                "30000",
                "--project",
                project.to_str().expect("project path"),
            ],
        );
        assert!(
            out.status.success(),
            "an unsupported operation is a returned code, not a driver failure: stderr {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    assert_eq!(
        run(&project),
        "RESULT -11",
        "`udp` is not provided by an outbound-TCP capability"
    );
    assert_eq!(
        run(&project_without_network(&project)),
        "RESULT -5",
        "with no network block there is no policy to answer with `-11`"
    );

    let unknown = fake_front_end(&dir, &cps("compute", unsupported_verb("smtp")));
    let out = run_script(
        &dir,
        &unknown,
        &[
            "--supervised",
            "--deadline-ms",
            "30000",
            "--project",
            project_with_network(&project, 9).to_str().expect("project path"),
        ],
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "RESULT -5",
        "an unknown word is refused as a non-operation, not reported as unsupported"
    );
}

/// A path the module deletes reads as missing afterwards: the answer is `-7`
/// (`CAP_ERR_NOT_FOUND`), not a stale copy and not a generic refusal. The
/// independent oracle is the filesystem — nothing but the module's own
/// `rs_cap_delete` removed `state/note.txt`, so the file's absence and the code
/// agree. The control is the identical write-and-read generation without the
/// delete: `RESULT <word>` plus the bytes on disk, which is what makes `-7` the
/// deletion rather than a document whose write or read right is missing.
#[test]
fn a_supervised_project_run_reads_a_path_it_deleted_as_not_found() {
    let dir = scratch("capability-delete-read");
    let word: i64 = 0x5152_5354_5556_5758;
    let provider = provider_library(
        &dir,
        "add",
        "#[no_mangle]\n\
         pub extern \"C\" fn rs_add(a: i64, b: i64) -> i64 { a + b }\n",
    );
    let project = project_document(
        &dir,
        "SupervisedProject",
        &provider,
        &[
            "rs_cap_dir_open",
            "rs_cap_write",
            "rs_cap_delete",
            "rs_cap_read",
        ],
        &["rs_add"],
        "create,read,write,delete",
    );
    let run = |buffer: &[u8]| -> (String, Output) {
        let austral = fake_front_end(&dir, buffer);
        let out = run_script(
            &dir,
            &austral,
            &[
                "--supervised",
                "--deadline-ms",
                "30000",
                "--project",
                project.to_str().expect("project path"),
            ],
        );
        (String::from_utf8_lossy(&out.stdout).trim().to_string(), out)
    };

    let written = dir.join("state").join("note.txt");
    let (stdout, out) = run(&cps(
        "compute",
        write_delete_read(word, app("rs_cap_dir_open", &[])),
    ));
    assert!(
        out.status.success(),
        "a missing file is a returned code, not a driver failure: stderr {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        stdout, "RESULT -7",
        "a deleted path is `CAP_ERR_NOT_FOUND`: stderr {:?}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        !written.exists(),
        "the module's delete must leave no file at {}: it is the oracle for the code",
        written.display()
    );

    // The control: the same write and the same read, with the delete left out.
    // A word here is what attributes the `-7` to the removal and not to the
    // verb, the handle, or the document's rights.
    let (control, control_run) = run(&cps(
        "compute",
        write_and_read_capability(word, app("rs_cap_dir_open", &[])),
    ));
    assert!(
        control_run.status.success(),
        "the control must run: stderr {}",
        String::from_utf8_lossy(&control_run.stderr)
    );
    assert_eq!(
        control, format!("RESULT {word}"),
        "without the delete the same generation reads the word back"
    );
    let bytes = std::fs::read(&written).unwrap_or_else(|e| {
        panic!("the control's write must reach {}: {e}", written.display())
    });
    assert_eq!(
        bytes,
        word.to_le_bytes(),
        "the control leaves the file the refused read looked for"
    );
}

/// A revoked capability handle is refused before any syscall, in the worker that
/// installed it. The module writes once, calls `rs_cap_revoke` on its own
/// directory handle, and writes again: the answer is `-8` (`CAP_ERR_REVOKED`),
/// and the first write's bytes are still on disk because revocation withdraws the
/// authority, it does not undo the work. The control runs the *same two writes*
/// without the revoke: `RESULT 8`, so the `-8` is the withdrawal and not the
/// second write.
#[test]
fn a_supervised_project_run_refuses_a_revoked_capability() {
    let dir = scratch("capability-revoke");
    let word: i64 = 0x4142_4344_4546_4748;
    let provider = provider_library(
        &dir,
        "add",
        "#[no_mangle]\n\
         pub extern \"C\" fn rs_add(a: i64, b: i64) -> i64 { a + b }\n",
    );
    let project = project_document(
        &dir,
        "SupervisedProject",
        &provider,
        &["rs_cap_dir_open", "rs_cap_write", "rs_cap_revoke"],
        &["rs_add"],
        "create,write",
    );
    let run = |body: Vec<u8>| -> Output {
        let austral = fake_front_end(&dir, &cps("compute", body));
        run_script(
            &dir,
            &austral,
            &[
                "--supervised",
                "--deadline-ms",
                "30000",
                "--project",
                project.to_str().expect("project path"),
            ],
        )
    };
    let out = run(write_revoke_write(word, app("rs_cap_dir_open", &[])));
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "a revoked handle is a returned code, not a driver failure: stdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert_eq!(
        stdout.trim(),
        "RESULT -8",
        "the second write uses a revoked handle: {stdout:?} stderr {stderr:?}"
    );
    let written = dir.join("state").join("note.txt");
    assert_eq!(
        std::fs::read(&written).expect("the admitted write must land"),
        word.to_le_bytes(),
        "revocation withdraws the handle, it does not remove what it wrote"
    );

    std::fs::remove_file(&written).expect("clear the revoked run's file");
    let control = run(write_twice(word, app("rs_cap_dir_open", &[])));
    let control_out = String::from_utf8_lossy(&control.stdout);
    assert_eq!(
        control_out.trim(),
        "RESULT 8",
        "without the revoke the second write lands: stderr {:?}",
        String::from_utf8_lossy(&control.stderr)
    );
}

/// The whole capability set can be revoked from the module. The module writes
/// once, calls `rs_cap_revoke_all`, then writes again through the same handle:
/// the answer is `-8` (`CAP_ERR_REVOKED`), and the first write's bytes are still
/// on disk. A second run writes once, revokes the set, then opens a new handle:
/// the open itself is refused with `-5` (`CAP_ERR_REFUSED`, the code
/// `rs_cap_dir_open` uses for any open error), so the whole set is gone and not
/// only the first handle. The control runs the same two writes without the revoke:
/// `RESULT 8`, which attributes both refusals to the withdrawal.
#[test]
fn a_supervised_project_run_refuses_a_revoked_capability_set() {
    let dir = scratch("capability-revoke-all");
    let word: i64 = 0x5152_5354_5556_5758;
    let provider = provider_library(
        &dir,
        "add",
        "#[no_mangle]\n\
         pub extern \"C\" fn rs_add(a: i64, b: i64) -> i64 { a + b }\n",
    );
    let project = project_document(
        &dir,
        "SupervisedProject",
        &provider,
        &["rs_cap_dir_open", "rs_cap_write", "rs_cap_revoke_all"],
        &["rs_add"],
        "create,write",
    );
    let run = |body: Vec<u8>| -> Output {
        let austral = fake_front_end(&dir, &cps("compute", body));
        run_script(
            &dir,
            &austral,
            &[
                "--supervised",
                "--deadline-ms",
                "30000",
                "--project",
                project.to_str().expect("project path"),
            ],
        )
    };
    let written = dir.join("state").join("note.txt");
    let out = run(write_revoke_all_write(word, app("rs_cap_dir_open", &[])));
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "a revoked set is a returned code, not a driver failure: stdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert_eq!(
        stdout.trim(),
        "RESULT -8",
        "the write after revoke_all uses a revoked set: {stdout:?} stderr {stderr:?}"
    );
    assert_eq!(
        std::fs::read(&written).expect("the admitted write must land"),
        word.to_le_bytes(),
        "revocation withdraws the capability set, it does not remove what it wrote"
    );

    std::fs::remove_file(&written).expect("clear the revoked run's file");
    let opened = run(write_revoke_all_open(word, app("rs_cap_dir_open", &[])));
    let opened_stdout = String::from_utf8_lossy(&opened.stdout);
    let opened_stderr = String::from_utf8_lossy(&opened.stderr);
    assert!(
        opened.status.success(),
        "a refused open is a returned code, not a driver failure: stdout:\n{opened_stdout}\nstderr:\n{opened_stderr}"
    );
    assert_eq!(
        opened_stdout.trim(),
        "RESULT -5",
        "a fresh open after revoke_all is refused: {opened_stdout:?} stderr {opened_stderr:?}"
    );
    assert!(
        written.exists(),
        "the pre-revoke write still landed before the refused open"
    );

    std::fs::remove_file(&written).expect("clear the open run's file");
    let control = run(write_twice(word, app("rs_cap_dir_open", &[])));
    let control_out = String::from_utf8_lossy(&control.stdout);
    assert_eq!(
        control_out.trim(),
        "RESULT 8",
        "without the revoke the second write lands: stderr {:?}",
        String::from_utf8_lossy(&control.stderr)
    );
}

/// A path that leaves the capability root is refused in the worker, and nothing
/// is written outside the root. The module supplies `../escaped.txt`; the answer
/// is `-5` (`CAP_ERR_REFUSED`, which is what `FsError::Escape` maps to), and the
/// file at the instance directory — one level *above* `state/` — must not exist.
/// The control writes `note.txt` through the same handle and lands it under
/// `state/`, so the refusal is the path and not the verb.
#[test]
fn a_supervised_project_run_refuses_a_path_that_leaves_its_root() {
    let dir = scratch("capability-escape");
    let word: i64 = 0x3132_3334_3536_3738;
    let provider = provider_library(
        &dir,
        "add",
        "#[no_mangle]\n\
         pub extern \"C\" fn rs_add(a: i64, b: i64) -> i64 { a + b }\n",
    );
    let project = project_document(
        &dir,
        "SupervisedProject",
        &provider,
        &["rs_cap_dir_open", "rs_cap_write"],
        &["rs_add"],
        "create,write",
    );
    let run = |name: &str| -> Output {
        let austral = fake_front_end(
            &dir,
            &cps("compute", write_named(name, word, app("rs_cap_dir_open", &[]))),
        );
        run_script(
            &dir,
            &austral,
            &[
                "--supervised",
                "--deadline-ms",
                "30000",
                "--project",
                project.to_str().expect("project path"),
            ],
        )
    };
    let out = run("../escaped.txt");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "a refused write is a returned code, not a driver failure: stdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert_eq!(
        stdout.trim(),
        "RESULT -5",
        "`..` leaves the root: {stdout:?} stderr {stderr:?}"
    );
    let escaped = dir.join("escaped.txt");
    assert!(
        !escaped.exists(),
        "nothing may be written outside the root: {}",
        escaped.display()
    );

    let control = run("note.txt");
    let control_out = String::from_utf8_lossy(&control.stdout);
    assert_eq!(
        control_out.trim(),
        "RESULT 8",
        "a path inside the root is admitted: stderr {:?}",
        String::from_utf8_lossy(&control.stderr)
    );
    assert_eq!(
        std::fs::read(dir.join("state").join("note.txt")).expect("the control must land"),
        word.to_le_bytes(),
        "the control's bytes are the word written"
    );
}

/// The document's `quota_bytes` is applied in the worker, cumulatively across
/// writes rather than as a per-file size. Quota 12 admits the first 8-byte write
/// and refuses the second (`-6`, `CAP_ERR_TOO_LONG`) — the charge is taken before
/// the descriptor opens, so the file keeps the first write's bytes. The control
/// raises the same document's quota to 4096: the identical CPS then returns `8`
/// from the second write, which is what makes the refusal a quota rather than a
/// broken verb.
#[test]
fn a_supervised_project_run_refuses_a_write_past_its_quota() {
    let dir = scratch("capability-quota");
    let word: i64 = 0x2122_2324_2526_2728;
    let provider = provider_library(
        &dir,
        "add",
        "#[no_mangle]\n\
         pub extern \"C\" fn rs_add(a: i64, b: i64) -> i64 { a + b }\n",
    );
    let project = project_with_quota(
        &project_document(
            &dir,
            "SupervisedProject",
            &provider,
            &["rs_cap_dir_open", "rs_cap_write"],
            &["rs_add"],
            "create,write",
        ),
        12,
    );
    let austral = fake_front_end(
        &dir,
        &cps(
            "compute",
            write_twice(word, app("rs_cap_dir_open", &[])),
        ),
    );
    let run = |project: &Path| -> Output {
        run_script(
            &dir,
            &austral,
            &[
                "--supervised",
                "--deadline-ms",
                "30000",
                "--project",
                project.to_str().expect("project path"),
            ],
        )
    };
    let out = run(&project);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "a refused write is a returned code, not a driver failure: stdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert_eq!(
        stdout.trim(),
        "RESULT -6",
        "the second write passes the 12-byte quota: {stdout:?} stderr {stderr:?}"
    );
    let written = dir.join("state").join("note.txt");
    assert_eq!(
        std::fs::read(&written).expect("the admitted write must land"),
        word.to_le_bytes(),
        "a refused write is never charged, so the admitted one's bytes stay"
    );

    std::fs::remove_file(&written).expect("clear the refused run's file");
    let roomy = run(&project_with_quota(&project, 4096));
    let control = String::from_utf8_lossy(&roomy.stdout);
    assert_eq!(
        control.trim(),
        "RESULT 8",
        "with room, the same CPS writes twice: stderr {:?}",
        String::from_utf8_lossy(&roomy.stderr)
    );
    assert_eq!(
        std::fs::read(&written).expect("the control's write must land"),
        word.to_le_bytes(),
        "the control's file holds the word as well"
    );
}

/// A declared root, addressed only by index: the worker opens root 1 (the
/// document's `roots` entry, never a path from the module), writes and reads a
/// file under it, and the same verbs are refused when that root carries only
/// `read`. An index the host never approved is refused too, so the module can
/// choose among approved roots but cannot invent one.
#[test]
fn a_supervised_project_run_opens_a_declared_root_by_index() {
    let dir = scratch("capability-root-index");
    let word: i64 = 0x1112_1314_1516_1718;
    let provider = provider_library(
        &dir,
        "add",
        "#[no_mangle]\n\
         pub extern \"C\" fn rs_add(a: i64, b: i64) -> i64 { a + b }\n",
    );
    let project = project_with_root(
        &project_document(
            &dir,
            "SupervisedProject",
            &provider,
            &["rs_cap_open_root", "rs_cap_write", "rs_cap_read"],
            &["rs_add"],
            "read",
        ),
        "data",
        "create,read,write",
    );
    let opening = app("rs_cap_open_root", &[int_lit(1)]);
    let austral = fake_front_end(
        &dir,
        &cps("compute", write_and_read_capability(word, opening)),
    );
    let run = |austral: &Path, project: &Path| -> Output {
        run_script(
            &dir,
            austral,
            &[
                "--supervised",
                "--deadline-ms",
                "30000",
                "--project",
                project.to_str().expect("project path"),
            ],
        )
    };
    let out = run(&austral, &project);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "stdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert_eq!(
        stdout.trim(),
        format!("RESULT {word}"),
        "root 1 must answer both verbs: {stdout:?} stderr {stderr:?}"
    );
    // An approved root is a directory inside the instance's state dir, which
    // the capability set provisions when absent.
    let written = dir.join("state").join("data").join("note.txt");
    assert_eq!(
        std::fs::read(&written).unwrap_or_else(|e| {
            panic!("the write must land under the declared root: {e}")
        }),
        word.to_le_bytes(),
        "the file under `data/` is the independent oracle"
    );

    // The same root with `read` only: the handle opens, but the write is
    // refused, so no file appears and the read-back word cannot be produced.
    std::fs::remove_file(&written).expect("clear the first run's file");
    let read_only = project_with_root(&project, "data", "read");
    let refused = run(&austral, &read_only);
    assert!(
        refused.status.success(),
        "a refused verb is still a value: {}",
        String::from_utf8_lossy(&refused.stderr)
    );
    assert_ne!(
        String::from_utf8_lossy(&refused.stdout).trim(),
        format!("RESULT {word}"),
        "a read-only root cannot answer the write/read round trip"
    );
    assert!(!written.exists(), "the refused write must create nothing");

    // An index the document never declared is refused by the host.
    let unapproved = fake_front_end(&dir, &cps("compute", calls("rs_cap_open_root", 9)));
    let out = run(&unapproved, &project);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let value = stdout
        .trim()
        .strip_prefix("RESULT ")
        .and_then(|n| n.parse::<i64>().ok())
        .unwrap_or_else(|| panic!("no RESULT in {stdout:?}"));
    assert!(
        value < 0,
        "an index with no approved root must be refused: {stdout:?}"
    );
}

/// A granted loopback endpoint through the supervised worker: the module opens
/// a net capability, dials the endpoint the *document* approves, writes `PING`,
/// reads the reply and returns its length. The listener is an independent peer
/// in the test process, so `RESULT 4` also means the bytes really crossed the
/// socket. The control removes only the `network` block: every verb stays
/// granted, so a refusal there is the missing policy, not a denied symbol.
#[test]
fn a_supervised_project_run_dials_a_granted_loopback_endpoint() {
    use std::io::{Read, Write};

    let dir = scratch("capability-network");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().expect("local addr").port();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept one dial");
        let mut request = [0u8; 4];
        stream.read_exact(&mut request).expect("read the request");
        assert_eq!(&request, b"PING", "the module must send its own bytes");
        stream.write_all(b"PONG").expect("reply");
    });

    let provider = provider_library(
        &dir,
        "add",
        "#[no_mangle]\n\
         pub extern \"C\" fn rs_add(a: i64, b: i64) -> i64 { a + b }\n",
    );
    let project = project_with_network(
        &project_document(
            &dir,
            "SupervisedProject",
            &provider,
            &[
                "rs_cap_net_open",
                "rs_cap_net_dial",
                "rs_cap_net_write",
                "rs_cap_net_read",
                "rs_cap_net_shutdown",
            ],
            &["rs_add"],
            "read",
        ),
        port,
    );
    let austral = fake_front_end(&dir, &cps("compute", ping_loopback(port, 0)));
    let run = |project: &Path| -> Output {
        run_script(
            &dir,
            &austral,
            &[
                "--supervised",
                "--deadline-ms",
                "30000",
                "--project",
                project.to_str().expect("project path"),
            ],
        )
    };
    let out = run(&project);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "stdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert_eq!(
        stdout.trim(),
        "RESULT 4",
        "the reply length is the answer: {stdout:?} stderr {stderr:?}"
    );
    server.join().expect("the listener must see the dial and reply");

    // The control: the same grants and CPS, no `network` block. A second
    // listener must stay unaccepted, so a negative RESULT is the policy.
    let control_listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind control");
    control_listener
        .set_nonblocking(true)
        .expect("non-blocking control listener");
    let text = std::fs::read_to_string(&project).expect("read project document");
    let mut document: serde_json::Value = serde_json::from_str(&text).expect("parse document");
    document["capabilities"]
        .as_object_mut()
        .expect("capabilities object")
        .remove("network");
    let control = dir.join("project-without-network.json");
    std::fs::write(&control, document.to_string()).expect("write control document");
    let refused = run(&control);
    let control_out = String::from_utf8_lossy(&refused.stdout);
    let value = control_out
        .trim()
        .strip_prefix("RESULT ")
        .and_then(|n| n.parse::<i64>().ok())
        .unwrap_or_else(|| panic!("no RESULT in {control_out:?}"));
    assert!(value < 0, "no network grant means no dial: {control_out:?}");
    assert!(
        matches!(
            control_listener.accept(),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock
        ),
        "the refusing run must not reach a listener"
    );
}

/// The second half of the network authority: the document approves the endpoint
/// by name, but the address it resolves to lies outside every approved range,
/// so the dial is refused before a socket is opened. The same listener is then
/// reached when the range admits loopback, which is what makes the refusal the
/// range rather than a listener that never worked.
#[test]
fn a_supervised_project_run_refuses_a_dial_outside_the_approved_ranges() {
    use std::io::{Read, Write};

    let dir = scratch("capability-network-range");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().expect("local addr").port();
    listener
        .set_nonblocking(true)
        .expect("non-blocking listener");

    let provider = provider_library(
        &dir,
        "add",
        "#[no_mangle]\n\
         pub extern \"C\" fn rs_add(a: i64, b: i64) -> i64 { a + b }\n",
    );
    // The endpoint is exactly the one the test listens on; only the range list
    // excludes it, so the dial must fail on the resolved address.
    let project = project_with_allow_ips(
        &project_with_network(
            &project_document(
                &dir,
                "SupervisedProject",
                &provider,
                &[
                    "rs_cap_net_open",
                    "rs_cap_net_dial",
                    "rs_cap_net_write",
                    "rs_cap_net_read",
                    "rs_cap_net_shutdown",
                ],
                &["rs_add"],
                "read",
            ),
            port,
        ),
        &["10.0.0.0/8"],
    );
    let austral = fake_front_end(&dir, &cps("compute", ping_loopback(port, 0)));
    let run = |project: &Path| -> Output {
        run_script(
            &dir,
            &austral,
            &[
                "--supervised",
                "--deadline-ms",
                "30000",
                "--project",
                project.to_str().expect("project path"),
            ],
        )
    };
    let value = |out: &Output| -> i64 {
        let stdout = String::from_utf8_lossy(&out.stdout);
        stdout
            .trim()
            .strip_prefix("RESULT ")
            .and_then(|n| n.parse::<i64>().ok())
            .unwrap_or_else(|| {
                panic!(
                    "no RESULT in {stdout:?}, stderr {:?}",
                    String::from_utf8_lossy(&out.stderr)
                )
            })
    };

    let out = run(&project);
    assert!(
        out.status.success(),
        "a refused dial is a value, not a crash: stderr {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        value(&out),
        -5,
        "a resolved address outside the ranges is `CAP_ERR_REFUSED`"
    );
    assert!(
        matches!(
            listener.accept(),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock
        ),
        "the refused dial must not reach a listener"
    );

    // The control: the same endpoint and document with a range that admits
    // loopback. The same CPS then completes the ping, so the listener was
    // reachable all along.
    listener
        .set_nonblocking(false)
        .expect("blocking control listener");
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept the admitted dial");
        let mut request = [0u8; 4];
        stream.read_exact(&mut request).expect("read the request");
        assert_eq!(&request, b"PING", "the module must send its own bytes");
        stream.write_all(b"PONG").expect("reply");
    });
    let admitting = project_with_allow_ips(&project, &["127.0.0.1"]);
    let admitted = run(&admitting);
    assert_eq!(
        value(&admitted),
        4,
        "the admitted dial must complete: stderr {:?}",
        String::from_utf8_lossy(&admitted.stderr)
    );
    server.join().expect("the listener must see the admitted dial");
}

/// The TLS mode: the module dials with `tls = 1` and the worker completes a
/// real handshake against a peer the document's trust anchor signs, so `RESULT
/// 4` means `PING` crossed an encrypted connection and `PONG` came back. The
/// control is the same CPS and endpoint with **no** anchor in the document:
/// `-10` (`CAP_ERR_TLS`) is the refusal to fall back to plaintext, and the
/// second listener is never accepted.
#[test]
fn a_supervised_project_run_dials_a_tls_endpoint_with_the_documents_anchor() {
    use std::io::{Read, Write};

    let dir = scratch("capability-network-tls");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().expect("local addr").port();
    let (anchor, config) = tls_identity(&dir, std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST));
    let server = std::thread::spawn(move || {
        let (socket, _) = listener.accept().expect("accept the TLS dial");
        let connection = rustls::ServerConnection::new(config).expect("server connection");
        let mut stream = rustls::StreamOwned::new(connection, socket);
        let mut request = [0u8; 4];
        stream
            .read_exact(&mut request)
            .expect("read the request over TLS");
        assert_eq!(&request, b"PING", "the module's bytes must arrive over TLS");
        stream.write_all(b"PONG").expect("reply");
        let _ = stream.flush();
    });

    let provider = provider_library(
        &dir,
        "add",
        "#[no_mangle]\n\
         pub extern \"C\" fn rs_add(a: i64, b: i64) -> i64 { a + b }\n",
    );
    let project = project_with_ca(
        &project_with_network(
            &project_document(
                &dir,
                "SupervisedProject",
                &provider,
                &[
                    "rs_cap_net_open",
                    "rs_cap_net_dial",
                    "rs_cap_net_write",
                    "rs_cap_net_read",
                    "rs_cap_net_shutdown",
                ],
                &["rs_add"],
                "read",
            ),
            port,
        ),
        anchor
            .file_name()
            .expect("anchor file name")
            .to_str()
            .expect("anchor name is UTF-8"),
    );
    let austral = fake_front_end(&dir, &cps("compute", ping_loopback(port, 1)));
    let run = |project: &Path| -> Output {
        run_script(
            &dir,
            &austral,
            &[
                "--supervised",
                "--deadline-ms",
                "30000",
                "--project",
                project.to_str().expect("project path"),
            ],
        )
    };
    let value = |out: &Output| -> i64 {
        let stdout = String::from_utf8_lossy(&out.stdout);
        stdout
            .trim()
            .strip_prefix("RESULT ")
            .and_then(|n| n.parse::<i64>().ok())
            .unwrap_or_else(|| {
                panic!(
                    "no RESULT in {stdout:?}, stderr {:?}",
                    String::from_utf8_lossy(&out.stderr)
                )
            })
    };

    let out = run(&project);
    assert!(
        out.status.success(),
        "a completed TLS ping is success: stderr {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        value(&out),
        4,
        "the reply length is the answer: stderr {:?}",
        String::from_utf8_lossy(&out.stderr)
    );
    server.join().expect("the TLS peer must complete the ping");

    // The control: a document with no trust anchor. `tls = 1` must be refused
    // rather than downgraded, so no plaintext socket is ever opened.
    let plaintext = std::net::TcpListener::bind("127.0.0.1:0").expect("bind control");
    let control_port = plaintext.local_addr().expect("control addr").port();
    plaintext
        .set_nonblocking(true)
        .expect("non-blocking control listener");
    // The replacement block approves the control listener's port and drops
    // `ca`, so this CPS must dial that port for the anchor to be the variable.
    let no_anchor = project_with_network(&project, control_port);
    let control_austral = fake_front_end(&dir, &cps("compute", dial_only(control_port, 1)));
    let refused = run_script(
        &dir,
        &control_austral,
        &[
            "--supervised",
            "--deadline-ms",
            "30000",
            "--project",
            no_anchor.to_str().expect("control project path"),
        ],
    );
    assert_eq!(
        value(&refused),
        -10,
        "TLS without an anchor is `CAP_ERR_TLS`, not a downgrade"
    );
    assert!(
        matches!(
            plaintext.accept(),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock
        ),
        "the refused dial must not reopen the socket in plaintext"
    );
}

/// A CA-signed certificate for a name the dial did not ask for is refused. The
/// preceding case proves the anchor makes a verified round trip possible; this
/// one proves the anchor is not merely "any certificate from this CA": the
/// document is identical (approved endpoint and range included), the only
/// difference is that the server's certificate names `127.0.0.2` while the
/// module dials `127.0.0.1`. Hostname verification therefore has to fire, and
/// because the bridge finishes the handshake inside the dial, the refusal is
/// `rs_cap_net_dial`'s own `-10` (`CAP_ERR_TLS`) rather than a plaintext one.
#[test]
fn a_supervised_project_run_refuses_a_tls_peer_with_a_mismatched_name() {
    use std::io::Read;

    let dir = scratch("capability-network-tls-mismatch");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().expect("local addr").port();
    // The certificate is signed by the trusted CA but names a different
    // loopback address than the one the module dials.
    let (anchor, config) = tls_identity(
        &dir,
        std::net::IpAddr::V4(std::net::Ipv4Addr::new(127, 0, 0, 2)),
    );
    let server = std::thread::spawn(move || {
        let (socket, _) = listener.accept().expect("accept the TCP connection");
        let connection = rustls::ServerConnection::new(config).expect("server connection");
        let mut stream = rustls::StreamOwned::new(connection, socket);
        let mut request = [0u8; 4];
        assert!(
            stream.read_exact(&mut request).is_err(),
            "a certificate for 127.0.0.2 must not complete a handshake for 127.0.0.1"
        );
    });

    let provider = provider_library(
        &dir,
        "add",
        "#[no_mangle]\n\
         pub extern \"C\" fn rs_add(a: i64, b: i64) -> i64 { a + b }\n",
    );
    let project = project_with_ca(
        &project_with_network(
            &project_document(
                &dir,
                "SupervisedProject",
                &provider,
                &["rs_cap_net_open", "rs_cap_net_dial"],
                &["rs_add"],
                "read",
            ),
            port,
        ),
        anchor
            .file_name()
            .expect("anchor file name")
            .to_str()
            .expect("anchor name is UTF-8"),
    );
    let austral = fake_front_end(&dir, &cps("compute", dial_only(port, 1)));
    let out = run_script(
        &dir,
        &austral,
        &[
            "--supervised",
            "--deadline-ms",
            "30000",
            "--project",
            project.to_str().expect("project path"),
        ],
    );
    assert!(
        out.status.success(),
        "a refused dial is a returned code, not a driver failure: stderr {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        stdout.trim(),
        "RESULT -10",
        "a mismatched certificate is `CAP_ERR_TLS`: stderr {:?}",
        String::from_utf8_lossy(&out.stderr)
    );
    server.join().expect("the TLS peer must observe the failed handshake");
}

/// An expired certificate from the trusted CA is refused. The certificate's
/// name matches the dial (`127.0.0.1`) and its chain ends in the document's
/// anchor, so the only defect is its validity window: the leaf expired in 2020
/// while the CA is valid through 2031. The run returns `-10` (`CAP_ERR_TLS`)
/// and the peer never sees a request, which is what makes validity a check
/// rather than a chain-presence check.
#[test]
fn a_supervised_project_run_refuses_an_expired_tls_peer() {
    use std::io::Read;

    let dir = scratch("capability-network-tls-expired");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().expect("local addr").port();
    let (anchor, config) = tls_identity_with(
        &dir,
        std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
        true,
    );
    let server = std::thread::spawn(move || {
        let (socket, _) = listener.accept().expect("accept the TCP connection");
        let connection = rustls::ServerConnection::new(config).expect("server connection");
        let mut stream = rustls::StreamOwned::new(connection, socket);
        let mut request = [0u8; 4];
        assert!(
            stream.read_exact(&mut request).is_err(),
            "an expired certificate must not complete a handshake"
        );
    });

    let provider = provider_library(
        &dir,
        "add",
        "#[no_mangle]\n\
         pub extern \"C\" fn rs_add(a: i64, b: i64) -> i64 { a + b }\n",
    );
    let project = project_with_ca(
        &project_with_network(
            &project_document(
                &dir,
                "SupervisedProject",
                &provider,
                &["rs_cap_net_open", "rs_cap_net_dial"],
                &["rs_add"],
                "read",
            ),
            port,
        ),
        anchor
            .file_name()
            .expect("anchor file name")
            .to_str()
            .expect("anchor name is UTF-8"),
    );
    let austral = fake_front_end(&dir, &cps("compute", dial_only(port, 1)));
    let out = run_script(
        &dir,
        &austral,
        &[
            "--supervised",
            "--deadline-ms",
            "30000",
            "--project",
            project.to_str().expect("project path"),
        ],
    );
    assert!(
        out.status.success(),
        "a refused dial is a returned code, not a driver failure: stderr {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        stdout.trim(),
        "RESULT -10",
        "an expired certificate is `CAP_ERR_TLS`: stderr {:?}",
        String::from_utf8_lossy(&out.stderr)
    );
    server.join().expect("the TLS peer must observe the failed handshake");
}

/// U23 mTLS: the project document names a client certificate and key, and the
/// worker's TLS dial presents them when the peer demands client auth. The
/// control removes only the identity pair: the same document and the same
/// demanding peer then make the handshake fail with `CAP_ERR_TLS` (`-10`), so
/// the positive run's `RESULT 4` depends on the presented certificate.
#[test]
fn a_supervised_project_run_presents_a_client_certificate_when_the_peer_demands_it() {
    use std::io::{Read, Write};

    let dir = scratch("capability-network-mtls");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().expect("local addr").port();
    let (anchor, config, client_cert, client_key) = mtls_identity(&dir);
    let server = std::thread::spawn(move || {
        let (socket, _) = listener.accept().expect("accept the TLS dial");
        let connection = rustls::ServerConnection::new(config).expect("server connection");
        let mut stream = rustls::StreamOwned::new(connection, socket);
        let mut request = [0u8; 4];
        stream
            .read_exact(&mut request)
            .expect("a client matching the required identity completes the handshake");
        assert_eq!(&request, b"PING", "the module's bytes must arrive over mTLS");
        stream.write_all(b"PONG").expect("reply");
        let _ = stream.flush();
    });

    let provider = provider_library(
        &dir,
        "add",
        "#[no_mangle]\n\
         pub extern \"C\" fn rs_add(a: i64, b: i64) -> i64 { a + b }\n",
    );
    let project = project_with_client_identity(
        &project_with_ca(
            &project_with_network(
                &project_document(
                    &dir,
                    "SupervisedProject",
                    &provider,
                    &[
                        "rs_cap_net_open",
                        "rs_cap_net_dial",
                        "rs_cap_net_write",
                        "rs_cap_net_read",
                        "rs_cap_net_shutdown",
                    ],
                    &["rs_add"],
                    "read",
                ),
                port,
            ),
            anchor.file_name().expect("anchor name").to_str().expect("utf8"),
        ),
        client_cert.file_name().expect("cert name").to_str().expect("utf8"),
        client_key.file_name().expect("key name").to_str().expect("utf8"),
    );
    let austral = fake_front_end(&dir, &cps("compute", ping_loopback(port, 1)));
    let out = run_script(
        &dir,
        &austral,
        &[
            "--supervised",
            "--deadline-ms",
            "30000",
            "--project",
            project.to_str().expect("project path"),
        ],
    );
    assert!(
        out.status.success(),
        "a completed mTLS ping is success: stderr {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        stdout.trim(),
        "RESULT 4",
        "the mTLS reply length is the answer: stderr {:?}",
        String::from_utf8_lossy(&out.stderr)
    );
    server.join().expect("the demanding TLS peer must complete the ping");

    // Control: the same project without a client identity. The demanding peer
    // receives no certificate, so the worker's handshake must fail with -10.
    let control_listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind control");
    let control_port = control_listener.local_addr().expect("control addr").port();
    let control_dir = dir.join("control");
    std::fs::create_dir_all(&control_dir).expect("control dir");
    let (_control_anchor, control_config, _, _) = mtls_identity(&control_dir);
    let control_server = std::thread::spawn(move || {
        let (socket, _) = control_listener.accept().expect("accept the control dial");
        let connection = rustls::ServerConnection::new(control_config).expect("server connection");
        let mut stream = rustls::StreamOwned::new(connection, socket);
        let mut request = [0u8; 4];
        stream.read_exact(&mut request).is_err()
    });
    let control = project_with_ca(
        &project_with_network(
            &project_document(
                &dir,
                "SupervisedProject",
                &provider,
                &[
                    "rs_cap_net_open",
                    "rs_cap_net_dial",
                    "rs_cap_net_write",
                    "rs_cap_net_read",
                    "rs_cap_net_shutdown",
                ],
                &["rs_add"],
                "read",
            ),
            control_port,
        ),
        "control/mtls-ca.der",
    );
    let control_austral = fake_front_end(&dir, &cps("compute", ping_loopback(control_port, 1)));
    let refused = run_script(
        &dir,
        &control_austral,
        &[
            "--supervised",
            "--deadline-ms",
            "30000",
            "--project",
            control.to_str().expect("control project path"),
        ],
    );
    assert!(
        refused.status.success(),
        "a refused mTLS exchange is a returned code, not a driver failure: stderr {}",
        String::from_utf8_lossy(&refused.stderr)
    );
    let control_stdout = String::from_utf8_lossy(&refused.stdout);
    let control_result = control_stdout
        .trim()
        .strip_prefix("RESULT ")
        .and_then(|n| n.parse::<i64>().ok())
        .unwrap_or_else(|| {
            panic!(
                "no RESULT in {control_stdout:?}, stderr {:?}",
                String::from_utf8_lossy(&refused.stderr)
            )
        });
    // The TLS 1.3 client finishes its own handshake before the server's
    // client-auth alert reaches it, so the refusal surfaces on the first
    // read as an error or EOF, never as the 4-byte PONG.
    assert!(
        control_result <= 0,
        "a missing client identity must not complete the exchange, got {control_result}"
    );
    assert!(
        control_server.join().expect("the demanding control peer exits"),
        "the demanding peer must see the client handshake fail"
    );
}

/// A peer that accepts the connection and then says nothing is bounded by the
/// document's per-operation deadline, not by the worker's process deadline. The
/// block is granted with `timeout_ms: 300` while the run's `--deadline-ms` is
/// 30 s; the peer holds the socket open for 1.5 s without replying, so a read
/// that returned would return 0 (a closed socket) and a read that blocked
/// would be ended by the parent as a worker death with no `RESULT`. Getting
/// `-9` (`CAP_ERR_TIMEOUT`) back inside the parent's deadline is therefore the
/// document's timeout firing in the worker.
#[test]
fn a_supervised_project_run_times_out_a_silent_network_peer() {
    let dir = scratch("capability-network-timeout");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().expect("local addr").port();
    let server = std::thread::spawn(move || {
        let (socket, _) = listener.accept().expect("accept the dial");
        // Hold the connection open past the document's deadline without ever
        // reading or writing, so the client's read hits its socket timeout
        // instead of observing a clean EOF.
        std::thread::sleep(Duration::from_millis(1500));
        drop(socket);
    });

    let provider = provider_library(
        &dir,
        "add",
        "#[no_mangle]\n\
         pub extern \"C\" fn rs_add(a: i64, b: i64) -> i64 { a + b }\n",
    );
    let project = project_with_timeout(
        &project_with_network(
            &project_document(
                &dir,
                "SupervisedProject",
                &provider,
                &[
                    "rs_cap_net_open",
                    "rs_cap_net_dial",
                    "rs_cap_net_write",
                    "rs_cap_net_read",
                    "rs_cap_net_shutdown",
                ],
                &["rs_add"],
                "read",
            ),
            port,
        ),
        300,
    );
    let austral = fake_front_end(&dir, &cps("compute", ping_loopback(port, 0)));
    let started = Instant::now();
    let out = run_script(
        &dir,
        &austral,
        &[
            "--supervised",
            "--deadline-ms",
            "30000",
            "--project",
            project.to_str().expect("project path"),
        ],
    );
    server.join().expect("the silent peer must accept the dial");
    assert!(
        out.status.success(),
        "a timed-out read is a returned code, not a driver failure: stderr {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        stdout.trim(),
        "RESULT -9",
        "a silent peer is `CAP_ERR_TIMEOUT`: stderr {:?}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "the document's 300 ms deadline, not the 30 s process deadline, ended the read: {:?}",
        started.elapsed()
    );
}

/// The peer allowlist is enforced through the supervised worker, from the
/// document's `capabilities.peers` and nothing else. A request to a configured
/// peer gets an id (`1`, the first request on a fresh handle), the same request
/// is still pending when queried, and a peer the document did not name is
/// refused at `send` with the ABI's bad-argument code. Nothing settles a
/// request in a worker, so a delivery would mean a transport ran that no part
/// of this run installed: `sink.log` must not exist.
#[test]
fn a_supervised_project_run_queues_a_request_for_a_configured_peer() {
    let dir = scratch("capability-peer-send");
    let provider = provider_library(
        &dir,
        "add",
        "#[no_mangle]\n\
         pub extern \"C\" fn rs_add(a: i64, b: i64) -> i64 { a + b }\n",
    );
    // The `network` block is what makes `rs_cap_net_open` issue a `Net` handle;
    // no endpoint is dialed here, so the port is only a valid approval.
    let project = project_with_peers(
        &project_with_network(
            &project_document(
                &dir,
                "SupervisedProject",
                &provider,
                &["rs_cap_net_open", "rs_cap_send", "rs_cap_query"],
                &["rs_add"],
                "read",
            ),
            9,
        ),
        &["sink"],
    );
    let run = |body: Vec<u8>, project: &Path| -> Output {
        let austral = fake_front_end(&dir, &cps("compute", body));
        run_script(
            &dir,
            &austral,
            &[
                "--supervised",
                "--deadline-ms",
                "30000",
                "--project",
                project.to_str().expect("project path"),
            ],
        )
    };
    let result = |out: &Output| -> i64 {
        let stdout = String::from_utf8_lossy(&out.stdout);
        stdout
            .trim()
            .strip_prefix("RESULT ")
            .and_then(|n| n.parse::<i64>().ok())
            .unwrap_or_else(|| {
                panic!(
                    "no RESULT in {stdout:?}, stderr {:?}",
                    String::from_utf8_lossy(&out.stderr)
                )
            })
    };

    let out = run(send_to_peer("sink", false), &project);
    assert!(
        out.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        result(&out),
        1,
        "a configured peer gets the first request id"
    );
    let sink = dir.join("state").join("sink.log");
    assert!(
        !sink.exists(),
        "a queued request is not a delivered one: {}",
        sink.display()
    );

    // Nothing settles the request, so `query` reports it as pending rather than
    // as an answer or a refusal.
    let pending = run(send_to_peer("sink", true), &project);
    assert_eq!(
        result(&pending),
        0,
        "a queued request stays pending: stderr {:?}",
        String::from_utf8_lossy(&pending.stderr)
    );

    // The control: only the peer list changes. The same CPS now names a peer
    // the document did not approve, and `send` refuses it with -4 (bad
    // argument) instead of queueing it.
    let other = project_with_peers(&project, &["other"]);
    let refused = run(send_to_peer("sink", false), &other);
    assert_eq!(
        result(&refused),
        -4,
        "a peer outside the document's list is refused: stderr {:?}",
        String::from_utf8_lossy(&refused.stderr)
    );
    assert!(
        !sink.exists(),
        "a refused peer must not reach the sink: {}",
        sink.display()
    );
}

/// The worker's address-space cap is real, and it fires at two different
/// points. The JIT reserves 4 GiB of address space for its arena, so a cap
/// below that kills the worker *before* it enters the generation (no effect is
/// possible, retryable), while a cap above it lets the generation run and makes
/// its own oversized allocation fail (a null read, after entry). The unbounded
/// run is the control: the same 8 GiB allocation succeeds there, so the two
/// failures are attributable to the cap rather than to this host.
#[test]
fn a_supervised_run_bounds_the_workers_address_space() {
    let dir = scratch("memory-cap");
    let generation = allocate_and_deref(8 * 1024 * 1024 * 1024);

    let unbounded = run(&dir, &cps("compute", generation.clone()), &["--supervised"]);
    let stdout = String::from_utf8_lossy(&unbounded.stdout);
    let stderr = String::from_utf8_lossy(&unbounded.stderr);
    assert!(
        unbounded.status.success(),
        "without a cap the same allocation must succeed: stdout {stdout:?} stderr {stderr:?}"
    );
    assert!(stdout.contains("RESULT 0"), "the zeroed buffer reads back as 0");

    // Above the arena reservation but below the generation's demand: the
    // generation runs, its allocation fails, and the read faults.
    let after = run(
        &dir,
        &cps("compute", generation.clone()),
        &["--supervised", "--worker-memory-mb", "6144"],
    );
    let stdout = String::from_utf8_lossy(&after.stdout);
    let stderr = String::from_utf8_lossy(&after.stderr);
    assert!(
        !after.status.success(),
        "a fault under the cap is never success: stdout {stdout:?}"
    );
    assert!(
        stderr.contains("memory 6144 MiB"),
        "the driver must report the bound it applied: {stderr:?}"
    );
    assert!(
        stderr.contains("before replying") && stderr.contains("after entering its generation"),
        "the generation started, so an effect may have applied: {stderr:?}"
    );

    // Below the arena reservation: the worker dies before any generation
    // exists, which is the retryable side of the effect boundary.
    let before = run(
        &dir,
        &cps("compute", generation),
        &["--supervised", "--worker-memory-mb", "128"],
    );
    let stderr = String::from_utf8_lossy(&before.stderr);
    assert!(!before.status.success(), "the worker cannot load under 128 MiB");
    assert!(
        stderr.contains("before replying"),
        "the worker must report an exit without a reply: {stderr:?}"
    );
    assert!(
        !stderr.contains("after entering its generation"),
        "the arena reservation fails before any generation runs: {stderr:?}"
    );

    // A cap that no supervised run would read is a usage error, not a no-op.
    let misuse = run(
        &dir,
        &cps("compute", returns(0)),
        &["--worker-memory-mb", "128"],
    );
    assert_eq!(misuse.status.code(), Some(2), "usage errors exit 2");
    assert!(
        String::from_utf8_lossy(&misuse.stderr)
            .contains("`--worker-memory-mb` requires `--supervised`"),
        "the refusal must name the option"
    );
}

/// The driver preflights stages but not capability rights, so a malformed right
/// reaches the worker. Its refusal before serving is what proves the worker is
/// the one constructing the capability set rather than the driver.
#[test]
fn a_supervised_project_with_unconstructible_capabilities_is_refused() {
    let dir = scratch("project-cap-refusal");
    let provider = provider_library(
        &dir,
        "add",
        "#[no_mangle]\n\
         pub extern \"C\" fn rs_add(a: i64, b: i64) -> i64 { a + b }\n",
    );
    let project = project_with_missing_ca(&project_document(
        &dir,
        "SupervisedProject",
        &provider,
        &["rs_add"],
        &["rs_add"],
        "read,write",
    ));
    let austral = fake_front_end(&dir, &cps("compute", calls_two("rs_add", 3, 4)));
    let out = run_script(
        &dir,
        &austral,
        &[
            "--supervised",
            "--deadline-ms",
            "30000",
            "--project",
            project.to_str().expect("project path"),
        ],
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "an invalid right is not success");
    assert!(
        stderr.contains("cannot construct capabilities"),
        "the worker must refuse its own capability set: {stderr:?}"
    );
}

/// A file the module renames is readable under its new name, in the worker that
/// installed the capability. The generation writes `note.txt`, renames it to
/// `moved.txt` and reads `moved.txt` back — a name it never wrote — so the word
/// it returns could only come from the file having moved. The oracle is the
/// filesystem: `state/note.txt` no longer exists and `state/moved.txt` holds the
/// exact bytes. The control renames a name the capability does not hold: `-7`
/// (`CAP_ERR_NOT_FOUND`), so a verb that answered `0` without touching the
/// filesystem would not produce that answer.
#[test]
fn a_supervised_project_run_renames_a_file_it_then_reads() {
    let dir = scratch("capability-rename");
    let word: i64 = 0x6162_6364_6566_6768;
    let provider = provider_library(
        &dir,
        "add",
        "#[no_mangle]\n\
         pub extern \"C\" fn rs_add(a: i64, b: i64) -> i64 { a + b }\n",
    );
    let project = project_document(
        &dir,
        "SupervisedProject",
        &provider,
        &[
            "rs_cap_dir_open",
            "rs_cap_write",
            "rs_cap_read",
            "rs_cap_rename",
        ],
        &["rs_add"],
        "create,read,write,rename",
    );
    let run = |buffer: &[u8]| -> (String, Output) {
        let austral = fake_front_end(&dir, buffer);
        let out = run_script(
            &dir,
            &austral,
            &[
                "--supervised",
                "--deadline-ms",
                "30000",
                "--project",
                project.to_str().expect("project path"),
            ],
        );
        (String::from_utf8_lossy(&out.stdout).trim().to_string(), out)
    };

    let (stdout, out) = run(&cps(
        "compute",
        rename_and_read(word, app("rs_cap_dir_open", &[])),
    ));
    assert!(
        out.status.success(),
        "a rename is a returned code, not a driver failure: stderr {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        stdout,
        format!("RESULT {word}"),
        "the value read from the new name is what the rename moved: stderr {:?}",
        String::from_utf8_lossy(&out.stderr)
    );

    let state = dir.join("state");
    assert!(
        !state.join("note.txt").exists(),
        "the old name must not survive the rename: it is the oracle for the code"
    );
    let moved = state.join("moved.txt");
    assert_eq!(
        std::fs::read(&moved).expect("the renamed file must exist under its new name"),
        word.to_le_bytes(),
        "the bytes move with the name, they are not rewritten"
    );

    // The control: the same verb, with a name the capability does not hold.
    let (control, control_run) = run(&cps(
        "compute",
        rename_missing("gone.txt", "never.txt", app("rs_cap_dir_open", &[])),
    ));
    assert!(
        control_run.status.success(),
        "a missing source is a returned code, not a driver failure: stderr {}",
        String::from_utf8_lossy(&control_run.stderr)
    );
    assert_eq!(
        control, "RESULT -7",
        "renaming a name the capability does not hold is `CAP_ERR_NOT_FOUND`"
    );
    assert!(
        !state.join("never.txt").exists(),
        "a refused rename must not create its target"
    );
}

#[test]
fn a_deadline_without_supervision_is_a_usage_error() {
    let dir = scratch("usage");
    let out = run(&dir, &cps("compute", returns(7)), &["--deadline-ms", "300"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "stderr was {stderr:?}");
    assert!(
        stderr.contains("`--deadline-ms` requires `--supervised`"),
        "stderr was {stderr:?}"
    );
}
