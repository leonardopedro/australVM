//! extended.md EX7d controls: root-only transitive delegation chains and
//! explicit callback allowlists in the manifest authorizer.

use austral_cranelift_bridge::auth::{
    is_callback_symbol, AuthorizationEngine, Decision, ManifestAuthEngine,
};

fn write_u32(buf: &mut Vec<u8>, v: u32) {
    buf.extend_from_slice(&v.to_le_bytes());
}
fn write_i64(buf: &mut Vec<u8>, v: i64) {
    buf.extend_from_slice(&v.to_le_bytes());
}
fn write_str(buf: &mut Vec<u8>, s: &str) {
    write_u32(buf, s.len() as u32);
    buf.extend_from_slice(s.as_bytes());
}

fn body_return_const(val: i64) -> Vec<u8> {
    let mut body = Vec::new();
    body.push(0x07);
    body.push(0x01);
    write_i64(&mut body, val);
    body
}

fn cps_v2_two(module: &str, a: &str, body_a: &[u8], b: &str, body_b: &[u8]) -> Vec<u8> {
    let mut buf = Vec::new();
    write_u32(&mut buf, 0x43505332);
    write_str(&mut buf, module);
    write_u32(&mut buf, 2);
    for (name, body) in [(a, body_a), (b, body_b)] {
        write_str(&mut buf, name);
        write_u32(&mut buf, 0); // param_count
        buf.push(0); // ret_type
        write_u32(&mut buf, body.len() as u32);
        buf.extend_from_slice(body);
    }
    buf
}

fn write_callback_module(dir: &std::path::Path, manifest: &str, cps: &[u8]) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("module.toml"), manifest).unwrap();
    std::fs::write(dir.join("module.cps"), cps).unwrap();
}

