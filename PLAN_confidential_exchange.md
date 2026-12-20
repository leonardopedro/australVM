# Confidential Work-to-Compute Exchange (adapted from `../test/basics/ads.md`)

Status: implemented for the scope below on 2026-12-20; measurements and
limits are in [`docs/confidential_exchange/EXECUTION.md`](docs/confidential_exchange/EXECUTION.md).

This plan adapts the ideas in the note "Confidential Ad-to-Compute Exchanges"
to australVM. The original note joins user attention, a confidential auction
and unlinkable Privacy Pass credits. australVM is a module runtime, not an ad
network, so the adaptation replaces user attention with **verified module work**
and replaces ad credits with **compute credits** that a host can issue and
redeem without linking them back to the module that earned them.

## 1. Adaptation map

| Idea in `ads.md` | Adaptation in australVM | Where it lives |
| --- | --- | --- |
| Android TEE / StrongBox key attestation proves app integrity | An ML-DSA-65 signed module attestation binds the module name and the SHA-256 digest of its `.aui`/`.aum` sources. The issuer trusts only an allowlist of module signer keys. | `umbrella/src/exchange.rs`, `avm-manifest` raw ML-DSA-65 signing |
| Server-side confidential enclave runs the open-source auction stack | The in-process `Exchange` keeps its issuer secret private. Callers see only its public key and the issue/redeem API. This is an in-process model, not a hardware TEE. | `Exchange` in `umbrella/src/exchange.rs` |
| Context-to-OpenRTB mapping strips device IDs, IPs and cookies | A mint request carries only a context topic and a verified work receipt; the unlinkable token contains a client-chosen random message and no module, principal or topic. | `WorkReceipt.topic`, `Blinding` / `UnlinkableToken` |
| Unified auction pays the winning impression | A successful issue awards a bounded number of single-unit tokens. A verifier-signed `WorkReceipt` and a per-module quota replace the competing bidders. | `Exchange::issue_tokens` |
| Privacy Pass unlinkable credit tokens | A single-issuer VOPRF-style blind token over Ristretto255. The client blinds a random message, the issuer evaluates it with a Chaum-Pedersen DLEQ proof, the client unblinds, and redemption checks the evaluation against a spent set. | `Blinding`, `IssuedToken`, `UnlinkableToken`, `Exchange::redeem` |
| Biometric gate and ADB checks stop click-farms | The analog defence is a fresh verifier-signed work receipt (replay refused), a trusted module signer allowlist, and a per-module issuance cap. No hardware display or biometric claim is made. | `WorkReceipt`, `MintPolicy`, `Exchange` state |
| Mature open-source components (Prebid, TDX, Privacy Pass) | Existing in-tree parts: `avm-manifest`, `umbrella`, `austral_cranelift_bridge::liquid_attest`, plus the already cached `curve25519-dalek`. | `umbrella/Cargo.toml` |

## 2. Limits (stated, not hidden)

- This is an in-process model. It adds no network service, no OpenRTB/Prebid
  server, no TDX guest, no Android attestation and no hardware biometrics.
- The token scheme is a simplified single-issuer VOPRF-style construction. It is
  not byte-compatible with RFC 9578 and does not claim production deployment.
- ML-DSA-65 remains the only artifact/manifest signature. Ristretto255 is used
  only for the unlinkable token primitive, never for a manifest or claim.
- State is in memory only: work-receipt replay state, quotas and spent tokens
  are lost on restart. Crash durability is out of scope.
- Issued tokens are not yet wired into `check_call_permission` or the JIT
  authorization gate. `redeem` returns a `Redemption` grant for a caller-chosen
  workload name; the host still decides how to enforce it.

## 3. Implementation steps and acceptance

1. **Dependencies** in `umbrella/Cargo.toml`: add the cached
   `curve25519-dalek` (`rand_core`) and `rand = "0.8"` crates. Keep
   `Cargo.lock` offline-resolved and `--locked` clean.
2. **Attestation gate** in `umbrella/src/exchange.rs`:
   - `digest_sources(dir)` hashes sorted `.aui`/`.aum` files with SHA-256.
   - `ModuleAttestation::sign` signs the framed `(module, source_digest)` with
     ML-DSA-65; `verify` and `verify_for_dir` are fail-closed.
   - Acceptance: an edited source directory no longer matches; a re-signed
     attestation matches again; an untrusted signer is refused by policy.
3. **Work and policy gate**:
   - `WorkReceipt::sign` binds module, source digest, unique `work_id`, topic,
     requested credit count and output digest under a verifier ML-DSA-65 key.
   - `MintPolicy` holds trusted module signers, trusted work verifiers, a
     per-issuance cap and a per-module cap.
   - Acceptance: untrusted signer/verifier, mismatched module/digest/topic,
     reused `work_id`, wrong credit count and over-quota requests are refused.
4. **Unlinkable credit tokens**:
   - `Blinding::fresh` blinds a random message with Ristretto255;
     `Exchange::issue_tokens` evaluates each blinded point and returns a
     Chaum-Pedersen DLEQ proof; `Blinding::finalize` verifies the proof and
     unblinds; `Exchange::redeem` verifies the token and records its nullifier
     in the spent set.
   - State changes happen only after every check passes (validate-then-commit):
     a refused issue consumes neither the `work_id` nor quota.
   - Acceptance: a valid token redeems once; a second redemption is refused; a
     wrong evaluation/proof, tampered token, foreign issuer token and invalid
     blind point are refused.
5. **Evidence**: run the focused `exchange` unit tests with the standalone
   profile (`--no-default-features`) and with default features; record the
   measured results in `docs/confidential_exchange/EXECUTION.md`. Update the
   `ASAN_UMBRELLA_LIB` test count in `scripts/test-umbrella` if the unit-test
   total changed.

## 4. Stop rules

- Do not add fixtures for frozen `PLAN_avm_pkg.md §12 M1–M3` or new
  `plan_lfi.md` L4 decoder cases.
- Do not rebuild or restage the Cranelift bridge release artifact for this
  feature; it stays inside `umbrella`.
- Do not add a claim of hardware attestation, TEE, Privacy Pass
  interoperability or durable state beyond what the tests measure.
