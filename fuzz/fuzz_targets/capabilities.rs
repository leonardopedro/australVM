//! Coverage-guided fuzzing of the `capabilities` block boundary.
//!
//! `project_json` fuzzes whole documents, so a mutated capability block is one
//! field among many; this target feeds capabilities blocks directly, which is
//! where the rights, roots, quota and network grants are decided. Every derived
//! view must agree with the block it was derived from: `state_rights` is the
//! same parser `rights` names, `root_grants` accepts exactly the roots whose
//! path is UTF-8 and whose rights parse, and `net_policy` refuses a `ca` it
//! cannot read instead of granting plaintext. A crash is a finding and
//! libFuzzer writes the input under `fuzz/corpus/capabilities/`.
#![no_main]

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::Path;

use austral_cranelift_bridge::capstd_mod::caps::FsRights;
use austral_cranelift_bridge::netstd_mod::{Endpoint, IpNet, NetError, NetPolicy};
use libfuzzer_sys::fuzz_target;
use umbrella::project::{Capabilities, NetworkCapability};

/// The document's directory a relative `ca` resolves against. It does not
/// exist, so an anchor is a refusal rather than a file the fuzzer picks.
const BASE_DIR: &str = "/nonexistent-umbrella-fuzz-base";

fn check(caps: &Capabilities) {
    let rights = caps.state_rights();
    match (&caps.rights, &rights) {
        (None, Ok(rights)) => assert_eq!(
            *rights,
            FsRights::ALL,
            "an absent `rights` must be the historical all-rights grant"
        ),
        (Some(text), Ok(rights)) => assert_eq!(
            FsRights::parse(text),
            Ok(*rights),
            "`state_rights` and `FsRights::parse` disagree about `{text}`"
        ),
        (_, Err(error)) => assert!(
            !error.trim().is_empty(),
            "refused `rights` with an empty diagnostic"
        ),
    }

    // One grant per root, in document order, from the same rights parser.
    let mut parsed = Vec::with_capacity(caps.roots.len());
    let mut expected_ok = true;
    for root in &caps.roots {
        if root.path.to_str().is_none() {
            expected_ok = false;
            parsed.push(Err(String::from("not UTF-8")));
            continue;
        }
        let rights = FsRights::parse(&root.rights);
        if rights.is_err() {
            expected_ok = false;
        }
        parsed.push(rights);
    }
    match caps.root_grants() {
        Ok(grants) => {
            assert!(
                expected_ok,
                "`root_grants` accepted a root its own parsers refuse"
            );
            assert_eq!(grants.len(), caps.roots.len(), "one grant per root");
            for (i, grant) in grants.iter().enumerate() {
                assert_eq!(
                    grant.root,
                    caps.roots[i].path.to_str().unwrap(),
                    "root {i} was not granted under its document spelling"
                );
                assert_eq!(
                    grant.rights,
                    *parsed[i].as_ref().unwrap(),
                    "root {i} was granted rights its spelling does not name"
                );
            }
        }
        Err(error) => {
            assert!(
                !expected_ok,
                "`root_grants` refused a grant its own parsers accept: {error}"
            );
            assert!(
                !error.trim().is_empty(),
                "refused a root with an empty diagnostic"
            );
        }
    }

    // The network grant: absent means no policy at all, and a `ca` that cannot
    // be read is a refusal. An absolute `ca` is skipped rather than read, so
    // the fuzzer cannot choose a file on this host.
    let Some(net) = &caps.network else {
        let policy = caps
            .net_policy(Path::new(BASE_DIR))
            .expect("no `network` block must not fail");
        assert!(
            policy.is_none(),
            "a document with no network block was granted one"
        );
        return;
    };
    if net.ca.as_ref().is_some_and(|path| path.is_absolute()) {
        return;
    }
    let mut parses = true;
    for text in &net.endpoints {
        match Endpoint::parse(text) {
            Ok(_) => {}
            Err(error) => {
                parses = false;
                assert!(
                    !error.trim().is_empty(),
                    "refused endpoint `{text}` with an empty diagnostic"
                );
            }
        }
    }
    for text in &net.allow_ips {
        match IpNet::parse(text) {
            Ok(_) => {}
            Err(error) => {
                parses = false;
                assert!(
                    !error.trim().is_empty(),
                    "refused range `{text}` with an empty diagnostic"
                );
            }
        }
    }
    let expected_ok = net.ca.is_none() && parses;
    match caps.net_policy(Path::new(BASE_DIR)) {
        Ok(policy) => {
            assert!(expected_ok, "built a policy the block does not spell");
            let policy = policy.expect("a `network` block must yield a policy");
            check_policy(net, &policy);
        }
        Err(error) => {
            assert!(!expected_ok, "refused a network grant it could spell: {error}");
            assert!(
                !error.trim().is_empty(),
                "refused a network grant with an empty diagnostic"
            );
        }
    }
}

