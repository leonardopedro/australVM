//! CLI contracts for the `modhost` binary (adapted from celld).
//!
//! These run the real binary, not the library: usage errors must exit 2 with
//! a message + usage line, `--help` must exit 0 with usage on stdout, option
//! values must be strict (no silent defaults, no silently dropped `--args`
//! tokens), and `--json` must emit one parseable object per line on stdout
//! while the human transcript outside it stays unchanged.

use std::path::{Path, PathBuf};
use std::process::Command;

fn modhost(args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_modhost"))
        .args(args)
        .output()
        .expect("modhost binary runs");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn demo_manifest() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/modules/demo_hosted/module.toml")
}

// --- minimal module fixture, same shape tests/module_tests.rs builds ------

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

fn cps_v1_with_name(func_name: &str, body: &[u8]) -> Vec<u8> {
    let mut buf = Vec::new();
    write_u32(&mut buf, 0x43505331);
    write_u32(&mut buf, 1);
    write_str(&mut buf, func_name);
    write_u32(&mut buf, 0);
    buf.push(0);
    write_u32(&mut buf, body.len() as u32);
    buf.extend_from_slice(body);
    buf
}

fn body_return_const(val: i64) -> Vec<u8> {
    let mut body = Vec::new();
    body.push(0x07);
    body.push(0x01);
    write_i64(&mut body, val);
    body
}

/// A one-function module whose entry takes named parameters, so a body can
/// read back a word the host passed it.
fn cps_module_with_params(func_name: &str, params: &[&str], body: &[u8]) -> Vec<u8> {
    let mut buf = Vec::new();
    write_u32(&mut buf, 0x43505331);
    write_u32(&mut buf, 1);
    write_str(&mut buf, func_name);
    write_u32(&mut buf, params.len() as u32);
    for p in params {
        write_str(&mut buf, p);
    }
    buf.push(0);
    write_u32(&mut buf, body.len() as u32);
    buf.extend_from_slice(body);
    buf
}

/// `return <name>;` — reads one parameter back out of the call.
fn body_return_var(name: &str) -> Vec<u8> {
    let mut body = Vec::new();
    body.push(0x07);
    body.push(0x02);
    write_str(&mut body, name);
    body
}

fn make_module_dir(dir: &Path, name: &str, grants: &[&str], cps_data: &[u8]) {
    std::fs::create_dir_all(dir).unwrap();
    let grants_toml: Vec<String> = grants.iter().map(|g| format!("    \"{g}\",")).collect();
    let toml = format!(
        "[module]\nname = \"{name}\"\nversion = \"0.1.0\"\narchetypes = [\"austral_cps\"]\narchetype = \"austral_cps\"\nentry = \"run\"\n\n[grants]\nkernel = [\n{}\n]\n",
        grants_toml.join("\n")
    );
    std::fs::write(dir.join("module.toml"), toml).unwrap();
    std::fs::write(dir.join("module.cps"), cps_data).unwrap();
}

/// A module that serves a remote node: the manifest declares `node`, and the
/// entrypoint it exposes is granted by name.
fn temp_remote_module(name: &str, node: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("modhost_cli_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let toml = format!(
        "[module]\nname = \"{name}\"\nversion = \"0.1.0\"\narchetypes = [\"austral_cps\"]\narchetype = \"austral_cps\"\nentry = \"run\"\nnode = \"{node}\"\n\n[grants]\nkernel = [\"run\"]\n"
    );
    std::fs::write(dir.join("module.toml"), toml).unwrap();
    std::fs::write(
        dir.join("module.cps"),
        cps_v1_with_name("run", &body_return_const(7)),
    )
    .unwrap();
    dir
}

fn temp_module(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("modhost_cli_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    make_module_dir(
        &dir,
        name,
        &["uk_version"],
        &cps_v1_with_name("run", &body_return_const(42)),
    );
    dir
}

// --- usage discipline -----------------------------------------------------

