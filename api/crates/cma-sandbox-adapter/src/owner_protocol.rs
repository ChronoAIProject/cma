//! Internal Agent Manager ownership negotiation, independent of public APIs.
use std::{future::Future, sync::Arc, time::SystemTime};

#[path = "hosted/provider_ownership_exchange_failure.rs"]
mod failure;
pub(crate) use failure::{OwnershipExchangeFailure, WithProviderError};
#[cfg(feature = "qualification-hooks")]
pub use cma_sandbox_contract::owner_protocol::RevokeQualificationFault;
pub use cma_sandbox_contract::owner_protocol::{
    FirstOwnershipFailure, OwnershipEvidence, OwnershipFailure, OwnershipFailureReason,
    OwnershipPhase, OwnershipReceiver, ReceiverRevocationSource, TransportAuthority,
};
#[path = "receiver_settlement_transport.rs"]
pub(crate) mod settlement;
pub use cma_sandbox_contract::receiver_settlement::{
    ReceiverSettlementFailure, ReceiverSettlementWatch,
};

#[async_trait::async_trait]
pub trait ReceiverRevocation: Send + Sync {
    fn identity(&self) -> String;
    fn sandbox_id(&self) -> Option<&str> {
        None
    }
    async fn revoke(&self) -> crate::Result<()>;
    /// Attempt revocation of the exact receiver. The caller decides whether
    /// negative receiver evidence can satisfy the cleanup obligation.
    async fn settle(&self) -> crate::Result<ReceiverCleanup> {
        self.revoke().await?;
        Ok(ReceiverCleanup::Acknowledged)
    }

    async fn settle_typed(
        &self,
        outcome: &ReceiverSettlementWatch,
    ) -> Result<ReceiverCleanup, ReceiverSettlementFailure> {
        self.settle().await.map_err(|_| {
            outcome.record(ReceiverSettlementFailure::Unclassified);
            ReceiverSettlementFailure::Unclassified
        })
    }

    /// Verify a stopped receiver using lifecycle readback supplied by process drain.
    async fn settle_stopped_receiver(
        &self,
        _pauses: &dyn ReceiverPauseLookup,
    ) -> Result<Option<ReceiverCleanup>, ReceiverSettlementFailure> {
        Ok(None)
    }
}

pub use cma_sandbox_contract::owner_protocol::{
    CommittedReceiverStop, ReceiverCleanup, ReceiverConfirmationCustody, ReceiverReplacement,
};

#[async_trait::async_trait]
pub trait ReceiverPauseLookup: Send + Sync {
    /// Read the generation of an applied Pause for the exact Sandbox and runtime.
    async fn committed_pause_generation(
        &self,
        sandbox_id: &str,
        runtime: &crate::RuntimeHandle,
    ) -> Result<Option<u64>, ReceiverSettlementFailure>;

    /// Read the successor installed by a committed replacement of this generation.
    async fn committed_receiver_replacement(
        &self,
        sandbox_id: &str,
        runtime: &crate::RuntimeHandle,
        predecessor_generation: u64,
    ) -> Result<Option<ReceiverReplacement>, ReceiverSettlementFailure>;

    /// Single-RTT lookup for committed Pause, Revive/ImageUpdate, or Retirement.
    async fn committed_receiver_stop(
        &self,
        sandbox_id: &str,
        runtime: &crate::RuntimeHandle,
        generation: u64,
    ) -> Result<CommittedReceiverStop, ReceiverSettlementFailure> {
        let paused_generation = self
            .committed_pause_generation(sandbox_id, runtime)
            .await?
            .filter(|stopped| generation > 0 && generation <= *stopped);
        let replacement = if paused_generation.is_some() {
            None
        } else {
            self.committed_receiver_replacement(sandbox_id, runtime, generation)
                .await?
        };
        Ok(CommittedReceiverStop {
            paused_generation,
            replacement,
            retired: false,
        })
    }
}

pub type BoundAuthority = dyn TransportAuthority<
    Error = crate::AdapterError,
    Receiver = dyn ReceiverRevocation,
    Deadline = tokio::time::Instant,
