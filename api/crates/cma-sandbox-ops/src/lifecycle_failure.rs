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

macro_rules! closed_codes {
    ($name:ident { $($variant:ident => $code:literal),+ $(,)? }) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
        pub enum $name {
            $(#[serde(rename = $code)] $variant),+
        }
        impl $name {
            // formal: blocked — Macro-generated closed Serde diagnostic labels | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
            pub const fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $code),+ }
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
    // formal: blocked — Process identity, monotonic atomic attempt sequence and clock sample | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
    pub fn new(phase: Phase, agent: Option<&AgentId>) -> Self {
        static NEXT_ATTEMPT: AtomicU64 = AtomicU64::new(1);
        let sequence = NEXT_ATTEMPT.fetch_add(1, Ordering::Relaxed);
        let local_id = (u128::from(std::process::id()) << 64) | u128::from(sequence);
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

    // formal: blocked — Atomic store of bounded continuation index | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
    pub fn continuation(&self, index: u8) {
        self.continuation.store(index.min(6), Ordering::Relaxed);
    }

    // formal: blocked — Project macro-generated diagnostic phase label | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
    pub fn phase(&self) -> &'static str {
        self.phase.as_str()
    }

    // formal: no decision — Return retained attempt UUID
    pub fn id(&self) -> Uuid {
        self.id
    }

    // formal: blocked — Tokio Instant and Duration conversion saturates to u64 | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
    pub fn elapsed_ms(&self) -> u64 {
        self.started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64
    }

    // formal: blocked — Project retained correlation and read shared atomic continuation index | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
    pub fn correlation(&self) -> (Uuid, Option<&str>, u8) {
        (
            self.id,
            self.agent_hash.as_deref(),
            self.continuation.load(Ordering::Relaxed),
        )
    }

    // formal: blocked — Closed diagnostic cause/detail codes and clock/atomic observations build privacy-bounded serialized fields | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
    fn observe(
        &self,
        origin: Origin,
        cause_class: CauseClass,
        detail_code: DetailCode,
    ) -> FailureObservation {
        let (detail_retained, detail_suppressed) = retry_rules::detail_flags(
            detail_code == DetailCode::NotApplicable,
            detail_code == DetailCode::Suppressed,
        );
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

    // formal: blocked — Legacy store error variants and exact transaction detail classifier | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
    pub fn store(&self, origin: Origin, error: SandboxStoreError) -> LifecycleTaskFailure {
        let (cause, detail) = match &error {
            SandboxStoreError::Conflict => (CauseClass::StoreConflict, DetailCode::NotApplicable),
            SandboxStoreError::TransactionCleanupCapacityExhausted => {
                (CauseClass::StoreUnavailable, DetailCode::NotApplicable)
            }
            SandboxStoreError::Unavailable(text) => (
                CauseClass::StoreUnavailable,
                unavailable_detail(retry_rules::store_detail(origin == Origin::Discovery, text)),
            ),
            SandboxStoreError::Corrupt(_) => {
                (CauseClass::StoredDataInvalid, DetailCode::Suppressed)
            }
            SandboxStoreError::InvalidTransaction(_) => {
                (CauseClass::DomainRefusal, DetailCode::Suppressed)
            }
            _ => (CauseClass::DomainRefusal, DetailCode::NotApplicable),
        };
        LifecycleTaskFailure {
            compatibility_error: error,
            observation: self.observe(origin, cause, detail),
            workspace_wait_retry_revision: None,
        }
    }

    // formal: blocked — Legacy claim error variants and one exact captured revision eligibility | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
    pub fn claim(&self, error: AgentWorkClaimError) -> LifecycleTaskFailure {
        let mut workspace_wait_retry_revision = None;
        let detail = match (&error.store_error, error.detail) {
            (
                SandboxStoreError::Unavailable(_),
                Some(AgentWorkClaimDetail::WorkspaceWaitParentFenceExhausted { revision }),
            ) => {
                workspace_wait_retry_revision =
                    retry_rules::workspace_wait_retry(self.workspace_wait_revision, revision);
                DetailCode::WorkspaceWaitParentFenceExhausted
            }
            (SandboxStoreError::Unavailable(_), Some(AgentWorkClaimDetail::RetryExhausted)) => {
                DetailCode::ClaimRetryExhausted
            }
            (SandboxStoreError::Unavailable(_), Some(AgentWorkClaimDetail::Read)) => {
                DetailCode::ClaimReadFailed
            }
            (SandboxStoreError::Unavailable(_), Some(AgentWorkClaimDetail::Driver)) => {
                DetailCode::ClaimDriverFailed
            }
            (SandboxStoreError::Unavailable(_), Some(AgentWorkClaimDetail::PublicationCustody)) => {
                DetailCode::ClaimPublicationCustodyFailed
            }
            _ => return self.store(Origin::Claim, error.store_error),
        };
        LifecycleTaskFailure {
            compatibility_error: error.store_error,
            observation: self.observe(Origin::Claim, CauseClass::StoreUnavailable, detail),
            workspace_wait_retry_revision,
        }
    }

    // formal: blocked — Legacy ownership refusal maps exact source-owned codes and compatible conflict result | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
    pub fn ownership(&self, origin: Origin, error: OwnershipError) -> LifecycleTaskFailure {
        let (cause, detail) = match &error {
            OwnershipError::Stale => (CauseClass::OwnershipStale, DetailCode::NotApplicable),
            OwnershipError::IncompatibleProtocol => {
                (CauseClass::IncompatibleProtocol, DetailCode::NotApplicable)
            }
            OwnershipError::Invalid(_) => (CauseClass::OwnershipInvalid, DetailCode::Suppressed),
            OwnershipError::Unavailable(text) => (
                CauseClass::OwnershipUnavailable,
                unavailable_detail(retry_rules::ownership_detail(
                    origin == Origin::OwnershipAcquire,
                    origin == Origin::Handoff,
                    text,
                )),
            ),
        };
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

// formal: blocked — Convert the closed proved detail code to the existing serialized diagnostic enum | retry_review::store_detail_rule
fn unavailable_detail(detail: UnavailableDetail) -> DetailCode {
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

// formal: blocked — Deterministic key and UUID prefix conversion | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
pub fn diagnostic_id(keys: &DeterministicKeyTree, action: &str) -> Uuid {
    let key = keys.supervisor_operation_key(action);
    // Keep the existing diagnostic wire type. The key has 64 ASCII hex digits.
    Uuid::parse_str(&key.as_str()[..32]).expect("derived key contains fixed hexadecimal digits")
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
