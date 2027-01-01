//! Private, bounded diagnostic projection; never format the compatibility error.

use crate::retry_rules::{self, UnavailableDetail};
use layer2_core::{
    agent_ownership::OwnershipError,
    operation_keys::DeterministicKeyTree,
    sandbox::store::{AgentWorkClaimDetail, AgentWorkClaimError, SandboxStoreError},
    AgentId,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::sync::{
    atomic::{AtomicU64, AtomicU8, Ordering},
    Arc,
};
use tokio::time::Instant;
use uuid::Uuid;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_failure_spec.rs");

macro_rules! closed_codes {
    ($name:ident { $($variant:ident => $code:literal),+ $(,)? }) => {
        #[cfg_attr(verus_keep_ghost, verus_verify)]
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum $name {
            $($variant),+
        }
        impl Serialize for $name {
            // formal: blocked — Serde unit-variant serialization of the closed name and discriminant | retry_review::lifecycle_diagnostics_preserve_codes_and_refuse_foreign_retry_evidence
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_unit_variant(stringify!($name), *self as u32, self.as_str())
            }
        }
    };
}

closed_codes!(Phase {
    Discovery => "discovery", Execution => "execution", Reconciliation => "reconciliation"
});
closed_codes!(Origin {
    Discovery => "discovery", OwnershipAcquire => "ownership_acquire",
    AuthorityScope => "authority_scope", Claim => "claim", Execute => "execute",
    PostWorkRead => "post_work_read", ContinuationRead => "continuation_read",
    Handoff => "handoff", Reconciliation => "reconciliation", Unspecified => "unspecified"
});
closed_codes!(CauseClass {
    OwnershipStale => "ownership_stale", OwnershipUnavailable => "ownership_unavailable",
    OwnershipInvalid => "ownership_invalid", IncompatibleProtocol => "incompatible_protocol",
    StoreConflict => "store_conflict", StoreUnavailable => "store_unavailable",
    StoredDataInvalid => "stored_data_invalid", DomainRefusal => "domain_refusal",
    TaskCancelled => "task_cancelled", TaskPanicked => "task_panicked"
});
closed_codes!(DetailCode {
    NotApplicable => "not_applicable", Suppressed => "unstructured_detail_suppressed",
    DiscoveryDeadline => "discovery_deadline",
    OwnedAgentDiscoveryDeadline => "owned_agent_discovery_deadline",
    OwnershipDeadline => "ownership_deadline",
    ReceiverRevocationUnconfirmed => "receiver_revocation_unconfirmed",
    ClaimRetryExhausted => "claim_retry_exhausted", ClaimReadFailed => "claim_read_failed",
    WorkspaceWaitParentFenceExhausted => "workspace_wait_parent_fence_exhausted",
    ClaimDriverFailed => "claim_driver_failed",
    ClaimPublicationCustodyFailed => "claim_publication_custody_failed",
    StartupWriteConflict => "startup_mongo_write_conflict",
    StartupTransientAbort => "startup_mongo_transient_abort",
    StartupUnknownCommit => "startup_mongo_unknown_commit",
    StartupDeadline => "startup_store_deadline"
});

impl Phase {
    // Rule — Use the exact existing diagnostic label for every Phase variant.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_phase_label_rule(self, result)))]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Discovery => "discovery",
            Self::Execution => "execution",
            Self::Reconciliation => "reconciliation",
        }
    }
}

impl Origin {
    // Rule — Use the exact existing diagnostic label for every Origin variant.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_origin_label_rule(self, result)))]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Discovery => "discovery",
            Self::OwnershipAcquire => "ownership_acquire",
            Self::AuthorityScope => "authority_scope",
            Self::Claim => "claim",
            Self::Execute => "execute",
            Self::PostWorkRead => "post_work_read",
            Self::ContinuationRead => "continuation_read",
            Self::Handoff => "handoff",
            Self::Reconciliation => "reconciliation",
            Self::Unspecified => "unspecified",
        }
    }
}