/// The policy must be exactly the block's spellings: the same rules in the same
/// order, each admitting what it names and nothing more.
fn check_policy(net: &NetworkCapability, policy: &NetPolicy) {
    let mut rules = Vec::new();
    for text in &net.endpoints {
        let parsed = Endpoint::parse(text).expect("the block was checked first");
        if !rules.contains(&parsed) {
            rules.push(parsed);
        }
    }
    assert_eq!(
        policy.endpoints(),
        rules.as_slice(),
        "the policy's rules are not the block's endpoints"
    );
    for rule in policy.endpoints() {
        match rule.host.strip_prefix("*.") {
            // A wildcard admits one label or more, never the bare suffix: a
            // grant for `*.example.com` is not a grant for `example.com`.
            Some(suffix) => {
                assert!(
                    policy.approves_endpoint(&format!("api.{suffix}"), rule.port),
                    "`{}` did not admit a subdomain",
                    rule.host
                );
                assert!(
                    !policy.approves_endpoint(suffix, rule.port),
                    "`{}` admitted the bare suffix",
                    rule.host
                );
            }
            None => assert!(
                policy.approves_endpoint(&rule.host, rule.port),
                "`{}:{}` did not admit itself",
                rule.host,
                rule.port
            ),
        }
    }

    let mut v4 = false;
    let mut v6 = false;
    for text in &net.allow_ips {
        let text = text.trim();
        let address = text.split('/').next().unwrap_or(text);
        let address: IpAddr = address.parse().expect("the range was checked first");
        assert!(
            policy.approves_address(address),
            "range `{text}` did not admit its own network address"
        );
        if address.is_ipv4() {
            v4 = true;
        } else {
            v6 = true;
        }
    }
    // A v4 range says nothing about a v6 address, or the reverse.
    if v4 && !v6 {
        assert!(
            !policy.approves_address(IpAddr::V6(Ipv6Addr::LOCALHOST)),
            "a v4-only grant admitted a v6 address"
        );
    }
    if v6 && !v4 {
        assert!(
            !policy.approves_address(IpAddr::V4(Ipv4Addr::LOCALHOST)),
            "a v6-only grant admitted a v4 address"
        );
    }

    // Only the forms the capability has no rights model for are unsupported;
    // anything else is a malformed request, not a grant.
    for operation in ["udp", "listen", "raw"] {
        let error = policy.unsupported(operation);
        assert!(
            matches!(error, NetError::Unsupported(_)),
            "`{operation}` was not named unsupported"
        );
        assert!(!error.message().trim().is_empty());
    }
    let error = policy.unsupported("tcp");
    assert!(
        matches!(error, NetError::Denied(_)),
        "`tcp` is a dial, not an unsupported operation"
    );
    assert!(!error.message().trim().is_empty());
}

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data);
    match serde_json::from_str::<Capabilities>(&text) {
        Ok(caps) => check(&caps),
        Err(error) => assert!(
            !error.to_string().trim().is_empty(),
            "refused a capabilities block with an empty diagnostic"
        ),
    }
});
