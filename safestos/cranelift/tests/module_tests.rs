//! Integration tests for the persistent module hosting infrastructure (B8).
//!
//! Tests: load-once / call-many, manifest parsing, hot-swap with grant
//! escalation rejection, and entrypoint resolution.

use std::path::Path;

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

fn make_module_dir(dir: &Path, name: &str, grants: &[&str], cps_data: &[u8]) {
    std::fs::create_dir_all(dir).unwrap();
    let grants_toml: Vec<String> = grants.iter().map(|g| format!("    \"{g}\",")).collect();
    // H8: the loader's archetype resolver only maps registered harness
    // profiles, so the helper uses the austral_cps JIT profile ("actor" was
    // never a harness profile; it made every load fail the resolver).
    let toml = format!(
        "[module]\nname = \"{name}\"\nversion = \"0.1.0\"\narchetypes = [\"austral_cps\"]\narchetype = \"austral_cps\"\nentry = \"run\"\n\n[grants]\nkernel = [\n{}\n]\n",
        grants_toml.join("\n")
    );
    std::fs::write(dir.join("module.toml"), toml).unwrap();
    std::fs::write(dir.join("module.cps"), cps_data).unwrap();
}

/// A module that serves a remote node (`[module] node`). The receiver compares
/// that declared node with the peer its transport authenticated.
fn make_remote_module_dir(dir: &Path, name: &str, node: &str, grants: &[&str], cps_data: &[u8]) {
    std::fs::create_dir_all(dir).unwrap();
    let grants_toml: Vec<String> = grants.iter().map(|g| format!("    \"{g}\",")).collect();
    let toml = format!(
        "[module]\nname = \"{name}\"\nversion = \"0.1.0\"\narchetypes = [\"austral_cps\"]\narchetype = \"austral_cps\"\nentry = \"run\"\nnode = \"{node}\"\n\n[grants]\nkernel = [\n{}\n]\n",
        grants_toml.join("\n")
    );
    std::fs::write(dir.join("module.toml"), toml).unwrap();
    std::fs::write(dir.join("module.cps"), cps_data).unwrap();
}

#[test]
fn manifest_parses_correctly() {
    use austral_cranelift_bridge::module::ModuleManifest;
    let toml = r#"
[module]
name = "test_mod"
version = "1.2.3"
archetypes = ["actor", "data_source"]
entry = "run"

[grants]
kernel = ["uk_version", "uk_evolve"]
"#;
    let m = ModuleManifest::from_toml_str(toml).unwrap();
    assert_eq!(m.name, "test_mod");
    assert_eq!(m.version, "1.2.3");
    assert_eq!(m.archetypes, vec!["actor", "data_source"]);
    assert_eq!(m.entry, "run");
    assert_eq!(m.grants, vec!["uk_version", "uk_evolve"]);
}

#[test]
fn manifest_defaults() {
    use austral_cranelift_bridge::module::ModuleManifest;
    let toml = "[module]\nname = \"minimal\"\n";
    let m = ModuleManifest::from_toml_str(toml).unwrap();
    assert_eq!(m.name, "minimal");
    assert_eq!(m.version, "0.0.0");
    assert!(m.archetypes.is_empty());
    assert_eq!(m.entry, "run");
    assert!(m.grants.is_empty());
}

/// L7: `[limits] isolate = "process"` is an explicit choice; `"thread"` and
/// absence keep the in-process entry, and any other value is refused rather
/// than silently read as one of them.
#[test]
fn manifest_parses_the_isolation_choice() {
    use austral_cranelift_bridge::module::ModuleManifest;

    let absent = ModuleManifest::from_toml_str("[module]\nname = \"m\"\n").unwrap();
    assert!(!absent.isolate_process);

    let thread =
        ModuleManifest::from_toml_str("[module]\nname = \"m\"\n[limits]\nisolate = \"thread\"\n")
            .unwrap();
    assert!(!thread.isolate_process);

    let process =
        ModuleManifest::from_toml_str("[module]\nname = \"m\"\n[limits]\nisolate = \"process\"\n")
            .unwrap();
    assert!(process.isolate_process);

    for bad in [
        "[limits]\nisolate = \"worker\"\n",
        "[limits]\nisolate = true\n",
    ] {
        let toml = format!("[module]\nname = \"m\"\n{bad}");
        let error = ModuleManifest::from_toml_str(&toml).unwrap_err();
        assert!(error.contains("isolate"), "{error}");
    }
}