impl CauseClass {
    // Rule — Use the exact existing diagnostic label for every CauseClass variant.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_cause_class_label_rule(self, result)))]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OwnershipStale => "ownership_stale",
            Self::OwnershipUnavailable => "ownership_unavailable",
            Self::OwnershipInvalid => "ownership_invalid",
            Self::IncompatibleProtocol => "incompatible_protocol",
            Self::StoreConflict => "store_conflict",
            Self::StoreUnavailable => "store_unavailable",
            Self::StoredDataInvalid => "stored_data_invalid",
            Self::DomainRefusal => "domain_refusal",
            Self::TaskCancelled => "task_cancelled",
            Self::TaskPanicked => "task_panicked",
        }
    }
}

impl DetailCode {
    // Rule — Use the exact existing diagnostic label for every DetailCode variant.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_detail_code_label_rule(self, result)))]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotApplicable => "not_applicable",
            Self::Suppressed => "unstructured_detail_suppressed",
            Self::DiscoveryDeadline => "discovery_deadline",
            Self::OwnedAgentDiscoveryDeadline => "owned_agent_discovery_deadline",
            Self::OwnershipDeadline => "ownership_deadline",
            Self::ReceiverRevocationUnconfirmed => "receiver_revocation_unconfirmed",
            Self::ClaimRetryExhausted => "claim_retry_exhausted",
            Self::ClaimReadFailed => "claim_read_failed",
            Self::WorkspaceWaitParentFenceExhausted => "workspace_wait_parent_fence_exhausted",
            Self::ClaimDriverFailed => "claim_driver_failed",
            Self::ClaimPublicationCustodyFailed => "claim_publication_custody_failed",
            Self::StartupWriteConflict => "startup_mongo_write_conflict",
            Self::StartupTransientAbort => "startup_mongo_transient_abort",
            Self::StartupUnknownCommit => "startup_mongo_unknown_commit",
            Self::StartupDeadline => "startup_store_deadline",
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const DISCOVERY_DEADLINE: &str = "discovery deadline";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const OWNED_AGENT_DISCOVERY_DEADLINE: &str = "ownership hint discovery exceeded its deadline";

pub mod startup_codes {
    #[cfg(verus_keep_ghost)]
    use vstd::prelude::*;
    #[cfg_attr(verus_keep_ghost, verus_verify)]
    pub const WRITE_CONFLICT: &str = "Agent startup MongoDB WriteConflict (112)";
    #[cfg_attr(verus_keep_ghost, verus_verify)]
    pub const TRANSIENT_ABORT: &str = "Agent startup MongoDB TransientTransactionError";
    #[cfg_attr(verus_keep_ghost, verus_verify)]
    pub const UNKNOWN_COMMIT: &str = "Agent startup MongoDB commit outcome unknown";
    #[cfg_attr(verus_keep_ghost, verus_verify)]
    pub const DEADLINE: &str = "Agent startup transaction timed out";
}

tokio::task_local! {
    pub static DISCOVERY_BATCH: Uuid;
}

// formal: blocked — Tokio task-local correlation lookup | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
pub fn discovery_batch_id() -> Option<Uuid> {
    DISCOVERY_BATCH.try_with(|id| *id).ok()
}

/// Metadata is retained by the scheduler outside the spawned result as well.
/// Only the continuation counter is shared, and only within this task attempt.
#[derive(Clone)]
pub struct LifecycleAttempt {
    phase: Phase,
    id: Uuid,
    agent_hash: Option<String>,
    started: Instant,
    continuation: Arc<AtomicU8>,
    workspace_wait_revision: Option<u64>,
}

impl LifecycleAttempt {
    // formal: blocked — Process identity, atomic sequence and clock sampling. local_attempt_identity packs the sampled process and sequence | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
    pub fn new(phase: Phase, agent: Option<&AgentId>) -> Self {
        static NEXT_ATTEMPT: AtomicU64 = AtomicU64::new(1);
        let sequence = NEXT_ATTEMPT.fetch_add(1, Ordering::Relaxed);
        let local_id = crate::operation_rules::local_attempt_identity(std::process::id(), sequence);
        Self::with_identity(phase, agent, Uuid::from_u128(local_id))
    }

