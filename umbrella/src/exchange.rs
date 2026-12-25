//! Confidential work-to-compute exchange (adapted from the `ads.md` note).
//!
//! The host side keeps the issuer secret private, checks an ML-DSA-65 module
//! attestation and a fresh verifier-signed work receipt, and issues unlinkable
//! single-unit compute tokens. A token is a VOPRF-style blind evaluation over
//! Ristretto255 with a Chaum-Pedersen DLEQ proof; redemption verifies the
//! unblinded evaluation and records a nullifier in the spent set.
//!
//! Limits: this is an in-process model, not a network service or a hardware
//! TEE, and the token format is not RFC 9578 interoperability code. See
//! `PLAN_confidential_exchange.md` for the adaptation map and the limits.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};

use avm_manifest::{
    sign_raw_ml_dsa65, signing_key_from_seed, verify_raw_ml_dsa65, verifying_key_bytes,
};
use curve25519_dalek::ristretto::{CompressedRistretto, RistrettoPoint};
use curve25519_dalek::scalar::Scalar;
use rand::rngs::OsRng;
use rand::RngCore;
use sha2::{Digest, Sha256, Sha512};

/// One token grants one compute unit. Multiple units are multiple tokens, so
/// the token does not need to carry a client-visible credit amount.
pub const CREDITS_PER_TOKEN: u32 = 1;

/// Domain separators keep the attestation, work receipt, hash-to-group,
/// DLEQ challenge, issuer key and nullifier hashes independent.
const ATTESTATION_DOMAIN: &[u8] = b"australvm/exchange/v1/module-attestation\0";
const WORK_DOMAIN: &[u8] = b"australvm/exchange/v1/work-receipt\0";
const SOURCE_DOMAIN: &[u8] = b"australvm/exchange/v1/module-sources\0";
const HASH_TO_GROUP_DOMAIN: &[u8] = b"australvm/exchange/v1/hash-to-group\0";
const DLEQ_DOMAIN: &[u8] = b"australvm/exchange/v1/dleq\0";
const ISSUER_DOMAIN: &[u8] = b"australvm/exchange/v1/issuer\0";
const NULLIFIER_DOMAIN: &[u8] = b"australvm/exchange/v1/nullifier\0";

/// A refusal from the exchange. Every refusal is explicit and named.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExchangeError {
    EmptyModule,
    MissingTopic,
    InvalidSignature(String),
    SourceDigestMismatch,
    UntrustedModuleSigner,
    UntrustedWorkVerifier,
    WorkModuleMismatch,
    WorkSourceMismatch,
    WorkCreditsMismatch {
        requested: u32,
        receipt: u32,
    },
    WorkAlreadyUsed,
    NoCreditsRequested,
    CreditsPerIssuanceExceeded {
        requested: u32,
        max: u32,
    },
    ModuleQuotaExceeded {
        module: String,
        requested: u32,
        issued: u64,
        max: u64,
    },
    InvalidBlindedPoint,
    InvalidIssuerKey,
    InvalidIssuedToken,
    InvalidProof,
    InvalidToken,
    TokenAlreadySpent,
}

impl fmt::Display for ExchangeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyModule => write!(f, "module name must not be empty"),
            Self::MissingTopic => write!(f, "work receipt must name a context topic"),
            Self::InvalidSignature(detail) => write!(f, "signature check failed: {detail}"),
            Self::SourceDigestMismatch => {
                write!(f, "module source digest does not match the attestation")
            }
            Self::UntrustedModuleSigner => write!(f, "module signer is not trusted by the policy"),
            Self::UntrustedWorkVerifier => {
                write!(f, "work receipt verifier is not trusted by the policy")
            }
            Self::WorkModuleMismatch => {
                write!(
                    f,
                    "work receipt names a different module than the attestation"
                )
            }
            Self::WorkSourceMismatch => {
                write!(
                    f,
                    "work receipt names a different source digest than the attestation"
                )
            }
            Self::WorkCreditsMismatch { requested, receipt } => write!(
                f,
                "requested {requested} token(s), but the work receipt awards {receipt}"
            ),
            Self::WorkAlreadyUsed => write!(f, "work receipt was already spent"),
            Self::NoCreditsRequested => write!(f, "must request at least one token"),
            Self::CreditsPerIssuanceExceeded { requested, max } => write!(
                f,
                "requested {requested} token(s), above the per-issuance cap of {max}"
            ),
            Self::ModuleQuotaExceeded {
                module,
                requested,
                issued,
                max,
            } => write!(
                f,
                "module {module:?} already has {issued} credit(s) issued; \
                 {requested} more would exceed the cap of {max}"
            ),
            Self::InvalidBlindedPoint => write!(f, "blinded token is not a valid Ristretto point"),
            Self::InvalidIssuerKey => write!(f, "issuer public key is not a valid Ristretto point"),
            Self::InvalidIssuedToken => {
                write!(f, "issued evaluation is not a valid Ristretto point")
            }
            Self::InvalidProof => write!(f, "DLEQ proof does not verify for this issuer"),
            Self::InvalidToken => write!(f, "token signature does not verify"),
            Self::TokenAlreadySpent => write!(f, "token was already redeemed"),
        }
    }
}