#[test]
fn help_exits_zero_with_usage_on_stdout() {
    for args in [vec!["--help"], vec!["-h"], vec!["host", "--help"]] {
        let (code, stdout, stderr) = modhost(&args);
        assert_eq!(code, 0, "{args:?} should exit 0, stderr={stderr}");
        assert!(stdout.contains("usage:"), "{args:?}: usage on stdout");
        assert!(stdout.contains("modhost authorize"), "{args:?}");
    }
}

#[test]
fn unknown_option_is_a_usage_error() {
    let (code, stdout, stderr) = modhost(&["host", "/nonexistent", "--bogus"]);
    assert_eq!(code, 2);
    assert!(stdout.is_empty(), "usage errors stay off stdout");
    assert!(stderr.contains("unknown option"), "{stderr}");
    assert!(stderr.contains("usage:"), "{stderr}");
}

#[test]
fn missing_option_value_is_a_usage_error() {
    // A trailing --call used to keep the default entrypoint silently.
    let (code, _, stderr) = modhost(&["host", "/nonexistent", "--call"]);
    assert_eq!(code, 2);
    assert!(stderr.contains("--call requires a value"), "{stderr}");

    // A flag where a value belongs is not a value either.
    let (code, _, stderr) = modhost(&["host", "/nonexistent", "--call", "--repeat"]);
    assert_eq!(code, 2);
    assert!(stderr.contains("--call requires a value"), "{stderr}");
}

#[test]
fn malformed_repeat_is_a_usage_error() {
    // parse().unwrap_or(1) used to fall back to 1 silently.
    let (code, _, stderr) = modhost(&["host", "/nonexistent", "--repeat", "lots"]);
    assert_eq!(code, 2);
    assert!(stderr.contains("--repeat expects"), "{stderr}");
}

#[test]
fn non_integer_args_is_a_usage_error() {
    // Non-integer tokens used to be dropped silently, shifting every later
    // positional argument the module actually received.
    let (code, _, stderr) = modhost(&["host", "/nonexistent", "--args", "1", "oops"]);
    assert_eq!(code, 2);
    assert!(stderr.contains("--args expects integers"), "{stderr}");
}

#[test]
fn authorize_requires_exactly_three_positionals() {
    let (code, _, stderr) = modhost(&["authorize", "only-one.toml"]);
    assert_eq!(code, 2);
    assert!(stderr.contains("usage: modhost authorize"), "{stderr}");
}

// --- authorize decisions --------------------------------------------------

#[test]
fn authorize_human_allowed() {
    let m = demo_manifest();
    let (code, stdout, stderr) = modhost(&[
        "authorize",
        m.to_str().unwrap(),
        "demo_hosted",
        "uk_version",
    ]);
    assert_eq!(code, 0, "stderr={stderr}");
    assert!(stdout.starts_with("ALLOW: module 'demo_hosted' may Call 'uk_version'"));
}

#[test]
fn authorize_json_allowed_is_one_decision_object() {
    let m = demo_manifest();
    let (code, stdout, _) = modhost(&[
        "authorize",
        m.to_str().unwrap(),
        "demo_hosted",
        "uk_version",
        "--json",
    ]);
    assert_eq!(code, 0);
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).expect("one JSON object");
    assert_eq!(v["event"], "decision");
    assert_eq!(v["allowed"], true);
    assert_eq!(v["principal"], "demo_hosted");
    assert_eq!(v["symbol"], "uk_version");
}

#[test]
fn authorize_denied_is_exit_1_with_reason() {
    let m = demo_manifest();
    let manifest = m.to_str().unwrap();

    let (code, stdout, stderr) = modhost(&["authorize", manifest, "demo_hosted", "uk_not_granted"]);
    assert_eq!(code, 1);
    assert!(stdout.is_empty(), "deny is not an ALLOW line");
    assert!(stderr.contains("UK-4001 CallDenied"), "{stderr}");

    let (code, stdout, _) = modhost(&[
        "authorize",
        manifest,
        "demo_hosted",
        "uk_not_granted",
        "--json",
    ]);
    assert_eq!(code, 1);
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).expect("one JSON object");
    assert_eq!(v["event"], "decision");
    assert_eq!(v["allowed"], false);
    assert!(v["reason"].as_str().is_some(), "deny carries a reason");
}