    // formal: blocked — Deterministic diagnostic key derivation for an admitted attempt | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
    pub fn admitted(keys: &DeterministicKeyTree, attempt: u32) -> Self {
        Self::with_identity(
            Phase::Execution,
            None,
            diagnostic_id(keys, &format!("diagnostic.execution.{attempt}")),
        )
    }

    // formal: blocked — Clock, optional exact Agent hash and atomic continuation initialization | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
    fn with_identity(phase: Phase, agent: Option<&AgentId>, id: Uuid) -> Self {
        Self {
            phase,
            id,
            agent_hash: agent.map(agent_hash),
            started: Instant::now(),
            continuation: Arc::new(AtomicU8::new(0)),
            workspace_wait_revision: None,
        }
    }

    // formal: no decision — Retain the supplied workspace wait revision
    pub fn with_workspace_wait_revision(mut self, revision: u64) -> Self {
        self.workspace_wait_revision = Some(revision);
        self
    }

    // formal: blocked — Atomic continuation state gates the captured claim revision | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
    pub fn workspace_wait_revision(&self) -> Option<u64> {
        retry_rules::workspace_wait_read(
            self.workspace_wait_revision,
            self.continuation.load(Ordering::Relaxed),
        )
    }

    // formal: blocked — Atomic store of the continuation index selected by lifecycle_continuation | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
    pub fn continuation(&self, index: u8) {
        self.continuation.store(
            crate::operation_rules::lifecycle_continuation(index),
            Ordering::Relaxed,
        );
    }

    // formal: blocked — Project macro-generated diagnostic phase label | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
    pub fn phase(&self) -> &'static str {
        self.phase.as_str()
    }

    // formal: no decision — Return retained attempt UUID
    pub fn id(&self) -> Uuid {
        self.id
    }

    // formal: blocked — Tokio Instant and Duration observation. lifecycle_elapsed_ms supplies the exact saturated result | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
    pub fn elapsed_ms(&self) -> u64 {
        crate::operation_rules::lifecycle_elapsed_ms(self.started.elapsed().as_millis())
    }

    // formal: blocked — Project retained correlation and read shared atomic continuation index | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
    pub fn correlation(&self) -> (Uuid, Option<&str>, u8) {
        (
            self.id,
            self.agent_hash.as_deref(),
            self.continuation.load(Ordering::Relaxed),
        )
    }

    // formal: blocked — Reads clock and atomic continuation for the observation. lifecycle_detail_flags proves the flags from the exact detail code | retry_review::lifecycle_diagnostics_preserve_codes_and_refuse_foreign_retry_evidence
    fn observe(
        &self,
        origin: Origin,
        cause_class: CauseClass,
        detail_code: DetailCode,
    ) -> FailureObservation {
        let (detail_retained, detail_suppressed) = lifecycle_detail_flags(detail_code);
        FailureObservation {
            phase: self.phase,
            origin,
            cause_class,
            detail_code,
            detail_retained,
            detail_suppressed,
            attempt_id: self.id,
            agent_hash: self.agent_hash.clone(),
            elapsed_ms: self.elapsed_ms(),
            continuation_index: self.continuation.load(Ordering::Relaxed),
        }
    }

    // formal: core — Carry the source error and attach the exact store_failure_fields classification | lifecycle_failure::store_failure_fields
    pub fn store(&self, origin: Origin, error: SandboxStoreError) -> LifecycleTaskFailure {
        let (cause, detail) = store_failure_fields(origin, store_failure_source(&error));
        LifecycleTaskFailure {
            compatibility_error: error,
            observation: self.observe(origin, cause, detail),
            workspace_wait_retry_revision: None,
        }
    }

