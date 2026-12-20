# Confidential exchange: execution record (2026-12-20)

Plan: [`PLAN_confidential_exchange.md`](../../PLAN_confidential_exchange.md).
This adapts the ideas in `../test/basics/ads.md` to australVM.

## Implemented

- `umbrella/src/exchange.rs`
  - `digest_sources` (SHA-256 over sorted `.aui`/`.aum` files).
  - `ModuleAttestation` (ML-DSA-65 over module name + source digest).
  - `WorkReceipt` (ML-DSA-65 over module, digest, one-use work id, topic,
    credit count and output digest).
  - `MintPolicy` (trusted module signers, trusted work verifiers, per-issuance
    and per-module credit caps).
  - `Blinding`, `IssuedToken`, `DleqProof`, `UnlinkableToken` and
    `Exchange::issue_tokens` / `Exchange::redeem`: Ristretto255 VOPRF-style
    blind tokens with a Chaum-Pedersen DLEQ proof and a spent-nullifier set.
- `umbrella/Cargo.toml`: direct `curve25519-dalek` (`rand_core`) and `rand = "0.8"`
  dependencies. Both were already in the offline lock; `umbrella/Cargo.lock`
  only adds them to the `umbrella` package entry.
- `umbrella/src/lib.rs`: exports `exchange`.
- `scripts/test-umbrella`: `ASAN_UMBRELLA_LIB` pin moved from 237 to 245 after
  adding the eight exchange unit tests.

## Measured

Run from the repository root on 2026-12-20:

```sh
cargo test --offline --no-default-features --lib exchange \
  --manifest-path umbrella/Cargo.toml -j 2
# 9 passed (8 exchange tests + 1 existing worker exchange test), 236 filtered
# out → 245 total, 0 failed.

cargo test --offline --lib exchange \
  --manifest-path umbrella/Cargo.toml -j 2
# 9 passed, 236 filtered out → 245 total, 0 failed (default features; 1m52s).
```

The eight exchange tests cover:

1. attested module earns and redeems two unlinkable credits;
2. a token cannot be redeemed twice;
3. tampered signature or message is refused without consuming state;
4. untrusted attestation/verifier, module/digest mismatch, wrong credit count
   and reused work id are refused;
5. a refused issue (invalid blinded point) consumes no work id or quota;
6. per-issuance cap and per-module quota are enforced;
7. a bad DLEQ proof or tampered evaluation is rejected by `finalize`;
8. a source edit invalidates the attestation and a re-signed one verifies.

## Not measured / not claimed

- Full `scripts/test-umbrella` lanes were not run for this change.
- `cargo clippy -D warnings` on the whole `umbrella` crate still reports
  pre-existing errors in other files (`process.rs`, `provider.rs`, `trust.rs`,
  `cli.rs`). The new `exchange.rs` had two clippy suggestions, both fixed; it
  has no remaining clippy diagnostics in the checked run.
- No network service, OpenRTB/Prebid/Revive, Intel TDX, Android Keystore,
  biometric gate, persistent ledger or JIT-call authorization wiring is added.
  These remain outside this adaptation and are listed in the plan's limits.