#[test]
fn authorize_missing_manifest_is_usage_error_and_json_error_event() {
    let (code, _, stderr) = modhost(&["authorize", "/nonexistent/manifest.toml", "m", "uk_x"]);
    assert_eq!(code, 2);
    assert!(stderr.contains("cannot read manifest"), "{stderr}");

    let (code, stdout, _) = modhost(&[
        "authorize",
        "/nonexistent/manifest.toml",
        "m",
        "uk_x",
        "--json",
    ]);
    assert_eq!(code, 2);
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).expect("one JSON object");
    assert_eq!(v["event"], "error");
    assert_eq!(v["kind"], "manifest_unreadable");
}

// --- host: human transcript and --json events -----------------------------

#[test]
fn host_human_transcript_unchanged() {
    let dir = temp_module("human");
    let d = dir.to_str().unwrap();
    let (code, stdout, stderr) = modhost(&["host", d, "--call", "run", "--repeat", "3"]);
    assert_eq!(code, 0, "stderr={stderr}");
    assert!(
        stdout.contains("modhost: loaded 'human' v0.1.0 (1 functions, entry='run')"),
        "{stdout}"
    );
    assert_eq!(stdout.matches("run: 42").count(), 3, "{stdout}");
    assert!(stdout.contains("--- call 1/3 ---"), "{stdout}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn host_json_emits_loaded_and_call_events_per_line() {
    let dir = temp_module("json");
    let d = dir.to_str().unwrap();
    let (code, stdout, stderr) = modhost(&["host", d, "--call", "run", "--repeat", "2", "--json"]);
    assert_eq!(code, 0, "stderr={stderr}");

    let events: Vec<serde_json::Value> = stdout
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("line {l:?}: {e}")))
        .collect();
    assert!(events.iter().all(|e| e["event"].is_string()), "{stdout}");

    let loaded = &events[0];
    assert_eq!(loaded["event"], "loaded");
    assert_eq!(loaded["module"], "json");
    assert_eq!(loaded["functions"], 1);
    assert_eq!(loaded["entry"], "run");

    let calls: Vec<&serde_json::Value> = events.iter().filter(|e| e["event"] == "call").collect();
    assert_eq!(calls.len(), 2, "{stdout}");
    assert_eq!(calls[0]["result"], "42");
    assert_eq!(calls[0]["iteration"], 1);
    assert_eq!(calls[1]["iteration"], 2);
    assert!(
        !stdout.contains("--- call"),
        "no human headers under --json"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn host_load_failure_is_error_event_json_and_exit_1() {
    let (code, _, stderr) = modhost(&["host", "/nonexistent/module-dir", "--call", "run"]);
    assert_eq!(code, 1);
    assert!(stderr.contains("load failed"), "{stderr}");

    let (code, stdout, _) =
        modhost(&["host", "/nonexistent/module-dir", "--call", "run", "--json"]);
    assert_eq!(code, 1);
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).expect("one JSON object");
    assert_eq!(v["event"], "error");
    assert_eq!(v["kind"], "load_failed");
}