    // formal: core — Carry the original store error and publish the exact claim_failure_fields diagnostic and revision | lifecycle_failure::claim_failure_fields
    pub fn claim(&self, error: AgentWorkClaimError) -> LifecycleTaskFailure {
        let (cause, detail, workspace_wait_retry_revision) = claim_failure_fields(
            store_failure_source(&error.store_error),
            error.detail.map(claim_failure_source),
            self.workspace_wait_revision,
        );
        LifecycleTaskFailure {
            compatibility_error: error.store_error,
            observation: self.observe(Origin::Claim, cause, detail),
            workspace_wait_retry_revision,
        }
    }

    // formal: core — Forward the ownership_failure_fields codes and return the fixed compatibility conflict | lifecycle_failure::ownership_failure_fields
    pub fn ownership(&self, origin: Origin, error: OwnershipError) -> LifecycleTaskFailure {
        let source = match &error {
            OwnershipError::Stale => OwnershipFailureSource::Stale,
            OwnershipError::IncompatibleProtocol => OwnershipFailureSource::IncompatibleProtocol,
            OwnershipError::Invalid(_) => OwnershipFailureSource::Invalid,
            OwnershipError::Unavailable(text) => OwnershipFailureSource::Unavailable(text),
        };
        let (cause, detail) = ownership_failure_fields(origin, source);
        LifecycleTaskFailure {
            compatibility_error: SandboxStoreError::Conflict,
            observation: self.observe(origin, cause, detail),
            workspace_wait_retry_revision: None,
        }
    }

