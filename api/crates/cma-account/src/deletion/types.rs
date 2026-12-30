use crate::SubjectId;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, time::Duration};

/// Subject-bound evidence for account reads.
#[derive(Debug, Clone)]
pub struct AccountReadAuthority(SubjectId);

impl AccountReadAuthority {
    // formal: no decision — Store the subject supplied by the authentication boundary.
    pub fn verified(subject: SubjectId) -> Self {
        Self(subject)
    }

    // formal: no decision — Borrow the stored subject.
    pub fn subject(&self) -> &SubjectId {
        &self.0
    }
}

/// Personal sign-in evidence that can also be borrowed for account reads.
#[derive(Debug, Clone)]
pub struct OwnerSessionAuthority(AccountReadAuthority);

impl OwnerSessionAuthority {
    // formal: no decision — Store the subject supplied by the authentication boundary.
    pub fn verified_personal(subject: SubjectId) -> Self {
        Self(AccountReadAuthority::verified(subject))
    }

    // formal: no decision — Borrow the stored subject via the existing owner API.
    pub fn subject(&self) -> &SubjectId {
        self.0.subject()
    }
}

impl std::ops::Deref for OwnerSessionAuthority {
    type Target = AccountReadAuthority;

    // formal: no decision — Borrow the same subject's read evidence.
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
    // formal: no decision — Borrow the stored identifier text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl std::fmt::Display for AccountDeletionId {
    // formal: no decision — Pass the stored identifier text to the formatter.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
pub use crate::audit_policy::{ErasureBlock, ErasureFailureCode};
pub use crate::work_policy::{AccountDeletionStatus, ErasureStep, ERASURE_ORDER};

impl ErasureBlock {
    // formal: blocked — The digest library supplies the SHA-256 value for the exact identity selected by audit_policy::audit_subject. The write uses audit_policy::replace_audit_subject. | deletion_audit_removes_exactly_the_three_sandbox_ids
    pub(super) fn for_audit(mut self) -> Self {
        if let Some(id) = crate::audit_policy::audit_subject(&self) {
            let digest = cma_documents::document_artifacts::digest(id.as_bytes());
            crate::audit_policy::replace_audit_subject(&mut self, digest);
        }
        self
    }
}
pub use crate::worker_policy::AccountDeletionError;

impl std::fmt::Display for AccountDeletionError {
    // formal: blocked — std::fmt::Formatter renders the prefix and optional payload from worker_policy::account_deletion_error_message. | worker_renewal_classifies_store_conflict_without_accepting_it
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (message, detail) = crate::worker_policy::account_deletion_error_message(self);
        f.write_str(message)?;
        if let Some(detail) = detail {
            f.write_str(detail)?;
        }
        Ok(())
    }
}

impl std::error::Error for AccountDeletionError {}
pub use crate::erasure::ErasureInventory;
pub use crate::work_policy::{ErasureLease, ErasureWork};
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
        let records: Vec<_> = self.records.values().copied().collect();
        crate::erasure::residue_is_zero(
            &records,
            self.objects,
            self.homes.len(),
            self.keys.remaining,
            self.keys
                .empty_at
                .as_deref()
                .and_then(crate::seconds_from_rfc3339),
        )
    }
}
pub use crate::work_policy::ErasureEventKind;
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ErasureEvent {
    pub deletion_id: AccountDeletionId,
    pub seq: u64,
    pub at: String,
    pub step: ErasureStep,
    pub kind: ErasureEventKind,
}
pub use crate::work_policy::StepProgress;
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
    // formal: core — Decode checkpoint JSON and map admission to the existing Invalid error. | erasure::completion_evidence_matches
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
    // formal: core — Project the decoded checkpoint and timestamp into the drain decision. | erasure::completion_evidence_matches
    pub fn valid_for(&self, id: &str, committed_at: &str) -> bool {
        use crate::erasure::{completion_evidence_matches, receipt_millis, CompletionDrain};

        completion_evidence_matches(
            id,
            &self.receipt_id,
            cma_documents::document_artifacts::valid_id(id, "acd_"),
            cma_types::resource_access::digest_valid(&self.sandbox_ids_sha256),
            CompletionDrain {
                started_at_ms: self.started_at_ms,
                deadline_at_ms: self.deadline_at_ms,
                deadline_reached_at_ms: self.deadline_reached_at_ms,
                qualified_minimum_ms: self.qualified_minimum_ms,
            },
            crate::seconds_from_rfc3339(committed_at).and_then(receipt_millis),
            self.fence_recheck_new_rows,
        )
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ErasureFailure {
    Transient { reason: ErasureFailureCode },
    Blocked { reason: ErasureBlock },
}
// formal: no decision — Digest all bytes of the supplied subject identity.
pub fn subject_hash(subject: &SubjectId) -> String {
    cma_documents::document_artifacts::digest(subject.as_str().as_bytes())
}
