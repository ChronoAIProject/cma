//! Wire identity and minimal evidence for a single Sandbox creation.

use crate::creation_key::{lookup_operation, parse_creation_key, LookupFacts};
use layer2_core::{operation::valid_idempotency_key, SubjectId};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use utoipa::ToSchema;

pub(super) mod routes;
pub use routes::{problem, router, AuthorizedLookup, Backend, Begin, Submission};

pub const LOOKUP_PATH: &str = "/api/v1/sandbox-creation-outcomes/lookup";
pub const MAX_LOOKUP_BYTES: usize = 2048;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    Sandbox,
    AgentBootstrap,
}

impl Operation {
    pub const fn path(self) -> &'static str {
        match self {
            Self::Sandbox => "/api/v1/sandboxes",
            Self::AgentBootstrap => "/api/v1/agents",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, ToSchema)]
pub enum Algorithm {
    #[serde(rename = "nyxid-wire-v1")]
    NyxidWire,
    #[serde(rename = "sha256-wire-v1")]
    Sha256Wire,
}

impl Algorithm {
    const fn tag(self) -> &'static str {
        match self {
            Self::NyxidWire => "nyxid-wire-v1",
            Self::Sha256Wire => "sha256-wire-v1",
        }
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RequestFingerprint {
    pub algorithm: Algorithm,
    pub digest: String,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct LookupRequest {
    pub version: u8,
    pub deployment: String,
    pub method: String,
    pub path: String,
    pub idempotency_key: String,
    pub fingerprint: RequestFingerprint,
    pub claim_id: Option<String>,
    pub operation_id: Option<String>,
}

pub use crate::creation_key::IdentityError;

pub struct KeyPeriod<'a> {
    pub epoch: &'a str,
    pub day: i64,
}

pub struct Identity<'a> {
    pub owner: &'a SubjectId,
    pub deployment: &'a str,
    pub operation: Operation,
    pub key: &'a str,
    pub algorithm: Algorithm,
    pub wire_digest: &'a str,
}

impl LookupRequest {
    pub fn identity<'a>(
        &'a self,
        owner: &'a SubjectId,
        deployment: &str,
    ) -> Result<Identity<'a>, IdentityError> {
        let identity = lookup_operation(
            LookupFacts {
                version: self.version,
                method: &self.method,
                path: &self.path,
                deployment: self.deployment.as_bytes(),
                expected_deployment: deployment.as_bytes(),
                wire_digest: self.fingerprint.digest.as_bytes(),
                key: &self.idempotency_key,
                valid_key: valid_idempotency_key(self.idempotency_key.as_bytes()),
                claim_id: self.claim_id.as_deref().map(str::as_bytes),
                operation_id: self.operation_id.as_deref().map(str::as_bytes),
            },
            owner,
            self.fingerprint.algorithm,
            Operation::Sandbox,
            Operation::AgentBootstrap,
        )?;
        Ok(Identity {
            owner: identity.owner,
            deployment: std::str::from_utf8(identity.deployment)
                .map_err(|_| IdentityError::Invalid)?,
            operation: identity.operation,
            key: identity.key,
            algorithm: identity.algorithm,
            wire_digest: std::str::from_utf8(identity.wire_digest)
                .map_err(|_| IdentityError::Invalid)?,
        })
    }
}

struct CoveredKey<'a> {
    epoch: &'a str,
    day: &'a str,
    day_number: u32,
    nonce: &'a str,
    binding: &'a str,
}

impl<'a> CoveredKey<'a> {
    fn parse(key: &'a str) -> Option<Self> {
        let fields = parse_creation_key(key.as_bytes())?;
        Some(Self {
            epoch: std::str::from_utf8(fields.epoch).ok()?,
            day: std::str::from_utf8(fields.day).ok()?,
            day_number: fields.day_number,
            nonce: std::str::from_utf8(fields.nonce).ok()?,
            binding: std::str::from_utf8(fields.binding).ok()?,
        })
    }
}

/// A covered key has the v1 wire shape. Its binding is checked separately.
pub fn is_covered_key(key: &str) -> bool {
    CoveredKey::parse(key).is_some()
}