impl std::error::Error for ExchangeError {}

fn push_framed(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u64).to_be_bytes());
    out.extend_from_slice(bytes);
}

fn sha256_parts(parts: &[&[u8]]) -> [u8; 32] {
    let mut h = Sha256::new();
    for part in parts {
        h.update(part);
    }
    let digest = h.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

fn random_bytes32() -> [u8; 32] {
    let mut out = [0u8; 32];
    OsRng.fill_bytes(&mut out);
    out
}

fn secret_from_seed(seed: &[u8; 32]) -> Scalar {
    let mut h = Sha512::new();
    h.update(ISSUER_DOMAIN);
    h.update(seed);
    let digest = h.finalize();
    let mut wide = [0u8; 64];
    wide.copy_from_slice(&digest);
    let scalar = Scalar::from_bytes_mod_order_wide(&wide);
    if scalar == Scalar::ZERO {
        Scalar::ONE
    } else {
        scalar
    }
}

/// SHA-256 of a module directory's sorted `.aui`/`.aum` files, framed by
/// name and content. The framing keeps renames and concatenation changes
/// distinct, and the domain separates it from other hashes in the tree.
pub fn digest_sources(module_dir: &Path) -> Result<[u8; 32], String> {
    let mut files: Vec<PathBuf> = Vec::new();
    let entries = std::fs::read_dir(module_dir)
        .map_err(|e| format!("cannot read {}: {e}", module_dir.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        if ext == "aui" || ext == "aum" {
            files.push(path);
        }
    }
    files.sort();
    let mut h = Sha256::new();
    h.update(SOURCE_DOMAIN);
    for path in files {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or("non-UTF-8 source name")?;
        let bytes =
            std::fs::read(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        h.update((name.len() as u64).to_be_bytes());
        h.update(name.as_bytes());
        h.update((bytes.len() as u64).to_be_bytes());
        h.update(&bytes);
    }
    let digest = h.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    Ok(out)
}

fn attestation_message(module: &str, source_digest: &[u8; 32]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(ATTESTATION_DOMAIN);
    push_framed(&mut out, module.as_bytes());
    push_framed(&mut out, source_digest);
    out
}

/// An ML-DSA-65 attestation binding a module name to its source digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleAttestation {
    pub module: String,
    pub source_digest: [u8; 32],
    pub signer_pk: Vec<u8>,
    pub signature: Vec<u8>,
}

impl ModuleAttestation {
    pub fn sign(
        seed: &[u8; 32],
        module: &str,
        source_digest: [u8; 32],
    ) -> Result<Self, ExchangeError> {
        if module.is_empty() {
            return Err(ExchangeError::EmptyModule);
        }
        let key = signing_key_from_seed(seed);
        let signer_pk = verifying_key_bytes(&key);
        let signature = sign_raw_ml_dsa65(seed, &attestation_message(module, &source_digest));
        Ok(Self {
            module: module.to_string(),
            source_digest,
            signer_pk,
            signature,
        })
    }

    pub fn verify(&self) -> Result<(), ExchangeError> {
        if self.module.is_empty() {
            return Err(ExchangeError::EmptyModule);
        }
        verify_raw_ml_dsa65(
            &self.signer_pk,
            &attestation_message(&self.module, &self.source_digest),
            &self.signature,
        )
        .map_err(|e| ExchangeError::InvalidSignature(format!("module attestation: {e}")))
    }

    /// Verify the signature and bind it to the actual sources on disk.
    pub fn verify_for_dir(&self, module_dir: &Path) -> Result<(), ExchangeError> {
        let actual = digest_sources(module_dir).map_err(ExchangeError::InvalidSignature)?;
        if actual != self.source_digest {
            return Err(ExchangeError::SourceDigestMismatch);
        }
        self.verify()
    }
}

#[allow(clippy::too_many_arguments)]
fn work_message(
    module: &str,
    source_digest: &[u8; 32],
    work_id: &[u8; 32],
    topic: &str,
    credits: u32,
    output_digest: &[u8; 32],
) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(WORK_DOMAIN);
    push_framed(&mut out, module.as_bytes());
    push_framed(&mut out, source_digest);
    push_framed(&mut out, work_id);
    push_framed(&mut out, topic.as_bytes());
    push_framed(&mut out, &credits.to_be_bytes());
    push_framed(&mut out, output_digest);
    out
}

/// A verifier's statement that one unit of work was executed for an attested
/// module. The `work_id` is one-use, so replaying the same receipt is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkReceipt {
    pub module: String,
    pub source_digest: [u8; 32],
    pub work_id: [u8; 32],
    pub topic: String,
    pub credits: u32,
    pub output_digest: [u8; 32],
    pub verifier_pk: Vec<u8>,
    pub signature: Vec<u8>,
}