/// L7: a module with `isolate = "process"` still loads and returns its value;
/// the entry runs in a forked address space instead of on the caller's thread.
#[test]
fn an_isolated_module_runs_in_its_own_address_space() {
    use austral_cranelift_bridge::module::ModuleHost;

    let dir = std::env::temp_dir().join("modhost_test_isolated_call");
    let _ = std::fs::remove_dir_all(&dir);
    let cps = cps_v1_with_name("run", &body_return_const(42));
    make_module_dir(&dir, "isolated_call", &[], &cps);
    let manifest = std::fs::read_to_string(dir.join("module.toml"))
        .unwrap()
        .replace(
            "\n[grants]",
            "\n[limits]\nisolate = \"process\"\n\n[grants]",
        );
    std::fs::write(dir.join("module.toml"), manifest).unwrap();

    let mut host = ModuleHost::new();
    let handle = host.load(&dir).unwrap();
    assert!(handle.manifest.isolate_process);
    for _ in 0..3 {
        assert_eq!(host.call("isolated_call", "run", &[]).unwrap(), 42);
    }
    assert_eq!(host.get("isolated_call").unwrap().call_count, 3);

    let _ = std::fs::remove_dir_all(&dir);
}

/// L9: the IPC tier is a manifest *request* and a host *grant*. A port-only
/// host refuses `ipc = "ring"` at load (it never runs it as a port), and the
/// same manifest loads once the host grants the ring.
#[test]
fn the_ring_tier_is_granted_by_the_host_not_claimed_by_the_manifest() {
    use austral_cranelift_bridge::module::{ModuleHost, ModuleManifest};

    let base = "[module]\nname = \"ring_mod\"\nversion = \"0.1.0\"\n";
    assert!(!ModuleManifest::from_toml_str(base).unwrap().ipc_ring);
    let port = format!("{base}\n[limits]\nipc = \"port\"\n");
    assert!(!ModuleManifest::from_toml_str(&port).unwrap().ipc_ring);
    let ring = format!("{base}\n[limits]\nipc = \"ring\"\n");
    assert!(ModuleManifest::from_toml_str(&ring).unwrap().ipc_ring);
    // A value the loader does not know is refused, not read as the default.
    assert!(
        ModuleManifest::from_toml_str(&format!("{base}\n[limits]\nipc = \"shared\"\n")).is_err()
    );
    assert!(ModuleManifest::from_toml_str(&format!("{base}\n[limits]\nipc = true\n")).is_err());

    let dir = std::env::temp_dir().join("modhost_test_ipc_tier");
    let _ = std::fs::remove_dir_all(&dir);
    let cps = cps_v1_with_name("run", &body_return_const(7));
    make_module_dir(&dir, "ring_mod", &[], &cps);
    let manifest = std::fs::read_to_string(dir.join("module.toml"))
        .unwrap()
        .replace("\n[grants]", "\n[limits]\nipc = \"ring\"\n\n[grants]");
    std::fs::write(dir.join("module.toml"), manifest).unwrap();

    let mut host = ModuleHost::new();
    let error = match host.load(&dir) {
        Ok(_) => panic!("a port-only host cannot grant a ring"),
        Err(error) => error,
    };
    assert!(error.starts_with("LFI-7102"), "{error}");
    assert!(
        host.get("ring_mod").is_none(),
        "a refused module is not loaded"
    );

    host.set_ring_allowed(true);
    assert!(host.load(&dir).unwrap().manifest.ipc_ring);
    assert_eq!(host.call("ring_mod", "run", &[]).unwrap(), 7);

    let _ = std::fs::remove_dir_all(&dir);
}

/// L12: the GPU batch tier is a manifest *request* and a host *grant*. A host
/// that did not grant it refuses `gpu = "batch"` at load (LFI-7155) and loads
/// nothing; the same manifest loads once the host grants the tier. An unknown
/// value is refused rather than read as the default.
#[test]
fn the_gpu_tier_is_granted_by_the_host_not_claimed_by_the_manifest() {
    use austral_cranelift_bridge::module::{ModuleHost, ModuleManifest};

    let base = "[module]\nname = \"gpu_mod\"\nversion = \"0.1.0\"\n";
    assert!(!ModuleManifest::from_toml_str(base).unwrap().gpu_batch);
    let none = format!("{base}\n[limits]\ngpu = \"none\"\n");
    assert!(!ModuleManifest::from_toml_str(&none).unwrap().gpu_batch);
    let batch = format!("{base}\n[limits]\ngpu = \"batch\"\n");
    assert!(ModuleManifest::from_toml_str(&batch).unwrap().gpu_batch);
    assert!(
        ModuleManifest::from_toml_str(&format!("{base}\n[limits]\ngpu = \"device\"\n")).is_err()
    );
    assert!(ModuleManifest::from_toml_str(&format!("{base}\n[limits]\ngpu = true\n")).is_err());

    let dir = std::env::temp_dir().join("modhost_test_gpu_tier");
    let _ = std::fs::remove_dir_all(&dir);
    let cps = cps_v1_with_name("run", &body_return_const(7));
    make_module_dir(&dir, "gpu_mod", &[], &cps);
    let manifest = std::fs::read_to_string(dir.join("module.toml"))
        .unwrap()
        .replace("\n[grants]", "\n[limits]\ngpu = \"batch\"\n\n[grants]");
    std::fs::write(dir.join("module.toml"), manifest).unwrap();

    let mut host = ModuleHost::new();
    let error = match host.load(&dir) {
        Ok(_) => panic!("a host that did not grant GPU batches cannot grant this module"),
        Err(error) => error,
    };
    assert!(error.starts_with("LFI-7155"), "{error}");
    assert!(
        host.get("gpu_mod").is_none(),
        "a refused module is not loaded"
    );

    host.set_gpu_allowed(true);
    assert!(host.load(&dir).unwrap().manifest.gpu_batch);
    assert_eq!(host.call("gpu_mod", "run", &[]).unwrap(), 7);

    let _ = std::fs::remove_dir_all(&dir);
}

