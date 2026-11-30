//! Coverage-guided fuzzing of the descriptor text boundary.
//!
//! The fixed-seed corpus in `umbrella/tests/fuzz_descriptors.rs` is the
//! deterministic evidence; this target lets libFuzzer's coverage feedback find
//! document shapes the generator does not name. Every accepted descriptor must
//! satisfy the invariants a generated wrapper depends on and must round-trip
//! through the canonical text. A crash is a finding and libFuzzer writes the
//! input under `fuzz/corpus/descriptor/`.
#![no_main]

use std::collections::BTreeSet;

use libfuzzer_sys::fuzz_target;
use umbrella::interface::{Adapter, Scalar, ADAPTER_ABI_VERSION, DESCRIPTOR_SCHEMA};

fn check(adapter: &Adapter) {
    assert_eq!(adapter.schema, DESCRIPTOR_SCHEMA, "wrong schema");
    assert_eq!(adapter.abi_version, ADAPTER_ABI_VERSION, "wrong ABI");
    assert!(
        !adapter.symbol.trim().is_empty() && !adapter.target.trim().is_empty(),
        "empty symbol or target"
    );
    assert!(
        adapter.params.iter().all(|p| *p != Scalar::Unit),
        "Unit is not a transport word"
    );
    assert_ne!(adapter.returns, Scalar::Unit, "Unit is not a return word");
    match (adapter.checked, adapter.checked_tags) {
        (false, Some(_)) => panic!("tags without `status checked`"),
        (true, None) => panic!("`status checked` without tags"),
        (true, Some((failure, success))) => {
            assert_ne!(failure, success, "the same tag twice");
            assert!(failure <= 1 && success <= 1, "tags outside 0/1");
        }
        (false, None) => {}
    }
    if let Some(union) = &adapter.checked_union {
        assert!(adapter.checked_tags.is_some(), "union without tags");
        assert!(
            !union.union_name.is_empty()
                && !union.failure_case.is_empty()
                && !union.success_case.is_empty(),
            "union with an empty name or case"
        );
        assert_ne!(
            union.failure_case, union.success_case,
            "the same union case twice"
        );
        assert_ne!(union.failure_payload, Scalar::Unit, "Unit payload");
    }
    let rendered = adapter.descriptor_text();
    let again = Adapter::parse_descriptor(&rendered)
        .expect("descriptor_text was refused by its own parser");
    assert_eq!(&again, adapter, "descriptor_text did not round-trip");
}

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    match Adapter::parse_descriptor(text) {
        Ok(adapter) => check(&adapter),
        Err(error) => assert!(!error.trim().is_empty(), "empty descriptor diagnostic"),
    }

    // Whole documents obey one more rule: a symbol gets one block.
    match Adapter::parse_descriptors(text) {
        Ok(adapters) => {
            let mut symbols = BTreeSet::new();
            for adapter in &adapters {
                check(adapter);
                assert!(
                    symbols.insert(adapter.symbol.clone()),
                    "document defined `{}` twice",
                    adapter.symbol
                );
            }
        }
        Err(error) => assert!(!error.trim().is_empty(), "empty document diagnostic"),
    }
});