impl Identity<'_> {
    pub fn period(&self) -> Result<Option<KeyPeriod<'_>>, IdentityError> {
        let Some(CoveredKey {
            epoch,
            day,
            day_number,
            nonce,
            binding,
        }) = CoveredKey::parse(self.key)
        else {
            return Ok(None);
        };
        let expected = hash_fields(&[
            "cma-creation-key-v1",
            epoch,
            day,
            nonce,
            self.owner.as_str(),
            self.deployment,
            "POST",
            self.operation.path(),
            self.wire_digest,
        ]);
        if !crate::creation_binding_valid(
            self.algorithm == Algorithm::NyxidWire,
            binding,
            &expected,
        ) {
            return Err(IdentityError::Mismatch);
        }
        Ok(Some(KeyPeriod {
            epoch,
            day: i64::from(day_number),
        }))
    }

    pub fn digest(&self) -> String {
        hash_fields(&[
            "cma-creation-identity-v1",
            self.owner.as_str(),
            self.deployment,
            "POST",
            self.operation.path(),
            self.key,
            self.algorithm.tag(),
            self.wire_digest,
        ])
    }
}

pub fn lower_hex(value: &str, length: usize) -> bool {
    crate::lower_hex_bytes(value.as_bytes(), length)
}

pub fn hash_fields(fields: &[&str]) -> String {
    let mut hash = Sha256::new();
    for field in fields {
        hash.update(
            u32::try_from(field.len())
                .expect("bounded identity field")
                .to_be_bytes(),
        );
        hash.update(field.as_bytes());
    }
    format!("{:x}", hash.finalize())
}

pub fn wire_digest(bytes: &[u8]) -> String {
    let mut hash = Sha256::new();
    hash.update(b"nyxid:cma-sandbox-creation:wire-v1\0");
    hash.update(bytes);
    format!("{:x}", hash.finalize())
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum RefusalCode {
    SandboxLimitReached,
    TrustConfirmationRequired,
    CreationFailed,
    CreationCancelled,
    CreationExpired,
}

/// The local semantic validation result to bind to the creation proof.
#[derive(Clone, Copy, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ValidationRefusal {
    TaskTemplate {
        code: &'static str,
        field: Option<&'static str>,
    },
    DesktopInitialMessageRequired,
}

impl RefusalCode {
    pub const fn code(self) -> &'static str {
        match self {
            Self::SandboxLimitReached => "sandbox_limit_reached",
            Self::TrustConfirmationRequired => "trust_confirmation_required",
            Self::CreationFailed => "creation_failed",
            Self::CreationCancelled => "creation_cancelled",
            Self::CreationExpired => "creation_expired",
        }
    }
}

#[derive(Debug, Serialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum UnknownReason {
    NoDurableEvidence,
    LegacyFingerprintUnavailable,
    GenerationAmbiguous,
    RecoveryRequired,
    CoverageUnavailable,
}

#[derive(Debug, Serialize, PartialEq, Eq, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Outcome {
    Created {
        sandbox_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        operation_id: Option<String>,
        proof_id: String,
    },
    Refused {
        code: RefusalCode,
        #[serde(skip_serializing_if = "Option::is_none")]
        operation_id: Option<String>,
        proof_id: String,
    },
    NeverReceived {
        proof_id: String,
    },
    InProgress {
        #[serde(skip_serializing_if = "Option::is_none")]
        operation_id: Option<String>,
    },
    Unknown {
        reason: UnknownReason,
    },
}

#[derive(Serialize, ToSchema)]
pub struct LookupResponse {
    pub version: u8,
    pub deployment: String,
    pub operation: Operation,
    pub identity_digest: String,
    pub result: Outcome,
}

impl Outcome {
    pub fn created(
        digest: &str,
        generation: &str,
        sandbox_id: String,
        operation_id: Option<String>,
    ) -> Self {
        let proof_id = hash_fields(&[
            "cma-creation-proof-v1",
            digest,
            generation,
            "created",
            &sandbox_id,
            operation_id.as_deref().unwrap_or(""),
        ]);
        Self::Created {
            sandbox_id,
            operation_id,
            proof_id,
        }
    }

    pub fn refused(
        digest: &str,
        generation: &str,
        code: RefusalCode,
        operation_id: Option<String>,
    ) -> Self {
        let proof_id = hash_fields(&[
            "cma-creation-proof-v1",
            digest,
            generation,
            "refused",
            code.code(),
            operation_id.as_deref().unwrap_or(""),
        ]);
        Self::Refused {
            code,
            operation_id,
            proof_id,
        }
    }

    pub fn never_received(digest: &str, period: &KeyPeriod<'_>) -> Self {
        let proof_id = hash_fields(&[
            "cma-creation-proof-v1",
            digest,
            period.epoch,
            &period.day.to_string(),
            "never_received",
        ]);
        Self::NeverReceived { proof_id }
    }
}

#[cfg(test)]
mod tests;
