# Deployment claims: key trust, epoch policy and review

This is the operator-facing side of `D24` ([`PLAN_distributed_security.md`](../../PLAN_distributed_security.md)).
It covers the `umbrella-bundle/2` payload, the `avm-manifest/d24/claim/v1`
ML-DSA-65 envelope, and the `avm-pkg deploy` gate. It does **not** claim the
payload is true: the envelope says who signed the bytes, and the evidence gate
says what those bytes are allowed to claim.

## The flow

```sh
# 1. Emit the canonical payload (umbrella measures, it does not sign).
umbrella --project example.json --emit-bundle-manifest bundle.json D.aum

# 2. Sign it. --epoch is the policy epoch; --issued-unix defaults to now.
avm-pkg claim sign \
    --bundle bundle.json \
    --sign "$SEED_HEX32" \
    --epoch 7 \
    --claim-out bundle.avmc

# 3. Review what the claim says before deploying it.
avm-pkg claim verify bundle.avmc \
    --trust "$VERIFYING_KEY_HEX" \
    --epoch 7 \
    --max-age 86400

# 4. Deploy only if the claim still passes at the deployment's clock and was
   signed by the manifest's signer.
avm-pkg deploy "$MANIFEST_HEX" \
    --remote "$REMOTE" --root /srv/avm \
    --claim bundle.avmc \
    --trust "$VERIFYING_KEY_HEX" \
    --epoch 7 --max-age 86400
```

`claim verify` and `deploy --claim` run the same gate, in this order:

1. parse the strict frame (magic, version, exact lengths, no trailing bytes);
2. refuse any algorithm id except ML-DSA-65;
3. require the embedded verifying key to be one of the `--trust` keys (an
   empty trust set trusts nothing — the embedded key never vouches for itself);
4. verify the signature over the signed header and the payload bytes verbatim;
5. require the signed policy epoch to be at least `--epoch`;
6. refuse an issue time beyond `--clock-skew` in the future;
7. refuse an age beyond `--max-age`;
8. check the shape of every measured field, then its evidence class and
   `unbound` coverage, plus any `--require FIELD=CLASS` floors;
9. require the deployed artifact to be a readable `.avm` cell whose derivation
   hash equals the payload's `cps.sha256`, and verify the cell's ML-DSA-65
   trailer under the claim signer.

A failure at any step exits non-zero and leaves `current` and the prefix
untouched; the artifact-binding step may cache immutable packs under the
deployment root before refusing, and `deploy` does not switch `current` until
the whole list passes.

`deploy --claim` and `install --claim` also bind the claim to the manifest:
the manifest's own ML-DSA-65 signature is verified (`deploy` accepts
`--allow-signer KEY` and `--require-signatures` for that policy), and the
claim's verifying key must equal the manifest's signing key. A claim signed by
another key is refused (`does not match manifest signer`), and a claim cannot
bind an unsigned manifest (`unsigned manifest`). Both refusals happen before
the deployment root or prefix is touched.

The payload is then bound to the deployed bytes: `umbrella --emit-cell` puts
the bundle's `cps.sha256` digest into the cell's derivation-hash field, and
the gate parses the deployed artifact as that cell, refuses a different
derivation hash (`does not match the deployed cell derivation`), and refuses
a cell trailer not signed by the claim signer (`signature does not verify
under the claim signer`). A channel claim (`suzuri-channel/1`) names no
bundle digest and is refused for deployment. **Limit:** the binding covers the
compiled cell (CPS digest via the cell derivation hash and the cell signature);
source, provider-library and descriptor digests remain build-time identities
that cannot be reconstructed from the cell bytes. A package archive is not a
cell, so `deploy --claim`/`install --claim` accept bundle claims only for a
single `.avm` cell artifact.

## Key trust

- A signer is a **32-byte FIPS 204 seed**. Keep it offline; it is the entire
  authority to claim.
- The public half is the **1952-byte ML-DSA-65 verifying key**, passed as hex
  to `--trust` (and to `--key` / `--allow-signer` for cell loading). The sign
  report prints it as `pubkey` so a review can compare before deploying.
- There is no Ed25519 fallback and no "unsigned is fine" path. A deployment
  with no `--trust` key refuses every claim.
