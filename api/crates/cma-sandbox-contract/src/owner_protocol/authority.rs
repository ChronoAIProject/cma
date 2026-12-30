use super::{
    failure, OwnershipEvidence, OwnershipFailure, OwnershipPhase, ReceiverRevocationSource,
    ReceiverSettlementFailure, TransportOwner,
};
use std::sync::Arc;

#[cfg(feature = "qualification-hooks")]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RevokeQualificationFault {
    Stale,
    Invalid,
}

#[async_trait::async_trait]
/// Implementations supply the provider refusal, revocation effect and clock.
pub trait TransportAuthority: Send + Sync {
    type Error;
    type Receiver: ?Sized + Send + Sync + 'static;
    type Deadline: Send + 'static;

    #[cfg(feature = "qualification-hooks")]
    fn qualification_revoke_fault(&self, _receiver: &str) -> Option<RevokeQualificationFault> {
        None
    }

    fn retry_evidence(&self) -> Option<Arc<OwnershipEvidence>> {
        None
    }
    fn owner(&self) -> TransportOwner;
    fn is_current(&self) -> bool;
    fn register_receiver(&self, receiver: Arc<Self::Receiver>) -> Result<(), Self::Error>;
    /// A successful challenge response contradicts a receiver-less image proof.
    fn receiver_observed(&self, _identity: &str) {}
    /// Record custody before dispatch, even if confirmation is then cancelled
    /// or its reply is lost. A retired authority must refuse this transition.
    fn begin_receiver_confirmation(&self, identity: &str) -> Result<(), Self::Error>;
    /// Advisory observation only, after an exact-owner confirmation succeeds.
    fn receiver_confirmed(&self, _identity: &str) {}
    async fn check(&self) -> Result<(), Self::Error>;
    async fn check_for_phase(&self, _phase: OwnershipPhase) -> Result<(), Self::Error> {
        self.check().await
    }
    /// Must renew the exact durable owner only after receiving a fresh runtime
    /// challenge. Never confirm a challenge when this call fails or is cancelled.
    async fn renew_for_challenge(&self) -> Result<(), Self::Error>;
    async fn renew_for_challenge_until(&self, _until: Self::Deadline) -> Result<(), Self::Error> {
        self.renew_for_challenge().await
    }

    /// Retain the first safe cause before signalling cancellation of the caller.
    async fn record_failure(&self, failure: OwnershipFailure);
    fn observe_settlement_failure(
        &self,
        _receiver: &str,
        _failure: OwnershipFailure,
        _kind: ReceiverSettlementFailure,
    ) {
    }
    /// Revoke after bounded diagnostics, even when a live link aborts renewal.
    async fn record_failure_and_revoke(&self, failure: OwnershipFailure) {
        let _revoke = failure::RevokeOnDrop(self, failure.phase);
        self.record_failure(failure).await;
    }
    async fn revoked(&self);
    fn revoke(&self);
    fn revoke_from(&self, _source: ReceiverRevocationSource) {
        self.revoke();
    }
}