// D08: `--peer` is the receiver path, not the local one. The call is dispatched
// only for the node the module declares; a different peer, and a module that
// declares no node at all, are refused with UK-4001.
#[test]
fn peer_calls_are_served_only_for_the_declared_node() {
    let remote = temp_remote_module("remote", "node-7");
    let d = remote.to_str().unwrap();

    let (code, stdout, stderr) = modhost(&["host", d, "--call", "run", "--peer", "node-7"]);
    assert_eq!(code, 0, "stderr={stderr}");
    assert!(stdout.contains("run: 7"), "{stdout}");

    let (code, stdout, stderr) = modhost(&["host", d, "--call", "run", "--peer", "node-8"]);
    assert_eq!(code, 1, "a different peer must be refused");
    assert!(
        !stdout.contains("run: "),
        "no result for a refused call: {stdout}"
    );
    assert!(stderr.contains("cannot certify its own node"), "{stderr}");

    // A module with no `[module] node` is local: it has no remote authority.
    let local = temp_module("local_peer");
    let l = local.to_str().unwrap();
    let (code, _, stderr) = modhost(&["host", l, "--call", "run", "--peer", "node-7"]);
    assert_eq!(code, 1);
    assert!(stderr.contains("names no remote node"), "{stderr}");
    // The same module still runs locally: `--peer` chooses the path, it does not
    // change what a local call is allowed to do.
    let (code, stdout, _) = modhost(&["host", l, "--call", "run"]);
    assert_eq!(code, 0);
    assert!(stdout.contains("run: 42"), "{stdout}");

    let _ = std::fs::remove_dir_all(&remote);
    let _ = std::fs::remove_dir_all(&local);
}

// L9: the deployment half of `hand_ring_page`. `--ring-page` hands the module a
// control page inside its own arena and passes the four words `attachRing`
// takes to the entry, so the entry below returns the generation the *host*
// stamped rather than one the module made up.
#[test]
fn the_ring_page_is_handed_to_the_entry_as_four_words() {
    let dir = std::env::temp_dir().join(format!("modhost_cli_ringpage_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("module.toml"),
        "[module]\nname = \"ringmod\"\nversion = \"0.1.0\"\n\
         archetypes = [\"austral_cps\"]\narchetype = \"austral_cps\"\n\
         entry = \"run\"\n\n[limits]\nipc = \"ring\"\n\n[grants]\nkernel = []\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("module.cps"),
        cps_module_with_params(
            "run",
            &["base", "slots", "slotBytes", "generation"],
            &body_return_var("generation"),
        ),
    )
    .unwrap();
    let d = dir.to_str().unwrap();

    // The tier is the host's grant: the same manifest is refused at load on a
    // port-only host, before any page could be handed out.
    let (code, _, stderr) = modhost(&["host", d, "--ring-page"]);
    assert_eq!(code, 1, "a port-only host refuses the load");
    assert!(stderr.contains("LFI-7102"), "{stderr}");

    // With the grant the page exists and its four words are the call's
    // arguments: the entry returns the generation the host stamped on it (1,
    // not the module's own 0), and the page's layout is the one it was told.
    let (code, stdout, stderr) = modhost(&["host", d, "--allow-ring", "--ring-page"]);
    assert_eq!(code, 0, "stderr={stderr}");
    assert!(
        stdout.contains("(8x512 bytes, generation 1)"),
        "the host's layout and generation: {stdout}"
    );
    assert!(stdout.contains("run: 1"), "{stdout}");

    // `--json` reports the handoff as its own event, before the call it fed.
    let (code, stdout, stderr) = modhost(&["host", d, "--allow-ring", "--ring-page", "--json"]);
    assert_eq!(code, 0, "stderr={stderr}");
    let events: Vec<serde_json::Value> = stdout
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("line {l:?}: {e}")))
        .collect();
    let page = events
        .iter()
        .find(|e| e["event"] == "ring_page")
        .unwrap_or_else(|| panic!("no ring_page event: {stdout}"));
    assert_eq!(page["slots"], 8);
    assert_eq!(page["slot_bytes"], 512);
    assert_eq!(page["generation"], 1);
    assert_ne!(page["base"], 0, "the page is inside the module's arena");

    // The other direction: a host that would grant the tier still hands no page
    // to a manifest that never asked for it.
    let port = temp_module("ringpage_port");
    let p = port.to_str().unwrap();
    let (code, _, stderr) = modhost(&["host", p, "--allow-ring", "--ring-page"]);
    assert_eq!(code, 1, "a port manifest gets no page");
    assert!(stderr.contains("does not ask"), "{stderr}");

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&port);
}