- Rotation: publish the new verifying key, sign with the new seed, add the new
  key to the trust list, then remove the old key. During the overlap both keys
  may be passed; after it, a claim signed by the retired key is `not trusted`.
- Compromise: remove the key and raise the required epoch in one change. A
  claim signed before the raise stays signature-valid but fails the epoch
  floor, which is the intended revocation semantics.

## Epoch policy

The epoch is a monotonically increasing policy counter inside the signed
message, so it cannot be edited after signing.

- Raise it when grants, the ABI, the schema or a required evidence class
  changes in a way an older claim must not satisfy.
- Never lower it to admit an old claim; that is exactly the rollback the gate
  exists to refuse. To roll back a deployment, deploy an older *manifest* with
  a claim signed at the current epoch — or accept that the old claim is no
  longer admissible.
- The deployment's `--epoch` is the floor, not an equality check: a claim at a
  higher epoch passes, which lets a signer move ahead of a slow rollout.
- Freshness is separate from the epoch. A high epoch does not excuse an old
  `issued_unix`; use `--max-age` for the time bound and `--clock-skew` only
  for the accepted future window (default 0).

## Claim review

Read the `claim verify` JSON, not just its exit status:

- `claims` names every measured field with its class. Today's umbrella emits
  `runtime-tested` for all ten; that means "this run measured these bytes",
  with the assumption that a digest is identity evidence and not a proof of
  semantics.
- Every measured field must also have its declared shape: non-empty
  `module`/`profile`, unsigned `schema`, sorted unique `sources` (path plus
  64-lowercase-hex SHA-256), `features`, `grants`, `provider.needed` and
  `exports`, exact-key `cps`/`provider`/`adapters` objects, and no unknown root
  field. A changed valid field is a different signed claim, not a refusal; the
  gate does not know your deployment's policy intent.
- `unbound` must be exactly the five `D24` gaps today: `approved_statements`,
  `object_capture_sha256`, `policy_epoch`, `proof_artifacts`, `theory`. If a
  field moves from `claims` to `unbound`, that is a weaker deployment than the
  reviewer saw before; require a recorded reason.
- A stronger class is a claim about method, not a license: a
  `model-refinement-proved` entry must name its substitution count, the
  four-token empty-grep (`implemented_by`, `@[extern]`, `native_decide`,
  `unsafe`) and the trusted Rust-to-model mirror.
- Use `--require FIELD=CLASS` to make the review a gate, e.g.
  `--require cps=symbolic-invariant-proved`. A floor on a field the payload
  calls `unbound` is refused, not silently satisfied.
- `--payload-out` writes exactly the bytes the signature covered, so the
  reviewer and the deployment cannot read different documents.

## CI control

`scripts/check-claim-manifest` is the `D24` claim-manifest job's body. It
signs `docs/data/claim/bundle.json` (the canonical payload shape), verifies
it, and requires **26 checks** to hold: the fresh verify (10 claims, 5 unbound)
plus refusals for an untrusted key, a stale claim, a future claim, an older
epoch, an empty trust set, a flipped signature byte, an unknown evidence
class, an evidence entry with no assumption, an unknown `unbound` name,
evidence for an absent field, a refinement claim without seams, a payload that
claims its own signature, and one-field shape mutations (module, profile,
schema, source digest/order, feature order, grant type, CPS bytes/digest,
provider needed order, adapter digest, export name, unknown root field).
Mutated payloads are re-signed first, so those refusals come from the
evidence/shape gate rather than a signature mismatch.
It runs in the `avm-pkg` job of
[`build-and-test.yml`](../../.github/workflows/build-and-test.yml).

## Formats and migration

- Binary manifests are format **v4**; `.avm` cells are version **2**; pack
  files are `GAVMPK02`. All three sign with ML-DSA-65.
- Legacy manifest formats 1–3, cell version 1 and `GAVMPK01` packs are not
  verified by this build. Manifests can be converted explicitly with
  `Manifest::migrate_to_current_format` (the identity moves because the format
  field is signed); cells and packs are rebuilt.
- The claim payload is opaque to the gate. `umbrella` remains the only
  authority on canonical bytes, and `sign_claim`/`verify_claim` never
  re-serialize it.
