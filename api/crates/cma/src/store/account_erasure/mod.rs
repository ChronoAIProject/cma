//! Bounded persistence effects for the account record erasure step.
#![cfg_attr(
    not(test),
    allow(
        dead_code,
        unused_imports,
        reason = "record effects are consumed by the separately delivered account erasure worker"
    )
)]
mod activity_scan_rules;
mod activity_target_rules;
mod barrier;
mod barrier_rules;
mod batch_rules;
#[cfg(test)]
mod batch_rules_tests;
mod batches;
pub(crate) mod catalog;
mod completion_rules;
mod context;
mod drain_qualification;
#[cfg(test)]
mod drain_qualification_tests;
mod erase_guild_shares;
mod erasure_finality_rules;
pub(in crate::store) mod erase_source_log;
mod execution_scope_rules;
pub(crate) mod executor;
pub(in crate::store) use executor::recheck_records_checkpoint;
mod executor_checkpoint_rules;
mod guards;
mod home_inventory_rules;
mod identity_activity;
mod identity_refs;
mod indexed;
mod indexes;
mod inventory_set;
mod optional;
mod ownership_rules;
#[cfg(test)]
mod ownership_rules_tests;
mod profile_discovery_rules;
mod profile_graph_rules;
mod profile_owner_rules;
mod profile_parent_rules;
mod profile_refs;
mod profile_walk_rules;
mod progress;
pub mod progress_rules;
mod provider_custody_rules;
mod provider_debt_rules;
mod provider_inventory_rules;
pub(crate) mod qualification_record;
mod record_rules;
#[cfg(test)]
mod record_rules_tests;
mod records;
mod reference_content_rules;
mod reference_hold_rules;
mod reference_rules;
mod references;
mod residue_rules;
mod refresh_protection_rules;
mod resource_execution;
pub(in crate::store) mod retirement_deferral;
mod retirement_executor_rules;
pub(super) mod sandbox_claims;
use cma_account::cohort_scan as scan;
mod selector_rules;
mod selectors;
pub(crate) use barrier_rules::DrainReceipt;
pub(crate) use drain_qualification::TransactionDrainQualification;
use layer2_core::{
    account_deletion::{AccountDeletionId, ErasureBlock, ErasureInventory},
    SubjectId,
};
use mongodb::Database;
pub(crate) use records::erase_records as erase_records_with_options;
pub(crate) use retirement_deferral::PurgeOutcome;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug)]
pub(crate) struct Options<'a> {
    /// Delivery to NyxID's existing provider, independent of prepaid funding.
    pub billing_enabled: bool,
    /// Only an explicitly disabled deployment can omit an absent projection.
    pub allocation_rollups_enabled: Option<bool>,
    pub agent_shared_observation: Option<bool>,
    pub retain_legal_consents: bool,
    pub sandbox_claims: bool,
    /// Operations admitted by the caller, keyed by the target account subject.
    pub sandbox_claim_operations: Option<&'a BTreeMap<String, AccountDeletionId>>,
    pub transaction_drain_minimum_secs: u64,
    pub drain_qualification: Option<TransactionDrainQualification>,
}
impl Options<'_> {
    pub fn from_config(config: &crate::config::Config) -> Self {
        Self {
            billing_enabled: config.usage_billing.is_some(),
            allocation_rollups_enabled: Some(config.usage_metrics.views.allocation_rollups_enabled),
            agent_shared_observation: Some(config.features.agent_shared_observation),
            retain_legal_consents: config.retain_legal_consents,
            sandbox_claims: config.account_erasure_sandbox_claims,
            sandbox_claim_operations: None,
            transaction_drain_minimum_secs: config.account_erasure_transaction_drain_seconds,
            drain_qualification: None,
        }
    }
}
// Test fixtures choose the disabled billing pilot explicitly. Production callers
// must supply the actual deployment mode through erase_records_with_options.
#[cfg(test)]
pub(crate) async fn erase_records(
    db: &Database,
    targets: &[Target<'_>],
    cursor: &mut Cursor,
    now: &str,
) -> Result<Batch, Error> {
    erase_records_for_test(
        db,
        targets,
        cursor,
        now,
        TransactionDrainQualification::fixture(),
    )
    .await
}

#[cfg(test)]
pub(in crate::store) async fn erase_records_for_test(
    db: &Database,
    targets: &[Target<'_>],
    cursor: &mut Cursor,
    now: &str,
    qualification: TransactionDrainQualification,
) -> Result<Batch, Error> {
    cursor.test_drain_seconds.get_or_insert(0);
    erase_records_with_options(
        db,
        targets,
        cursor,
        now,
        Options {
            drain_qualification: Some(qualification),
            billing_enabled: false,
            allocation_rollups_enabled: Some(false),
            agent_shared_observation: Some(false),
            retain_legal_consents: false,
            sandbox_claims: false,
            sandbox_claim_operations: None,
            transaction_drain_minimum_secs: 120,
        },
    )
    .await
}
#[derive(Debug, Clone)]
pub(crate) struct AttributedBlock {
    pub subject_hash: String,
    pub reason: ErasureBlock,
}
/// Permanent failures without evidence assigning them to a personal account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CohortBlock {
    CorruptRecord {
        collection: &'static str,
    },
    CollectionAuthority {
        collection: &'static str,
        operation: &'static str,
    },
    TransactionDrainQualificationRequired,
    ExecutionErasureQualificationRequired,
    SandboxClaimQualificationRequired,
    InvalidTransactionDrain {
        parameter: &'static str,
        maximum_seconds: u64,
    },
}
#[derive(Debug, thiserror::Error)]
pub(crate) enum Error {
    #[error("record erasure requires cohort intervention: {0:?}")]
    CohortBlocked(CohortBlock),
    #[error("record erasure blocked: {0:?}")]
    Blocked(AttributedBlock),
    #[error("record erasure interrupted after partial progress: {error}")]
    Interrupted {
        error: Box<Error>,
        batch: Box<Batch>,
    },
    #[error("record erasure store unavailable: {0}")]
    Store(String),
    #[error("invalid record in {0}")]
    InvalidRecord(&'static str),
}
impl Error {
    fn cohort(reason: CohortBlock) -> Self {
        tracing::error!(reason = ?reason, "Account erasure requires cohort intervention");
        Self::CohortBlocked(reason)
    }
    fn blocked(subject: &str, reason: ErasureBlock) -> Self {
        Self::Blocked(AttributedBlock {
            subject_hash: layer2_core::document_artifacts::digest(subject.as_bytes()),
            reason,
        })
    }
    fn capacity(subject: &str, class: &'static str, limit: usize) -> Self {
        Self::blocked(
            subject,
            ErasureBlock::CapacityExceeded {
                class: class.into(),
                limit: limit as u64,
            },
        )
    }
    fn attribute(self, subject: &str) -> Self {
        match self {
            Self::InvalidRecord(collection) => Self::blocked(
                subject,
                ErasureBlock::CorruptRecord {
                    collection: collection.into(),
                },
            ),
            other => other,
        }
    }
}
impl From<mongodb::error::Error> for Error {
    fn from(error: mongodb::error::Error) -> Self {
        Self::Store(error.to_string())
    }
}
impl From<drain_qualification::DrainQualificationError> for Error {
    // formal: core — Carry the checked drain refusal to the Account worker. | Account diagnostics | Translate each checked refusal to its existing CohortBlock and preserve its invalid-limit parameter and bound. | store::account_erasure::drain_qualification::DrainQualificationError::refusal
    fn from(error: drain_qualification::DrainQualificationError) -> Self {
        use drain_qualification::DrainRefusal;

        Self::cohort(match error.refusal() {
            DrainRefusal::QualificationRequired => {
                CohortBlock::TransactionDrainQualificationRequired
            }
            DrainRefusal::ExecutionEvidenceRequired => {
                CohortBlock::ExecutionErasureQualificationRequired
            }
            DrainRefusal::SandboxEvidenceRequired => CohortBlock::SandboxClaimQualificationRequired,
            DrainRefusal::Invalid {
                parameter,
                maximum_seconds,
            } => CohortBlock::InvalidTransactionDrain {
                parameter,
                maximum_seconds,
            },
        })
    }
}
#[derive(Debug, Default)]
pub(crate) struct Batch {
    pub deleted: BTreeMap<String, u64>,
    pub redacted: BTreeMap<String, u64>,
    pub pending_key_ids: BTreeMap<String, Vec<String>>,
    pub discovered: BTreeMap<String, ErasureInventory>,
    pub has_more: bool,
    pub waiting: bool,
}
impl Batch {
    /// Whether the batch erased, redacted or discovered any record, or owes a key.
    pub(crate) fn progressed(&self) -> bool {
        !self.deleted.is_empty()
            || !self.redacted.is_empty()
            || !self.pending_key_ids.is_empty()
            || !self.discovered.is_empty()
    }
}
pub(crate) struct Target<'a> {
    pub subject: &'a SubjectId,
    pub inventory: &'a ErasureInventory,
}
#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct Cursor {
    subjects: BTreeSet<String>,
    catalog_digest: String,
    collection: Option<String>,
    indexed: Option<bool>,
    billing_enabled: Option<bool>,
    operation: usize,
    after: Option<mongodb::bson::Bson>,
    selector: Option<indexed::Key>,
    billing_after: Option<mongodb::bson::Bson>,
    billing_checked: bool,
    contexts: Vec<context::Context>,
    retained_profiles: Option<BTreeSet<String>>,
    retained_profile_owners: BTreeMap<String, String>,
    profile_discovery: Option<profile_refs::Discovery>,
    #[serde(skip)]
    capacity_subject: Option<String>,
    indexes_ready: bool,
    // A rescan marker only: authorization always requires a fresh receipt.
    allocation_absent: Option<bool>,
    observer_absent: Option<bool>,
    usage_projections_absent: Option<bool>,
    execution_namespaces: BTreeSet<String>,
    drain_until: Option<mongodb::bson::DateTime>,
    drain_complete: bool,
    /// Server time the current drain window started, and its qualified length.
    drain_started: Option<mongodb::bson::DateTime>,
    drain_seconds: Option<u64>,
    /// Server time the window was observed over with no new fenced rows.
    drain_reached: Option<mongodb::bson::DateTime>,
    #[cfg(test)]
    #[serde(skip)]
    test_drain_seconds: Option<u64>,
}
impl Cursor {
    /// Restart the scan and drain while keeping the retained cohort evidence.
    pub(crate) fn restart_for_recheck(&mut self) {
        self.operation = 0;
        // The cursor binds this position to a catalog entry. Rebind it now so
        // preparation on the next claim preserves the retained cohort evidence.
        progress::bind(self, &progress::operations());
        self.after = None;
        self.selector = None;
        self.billing_after = None;
        self.billing_checked = false;
        self.indexes_ready = false;
        self.retained_profiles = None;
        self.profile_discovery = None;
        self.restart_drain();
    }