// L11 tier 2: the host is the loop's owner, so the fixed-step contract in
// `tick.rs` is exercised through the real binary and not only as a library.
#[test]
fn the_tier_two_loop_drives_the_entry_at_a_named_rate() {
    let dir = temp_module("ticks");
    let d = dir.to_str().unwrap();

    let (code, stdout, stderr) = modhost(&["host", d, "--ticks", "3", "--tick-hz", "120"]);
    assert_eq!(code, 0, "stderr={stderr}");
    assert!(
        stdout.contains("tick driver at 120 Hz (8333333 ns step, 4166 µs frame budget)"),
        "{stdout}"
    );
    assert!(stdout.contains("--- tick 1/3 ---"), "{stdout}");
    assert_eq!(stdout.matches("run: 42").count(), 3, "{stdout}");
    assert!(
        stdout.contains("modhost: 3 ticks at 120 Hz (0 late, 0 overrun(s))"),
        "a paced loop misses no frame: {stdout}"
    );
    assert!(!stdout.contains("--- call"), "{stdout}");

    // `--json` reports each frame under its tick id and the run as one summary.
    let (code, stdout, stderr) = modhost(&["host", d, "--ticks", "2", "--json"]);
    assert_eq!(code, 0, "stderr={stderr}");
    let events: Vec<serde_json::Value> = stdout
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("line {l:?}: {e}")))
        .collect();
    let ids: Vec<u64> = events
        .iter()
        .filter(|e| e["event"] == "tick")
        .map(|e| e["id"].as_u64().expect("tick id"))
        .collect();
    assert_eq!(ids, vec![1, 2], "{stdout}");
    let summary = events
        .iter()
        .find(|e| e["event"] == "tick_summary")
        .unwrap_or_else(|| panic!("no summary: {stdout}"));
    assert_eq!(summary["hz"], 60);
    assert_eq!(summary["ticks"], 2);
    assert_eq!(summary["late"], 0);
    assert_eq!(summary["overruns"], 0);
    assert_eq!(summary["retired"], false);

    // The rate and the budget are refused before any frame runs (`LFI-7204`),
    // and the two loop flags are not silently merged.
    let cases = [
        (vec!["--ticks", "2", "--tick-hz", "59"], "LFI-7204"),
        (
            vec!["--ticks", "2", "--tick-budget-us", "20000"],
            "LFI-7204",
        ),
    ];
    for (args, code_name) in cases {
        let mut full = vec!["host", d];
        full.extend(args.iter().copied());
        let (code, _, stderr) = modhost(&full);
        assert_eq!(code, 1, "{args:?} must be refused: {stderr}");
        assert!(stderr.contains(code_name), "{args:?}: {stderr}");
    }
    let (code, _, stderr) = modhost(&["host", d, "--ticks", "2", "--repeat", "2"]);
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("different loops"), "{stderr}");
    let (code, _, stderr) = modhost(&["host", d, "--tick-hz", "60"]);
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("only apply with --ticks"), "{stderr}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn host_unknown_entrypoint_is_call_failed_event() {
    let dir = temp_module("badep");
    let d = dir.to_str().unwrap();
    let (code, stdout, stderr) = modhost(&["host", d, "--call", "no_such_ep", "--json"]);
    assert_eq!(code, 1);
    assert!(stderr.contains("call failed"), "{stderr}");
    // The stream carries the earlier `loaded` event first; the last object
    // is the error that decided the exit code.
    let last = stdout.lines().next_back().expect("at least one event");
    let v: serde_json::Value = serde_json::from_str(last).unwrap_or_else(|e| panic!("{last}: {e}"));
    assert_eq!(v["event"], "error");
    assert_eq!(v["kind"], "call_failed");
    assert_eq!(v["entrypoint"], "no_such_ep");
    let _ = std::fs::remove_dir_all(&dir);
}