impl WorkReceipt {
    #[allow(clippy::too_many_arguments)]
    pub fn sign(
        seed: &[u8; 32],
        module: &str,
        source_digest: [u8; 32],
        work_id: [u8; 32],
        topic: &str,
        credits: u32,
        output_digest: [u8; 32],
    ) -> Result<Self, ExchangeError> {
        if module.is_empty() {
            return Err(ExchangeError::EmptyModule);
        }
        if topic.trim().is_empty() {
            return Err(ExchangeError::MissingTopic);
        }
        let key = signing_key_from_seed(seed);
        let verifier_pk = verifying_key_bytes(&key);
        let signature = sign_raw_ml_dsa65(
            seed,
            &work_message(
                module,
                &source_digest,
                &work_id,
                topic,
                credits,
                &output_digest,
            ),
        );
        Ok(Self {
            module: module.to_string(),
            source_digest,
            work_id,
            topic: topic.to_string(),
            credits,
            output_digest,
            verifier_pk,
            signature,
        })
    }

    pub fn verify(&self) -> Result<(), ExchangeError> {
        if self.module.is_empty() {
            return Err(ExchangeError::EmptyModule);
        }
        if self.topic.trim().is_empty() {
            return Err(ExchangeError::MissingTopic);
        }
        verify_raw_ml_dsa65(
            &self.verifier_pk,
            &work_message(
                &self.module,
                &self.source_digest,
                &self.work_id,
                &self.topic,
                self.credits,
                &self.output_digest,
            ),
            &self.signature,
        )
        .map_err(|e| ExchangeError::InvalidSignature(format!("work receipt: {e}")))
    }
}

/// Who may mint credits, and how many.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MintPolicy {
    pub trusted_module_signers: Vec<Vec<u8>>,
    pub trusted_work_verifiers: Vec<Vec<u8>>,
    pub max_credits_per_issuance: u32,
    pub max_credits_per_module: u64,
}

/// A Chaum-Pedersen proof that the issuer evaluated the blinded point with
/// its secret key without revealing the key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DleqProof {
    pub r1: [u8; 32],
    pub r2: [u8; 32],
    pub z: [u8; 32],
}

/// The issuer's response to one blinded token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssuedToken {
    pub evaluation: [u8; 32],
    pub proof: DleqProof,
}

/// A client's blinding state for one single-unit token.
pub struct Blinding {
    message: [u8; 32],
    scalar: Scalar,
}

impl Blinding {
    /// Start a token with a fresh random message.
    pub fn fresh() -> Self {
        Self::with_message(random_bytes32())
    }

    /// Start a token with a caller-chosen message (used by tests/vectors).
    pub fn with_message(message: [u8; 32]) -> Self {
        Self {
            message,
            scalar: Scalar::random(&mut OsRng),
        }
    }

    /// The blinded point sent to the issuer. The message stays hidden.
    pub fn blinded(&self) -> [u8; 32] {
        self.blinded_point().compress().to_bytes()
    }

    fn blinded_point(&self) -> RistrettoPoint {
        hash_to_group(&self.message) + RistrettoPoint::mul_base(&self.scalar)
    }