    /// The drain this cursor completed, once the barrier is passed.
    // formal: core — Project the completed drain into the receipt used by completion evidence. | BSON timestamps | Use the original start, qualified duration and reached time from the cursor. | store::account_erasure::barrier_rules::completed_drain_receipt
    pub(crate) fn drain_receipt(&self) -> Option<DrainReceipt> {
        barrier_rules::completed_drain_receipt(
            self.drain_complete,
            self.drain_started.map(|time| time.timestamp_millis()),
            self.drain_seconds,
            self.drain_reached.map(|time| time.timestamp_millis()),
        )
    }
    /// Discard the drain window so the barrier opens a new one.
    pub(crate) fn restart_drain(&mut self) {
        self.drain_until = None;
        self.drain_complete = false;
        self.drain_started = None;
        self.drain_seconds = None;
        self.drain_reached = None;
    }
    fn advance(&mut self) {
        self.operation += 1;
        self.after = None;
        self.selector = None;
    }
}
#[cfg(test)]
mod admission_tests;
#[cfg(test)]
mod batch_tests;
#[cfg(test)]
mod catalog_fixture_tests;
#[cfg(test)]
mod draft_admission_tests;
#[cfg(test)]
mod drain_authority_tests;
#[cfg(test)]
mod history_tests;
#[cfg(test)]
mod identity_pending_tests;
#[cfg(test)]
mod legal_consent_tests;
#[cfg(test)]
mod observer_tests;
#[cfg(test)]
pub(crate) mod optional_authority_tests;
#[cfg(test)]
mod organization_tests;
#[cfg(test)]
mod profile_tests;
#[cfg(test)]
mod race_tests;
#[cfg(test)]
mod reference_tests;
#[cfg(test)]
mod round2_activity_tests;
#[cfg(test)]
mod round2_barrier_tests;
#[cfg(test)]
mod round2_capacity_tests;
#[cfg(test)]
mod round2_hotpath_tests;
#[cfg(test)]
mod round2_profile_integrity_tests;
#[cfg(test)]
mod round2_query_tests;
#[cfg(test)]
mod round2_tests;
#[cfg(test)]
mod round3_barrier_tests;
#[cfg(test)]
mod round3_capacity_tests;
#[cfg(test)]
mod round3_continuation_tests;
#[cfg(test)]
mod round3_discovery_tests;
#[cfg(test)]
mod round4_continuation_tests;
#[cfg(test)]
mod round4_executor_tests;
#[cfg(test)]
mod round4_query_tests;
#[cfg(test)]
mod sandbox_claim_tests;
#[cfg(test)]
mod scan_tests;
#[cfg(test)]
mod tests;
// What the erasure does with a share, for a test that cannot have the
// whole erasure: it waits for the owner's sandbox to be retired.
#[cfg(test)]
pub(in crate::store) use erase_guild_shares::erase_guild_shares as test_erase_guild_shares;
#[cfg(test)]
pub(in crate::store) use tests::{
    acknowledge_test_batch, try_drain_execution as test_try_drain_execution,
};