/// L12: the host-side entry point for a ring module's batch. The tier is
/// decided here in both directions (a manifest that did not ask has no batch
/// path; one that asked gets `LFI-7155` unless the host granted it), and a
/// granted host reads the page the host itself installed — an empty ring is a
/// refusal, not an empty batch.
#[cfg(feature = "gpu-batch")]
#[test]
fn a_gpu_batch_is_admitted_from_the_hosts_own_ring_page() {
    use austral_cranelift_bridge::ipc::{ring_init, RingLayout};
    use austral_cranelift_bridge::module::{ModuleHost, ModuleManifest, RingPage};
    use avm_gpu::batch::{Artifacts, BatchBudget};
    use avm_gpu::run::LimitsView;

    let asked = ModuleManifest::from_toml_str(
        "[module]\nname = \"gpu_mod\"\nversion = \"0.1.0\"\n\n[limits]\ngpu = \"batch\"\n",
    )
    .unwrap();
    let not_asked =
        ModuleManifest::from_toml_str("[module]\nname = \"gpu_mod\"\nversion = \"0.1.0\"\n")
            .unwrap();
    let artifacts = Artifacts::new();
    let limits = LimitsView {
        max_buffer_size: 1 << 30,
        max_storage_buffer_binding_size: 1 << 28,
        max_compute_workgroups_per_dimension: 65_535,
        max_compute_workgroup_size_x: 256,
    };
    let budget = BatchBudget::default();

    let layout = RingLayout::new(4, 1024);
    let mut page_mem = vec![0u8; layout.span()];
    ring_init(&mut page_mem, layout, 7).unwrap();
    let page = RingPage {
        base: page_mem.as_mut_ptr() as u64,
        layout,
        generation: 7,
    };

    let host = ModuleHost::new();
    let error = host
        .admit_gpu_batch(&not_asked, &page, &artifacts, &limits, &budget)
        .unwrap_err();
    assert!(error.starts_with("LFI-7155"), "{error}");
    assert!(error.contains("does not ask"), "{error}");

    let error = host
        .admit_gpu_batch(&asked, &page, &artifacts, &limits, &budget)
        .unwrap_err();
    assert!(error.starts_with("LFI-7155"), "{error}");
    assert!(error.contains("does not grant"), "{error}");

    let mut granting = ModuleHost::new();
    granting.set_gpu_allowed(true);
    let error = granting
        .admit_gpu_batch(&asked, &page, &artifacts, &limits, &budget)
        .unwrap_err();
    assert!(
        error.contains("the ring holds no GPU batch to admit"),
        "{error}"
    );
}

#[test]
fn load_and_call_multiple_times() {
    use austral_cranelift_bridge::module::ModuleHost;

    let dir = std::env::temp_dir().join("modhost_test_load_call");
    let _ = std::fs::remove_dir_all(&dir);
    let cps = cps_v1_with_name("run", &body_return_const(42));
    make_module_dir(&dir, "test_load", &["uk_version"], &cps);

    let mut host = ModuleHost::new();
    let handle = host.load(&dir).unwrap();
    assert_eq!(handle.manifest.name, "test_load");
    assert_eq!(handle.function_count(), 1);
    assert!(handle.runtime.function_ptr("run").is_some());

    for _ in 0..5 {
        let result = host.call("test_load", "run", &[]).unwrap();
        assert_eq!(result, 42);
    }

    let handle = host.get("test_load").unwrap();
    assert_eq!(handle.call_count, 5);

    let _ = std::fs::remove_dir_all(&dir);
}

