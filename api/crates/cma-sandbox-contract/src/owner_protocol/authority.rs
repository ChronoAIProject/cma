//! Internal Agent Manager ownership negotiation, independent of public APIs.
use cma_runtime_wire::runtime::RuntimeHandle;
use std::{future::Future, sync::Arc, time::SystemTime};

use super::{
    authority_rules::{
        covered_pause_generation, current_header_route, inspection_refusal_reportable,
        staged_inspection_matches, HeaderRoute,
    },
    revocation,
};

use super::{
    OwnershipEvidence, OwnershipFailure, OwnershipPhase, OwnershipReceiver, ReceiverRevocationSource,
};
pub use crate::receiver_settlement::{ReceiverSettlementFailure, ReceiverSettlementWatch};

#[async_trait::async_trait]
pub trait ReceiverRevocation: Send + Sync {
    fn identity(&self) -> String;
    // formal: no decision — Return the original absent optional Sandbox identity.
    fn sandbox_id(&self) -> Option<&str> {
        None
    }
    async fn revoke(&self) -> crate::Result<()>;
    /// Attempt revocation of the exact receiver. The caller decides whether
    /// negative receiver evidence can satisfy the cleanup obligation.
    // formal: blocked — Revoke the original receiver before acknowledging settlement. | ReceiverRevocation effect | A refusal propagates unchanged and only success returns acknowledgement. | owner_protocol::authority::tests::default_settlement_and_scope_preserve_custody
    async fn settle(&self) -> crate::Result<ReceiverCleanup> {
        self.revoke().await?;
        Ok(ReceiverCleanup::Acknowledged)
    }

    // formal: blocked — Preserve the default settlement and record unclassified failure only on error. | ReceiverRevocation effect and ReceiverSettlementWatch | Retain the default success and original failure class. | owner_protocol::authority::tests::default_settlement_and_scope_preserve_custody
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
    // formal: no decision — Return the original default absent provider observation.
    async fn settle_stopped_receiver(
        &self,
        _pauses: &dyn ReceiverPauseLookup,
    ) -> Result<Option<ReceiverCleanup>, ReceiverSettlementFailure> {
        Ok(None)
    }
}

use super::{
    CommittedReceiverStop, ReceiverCleanup, ReceiverReplacement,
};

#[async_trait::async_trait]
pub trait ReceiverPauseLookup: Send + Sync {
    /// Read the generation of an applied Pause for the exact Sandbox and runtime.
    async fn committed_pause_generation(
        &self,
        sandbox_id: &str,
        runtime: &RuntimeHandle,
    ) -> Result<Option<u64>, ReceiverSettlementFailure>;

    /// Read the successor installed by a committed replacement of this generation.
    async fn committed_receiver_replacement(
        &self,
        sandbox_id: &str,
        runtime: &RuntimeHandle,
        predecessor_generation: u64,
    ) -> Result<Option<ReceiverReplacement>, ReceiverSettlementFailure>;

    /// Single-RTT lookup for committed Pause, Revive/ImageUpdate, or Retirement.
    // formal: blocked — Preserve the exact current Pause and replacement lookup ordering. | ReceiverPauseLookup effect | Use the checked Pause generation and read the replacement only when no eligible Pause was returned. | owner_protocol::authority::tests::default_pause_lookup_keeps_original_priority
    async fn committed_receiver_stop(
        &self,
        sandbox_id: &str,
        runtime: &RuntimeHandle,
        generation: u64,
    ) -> Result<CommittedReceiverStop, ReceiverSettlementFailure> {
        let paused_generation = self.committed_pause_generation(sandbox_id, runtime).await?;
        let paused_generation = covered_pause_generation(generation, paused_generation);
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

#[cfg(feature = "qualification-hooks")]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RevokeQualificationFault {
    Stale,
    Invalid,
}

#[async_trait::async_trait]
pub trait TransportAuthority: Send + Sync {
    #[cfg(feature = "qualification-hooks")]
    // formal: no decision — Return the original absent qualification fault.
    fn qualification_revoke_fault(&self, _receiver: &str) -> Option<RevokeQualificationFault> {
        None
    }

    // formal: no decision — Return the original absent optional retry evidence.
    fn retry_evidence(&self) -> Option<Arc<OwnershipEvidence>> {
        None
    }
    fn owner(&self) -> TransportOwner;
    fn is_current(&self) -> bool;
    fn register_receiver(&self, receiver: Arc<dyn ReceiverRevocation>) -> crate::Result<()>;
    /// A successful challenge response contradicts a receiver-less image proof.
    // formal: no decision — Preserve the original advisory no-op.
    fn receiver_observed(&self, _identity: &str) {}
    /// Record custody before dispatch, even if confirmation is then cancelled
    /// or its reply is lost. A retired authority must refuse this transition.
    fn begin_receiver_confirmation(&self, identity: &str) -> crate::Result<()>;
    /// Advisory observation only, after an exact-owner confirmation succeeds.
    // formal: no decision — Preserve the original advisory no-op.
    fn receiver_confirmed(&self, _identity: &str) {}
    async fn check(&self) -> crate::Result<()>;
    // formal: no decision — Forward the original authority check.
    async fn check_for_phase(&self, _phase: OwnershipPhase) -> crate::Result<()> {
        self.check().await
    }
    /// Must renew the exact durable owner only after receiving a fresh runtime
    /// challenge. Never confirm a challenge when this call fails or is cancelled.
    async fn renew_for_challenge(&self) -> crate::Result<()>;
    // formal: no decision — Forward the original challenge renewal.
    async fn renew_for_challenge_until(&self, _until: tokio::time::Instant) -> crate::Result<()> {
        self.renew_for_challenge().await
    }