    /// Verify the issuer's DLEQ proof, unblind the evaluation and keep the
    /// resulting token. The issuer never learns `message`.
    pub fn finalize(
        self,
        issuer_public_key: &[u8; 32],
        issued: &IssuedToken,
    ) -> Result<UnlinkableToken, ExchangeError> {
        let issuer_y = CompressedRistretto(*issuer_public_key)
            .decompress()
            .ok_or(ExchangeError::InvalidIssuerKey)?;
        let blinded = self.blinded_point();
        let evaluation = CompressedRistretto(issued.evaluation)
            .decompress()
            .ok_or(ExchangeError::InvalidIssuedToken)?;
        verify_dleq(&issuer_y, &blinded, &evaluation, &issued.proof)?;
        let unblinded = evaluation - issuer_y * self.scalar;
        Ok(UnlinkableToken {
            message: self.message,
            signature: unblinded.compress().to_bytes(),
        })
    }
}

/// A credit token that can be redeemed without revealing the module or topic
/// that earned it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnlinkableToken {
    pub message: [u8; 32],
    pub signature: [u8; 32],
}

/// What a successful redemption grants. The caller decides how to enforce the
/// grant; this module only records that the token was spent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Redemption {
    pub units: u32,
    pub workload: String,
    pub total_redeemed: u64,
}

fn hash_to_group(message: &[u8; 32]) -> RistrettoPoint {
    let mut h = Sha512::new();
    h.update(HASH_TO_GROUP_DOMAIN);
    h.update(message);
    let digest = h.finalize();
    let mut wide = [0u8; 64];
    wide.copy_from_slice(&digest);
    RistrettoPoint::from_uniform_bytes(&wide)
}

fn dleq_challenge(
    issuer_y: &[u8; 32],
    blinded: &[u8; 32],
    evaluation: &[u8; 32],
    r1: &[u8; 32],
    r2: &[u8; 32],
) -> Scalar {
    let mut h = Sha512::new();
    h.update(DLEQ_DOMAIN);
    for part in [issuer_y, blinded, evaluation, r1, r2] {
        h.update(part);
    }
    let digest = h.finalize();
    let mut wide = [0u8; 64];
    wide.copy_from_slice(&digest);
    Scalar::from_bytes_mod_order_wide(&wide)
}

fn verify_dleq(
    issuer_y: &RistrettoPoint,
    blinded: &RistrettoPoint,
    evaluation: &RistrettoPoint,
    proof: &DleqProof,
) -> Result<(), ExchangeError> {
    let r1 = CompressedRistretto(proof.r1)
        .decompress()
        .ok_or(ExchangeError::InvalidProof)?;
    let r2 = CompressedRistretto(proof.r2)
        .decompress()
        .ok_or(ExchangeError::InvalidProof)?;
    let z = Scalar::from_canonical_bytes(proof.z)
        .into_option()
        .ok_or(ExchangeError::InvalidProof)?;
    let y_bytes = issuer_y.compress().to_bytes();
    let b_bytes = blinded.compress().to_bytes();
    let s_bytes = evaluation.compress().to_bytes();
    let c = dleq_challenge(&y_bytes, &b_bytes, &s_bytes, &proof.r1, &proof.r2);
    let lhs1 = RistrettoPoint::mul_base(&z);
    let rhs1 = r1 + issuer_y * c;
    let lhs2 = blinded * z;
    let rhs2 = r2 + evaluation * c;
    if lhs1 == rhs1 && lhs2 == rhs2 {
        Ok(())
    } else {
        Err(ExchangeError::InvalidProof)
    }
}

/// The host-side issuer and redemption ledger.
pub struct Exchange {
    secret: Scalar,
    public_key: [u8; 32],
    policy: MintPolicy,
    issued_per_module: BTreeMap<(String, [u8; 32]), u64>,
    used_work: BTreeSet<(String, [u8; 32])>,
    spent: BTreeSet<[u8; 32]>,
    total_redeemed: u64,
}

impl Exchange {
    /// Create an exchange with a fresh random issuer key.
    pub fn new(policy: MintPolicy) -> Self {
        Self::from_secret(Scalar::random(&mut OsRng), policy)
    }

    /// Create an exchange from a deterministic seed (tests and demos).
    pub fn from_seed(seed: &[u8; 32], policy: MintPolicy) -> Self {
        Self::from_secret(secret_from_seed(seed), policy)
    }

    fn from_secret(secret: Scalar, policy: MintPolicy) -> Self {
        let public_key = RistrettoPoint::mul_base(&secret).compress().to_bytes();
        Self {
            secret,
            public_key,
            policy,
            issued_per_module: BTreeMap::new(),
            used_work: BTreeSet::new(),
            spent: BTreeSet::new(),
            total_redeemed: 0,
        }
    }