/// PLAN_lfi.md L6: the loader applies `[limits] allowlist` to the engine it
/// installs. A manifest that grants a symbol the host's file does not name is
/// refused at load (`LFI-6002`), the same module loads once the file names it,
/// and a missing file is a refusal rather than "no policy".
#[test]
fn the_allowlist_file_gates_a_loaded_module() {
    use austral_cranelift_bridge::module::ModuleHost;

    let dir = std::env::temp_dir().join("modhost_test_allowlist");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let toml = "[module]\nname = \"allow_listed\"\nversion = \"0.1.0\"\n\
                archetypes = [\"austral_cps\"]\narchetype = \"austral_cps\"\n\
                entry = \"run\"\n\n[limits]\nallowlist = \"host.txt\"\n\n\
                [grants]\nkernel = [\"uk_version\"]\n";
    std::fs::write(dir.join("module.toml"), toml).unwrap();
    std::fs::write(
        dir.join("module.cps"),
        cps_v1_with_name("run", &body_return_const(7)),
    )
    .unwrap();

    // The file names a different symbol, so the grant has no host permission.
    std::fs::write(dir.join("host.txt"), "uk_evolve\n").unwrap();
    let mut host = ModuleHost::new();
    let reason = match host.load(&dir) {
        Ok(_) => panic!("uk_version is not listed, so the load must be refused"),
        Err(e) => e,
    };
    assert!(reason.contains("LFI-6002"), "got: {reason}");
    assert!(reason.contains("uk_version"), "got: {reason}");

    // A missing file is a refusal too, never "no policy".
    std::fs::remove_file(dir.join("host.txt")).unwrap();
    let reason = match host.load(&dir) {
        Ok(_) => panic!("the allowlist file is missing, so the load must be refused"),
        Err(e) => e,
    };
    assert!(reason.contains("LFI-6002"), "got: {reason}");

    // Naming the grant admits the module, and the call still runs.
    std::fs::write(dir.join("host.txt"), "uk_version\n").unwrap();
    host.load(&dir).expect("admitted");
    assert_eq!(host.call("allow_listed", "run", &[]).unwrap(), 7);

    let _ = std::fs::remove_dir_all(&dir);
}

/// L3/L6: two hosted modules in one process never share a region. Each load
/// reserves its own arena, each compile records *that* arena as the region it
/// clamped against, and a call is dispatched with the module's own base — so
/// the second load cannot move the first module's heap, and re-entering the
/// first module after the second was loaded still runs against its own region.
#[test]
fn two_hosted_modules_get_their_own_regions() {
    use austral_cranelift_bridge::module::ModuleHost;

    fn sandboxed_dir(root: &Path, name: &str, value: i64) -> std::path::PathBuf {
        let dir = root.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let toml = format!(
            "[module]\nname = \"{name}\"\nversion = \"0.1.0\"\narchetypes = [\"austral_cps\"]\narchetype = \"austral_cps\"\nentry = \"run\"\n\n[limits]\nsandbox = true\narena_bytes = 65536\n\n[grants]\nkernel = []\n"
        );
        std::fs::write(dir.join("module.toml"), toml).unwrap();
        std::fs::write(
            dir.join("module.cps"),
            cps_v1_with_name("run", &body_return_const(value)),
        )
        .unwrap();
        dir
    }

    let root = std::env::temp_dir().join("modhost_test_two_regions");
    let _ = std::fs::remove_dir_all(&root);
    let a_dir = sandboxed_dir(&root, "region_a", 11);
    let b_dir = sandboxed_dir(&root, "region_b", 22);

    let mut host = ModuleHost::new();
    host.load(&a_dir).unwrap();
    let base_a = host.get("region_a").unwrap().runtime.arena_base().unwrap();
    assert_eq!(
        austral_cranelift_bridge::cps::arena_state(base_a).map(|(_, len, _)| len),
        Some(65536),
        "the first module's arena is the size its manifest asked for"
    );

    host.load(&b_dir).unwrap();
    let base_b = host.get("region_b").unwrap().runtime.arena_base().unwrap();
    assert_eq!(
        austral_cranelift_bridge::cps::arena_state(base_b).map(|(_, len, _)| len),
        Some(65536),
        "the second module reserves its own region, not the first one"
    );
    assert_ne!(base_a, base_b, "two modules must not share one arena");

    // The load order is what used to matter: the second install became the
    // process-global region. Both modules still run against their own base.
    assert_eq!(host.call("region_a", "run", &[]).unwrap(), 11);
    assert_eq!(host.call("region_b", "run", &[]).unwrap(), 22);
    assert_eq!(host.call("region_a", "run", &[]).unwrap(), 11);
    for base in [base_a, base_b] {
        assert_eq!(
            austral_cranelift_bridge::cps::arena_state(base).map(|(_, _, used)| used),
            Some(0),
            "a call allocates nothing here, so neither region moves"
        );
    }

    let _ = std::fs::remove_dir_all(&root);
}