    /// Retain the first safe cause before signalling cancellation of the caller.
    async fn record_failure(&self, failure: OwnershipFailure);
    // formal: no decision — Preserve the original default no-op observation.
    fn observe_settlement_failure(
        &self,
        _receiver: &str,
        _failure: OwnershipFailure,
        _kind: ReceiverSettlementFailure,
    ) {
    }
    /// Revoke after bounded diagnostics, even when a live link aborts renewal.
    // formal: blocked — Record the original failure under the scoped revoke guard. | Async caller and Drop | Revoke the original authority when recording finishes or the future is cancelled. | owner_protocol::authority::tests::default_settlement_and_scope_preserve_custody
    async fn record_failure_and_revoke(&self, failure: OwnershipFailure) {
        let _revoke = revocation::RevokeOnDrop(self, failure.phase);
        self.record_failure(failure).await;
    }
    async fn revoked(&self);
    fn revoke(&self);
    // formal: no decision — Forward revocation to the same owner.
    fn revoke_from(&self, _source: ReceiverRevocationSource) {
        self.revoke();
    }
}

tokio::task_local! {
    static AUTHORITY: Arc<dyn TransportAuthority>;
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
    // formal: no decision — Construct the supplied exact runtime and expiry.
    pub fn new(runtime_id: String, expires_at: SystemTime) -> Self {
        Self {
            runtime_id,
            expires_at,
        }
    }

    // formal: blocked — Check the original runtime identity and observed expiry relation. | SystemTime comparison | Apply the checked exact runtime and pre-expiry values. | owner_protocol::authority::tests::inspection_scope_keeps_binding_expiry_and_refusal
    fn applies(&self, runtime: &RuntimeHandle, now: SystemTime) -> bool {
        staged_inspection_matches(runtime.as_str(), &self.runtime_id, now < self.expires_at)
    }
}

// formal: blocked — Sample the present original staging refusal on its exact runtime. | Tokio task-local and SystemTime | Preserve missing scope and strict expiry; use the same scoped runtime. | owner_protocol::authority::tests::inspection_scope_keeps_binding_expiry_and_refusal
pub fn staging_inspection_refused(runtime: &RuntimeHandle) -> bool {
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
// formal: blocked — Scope the original refusal observer and optional control to the supplied read. | Tokio task-local | Preserve the nested scope and original read result. | owner_protocol::authority::tests::inspection_scope_keeps_binding_expiry_and_refusal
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

// formal: blocked — Record the actual failure only when the checked reason permits it and the scope exists. | Tokio task-local and observer callback | Preserve the original ownership evidence and suppress AuthorityLost. | owner_protocol::authority::tests::inspection_scope_keeps_binding_expiry_and_refusal
pub fn record_inspection_refusal(
    owner: TransportOwner,
    receiver: OwnershipReceiver,
    failure: OwnershipFailure,
) {
    if inspection_refusal_reportable(failure.reason) {
        let _ = INSPECTION.try_with(|scope| {
            (scope.observe)(InspectionRefusal {
                owner,
                receiver,
                failure,
            });
        });
    }
}

// formal: blocked — Borrow the exact live task owner. | Tokio task-local and Arc | Clone the same owner only while its original scope is active. | owner_protocol::authority::tests::default_settlement_and_scope_preserve_custody
pub fn current_authority() -> Option<Arc<dyn TransportAuthority>> {
    AUTHORITY.try_with(Arc::clone).ok()
}

// formal: blocked — Bind the supplied exact authority to the original operation. | Tokio task-local | Restore the previous owner and future result on scope exit. | owner_protocol::authority::tests::default_settlement_and_scope_preserve_custody
pub async fn scope<F: Future>(authority: Arc<dyn TransportAuthority>, operation: F) -> F::Output {
    AUTHORITY.scope(authority, operation).await
}

// formal: blocked — Return only a current scoped owner header. | Tokio task-local and Wire header encoding | Observe the actual owner currentness, reject a revoked owner before serialization, and retain the absent scope. | owner_protocol::authority::tests::default_settlement_and_scope_preserve_custody
pub fn current_header() -> crate::Result<Option<String>> {
    let authority = current_authority();
    match current_header_route(authority.as_ref().map(|owner| owner.is_current())) {
        HeaderRoute::Absent => Ok(None),
        HeaderRoute::Revoked => Err(crate::AdapterError::AccessRevoked),
        HeaderRoute::Current => authority
            .expect("checked current authority")
            .owner()
            .header()
            .map(Some)
            .map_err(Into::into),
    }
}

pub use cma_runtime_wire::owner_protocol::{
    OwnerChallenge, OWNER_HEADER, OWNER_PROTOCOL_VERSION, RECEIVER_LEASE_MS,
    SANDBOX_OWNER_CHALLENGE_PATH, SANDBOX_OWNER_CONFIRM_PATH, SANDBOX_OWNER_HEADER,
    SANDBOX_OWNER_REVOKE_PATH, SANDBOX_OWNER_WATERMARK_PATH, SANDBOX_RECEIVER_LEASE_MS,
    sandbox_receiver_offer, SandboxReceiverLease, SANDBOX_STARTUP_RECEIVER_LEASE_MS,
};

pub use cma_runtime_wire::owner_protocol::{
    OwnerAcknowledgement, OwnerConfirmation, SandboxOwnerAcknowledgement, SandboxOwnerChallenge,
    SandboxOwnerConfirmation, SandboxOwnerRecord, SandboxOwnerWatermark, SandboxTransportOwner,
    TransportOwner,
};

#[cfg(test)]
#[path = "authority_tests.rs"]
mod tests;
