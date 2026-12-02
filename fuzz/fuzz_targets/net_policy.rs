//! Coverage-guided fuzzing of the network-policy boundary (U20).
//!
//! The project document's `capabilities.network` block is the whole network
//! authority: endpoints, the resolved-address ranges every dial is checked
//! against, the trust anchor and the deadline. This target feeds that block
//! directly, so the spellings a document may carry are explored on their own.
//!
//! The oracle is the documented contract, not a re-implementation: `NetPolicy`
//! carries exactly the rules its spellings name, in document order, with
//! duplicates collapsed; a wildcard admits a subdomain and never the bare
//! suffix; a range admits its own network address and says nothing about the
//! other address family; and the three operations with no rights model are
//! `Unsupported` while everything else is `Denied`. A crash is a finding and
//! libFuzzer writes the input under `fuzz/corpus/net_policy/`.
#![no_main]

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use austral_cranelift_bridge::netstd_mod::{Endpoint, IpNet, NetError, NetPolicy};
use libfuzzer_sys::fuzz_target;
use umbrella::project::NetworkCapability;

/// The policy a document block builds. No anchor is passed: a certificate
/// bundle is a file and a dial is never attempted, so this stays a pure parse.
fn build(net: &NetworkCapability) -> Result<NetPolicy, String> {
    NetPolicy::new(
        &net.endpoints,
        &net.allow_ips,
        Vec::new(),
        Duration::from_millis(net.timeout_ms.unwrap_or(5000)),
    )
}

fn check_endpoint(text: &str) {
    match Endpoint::parse(text) {
        Ok(endpoint) => {
            let trimmed = text.trim();
            assert_eq!(
                Endpoint::parse(&format!("  {trimmed}  ")).ok(),
                Some(endpoint.clone()),
                "surrounding whitespace changed endpoint `{text}`"
            );
            // A spelling with no port is the one default this parser applies.
            if !trimmed.contains(':') {
                assert_eq!(endpoint.port, 443, "a bare host must mean port 443");
            }
            // The parsed endpoint is its own canonical spelling. Only an
            // IPv6 host is bracketed: `::1:443` is a different address, so
            // the bare host's spelling would not round-trip, while
            // `[10.0.0.1]:443` is refused (the bracket form is for an
            // IPv6 literal), so bracketing an IPv4 host would not re-parse
            // either.
            let canonical = if endpoint.host.parse::<Ipv6Addr>().is_ok() {
                format!("[{}]:{}", endpoint.host, endpoint.port)
            } else {
                format!("{}:{}", endpoint.host, endpoint.port)
            };
            assert_eq!(
                Endpoint::parse(&canonical).ok(),
                Some(endpoint),
                "`{text}` does not re-parse from its own canonical spelling `{canonical}`"
            );
        }
        Err(error) => assert!(
            !error.trim().is_empty(),
            "refused endpoint `{text}` with an empty diagnostic"
        ),
    }
}

fn check_range(text: &str) {
    match IpNet::parse(text) {
        Ok(_) => {
            let trimmed = text.trim();
            assert_eq!(
                IpNet::parse(&format!(" {trimmed} ")).ok(),
                Some(IpNet::parse(trimmed).unwrap()),
                "surrounding whitespace changed range `{text}`"
            );
        }
        Err(error) => assert!(
            !error.trim().is_empty(),
            "refused range `{text}` with an empty diagnostic"
        ),
    }
}

fn check(net: &NetworkCapability) {
    for text in &net.endpoints {
        check_endpoint(text);
    }
    for text in &net.allow_ips {
        check_range(text);
    }

    // `new` must be exactly as permissive as its element parsers.
    let expected_ok = net.endpoints.iter().all(|t| Endpoint::parse(t).is_ok())
        && net.allow_ips.iter().all(|t| IpNet::parse(t).is_ok());
    let built = build(net);
    assert_eq!(
        built.is_ok(),
        expected_ok,
        "NetPolicy::new disagrees with its element parsers about {net:?}"
    );
    let Ok(policy) = built else {
        return;
    };

    // Exactly the named rules, in document order, one per distinct spelling.
    let mut rules: Vec<Endpoint> = Vec::new();
    for text in &net.endpoints {
        let parsed = Endpoint::parse(text).expect("the block was accepted");
        if !rules.contains(&parsed) {
            rules.push(parsed);
        }
    }
    assert_eq!(
        policy.endpoints(),
        rules.as_slice(),
        "the policy's rules are not the block's endpoints"
    );

    // Each claim is about the rule itself: another rule in the same document
    // may legitimately admit what this one must refuse (`[`*.*`, `*`]`), so a
    // policy-wide question would not test the wildcard.
    for rule in policy.endpoints() {
        match rule.host.strip_prefix("*.") {
            Some(suffix) => {
                assert!(
                    rule.matches(&format!("api.{suffix}"), rule.port),
                    "`{}` did not admit a subdomain",
                    rule.host
                );
                assert!(
                    !rule.matches(suffix, rule.port),
                    "`{}` admitted the bare suffix",
                    rule.host
                );
            }
            None => {
                assert!(
                    rule.matches(&rule.host, rule.port),
                    "`{}:{}` did not admit itself",
                    rule.host,
                    rule.port
                );
                // Host matching is exact and case-insensitive.
                assert!(
                    rule.matches(&rule.host.to_ascii_uppercase(), rule.port),
                    "`{}` was matched case-sensitively",
                    rule.host
                );
            }
        }
    }

    let mut v4 = false;
    let mut v6 = false;
    for text in &net.allow_ips {
        let trimmed = text.trim();
        let address = trimmed.split('/').next().unwrap_or(trimmed);
        let address: IpAddr = address.parse().expect("the range was accepted");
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
    match serde_json::from_str::<NetworkCapability>(&text) {
        Ok(net) => check(&net),
        Err(error) => assert!(
            !error.to_string().trim().is_empty(),
            "refused a network block with an empty diagnostic"
        ),
    }
});