    pub fn public_key(&self) -> [u8; 32] {
        self.public_key
    }

    /// Validate and issue one token per blinded point. All checks run before
    /// any state changes, so a refused call consumes no work id and no quota.
    pub fn issue_tokens(
        &mut self,
        attestation: &ModuleAttestation,
        receipt: &WorkReceipt,
        blinded: &[[u8; 32]],
    ) -> Result<Vec<IssuedToken>, ExchangeError> {
        if blinded.is_empty() {
            return Err(ExchangeError::NoCreditsRequested);
        }
        let requested = u32::try_from(blinded.len()).map_err(|_| {
            ExchangeError::CreditsPerIssuanceExceeded {
                requested: u32::MAX,
                max: self.policy.max_credits_per_issuance,
            }
        })?;
        if requested > self.policy.max_credits_per_issuance {
            return Err(ExchangeError::CreditsPerIssuanceExceeded {
                requested,
                max: self.policy.max_credits_per_issuance,
            });
        }
        if receipt.credits != requested {
            return Err(ExchangeError::WorkCreditsMismatch {
                requested,
                receipt: receipt.credits,
            });
        }

        attestation.verify()?;
        if !self
            .policy
            .trusted_module_signers
            .iter()
            .any(|key| key == &attestation.signer_pk)
        {
            return Err(ExchangeError::UntrustedModuleSigner);
        }

        receipt.verify()?;
        if !self
            .policy
            .trusted_work_verifiers
            .iter()
            .any(|key| key == &receipt.verifier_pk)
        {
            return Err(ExchangeError::UntrustedWorkVerifier);
        }
        if receipt.module != attestation.module {
            return Err(ExchangeError::WorkModuleMismatch);
        }
        if receipt.source_digest != attestation.source_digest {
            return Err(ExchangeError::WorkSourceMismatch);
        }

        let work_key = (receipt.module.clone(), receipt.work_id);
        if self.used_work.contains(&work_key) {
            return Err(ExchangeError::WorkAlreadyUsed);
        }

        let module_key = (attestation.module.clone(), attestation.source_digest);
        let issued = self
            .issued_per_module
            .get(&module_key)
            .copied()
            .unwrap_or(0);
        let new_issued = issued.checked_add(u64::from(requested)).ok_or_else(|| {
            ExchangeError::ModuleQuotaExceeded {
                module: attestation.module.clone(),
                requested,
                issued,
                max: self.policy.max_credits_per_module,
            }
        })?;
        if new_issued > self.policy.max_credits_per_module {
            return Err(ExchangeError::ModuleQuotaExceeded {
                module: attestation.module.clone(),
                requested,
                issued,
                max: self.policy.max_credits_per_module,
            });
        }

        // Validate every point before committing state.
        let mut points = Vec::with_capacity(blinded.len());
        for bytes in blinded {
            let point = CompressedRistretto(*bytes)
                .decompress()
                .ok_or(ExchangeError::InvalidBlindedPoint)?;
            points.push(point);
        }

        self.used_work.insert(work_key);
        self.issued_per_module.insert(module_key, new_issued);

        let mut out = Vec::with_capacity(points.len());
        for point in points {
            out.push(self.evaluate_blinded(&point));
        }
        Ok(out)
    }

    fn evaluate_blinded(&self, blinded: &RistrettoPoint) -> IssuedToken {
        let evaluation = blinded * self.secret;
        let k = Scalar::random(&mut OsRng);
        let r1 = RistrettoPoint::mul_base(&k);
        let r2 = blinded * k;
        let y_bytes = self.public_key;
        let b_bytes = blinded.compress().to_bytes();
        let s_bytes = evaluation.compress().to_bytes();
        let r1_bytes = r1.compress().to_bytes();
        let r2_bytes = r2.compress().to_bytes();
        let c = dleq_challenge(&y_bytes, &b_bytes, &s_bytes, &r1_bytes, &r2_bytes);
        let z = k + c * self.secret;
        IssuedToken {
            evaluation: s_bytes,
            proof: DleqProof {
                r1: r1_bytes,
                r2: r2_bytes,
                z: z.to_bytes(),
            },
        }
    }