#[test]
fn an_unlisted_callback_fails_module_load_with_eperm() {
    use austral_cranelift_bridge::module::ModuleHost;
    let base = std::env::temp_dir().join("avm_ex7d_callback_load");
    let _ = std::fs::remove_dir_all(&base);
    let cps = cps_v2_two(
        "cb_mod",
        "run",
        &body_return_const(0),
        "cb_leak",
        &body_return_const(1),
    );
    let manifest_no_allow = r#"
[module]
name = "cb_mod"
version = "0.1.0"
archetypes = ["austral_cps"]
archetype = "austral_cps"
entry = "run"

[grants]
kernel = []
"#;
    let listed = base.join("listed");
    write_callback_module(&listed, manifest_no_allow, &cps);
    let mut host = ModuleHost::new();
    let err = match host.load(&listed) {
        Ok(_) => panic!("an unlisted callback export must be refused at load"),
        Err(err) => err,
    };
    assert!(err.contains("EPERM"), "expected EPERM, got: {err}");
    assert!(err.contains("cb_leak"), "refusal must name the callback: {err}");

    let manifest_allowed = manifest_no_allow.replace(
        "kernel = []",
        "kernel = []\nallow_callbacks = [\"cb_leak\"]",
    );
    let allowed = base.join("allowed");
    write_callback_module(&allowed, &manifest_allowed, &cps);
    let mut host = ModuleHost::new();
    let handle = host
        .load(&allowed)
        .expect("an allowlisted callback export must load");
    assert_eq!(handle.manifest.name, "cb_mod");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a_root_needs_its_own_grant_for_a_host_cap_verb() {
    let engine = ManifestAuthEngine::from_toml_str(
        r#"
[module]
name = "root"

[grants]
kernel = ["rs_cap_read"]
"#,
    )
    .unwrap();
    assert_eq!(engine.authorize("root", "Call", "rs_cap_read").unwrap(), Decision::Allow);
    assert_eq!(engine.authorize("root", "Call", "rs_cap_write").unwrap(), Decision::Deny);
    // A non-root with no chain gets nothing, even if the verb looks capable.
    assert_eq!(engine.authorize("dep", "Call", "rs_cap_read").unwrap(), Decision::Deny);
    // Ordinary kernel calls are unchanged.
    assert_eq!(engine.authorize("root", "Call", "uk_version").unwrap(), Decision::Deny);
}

#[test]
fn a_transitive_cap_verb_requires_an_explicit_root_declared_chain() {
    let engine = ManifestAuthEngine::from_toml_str(
        r#"
[module]
name = "root"

[grants]
kernel = ["rs_cap_read", "rs_cap_write", "uk_version"]

[[grants.delegation]]
via = ["lib_a", "lib_b"]
caps = ["rs_cap_read"]
"#,
    )
    .unwrap();
    assert_eq!(engine.authorize("lib_b", "Call", "rs_cap_read").unwrap(), Decision::Allow);
    // Only the last hop is authorized by the chain.
    assert_eq!(engine.authorize("lib_a", "Call", "rs_cap_read").unwrap(), Decision::Deny);
    // A verb the chain does not list stays denied even though the root holds it.
    assert_eq!(engine.authorize("lib_b", "Call", "rs_cap_write").unwrap(), Decision::Deny);
    assert_eq!(engine.authorize("stranger", "Call", "rs_cap_read").unwrap(), Decision::Deny);
    // A delegated dependency still cannot use ordinary ungranted kernel calls.
    assert_eq!(engine.authorize("lib_b", "Call", "uk_version").unwrap(), Decision::Deny);
}

#[test]
fn a_chain_cannot_lend_a_grant_the_root_does_not_hold() {
    let engine = ManifestAuthEngine::from_toml_str(
        r#"
[module]
name = "root"

[grants]
kernel = []

[[grants.delegation]]
via = ["dep"]
caps = ["rs_cap_read"]
"#,
    )
    .unwrap();
    assert_eq!(engine.authorize("dep", "Call", "rs_cap_read").unwrap(), Decision::Deny);
}

#[test]
fn a_malformed_delegation_is_refused_at_parse_time() {
    for manifest in [
        r#"
[module]
name = "root"
[[grants.delegation]]
via = []
caps = ["rs_cap_read"]
"#,
        r#"
[module]
name = "root"
[[grants.delegation]]
via = ["dep"]
caps = []
"#,
    ] {
        assert!(
            ManifestAuthEngine::from_toml_str(manifest).is_err(),
            "malformed delegation accepted: {manifest}"
        );
    }
}

#[test]
fn callback_exports_require_an_explicit_allowlist() {
    let engine = ManifestAuthEngine::from_toml_str(
        r#"
[module]
name = "root"

[grants]
kernel = []
allow_callbacks = ["cb_progress"]

[[grants.delegation]]
via = ["dep"]
caps = ["rs_cap_read"]
"#,
    )
    .unwrap();
    assert!(engine.callback_allowed("root", "cb_progress"));
    assert!(!engine.callback_allowed("root", "cb_other"));
    // A transitive dependency needs a chain ending at it and the root's list.
    assert!(engine.callback_allowed("dep", "cb_progress"));
    assert!(!engine.callback_allowed("dep", "cb_other"));
    assert!(!engine.callback_allowed("stranger", "cb_progress"));

    assert!(engine
        .check_exported_callbacks("root", ["run", "cb_progress"])
        .is_ok());
    let err = engine
        .check_exported_callbacks("root", ["run", "cb_unlisted"])
        .expect_err("unlisted callback must be refused");
    assert!(err.contains("EPERM"), "{err}");
    assert!(err.contains("cb_unlisted"), "{err}");
    let err = engine
        .check_exported_callbacks("root", ["callback_leak"])
        .expect_err("prefixed callback must be refused");
    assert!(err.contains("callback_leak"), "{err}");
    assert_eq!(engine.authorize("root", "Callback", "cb_progress").unwrap(), Decision::Allow);
    assert_eq!(engine.authorize("root", "Callback", "cb_other").unwrap(), Decision::Deny);
}

#[test]
fn callback_symbol_shape_is_explicit() {
    assert!(is_callback_symbol("cb_x"));
    assert!(is_callback_symbol("callback_x"));
    assert!(is_callback_symbol("tick__callback"));
    assert!(!is_callback_symbol("uk_version"));
    assert!(!is_callback_symbol("__sandbox_load"));
}