/// L2: the shared call budget is reset per entry, so five entries with a
/// two-call budget each succeed. Without the reset the third entry would abort
/// on fuel the previous entries spent. The work happens in a child process
/// because exhaustion is `std::process::abort`.
#[test]
fn each_entry_gets_its_own_shared_fuel_budget() {
    let out = std::process::Command::new(std::env::current_exe().expect("test binary path"))
        .args([
            "--exact",
            "per_entry_fuel_child",
            "--nocapture",
            "--ignored",
            "--test-threads=1",
        ])
        .output()
        .expect("re-exec the test binary");
    assert!(
        out.status.success(),
        "per-entry fuel child failed: status {:?}\nstderr: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Child half of `each_entry_gets_its_own_shared_fuel_budget`.
#[test]
#[ignore]
fn per_entry_fuel_child() {
    use austral_cranelift_bridge::module::ModuleHost;

    let dir = std::env::temp_dir().join(format!(
        "modhost_test_per_entry_fuel_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    // `run` spends one call per entry; a budget of 2 leaves the second entry
    // intact but not a third one if the counter is not re-armed.
    let cps = cps_v2_two(
        "per_entry_fuel",
        "run",
        &body_call_import("ping"),
        "ping",
        &body_return_const(5),
    );
    make_module_dir(&dir, "per_entry_fuel", &[], &cps);
    let text = std::fs::read_to_string(dir.join("module.toml"))
        .expect("manifest")
        .replace("\n[grants]", "\n[limits]\nfuel = 2\n\n[grants]");
    std::fs::write(dir.join("module.toml"), text).unwrap();

    let mut host = ModuleHost::new();
    host.load(&dir).unwrap();
    for entry in 0..5 {
        host.call("per_entry_fuel", "run", &[])
            .unwrap_or_else(|e| panic!("entry {entry} failed: {e}"));
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn call_nonexistent_entrypoint_fails() {
    use austral_cranelift_bridge::module::ModuleHost;

    let dir = std::env::temp_dir().join("modhost_test_bad_ep");
    let _ = std::fs::remove_dir_all(&dir);
    let cps = cps_v1_with_name("run", &body_return_const(1));
    make_module_dir(&dir, "test_ep", &[], &cps);

    let mut host = ModuleHost::new();
    host.load(&dir).unwrap();

    let err = host.call("test_ep", "nonexistent", &[]).unwrap_err();
    assert!(err.contains("not found"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn call_nonexistent_module_fails() {
    use austral_cranelift_bridge::module::ModuleHost;
    let mut host = ModuleHost::new();
    let err = host.call("ghost", "run", &[]).unwrap_err();
    assert!(err.contains("not loaded"));
}

#[test]
fn hotswap_preserves_name_rejects_escalation() {
    use austral_cranelift_bridge::module::ModuleHost;

    let dir_v1 = std::env::temp_dir().join("modhost_test_swap_v1");
    let dir_v2 = std::env::temp_dir().join("modhost_test_swap_v2");
    let _ = std::fs::remove_dir_all(&dir_v1);
    let _ = std::fs::remove_dir_all(&dir_v2);

    let cps_v1 = cps_v1_with_name("run", &body_return_const(10));
    let cps_v2 = cps_v1_with_name("run", &body_return_const(20));

    make_module_dir(&dir_v1, "swap_mod", &["uk_version"], &cps_v1);
    make_module_dir(&dir_v2, "swap_mod", &["uk_version", "uk_evolve"], &cps_v2);

    let mut host = ModuleHost::new();
    host.load(&dir_v1).unwrap();

    let result = host.call("swap_mod", "run", &[]).unwrap();
    assert_eq!(result, 10);

    let err = host.swap("swap_mod", &dir_v2).unwrap_err();
    assert!(err.contains("escalates grant"));

    let _ = std::fs::remove_dir_all(&dir_v1);
    let _ = std::fs::remove_dir_all(&dir_v2);
}

#[test]
fn hotswap_same_grants_succeeds() {
    use austral_cranelift_bridge::module::ModuleHost;

    let dir_v1 = std::env::temp_dir().join("modhost_test_swap_ok_v1");
    let dir_v2 = std::env::temp_dir().join("modhost_test_swap_ok_v2");
    let _ = std::fs::remove_dir_all(&dir_v1);
    let _ = std::fs::remove_dir_all(&dir_v2);

    let cps_v1 = cps_v1_with_name("run", &body_return_const(10));
    let cps_v2 = cps_v1_with_name("run", &body_return_const(99));

    make_module_dir(&dir_v1, "swap_ok", &["uk_version"], &cps_v1);
    make_module_dir(&dir_v2, "swap_ok", &["uk_version"], &cps_v2);

    let mut host = ModuleHost::new();
    host.load(&dir_v1).unwrap();
    assert_eq!(host.call("swap_ok", "run", &[]).unwrap(), 10);

    host.swap("swap_ok", &dir_v2).unwrap();
    assert_eq!(host.call("swap_ok", "run", &[]).unwrap(), 99);

    let _ = std::fs::remove_dir_all(&dir_v1);
    let _ = std::fs::remove_dir_all(&dir_v2);
}

#[test]
fn hotswap_name_mismatch_rejected() {
    use austral_cranelift_bridge::module::ModuleHost;

    let dir_v1 = std::env::temp_dir().join("modhost_test_swap_name_v1");
    let dir_v2 = std::env::temp_dir().join("modhost_test_swap_name_v2");
    let _ = std::fs::remove_dir_all(&dir_v1);
    let _ = std::fs::remove_dir_all(&dir_v2);

    let cps = cps_v1_with_name("run", &body_return_const(1));
    make_module_dir(&dir_v1, "mod_a", &[], &cps);
    make_module_dir(&dir_v2, "mod_b", &[], &cps);

    let mut host = ModuleHost::new();
    host.load(&dir_v1).unwrap();

    let err = host.swap("mod_a", &dir_v2).unwrap_err();
    assert!(err.contains("name mismatch"));

    let _ = std::fs::remove_dir_all(&dir_v1);
    let _ = std::fs::remove_dir_all(&dir_v2);
}

#[test]
fn loaded_modules_lists_all() {
    use austral_cranelift_bridge::module::ModuleHost;

    let dir_a = std::env::temp_dir().join("modhost_test_list_a");
    let dir_b = std::env::temp_dir().join("modhost_test_list_b");
    let _ = std::fs::remove_dir_all(&dir_a);
    let _ = std::fs::remove_dir_all(&dir_b);

    let cps = cps_v1_with_name("run", &body_return_const(1));
    make_module_dir(&dir_a, "mod_alpha", &[], &cps);
    make_module_dir(&dir_b, "mod_beta", &[], &cps);

    let mut host = ModuleHost::new();
    host.load(&dir_a).unwrap();
    host.load(&dir_b).unwrap();

    let mut names = host.loaded_modules();
    names.sort();
    assert_eq!(names, vec!["mod_alpha", "mod_beta"]);

    let _ = std::fs::remove_dir_all(&dir_a);
    let _ = std::fs::remove_dir_all(&dir_b);
}

// ── D08: scoped caller context and dynamic remote policy ─────────────

/// Body that tail-calls a 0-arg import (same encoding as the cps tests).
fn body_call_import(name: &str) -> Vec<u8> {
    let mut body = Vec::new();
    body.push(0x07); // tail context
    body.push(0x04); // App
    write_str(&mut body, name);
    write_u32(&mut body, 0);
    body
}

/// One test for the whole D08 story on purpose: the authorization engine and the
/// instance registry are process-global, and `cargo test` runs test functions in
/// parallel. Splitting these would make them race each other's auth state through
/// no fault of the code under test.
#[test]
fn d08_instances_are_isolated_revocable_and_retired_by_swap() {
    use austral_cranelift_bridge::auth;
    use austral_cranelift_bridge::module::ModuleHost;

    let stamp = std::process::id();
    let dir_a = std::env::temp_dir().join(format!("d08_a_{stamp}"));
    let dir_b = std::env::temp_dir().join(format!("d08_b_{stamp}"));
    let dir_c = std::env::temp_dir().join(format!("d08_c_{stamp}"));
    let dir_a2 = std::env::temp_dir().join(format!("d08_a2_{stamp}"));
    for dir in [&dir_a, &dir_b, &dir_c, &dir_a2] {
        let _ = std::fs::remove_dir_all(dir);
    }

    // A and B both *call* uk_version; only A is granted it. B's body is a
    // constant, so B loads fine with a disjoint grant set.
    make_module_dir(
        &dir_a,
        "d08_alpha",
        &["uk_version"],
        &cps_v1_with_name("run", &body_call_import("uk_version")),
    );
    make_module_dir(
        &dir_b,
        "d08_beta",
        &["uk_evolve"],
        &cps_v1_with_name("run", &body_return_const(7)),
    );
    // C calls uk_evolve and is not granted it: its load must fail.
    make_module_dir(
        &dir_c,
        "d08_gamma",
        &[],
        &cps_v1_with_name("run", &body_call_import("uk_evolve")),
    );
    make_module_dir(
        &dir_a2,
        "d08_alpha",
        &["uk_version"],
        &cps_v1_with_name("run", &body_return_const(11)),
    );

    let mut host = ModuleHost::new();
    {
        let alpha = host.load(&dir_a).unwrap();
        assert_eq!(alpha.manifest.name, "d08_alpha");
        let alpha_context = alpha.context.clone();
        assert!(auth::is_live(&alpha_context));

        let beta = host.load(&dir_b).unwrap();
        let beta_context = beta.context.clone();
        // Two modules, two identities: loading B did not redefine A.
        assert_ne!(alpha_context.instance, beta_context.instance);
        assert!(auth::is_live(&alpha_context), "A stays live after B loads");
        assert!(
            auth::check_instance_call(&alpha_context, "uk_version").is_ok(),
            "A keeps its own grant after B is loaded"
        );
        assert!(
            auth::check_instance_call(&alpha_context, "uk_evolve").is_err(),
            "A never borrows B's grant"
        );
        assert!(
            auth::check_instance_call(&beta_context, "uk_evolve").is_ok(),
            "B keeps its own grant"
        );
        assert!(
            auth::check_instance_call(&beta_context, "uk_version").is_err(),
            "B never borrows A's grant"
        );

        // A failed load is not a policy change: C asks for a symbol it is not
        // granted, so its compile is refused, and the modules already loaded are
        // untouched (their grants and their identities both).
        let refusal = match host.load(&dir_c) {
            Ok(_) => panic!("an ungranted kernel call must fail the load"),
            Err(error) => error,
        };
        assert!(refusal.contains("UK-4001"), "got: {refusal}");
        assert_eq!(host.loaded_modules().len(), 2, "C was never installed");
        assert!(auth::is_live(&alpha_context));
        assert!(
            auth::check_instance_call(&alpha_context, "uk_version").is_ok(),
            "the failed load did not roll back A's grants"
        );
        assert_eq!(
            host.call("d08_alpha", "run", &[]).unwrap(),
            host.call("d08_alpha", "run", &[]).unwrap()
        );

        // Revocation is enforced at the host boundary, where the call is made.
        assert!(auth::revoke_instance(alpha_context.instance));
        let refused = host
            .call("d08_alpha", "run", &[])
            .expect_err("a revoked instance cannot be called");
        assert!(refused.contains("no longer live"), "got: {refused}");
        assert!(host.call("d08_beta", "run", &[]).is_ok(), "B is unaffected");

        // A hot-swap replaces the code and retires the identity behind the old
        // code: a caller still holding that identity is refused from then on.
        let before_swap = host.get("d08_beta").unwrap().context.clone();
        // beta cannot swap to alpha's dir (name mismatch); it swaps to a matching
        // one built next.
        let dir_beta2 = std::env::temp_dir().join(format!("d08_beta2_{stamp}"));
        let _ = std::fs::remove_dir_all(&dir_beta2);
        make_module_dir(
            &dir_beta2,
            "d08_beta",
            &["uk_evolve"],
            &cps_v1_with_name("run", &body_return_const(9)),
        );
        host.swap("d08_beta", &dir_beta2)
            .expect("same grants, same profile");
        let after_swap = host.get("d08_beta").unwrap().context.clone();
        assert_eq!(after_swap.instance, before_swap.instance);
        assert_ne!(after_swap.epoch, before_swap.epoch, "the epoch moved");
        assert!(
            !auth::is_live(&before_swap),
            "the pre-swap identity is retired"
        );
        assert!(auth::is_live(&after_swap));
        assert_eq!(host.call("d08_beta", "run", &[]).unwrap(), 9);
        let _ = std::fs::remove_dir_all(&dir_beta2);

        // A swap that fails leaves the previous identity live and the previous
        // code callable.
        let identity = host.get("d08_beta").unwrap().context.clone();
        let bad = std::env::temp_dir().join(format!("d08_bad_{stamp}"));
        let _ = std::fs::remove_dir_all(&bad);
        // Escalation is refused before any compilation.
        make_module_dir(
            &bad,
            "d08_beta",
            &["uk_evolve", "uk_version"],
            &cps_v1_with_name("run", &body_return_const(1)),
        );
        assert!(host.swap("d08_beta", &bad).is_err());
        assert!(auth::is_live(&identity), "a refused swap changes nothing");
        assert_eq!(host.call("d08_beta", "run", &[]).unwrap(), 9);
        let _ = std::fs::remove_dir_all(&bad);
    }

    for dir in [&dir_a, &dir_b, &dir_c, &dir_a2] {
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// The receiver side of the distributed boundary: `call_from_peer` is the only
/// host entry point that takes a peer identity, and it dispatches only when the
/// loaded instance declares that node, is live, and is granted the entrypoint.
#[test]
fn d08_a_remote_call_is_served_only_for_the_declared_peer() {
    use austral_cranelift_bridge::auth;
    use austral_cranelift_bridge::module::ModuleHost;

    let stamp = std::process::id();
    let remote = std::env::temp_dir().join(format!("d08_remote_{stamp}"));
    let ungranted = std::env::temp_dir().join(format!("d08_ungranted_{stamp}"));
    let local = std::env::temp_dir().join(format!("d08_local_{stamp}"));
    let moved = std::env::temp_dir().join(format!("d08_moved_{stamp}"));
    for dir in [&remote, &ungranted, &local, &moved] {
        let _ = std::fs::remove_dir_all(dir);
    }

    // The served entrypoint is granted by name: a receiver never infers a grant
    // from the fact that the module compiled.
    make_remote_module_dir(
        &remote,
        "d08_remote",
        "node-7",
        &["run"],
        &cps_v1_with_name("run", &body_return_const(42)),
    );
    // Serves a node but is not granted the entrypoint it exposes.
    make_remote_module_dir(
        &ungranted,
        "d08_ungranted",
        "node-7",
        &[],
        &cps_v1_with_name("run", &body_return_const(43)),
    );
    make_module_dir(
        &local,
        "d08_local",
        &["run"],
        &cps_v1_with_name("run", &body_return_const(44)),
    );
    // Same module name, a different node: a re-load, not a swap.
    make_remote_module_dir(
        &moved,
        "d08_remote",
        "node-8",
        &["run"],
        &cps_v1_with_name("run", &body_return_const(45)),
    );

    let mut host = ModuleHost::new();
    let context = {
        let handle = host.load(&remote).unwrap();
        assert_eq!(handle.context.node.as_deref(), Some("node-7"));
        handle.context.clone()
    };
    host.load(&ungranted).unwrap();
    host.load(&local).unwrap();

    // The peer the transport authenticated matches the declared node.
    assert_eq!(
        host.call_from_peer("node-7", "d08_remote", "run", &[])
            .unwrap(),
        42
    );

    // A context cannot certify its own node: the same request from another
    // authenticated peer is refused before any grant is consulted.
    let spoofed = host
        .call_from_peer("node-8", "d08_remote", "run", &[])
        .expect_err("a peer that is not the declared node must be refused");
    assert!(
        spoofed.contains("cannot certify its own node"),
        "got: {spoofed}"
    );

    // A local module has no remote authority to lend.
    let local_refusal = host
        .call_from_peer("node-7", "d08_local", "run", &[])
        .expect_err("a local module cannot serve a remote call");
    assert!(
        local_refusal.contains("names no remote node"),
        "got: {local_refusal}"
    );

    // Serving the node is not serving the entrypoint: the grant is checked here,
    // at the receiver, against the receiver's own policy.
    let ungranted_refusal = host
        .call_from_peer("node-7", "d08_ungranted", "run", &[])
        .expect_err("an ungranted entrypoint must be refused");
    assert!(
        ungranted_refusal.contains("not granted"),
        "got: {ungranted_refusal}"
    );

    // Revocation reaches remote calls too, because they go through the host.
    assert!(auth::revoke_instance(context.instance));
    let revoked = host
        .call_from_peer("node-7", "d08_remote", "run", &[])
        .expect_err("a revoked instance cannot serve a remote call");
    assert!(revoked.contains("no longer live"), "got: {revoked}");

    // A swap may not point the same instance at a different node.
    let swap_refusal = match host.swap("d08_remote", &moved) {
        Ok(()) => panic!("a swap that changes the served node must be refused"),
        Err(error) => error,
    };
    assert!(swap_refusal.contains("served node"), "got: {swap_refusal}");

    for dir in [&remote, &ungranted, &local, &moved] {
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// D08 strict profile through the loader: a manifest asking for it is parsed,
/// an unknown profile is refused rather than silently downgraded, and a hot-swap
/// may not relax it.
#[test]
fn d08_strict_profile_is_explicit_and_cannot_be_swapped_away() {
    use austral_cranelift_bridge::module::{ModuleHost, ModuleManifest};

    let strict = ModuleManifest::from_toml_str(
        "[module]\nname = \"strict_mod\"\nprofile = \"strict\"\n\n[grants]\nkernel = [\"uk_version\"]\n",
    )
    .expect("strict profile parses");
    assert!(strict.strict);
    assert!(
        !ModuleManifest::from_toml_str("[module]\nname = \"plain\"\n")
            .unwrap()
            .strict
    );
    assert!(
        ModuleManifest::from_toml_str("  [module]\nname = \"odd\"\nprofile = \"paranoid\"\n")
            .is_err(),
        "an unknown profile must not be silently downgraded"
    );

    let stamp = std::process::id();
    let dir_strict = std::env::temp_dir().join(format!("d08_strict_{stamp}"));
    let dir_lax = std::env::temp_dir().join(format!("d08_lax_{stamp}"));
    for dir in [&dir_strict, &dir_lax] {
        let _ = std::fs::remove_dir_all(dir);
    }
    std::fs::create_dir_all(&dir_strict).unwrap();
    std::fs::write(
        dir_strict.join("module.toml"),
        "[module]\nname = \"d08_strictmod\"\nversion = \"0.1.0\"\narchetypes = [\"austral_cps\"]\narchetype = \"austral_cps\"\nprofile = \"strict\"\nentry = \"run\"\n\n[grants]\nkernel = [\"uk_version\"]\n",
    )
    .unwrap();
    std::fs::write(
        dir_strict.join("module.cps"),
        cps_v1_with_name("run", &body_return_const(3)),
    )
    .unwrap();
    // Same module name, same grants, no profile: a swap would relax the posture.
    std::fs::create_dir_all(&dir_lax).unwrap();
    std::fs::write(
        dir_lax.join("module.toml"),
        "[module]\nname = \"d08_strictmod\"\nversion = \"0.1.0\"\narchetypes = [\"austral_cps\"]\narchetype = \"austral_cps\"\nentry = \"run\"\n\n[grants]\nkernel = [\"uk_version\"]\n",
    )
    .unwrap();
    std::fs::write(
        dir_lax.join("module.cps"),
        cps_v1_with_name("run", &body_return_const(4)),
    )
    .unwrap();

    let mut host = ModuleHost::new();
    let loaded = host.load(&dir_strict).unwrap();
    assert!(
        loaded.context.strict,
        "the loaded identity carries the profile"
    );
    let refusal = host
        .swap("d08_strictmod", &dir_lax)
        .expect_err("a swap may not relax the authority profile");
    assert!(refusal.contains("authority profile"), "got: {refusal}");
    assert_eq!(host.call("d08_strictmod", "run", &[]).unwrap(), 3);
    let _ = std::fs::remove_dir_all(&dir_strict);
    let _ = std::fs::remove_dir_all(&dir_lax);
}