    /// Redeem one token for one compute unit. Verification happens before the
    /// spent set changes, and a second redemption of the same token is refused.
    pub fn redeem(
        &mut self,
        token: &UnlinkableToken,
        workload: &str,
    ) -> Result<Redemption, ExchangeError> {
        let signature = CompressedRistretto(token.signature)
            .decompress()
            .ok_or(ExchangeError::InvalidToken)?;
        let expected = hash_to_group(&token.message) * self.secret;
        if signature != expected {
            return Err(ExchangeError::InvalidToken);
        }

        let nullifier = sha256_parts(&[NULLIFIER_DOMAIN, &token.message]);
        if self.spent.contains(&nullifier) {
            return Err(ExchangeError::TokenAlreadySpent);
        }
        self.spent.insert(nullifier);
        self.total_redeemed += u64::from(CREDITS_PER_TOKEN);
        Ok(Redemption {
            units: CREDITS_PER_TOKEN,
            workload: workload.to_string(),
            total_redeemed: self.total_redeemed,
        })
    }

    pub fn total_redeemed(&self) -> u64 {
        self.total_redeemed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy(module_seed: &[u8; 32], verifier_seed: &[u8; 32]) -> MintPolicy {
        MintPolicy {
            trusted_module_signers: vec![verifying_key_bytes(&signing_key_from_seed(module_seed))],
            trusted_work_verifiers: vec![verifying_key_bytes(&signing_key_from_seed(
                verifier_seed,
            ))],
            max_credits_per_issuance: 4,
            max_credits_per_module: 10,
        }
    }

    fn receipt_for(
        verifier_seed: &[u8; 32],
        module: &str,
        source_digest: [u8; 32],
        work_id: [u8; 32],
        credits: u32,
    ) -> WorkReceipt {
        WorkReceipt::sign(
            verifier_seed,
            module,
            source_digest,
            work_id,
            "ai-coding",
            credits,
            [0x55; 32],
        )
        .expect("valid receipt")
    }

    #[test]
    fn an_attested_module_earns_and_redeems_unlinkable_credits() {
        let module_seed = [1u8; 32];
        let verifier_seed = [2u8; 32];
        let issuer_seed = [3u8; 32];
        let source_digest = [4u8; 32];
        let attestation = ModuleAttestation::sign(&module_seed, "Demo", source_digest).unwrap();
        let receipt = receipt_for(&verifier_seed, "Demo", source_digest, [5u8; 32], 2);
        let mut exchange = Exchange::from_seed(&issuer_seed, policy(&module_seed, &verifier_seed));

        let blindings = [Blinding::fresh(), Blinding::fresh()];
        let blinded: Vec<[u8; 32]> = blindings.iter().map(Blinding::blinded).collect();
        let issued = exchange
            .issue_tokens(&attestation, &receipt, &blinded)
            .expect("issued");
        assert_eq!(issued.len(), 2);
        assert_ne!(issued[0].evaluation, issued[1].evaluation);

        let tokens: Vec<UnlinkableToken> = blindings
            .into_iter()
            .zip(issued)
            .map(|(blinding, issued)| {
                blinding
                    .finalize(&exchange.public_key(), &issued)
                    .expect("proof and unblinding succeed")
            })
            .collect();
        assert_ne!(tokens[0].message, tokens[1].message);
        assert_ne!(tokens[0].signature, tokens[1].signature);

        let first = exchange.redeem(&tokens[0], "workload-a").expect("redeem");
        assert_eq!(first.units, 1);
        assert_eq!(first.total_redeemed, 1);
        let second = exchange.redeem(&tokens[1], "workload-b").expect("redeem");
        assert_eq!(second.units, 1);
        assert_eq!(second.total_redeemed, 2);
        assert_eq!(exchange.total_redeemed(), 2);
    }

    #[test]
    fn a_token_cannot_be_redeemed_twice() {
        let module_seed = [1u8; 32];
        let verifier_seed = [2u8; 32];
        let issuer_seed = [3u8; 32];
        let digest = [4u8; 32];
        let attestation = ModuleAttestation::sign(&module_seed, "Demo", digest).unwrap();
        let receipt = receipt_for(&verifier_seed, "Demo", digest, [6u8; 32], 1);
        let mut exchange = Exchange::from_seed(&issuer_seed, policy(&module_seed, &verifier_seed));
        let blinding = Blinding::fresh();
        let issued = exchange
            .issue_tokens(&attestation, &receipt, &[blinding.blinded()])
            .unwrap();
        let token = blinding
            .finalize(&exchange.public_key(), &issued[0])
            .unwrap();
        exchange.redeem(&token, "workload").unwrap();
        assert_eq!(
            exchange.redeem(&token, "workload"),
            Err(ExchangeError::TokenAlreadySpent)
        );
        assert_eq!(exchange.total_redeemed(), 1);
    }

    #[test]
    fn a_tampered_or_foreign_token_is_refused() {
        let module_seed = [1u8; 32];
        let verifier_seed = [2u8; 32];
        let digest = [4u8; 32];
        let attestation = ModuleAttestation::sign(&module_seed, "Demo", digest).unwrap();
        let receipt = receipt_for(&verifier_seed, "Demo", digest, [7u8; 32], 1);
        let mut exchange = Exchange::from_seed(&[3u8; 32], policy(&module_seed, &verifier_seed));
        let blinding = Blinding::fresh();
        let issued = exchange
            .issue_tokens(&attestation, &receipt, &[blinding.blinded()])
            .unwrap();
        let token = blinding
            .finalize(&exchange.public_key(), &issued[0])
            .unwrap();

        let mut bad_signature = token.clone();
        bad_signature.signature[0] ^= 1;
        assert_eq!(
            exchange.redeem(&bad_signature, "workload"),
            Err(ExchangeError::InvalidToken)
        );
        let mut bad_message = token;
        bad_message.message[0] ^= 1;
        assert_eq!(
            exchange.redeem(&bad_message, "workload"),
            Err(ExchangeError::InvalidToken)
        );
        assert_eq!(exchange.total_redeemed(), 0);
    }

    #[test]
    fn issuance_requires_trusted_attestation_and_fresh_work() {
        let module_seed = [1u8; 32];
        let verifier_seed = [2u8; 32];
        let digest = [4u8; 32];
        let attestation = ModuleAttestation::sign(&module_seed, "Demo", digest).unwrap();
        let mut exchange = Exchange::from_seed(&[3u8; 32], policy(&module_seed, &verifier_seed));
        let blinded = [Blinding::fresh().blinded()];

        let untrusted_attestation = ModuleAttestation::sign(&[9u8; 32], "Demo", digest).unwrap();
        let receipt = receipt_for(&verifier_seed, "Demo", digest, [8u8; 32], 1);
        assert_eq!(
            exchange.issue_tokens(&untrusted_attestation, &receipt, &blinded),
            Err(ExchangeError::UntrustedModuleSigner)
        );

        let untrusted_receipt = receipt_for(&[9u8; 32], "Demo", digest, [9u8; 32], 1);
        assert_eq!(
            exchange.issue_tokens(&attestation, &untrusted_receipt, &blinded),
            Err(ExchangeError::UntrustedWorkVerifier)
        );
        let other_module_receipt = receipt_for(&verifier_seed, "Other", digest, [10u8; 32], 1);
        assert_eq!(
            exchange.issue_tokens(&attestation, &other_module_receipt, &blinded),
            Err(ExchangeError::WorkModuleMismatch)
        );
        let other_digest_receipt = receipt_for(&verifier_seed, "Demo", [7u8; 32], [11u8; 32], 1);
        assert_eq!(
            exchange.issue_tokens(&attestation, &other_digest_receipt, &blinded),
            Err(ExchangeError::WorkSourceMismatch)
        );

        let wrong_count = receipt_for(&verifier_seed, "Demo", digest, [12u8; 32], 2);
        assert_eq!(
            exchange.issue_tokens(&attestation, &wrong_count, &blinded),
            Err(ExchangeError::WorkCreditsMismatch {
                requested: 1,
                receipt: 2
            })
        );

        exchange
            .issue_tokens(&attestation, &receipt, &blinded)
            .unwrap();
        assert_eq!(
            exchange.issue_tokens(&attestation, &receipt, &blinded),
            Err(ExchangeError::WorkAlreadyUsed)
        );
    }

    #[test]
    fn a_refused_issue_consumes_no_work_id_or_quota() {
        let module_seed = [1u8; 32];
        let verifier_seed = [2u8; 32];
        let digest = [4u8; 32];
        let attestation = ModuleAttestation::sign(&module_seed, "Demo", digest).unwrap();
        let receipt = receipt_for(&verifier_seed, "Demo", digest, [13u8; 32], 1);
        let mut exchange = Exchange::from_seed(&[3u8; 32], policy(&module_seed, &verifier_seed));
        let invalid = [[0xffu8; 32]];
        assert_eq!(
            exchange.issue_tokens(&attestation, &receipt, &invalid),
            Err(ExchangeError::InvalidBlindedPoint)
        );
        // Same receipt and quota still work after the refused call.
        exchange
            .issue_tokens(&attestation, &receipt, &[Blinding::fresh().blinded()])
            .expect("refusal did not commit state");
    }

    #[test]
    fn the_policy_caps_issuance_and_module_quota() {
        let module_seed = [1u8; 32];
        let verifier_seed = [2u8; 32];
        let digest = [4u8; 32];
        let attestation = ModuleAttestation::sign(&module_seed, "Demo", digest).unwrap();
        let small = MintPolicy {
            trusted_module_signers: vec![verifying_key_bytes(&signing_key_from_seed(&module_seed))],
            trusted_work_verifiers: vec![verifying_key_bytes(&signing_key_from_seed(
                &verifier_seed,
            ))],
            max_credits_per_issuance: 2,
            max_credits_per_module: 3,
        };
        let mut exchange = Exchange::from_seed(&[3u8; 32], small);

        let too_many = receipt_for(&verifier_seed, "Demo", digest, [14u8; 32], 3);
        let three = [
            Blinding::fresh().blinded(),
            Blinding::fresh().blinded(),
            Blinding::fresh().blinded(),
        ];
        assert_eq!(
            exchange.issue_tokens(&attestation, &too_many, &three),
            Err(ExchangeError::CreditsPerIssuanceExceeded {
                requested: 3,
                max: 2
            })
        );

        let two = receipt_for(&verifier_seed, "Demo", digest, [15u8; 32], 2);
        let pair = [Blinding::fresh().blinded(), Blinding::fresh().blinded()];
        exchange.issue_tokens(&attestation, &two, &pair).unwrap();

        let one_more = receipt_for(&verifier_seed, "Demo", digest, [16u8; 32], 2);
        assert_eq!(
            exchange.issue_tokens(&attestation, &one_more, &pair),
            Err(ExchangeError::ModuleQuotaExceeded {
                module: "Demo".to_string(),
                requested: 2,
                issued: 2,
                max: 3
            })
        );

        let one = receipt_for(&verifier_seed, "Demo", digest, [17u8; 32], 1);
        exchange
            .issue_tokens(&attestation, &one, &[Blinding::fresh().blinded()])
            .expect("one remaining unit still fits");
    }

    #[test]
    fn a_bad_evaluation_or_proof_is_not_unblinded() {
        let module_seed = [1u8; 32];
        let verifier_seed = [2u8; 32];
        let digest = [4u8; 32];
        let attestation = ModuleAttestation::sign(&module_seed, "Demo", digest).unwrap();
        let mut exchange = Exchange::from_seed(&[3u8; 32], policy(&module_seed, &verifier_seed));
        let public_key = exchange.public_key();

        let proof_blinding = Blinding::fresh();
        let mut bad_proof = exchange
            .issue_tokens(
                &attestation,
                &receipt_for(&verifier_seed, "Demo", digest, [20u8; 32], 1),
                &[proof_blinding.blinded()],
            )
            .unwrap();
        bad_proof[0].proof.z[0] ^= 1;
        assert_eq!(
            proof_blinding.finalize(&public_key, &bad_proof[0]).err(),
            Some(ExchangeError::InvalidProof)
        );

        let fresh = Blinding::fresh();
        let mut wrong_evaluation = exchange
            .issue_tokens(
                &attestation,
                &receipt_for(&verifier_seed, "Demo", digest, [19u8; 32], 1),
                &[fresh.blinded()],
            )
            .unwrap();
        wrong_evaluation[0].evaluation[0] ^= 1;
        assert!(fresh.finalize(&public_key, &wrong_evaluation[0]).is_err());
    }

    #[test]
    fn a_source_change_invalidates_the_attestation() {
        let module_seed = [1u8; 32];
        let nonce = format!("exchange-attestation-{}", std::process::id());
        let dir = std::env::temp_dir().join(nonce);
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("Demo.aum");
        std::fs::write(&source, b"module body\n").unwrap();
        let digest = digest_sources(&dir).unwrap();
        let attestation = ModuleAttestation::sign(&module_seed, "Demo", digest).unwrap();
        attestation.verify_for_dir(&dir).unwrap();

        std::fs::write(&source, b"module body changed\n").unwrap();
        assert_eq!(
            attestation.verify_for_dir(&dir),
            Err(ExchangeError::SourceDigestMismatch)
        );
        let new_digest = digest_sources(&dir).unwrap();
        let re_attested = ModuleAttestation::sign(&module_seed, "Demo", new_digest).unwrap();
        re_attested.verify_for_dir(&dir).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