>;

tokio::task_local! {
    static AUTHORITY: Arc<BoundAuthority>;
    static INSPECTION: Inspection;
}

struct Inspection {
    observe: Box<dyn Fn(InspectionRefusal) + Send + Sync>,
    staging_refusal: Option<StagingInspectionRefusal>,
}

/// A staging fixture may request a temporary refusal on its exact bound runtime.
pub struct StagingInspectionRefusal {
    runtime_id: String,
    expires_at: SystemTime,
}

impl StagingInspectionRefusal {
    pub fn new(runtime_id: String, expires_at: SystemTime) -> Self {
        Self {
            runtime_id,
            expires_at,
        }
    }

    fn applies(&self, runtime: &crate::RuntimeHandle, now: SystemTime) -> bool {
        runtime.as_str() == self.runtime_id && now < self.expires_at
    }
}

pub(crate) fn staging_inspection_refused(runtime: &crate::RuntimeHandle) -> bool {
    INSPECTION
        .try_with(|scope| {
            scope
                .staging_refusal
                .as_ref()
                .is_some_and(|control| control.applies(runtime, SystemTime::now()))
        })
        .unwrap_or(false)
}

/// Retain the receiver failure from this read even when it cancels the caller.
pub async fn observe_inspection_failure<F: Future>(
    observed: impl Fn(InspectionRefusal) + Send + Sync + 'static,
    staging_refusal: Option<StagingInspectionRefusal>,
    read: F,
) -> F::Output {
    INSPECTION
        .scope(
            Inspection {
                observe: Box::new(observed),
                staging_refusal,
            },
            read,
        )
        .await
}

/// Evidence from this exact receiver exchange, retained before scope cancellation.
pub struct InspectionRefusal {
    pub owner: TransportOwner,
    pub receiver: OwnershipReceiver,
    pub failure: OwnershipFailure,
}

pub(crate) fn record_inspection_refusal(
    owner: TransportOwner,
    receiver: OwnershipReceiver,
    failure: OwnershipFailure,
) {
    if failure.reason != OwnershipFailureReason::AuthorityLost {
        let _ = INSPECTION.try_with(|scope| {
            (scope.observe)(InspectionRefusal {
                owner,
                receiver,
                failure,
            });
        });
    }
}

pub fn current_authority() -> Option<Arc<BoundAuthority>> {
    AUTHORITY.try_with(Arc::clone).ok()
}

pub async fn scope<F: Future>(authority: Arc<BoundAuthority>, operation: F) -> F::Output {
    AUTHORITY.scope(authority, operation).await
}

pub fn current_header() -> crate::Result<Option<String>> {
    current_authority()
        .map(|authority| {
            if !authority.is_current() {
                return Err(crate::AdapterError::AccessRevoked);
            }
            authority.owner().header().map_err(Into::into)
        })
        .transpose()
}

pub use cma_runtime_wire::owner_protocol::{
    OwnerChallenge, OWNER_HEADER, OWNER_PROTOCOL_VERSION, RECEIVER_LEASE_MS,
    SANDBOX_OWNER_CHALLENGE_PATH, SANDBOX_OWNER_CONFIRM_PATH, SANDBOX_OWNER_HEADER,
    SANDBOX_OWNER_REVOKE_PATH, SANDBOX_OWNER_WATERMARK_PATH, SANDBOX_RECEIVER_LEASE_MS,
};

pub use cma_runtime_wire::owner_protocol::{
    OwnerAcknowledgement, OwnerConfirmation, SandboxOwnerAcknowledgement, SandboxOwnerChallenge,
    SandboxOwnerConfirmation, SandboxOwnerRecord, SandboxOwnerToken, SandboxOwnerWatermark,
    SandboxTransportOwner,
    TransportOwner,
};

#[cfg(test)]
#[path = "owner_protocol_test_support.rs"]
pub(crate) mod test_support;

pub use cma_runtime_wire::owner_protocol::{
    sandbox_receiver_offer, SandboxReceiverLease, SANDBOX_STARTUP_RECEIVER_LEASE_MS,
};