    // formal: blocked — Select closed cancellation or panic diagnostic with fixed suppressed detail | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
    pub fn terminated(&self, panic: bool) -> FailureObservation {
        let (panicked, suppressed) = retry_rules::terminated_diagnostic(panic);
        self.observe(
            Origin::Unspecified,
            if panicked {
                CauseClass::TaskPanicked
            } else {
                CauseClass::TaskCancelled
            },
            if suppressed {
                DetailCode::Suppressed
            } else {
                DetailCode::NotApplicable
            },
        )
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StoreFailureSource<'a> {
    Conflict,
    CleanupCapacity,
    Unavailable(&'a str),
    Corrupt,
    InvalidTransaction,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ClaimFailureSource {
    RetryExhausted,
    WorkspaceWaitParentFenceExhausted { revision: u64 },
    Read,
    Driver,
    PublicationCustody,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OwnershipFailureSource<'a> {
    Stale,
    IncompatibleProtocol,
    Invalid,
    Unavailable(&'a str),
}

// formal: core — Project the legacy error discriminant and borrow only the unavailable text used by store_failure_fields | lifecycle_failure::store_failure_fields
fn store_failure_source(error: &SandboxStoreError) -> StoreFailureSource<'_> {
    match error {
        SandboxStoreError::Conflict => StoreFailureSource::Conflict,
        SandboxStoreError::TransactionCleanupCapacityExhausted => {
            StoreFailureSource::CleanupCapacity
        }
        SandboxStoreError::Unavailable(text) => StoreFailureSource::Unavailable(text),
        SandboxStoreError::Corrupt(_) => StoreFailureSource::Corrupt,
        SandboxStoreError::InvalidTransaction(_) => StoreFailureSource::InvalidTransaction,
        _ => StoreFailureSource::Other,
    }
}

// formal: core — Project the legacy claim subtype and its original revision for claim_failure_fields | lifecycle_failure::claim_failure_fields
fn claim_failure_source(detail: AgentWorkClaimDetail) -> ClaimFailureSource {
    match detail {
        AgentWorkClaimDetail::RetryExhausted => ClaimFailureSource::RetryExhausted,
        AgentWorkClaimDetail::WorkspaceWaitParentFenceExhausted { revision } => {
            ClaimFailureSource::WorkspaceWaitParentFenceExhausted { revision }
        }
        AgentWorkClaimDetail::Read => ClaimFailureSource::Read,
        AgentWorkClaimDetail::Driver => ClaimFailureSource::Driver,
        AgentWorkClaimDetail::PublicationCustody => ClaimFailureSource::PublicationCustody,
    }
}

// Rule — An allowlisted detail is retained, a suppression code is suppressed, and an inapplicable detail has neither flag.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_detail_flags_rule(detail, result)))]
pub fn lifecycle_detail_flags(detail: DetailCode) -> (bool, bool) {
    retry_rules::detail_flags(
        matches!(detail, DetailCode::NotApplicable),
        matches!(detail, DetailCode::Suppressed),
    )
}

// Rule — The observed store error determines the cause and the sole set of applicable, public detail codes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures store_failure_fields_rule(origin, source, result)))]
pub fn store_failure_fields(
    origin: Origin,
    source: StoreFailureSource<'_>,
) -> (CauseClass, DetailCode) {
    match source {
        StoreFailureSource::Conflict => (CauseClass::StoreConflict, DetailCode::NotApplicable),
        StoreFailureSource::CleanupCapacity => {
            (CauseClass::StoreUnavailable, DetailCode::NotApplicable)
        }
        StoreFailureSource::Unavailable(text) => (
            CauseClass::StoreUnavailable,
            unavailable_detail(retry_rules::store_detail(
                matches!(origin, Origin::Discovery),
                text,
            )),
        ),
        StoreFailureSource::Corrupt => (CauseClass::StoredDataInvalid, DetailCode::Suppressed),
        StoreFailureSource::InvalidTransaction => {
            (CauseClass::DomainRefusal, DetailCode::Suppressed)
        }
        StoreFailureSource::Other => (CauseClass::DomainRefusal, DetailCode::NotApplicable),
    }
}

// Rule — Only an unavailable claim can add a claim-specific detail. Only its parent-fence exhaustion can supply the first retry revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_failure_fields_rule(source, detail, prior, result)))]
pub fn claim_failure_fields(
    source: StoreFailureSource<'_>,
    detail: Option<ClaimFailureSource>,
    prior: Option<u64>,
) -> (CauseClass, DetailCode, Option<u64>) {
    match (&source, detail) {
        (
            StoreFailureSource::Unavailable(_),
            Some(ClaimFailureSource::WorkspaceWaitParentFenceExhausted { revision }),
        ) => (
            CauseClass::StoreUnavailable,
            DetailCode::WorkspaceWaitParentFenceExhausted,
            retry_rules::workspace_wait_retry(prior, revision),
        ),
        (StoreFailureSource::Unavailable(_), Some(ClaimFailureSource::RetryExhausted)) => (
            CauseClass::StoreUnavailable,
            DetailCode::ClaimRetryExhausted,
            None,
        ),
        (StoreFailureSource::Unavailable(_), Some(ClaimFailureSource::Read)) => (
            CauseClass::StoreUnavailable,
            DetailCode::ClaimReadFailed,
            None,
        ),
        (StoreFailureSource::Unavailable(_), Some(ClaimFailureSource::Driver)) => (
            CauseClass::StoreUnavailable,
            DetailCode::ClaimDriverFailed,
            None,
        ),
        (StoreFailureSource::Unavailable(_), Some(ClaimFailureSource::PublicationCustody)) => (
            CauseClass::StoreUnavailable,
            DetailCode::ClaimPublicationCustodyFailed,
            None,
        ),
        _ => {
            let (cause, detail) = store_failure_fields(Origin::Claim, source);
            (cause, detail, None)
        }
    }
}

// Rule — Ownership causes retain their exact variant, while only the authorized origin and literal unavailable message yield retained detail.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ownership_failure_fields_rule(origin, source, result)))]
pub fn ownership_failure_fields(
    origin: Origin,
    source: OwnershipFailureSource<'_>,
) -> (CauseClass, DetailCode) {
    match source {
        OwnershipFailureSource::Stale => (CauseClass::OwnershipStale, DetailCode::NotApplicable),
        OwnershipFailureSource::IncompatibleProtocol => {
            (CauseClass::IncompatibleProtocol, DetailCode::NotApplicable)
        }
        OwnershipFailureSource::Invalid => (CauseClass::OwnershipInvalid, DetailCode::Suppressed),
        OwnershipFailureSource::Unavailable(text) => (
            CauseClass::OwnershipUnavailable,
            unavailable_detail(retry_rules::ownership_detail(
                matches!(origin, Origin::OwnershipAcquire),
                matches!(origin, Origin::Handoff),
                text,
            )),
        ),
    }
}

// Rule — Every unavailable detail has the corresponding public diagnostic code.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures unavailable_detail_rule(detail, result)))]
pub fn unavailable_detail(detail: UnavailableDetail) -> DetailCode {
    match detail {
        UnavailableDetail::DiscoveryDeadline => DetailCode::DiscoveryDeadline,
        UnavailableDetail::OwnedAgentDiscoveryDeadline => DetailCode::OwnedAgentDiscoveryDeadline,
        UnavailableDetail::StartupWriteConflict => DetailCode::StartupWriteConflict,
        UnavailableDetail::StartupTransientAbort => DetailCode::StartupTransientAbort,
        UnavailableDetail::StartupUnknownCommit => DetailCode::StartupUnknownCommit,
        UnavailableDetail::StartupDeadline => DetailCode::StartupDeadline,
        UnavailableDetail::OwnershipDeadline => DetailCode::OwnershipDeadline,
        UnavailableDetail::ReceiverRevocationUnconfirmed => {
            DetailCode::ReceiverRevocationUnconfirmed
        }
        UnavailableDetail::Suppressed => DetailCode::Suppressed,
    }
}

// formal: blocked — Opaque operation key generation and UUID parsing. diagnostic_key_prefix supplies the exact historical prefix | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
pub fn diagnostic_id(keys: &DeterministicKeyTree, action: &str) -> Uuid {
    let key = keys.supervisor_operation_key(action);
    // Keep the existing diagnostic wire type. The key has 64 ASCII hex digits.
    let prefix = crate::operation_rules::diagnostic_key_prefix(key.as_str().as_bytes())
        .expect("derived key contains fixed hexadecimal digits");
    Uuid::try_parse_ascii(prefix).expect("derived key contains fixed hexadecimal digits")
}

// formal: blocked — Library SHA-256 of exact Agent ID | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
pub fn agent_hash(id: &AgentId) -> String {
    format!("{:x}", Sha256::digest(id.as_str().as_bytes()))
}

/// Only generated correlations, closed codes and bounded numeric fields can
/// inhabit the serialized view. Arbitrary underlying error data has no slot.
#[derive(Debug, Serialize)]
pub struct FailureObservation {
    pub phase: Phase,
    pub origin: Origin,
    pub cause_class: CauseClass,
    pub detail_code: DetailCode,
    pub detail_retained: bool,
    pub detail_suppressed: bool,
    pub attempt_id: Uuid,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_hash: Option<String>,
    pub elapsed_ms: u64,
    pub continuation_index: u8,
}

pub struct LifecycleTaskFailure {
    compatibility_error: SandboxStoreError,
    pub observation: FailureObservation,
    pub workspace_wait_retry_revision: Option<u64>,
}

impl LifecycleTaskFailure {
    // formal: no decision — Return stored compatibility error
    pub fn into_compatibility(self) -> SandboxStoreError {
        self.compatibility_error
    }
}

// Result assertions may use Debug; it must be the safe view, never the source.
impl std::fmt::Debug for LifecycleTaskFailure {
    // formal: blocked — Delegate formatting to privacy-bounded observed fields only | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.observation.fmt(formatter)
    }
}

#[cfg(test)]
#[path = "lifecycle_failure_tests.rs"]
mod tests;
