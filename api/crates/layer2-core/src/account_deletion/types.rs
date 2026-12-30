use crate::SubjectId;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, time::Duration};

/// Subject-bound evidence for account reads. It cannot authorize a decision.
#[derive(Debug, Clone)]
pub struct AccountReadAuthority(SubjectId);

impl AccountReadAuthority {
    pub fn verified(subject: SubjectId) -> Self {
        Self(subject)
    }
    pub fn subject(&self) -> &SubjectId {
        &self.0
    }
}

/// Personal sign-in evidence can also be borrowed for account reads.
#[derive(Debug, Clone)]
pub struct OwnerSessionAuthority(AccountReadAuthority);

impl OwnerSessionAuthority {
    pub fn verified_personal(subject: SubjectId) -> Self {
        Self(AccountReadAuthority::verified(subject))
    }
}

impl std::ops::Deref for OwnerSessionAuthority {
    type Target = AccountReadAuthority;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AccountDeletionId(pub String);
impl AccountDeletionId {
    pub fn generate() -> Self {
        Self(format!("acd_{}", uuid::Uuid::new_v4().simple()))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl std::fmt::Display for AccountDeletionId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErasureStep {
    Inventory,
    RetireSandboxes,
    ReleaseHomes,
    EraseRecords,
    EraseObjects,
    RevokeCredentials,
    VerifyNoResidue,
}
pub const ERASURE_ORDER: [ErasureStep; 7] = [
    ErasureStep::Inventory,
    ErasureStep::RetireSandboxes,
    ErasureStep::ReleaseHomes,
    ErasureStep::EraseRecords,
    ErasureStep::EraseObjects,
    ErasureStep::RevokeCredentials,
    ErasureStep::VerifyNoResidue,
];
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountDeletionStatus {
    Running,
    Blocked,
    Completed,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErasureFailureCode {
    Unavailable,
    RateLimited,
    PermissionDenied,
    Unsupported,
    InvalidResponse,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ErasureBlock {
    OwnerAuthorityUnavailable,
    /// Permanent bounded-input refusal; isolate the attributed cohort member.
    CapacityExceeded {
        class: String,
        limit: u64,
    },
    /// The attributed record requires repair of its ownership evidence.
    CorruptRecord {
        collection: String,
    },
    /// Retained reference refusal accepted when reading persisted receipts and events.
    RetainedReferencePending {
        collection: String,
    },
    /// A reference that requires identity redaction before account erasure can proceed.
    IdentityRedactionPending {
        collection: String,
    },
    RetirementArchiveHold {
        sandbox_id: String,
    },
    SandboxRetirementFailed {
        sandbox_id: String,
    },
    HomeNotFinal {
        sandbox_id: String,
    },
    ObjectStoreRefused {
        reason: ErasureFailureCode,
    },
    BillingSettlementPending,
    /// A name from the static erasure catalog, never caller-supplied text.
    UnsupportedResidue {
        collection: String,
    },
    /// Static residue class names supplied by the reconciler.
    ResidueFound {
        classes: Vec<String>,
    },
    /// The record engine needs operator intervention for the whole cohort,
    /// such as a missing or mismatched transaction drain qualification. A
    /// static reason name, never caller-supplied text.
    CohortInterventionRequired {
        reason: String,
    },
}
impl ErasureBlock {
    pub(super) fn for_audit(&self) -> Self {
        let hash = |id: &str| crate::document_artifacts::digest(id.as_bytes());
        match self {
            Self::RetirementArchiveHold { sandbox_id } => Self::RetirementArchiveHold {
                sandbox_id: hash(sandbox_id),
            },
            Self::SandboxRetirementFailed { sandbox_id } => Self::SandboxRetirementFailed {
                sandbox_id: hash(sandbox_id),
            },
            Self::HomeNotFinal { sandbox_id } => Self::HomeNotFinal {
                sandbox_id: hash(sandbox_id),
            },
            other => other.clone(),
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AccountDeletionError {
    #[error("account deletion is unavailable")]
    Unavailable,
    #[error("irreversible deletion must be acknowledged")]
    AcknowledgementRequired,
    #[error("account deletion requires an owner session")]
    RequiresOwnerSession,
    #[error("account deletion was not found")]
    NotFound,
    #[error("account deletion changed")]
    Conflict,
    #[error("invalid account deletion transition")]
    Invalid,
    #[error("invalid idempotency key")]
    InvalidIdempotencyKey,
    #[error("account deletion lease is stale")]
    StaleFence,
    #[error("replay the same request to reconcile its commit")]
    RecoveryRequired,
    #[error("account deletion is in progress")]
    InProgress,
    #[error("account deletion store unavailable: {0}")]
    Store(String),
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ErasureLease {
    pub holder: String,
    pub fence: u64,
    pub token: String,
    pub expires_at: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ErasureWork {
    pub ready_at: String,
    pub attempts: u32,
    pub next_fence: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease: Option<ErasureLease>,
}
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ErasureInventory {
    pub sandboxes: Vec<String>,
    pub workspaces: Vec<String>,
    pub worktrees: Vec<String>,
    pub agents: Vec<String>,
    pub launches: Vec<String>,
    pub bindings: Vec<String>,
    pub triggers: Vec<String>,
    pub bots: Vec<String>,
    pub documents: Vec<String>,
    pub homes: Vec<String>,
    pub pending_key_ids: Vec<String>,
    pub counts: BTreeMap<String, u64>,
}
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyReceipt {
    pub remaining: u64,
    pub empty_at: Option<String>,
}
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResidueReport {
    pub records: BTreeMap<String, u64>,
    pub objects: u64,
    pub homes: Vec<String>,
    pub keys: KeyReceipt,
}
impl ResidueReport {
    pub fn is_zero(&self) -> bool {
        self.records.values().all(|count| *count == 0)
            && self.objects == 0
            && self.homes.is_empty()
            && self.keys.remaining == 0
            && self
                .keys
                .empty_at
                .as_deref()
                .and_then(crate::seconds_from_rfc3339)
                .is_some()
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ErasureEventKind {
    Started,
    Completed { counts: BTreeMap<String, u64> },
    Retried { failure: ErasureFailureCode },
    Blocked { reason: ErasureBlock },
    Rearmed,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ErasureEvent {
    pub deletion_id: AccountDeletionId,
    pub seq: u64,
    pub at: String,
    pub step: ErasureStep,
    pub kind: ErasureEventKind,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StepProgress {
    pub step: ErasureStep,
    pub completed_at: String,
    pub counts: BTreeMap<String, u64>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub id: AccountDeletionId,
    pub status: AccountDeletionStatus,
    pub step: ErasureStep,
    pub requested_at: String,
    pub deadline_at: String,
    pub completed_at: Option<String>,
    pub steps: Vec<StepProgress>,
}
#[derive(Debug)]
pub enum StepOutcome {
    /// The step finished with this durable inventory, recorded before it advances.
    Inventoried {
        inventory: ErasureInventory,
        counts: BTreeMap<String, u64>,
        checkpoint: Option<ErasureCheckpoint>,
    },
    /// Bounded progress: record the inventory and resume the same step later.
    Progressed {
        inventory: ErasureInventory,
        retry_after: Duration,
        checkpoint: Option<ErasureCheckpoint>,
    },
    /// The verification step's owner-wide residue report; zero completes.
    Verified {
        residue: ResidueReport,
        checkpoint: Option<ErasureCheckpoint>,
    },
    /// A permanent refusal after partial progress: the progress and inventory
    /// are kept with the block, so nothing already applied is forgotten.
    Refused {
        inventory: ErasureInventory,
        reason: ErasureBlock,
        checkpoint: Option<ErasureCheckpoint>,
    },
}
/// Opaque effect progress that a store commits in the same transaction as
/// the receipt transition it accompanies. On completion it is the committed,
/// identity-free completion evidence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErasureCheckpoint(pub String);

impl ErasureCheckpoint {
    pub fn validate_completion(
        &self,
        receipt_id: &str,
        committed_at: &str,
    ) -> Result<(), AccountDeletionError> {
        let evidence: ErasureCompletionEvidence =
            serde_json::from_str(&self.0).map_err(|_| AccountDeletionError::Invalid)?;
        if !evidence.valid_for(receipt_id, committed_at) {
            return Err(AccountDeletionError::Invalid);
        }
        Ok(())
    }
}
/// Account erasure completion evidence requires at least two minutes of drain.
const MIN_QUALIFIED_DRAIN_MS: i64 = 120_000;

/// Identity-free evidence that the receipt passed its drain and fence recheck.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ErasureCompletionEvidence {
    pub receipt_id: String,
    pub sandbox_ids_sha256: String,
    pub started_at_ms: i64,
    pub deadline_at_ms: i64,
    pub deadline_reached_at_ms: i64,
    pub qualified_minimum_ms: i64,
    pub fence_recheck_new_rows: u64,
}

impl ErasureCompletionEvidence {
    pub fn valid_for(&self, id: &str, committed_at: &str) -> bool {
        let committed_ms = crate::seconds_from_rfc3339(committed_at)
            .and_then(|seconds| i64::try_from(seconds).ok())
            .and_then(|seconds| seconds.checked_mul(1_000));
        self.receipt_id == id
            && crate::document_artifacts::valid_id(id, "acd_")
            && self.sandbox_ids_sha256.len() == 64
            && self
                .sandbox_ids_sha256
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
            && self.started_at_ms > 0
            && self.qualified_minimum_ms >= MIN_QUALIFIED_DRAIN_MS
            && self.deadline_at_ms.checked_sub(self.started_at_ms)
                == Some(self.qualified_minimum_ms)
            && self.deadline_reached_at_ms >= self.deadline_at_ms
            && committed_ms.is_some_and(|at| at >= self.deadline_reached_at_ms)
            && self.fence_recheck_new_rows == 0
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ErasureFailure {
    Transient { reason: ErasureFailureCode },
    Blocked { reason: ErasureBlock },
}
pub fn subject_hash(subject: &SubjectId) -> String {
    crate::document_artifacts::digest(subject.as_str().as_bytes())
}
