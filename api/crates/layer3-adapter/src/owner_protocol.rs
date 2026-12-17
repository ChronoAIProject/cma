//! Internal Agent Manager ownership negotiation, independent of public APIs.
use serde::{Deserialize, Serialize};
use std::{future::Future, sync::Arc, time::SystemTime};

#[path = "hosted/provider_ownership_failure.rs"]
mod failure;
pub(crate) use failure::OwnershipExchangeFailure;
pub use failure::{OwnershipFailure, OwnershipFailureReason, OwnershipPhase};

#[path = "hosted/provider_ownership_evidence.rs"]
mod evidence;
pub use evidence::{FirstOwnershipFailure, OwnershipEvidence, OwnershipReceiver};
#[path = "receiver_settlement.rs"]
pub(crate) mod settlement;
pub use settlement::{ReceiverSettlementFailure, ReceiverSettlementWatch};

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

#[derive(Default)]
pub struct CommittedReceiverStop {
    pub paused_generation: Option<u64>,
    pub replacement: Option<ReceiverReplacement>,
    pub retired: bool,
}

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

pub enum ReceiverReplacement {
    Revive(crate::wire::v4::RuntimeIdentity),
    ImageUpdate(crate::wire::v4::RuntimeIdentity),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReceiverConfirmationCustody {
    NeverSent,
    ReceiverObserved,
    PossiblyDelivered,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReceiverCleanup {
    Acknowledged,
    StoppedAfterPause,
    StoppedBeforeRevive,
    StoppedBeforeImageUpdate,
    StoppedAfterRetirement,
    NoReceiver,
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
    fn qualification_revoke_fault(&self, _receiver: &str) -> Option<RevokeQualificationFault> {
        None
    }

    fn retry_evidence(&self) -> Option<Arc<OwnershipEvidence>> {
        None
    }
    fn owner(&self) -> TransportOwner;
    fn is_current(&self) -> bool;
    fn register_receiver(&self, receiver: Arc<dyn ReceiverRevocation>) -> crate::Result<()>;
    /// A successful challenge response contradicts a receiver-less image proof.
    fn receiver_observed(&self, _identity: &str) {}
    /// Record custody before dispatch, even if confirmation is then cancelled
    /// or its reply is lost. A retired authority must refuse this transition.
    fn begin_receiver_confirmation(&self, identity: &str) -> crate::Result<()>;
    /// Advisory observation only, after an exact-owner confirmation succeeds.
    fn receiver_confirmed(&self, _identity: &str) {}
    async fn check(&self) -> crate::Result<()>;
    async fn check_for_phase(&self, _phase: OwnershipPhase) -> crate::Result<()> {
        self.check().await
    }
    /// Must renew the exact durable owner only after receiving a fresh runtime
    /// challenge. Never confirm a challenge when this call fails or is cancelled.
    async fn renew_for_challenge(&self) -> crate::Result<()>;
    async fn renew_for_challenge_until(&self, _until: tokio::time::Instant) -> crate::Result<()> {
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
    /// Finish a bounded diagnostic attempt before cancellation. Dropping the
    /// callback must still revoke, including when a live link aborts renewal.
    async fn record_failure_and_revoke(&self, failure: OwnershipFailure) {
        let _revoke = RevokeOnDrop(self);
        self.record_failure(failure).await;
    }
    async fn revoked(&self);
    fn revoke(&self);
}

struct RevokeOnDrop<'a, T: TransportAuthority + ?Sized>(&'a T);

impl<T: TransportAuthority + ?Sized> Drop for RevokeOnDrop<'_, T> {
    fn drop(&mut self) {
        self.0.revoke();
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

pub fn current_authority() -> Option<Arc<dyn TransportAuthority>> {
    AUTHORITY.try_with(Arc::clone).ok()
}

pub async fn scope<F: Future>(authority: Arc<dyn TransportAuthority>, operation: F) -> F::Output {
    AUTHORITY.scope(authority, operation).await
}

pub fn current_header() -> crate::Result<Option<String>> {
    current_authority()
        .map(|authority| {
            if !authority.is_current() {
                return Err(crate::AdapterError::AccessRevoked);
            }
            authority.owner().header()
        })
        .transpose()
}

pub const OWNER_PROTOCOL_VERSION: u32 = 1;
pub const OWNER_HEADER: &str = "x-cma-manager-ownership";
/// Starts at the receiver before the manager's subsequent 15-second Mongo
/// renewal. Retained receivers advertising the old 20-second lease are refused.
pub const RECEIVER_LEASE_MS: u64 = 10_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransportOwner {
    pub protocol: u32,
    pub agent_id: String,
    pub instance_id: String,
    pub epoch: u64,
}

impl TransportOwner {
    pub fn validate(&self) -> crate::Result<()> {
        if self.protocol != OWNER_PROTOCOL_VERSION
            || self.epoch == 0
            || self.agent_id.is_empty()
            || self.agent_id.len() > 128
            || self.instance_id.is_empty()
            || self.instance_id.len() > 128
        {
            return Err(crate::AdapterError::Rejected(
                "invalid transport ownership token".into(),
            ));
        }
        Ok(())
    }

    pub fn header(&self) -> crate::Result<String> {
        use base64::Engine;
        self.validate()?;
        let bytes = serde_json::to_vec(self)
            .map_err(|_| crate::AdapterError::Rejected("ownership token encoding failed".into()))?;
        Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes))
    }

    pub fn from_header(value: &str) -> crate::Result<Self> {
        use base64::Engine;
        let invalid = || crate::AdapterError::Rejected("invalid transport ownership header".into());
        if value.len() > 1_024 {
            return Err(invalid());
        }
        let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(value)
            .map_err(|_| invalid())?;
        let token: Self = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
        token.validate()?;
        Ok(token)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnerChallenge {
    pub protocol: u32,
    pub nonce: String,
    pub valid_for_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnerConfirmation {
    pub owner: TransportOwner,
    pub nonce: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnerAcknowledgement {
    pub owner: TransportOwner,
    pub protocol: u32,
}

pub const SANDBOX_OWNER_HEADER: &str = "x-cma-sandbox-ownership";
pub const SANDBOX_OWNER_CHALLENGE_PATH: &str = "/runtime/manager-ownership/challenge";
pub const SANDBOX_OWNER_CONFIRM_PATH: &str = "/runtime/manager-ownership/confirm";
pub const SANDBOX_OWNER_WATERMARK_PATH: &str = "/runtime/manager-ownership/watermark";
pub const SANDBOX_OWNER_REVOKE_PATH: &str = "/runtime/manager-ownership/revoke";
pub const SANDBOX_RECEIVER_LEASE_MS: u64 = 1_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxTransportOwner {
    pub protocol: u32,
    pub runtime: crate::wire::v4::RuntimeIdentity,
    pub instance_id: String,
    pub epoch: u64,
}

impl SandboxTransportOwner {
    pub fn validate(&self) -> crate::Result<()> {
        if self.protocol != OWNER_PROTOCOL_VERSION
            || self.epoch == 0
            || self.runtime.generation == 0
            || !crate::valid_home_identity(&self.runtime.home_identity)
            || self.runtime.sandbox_id.trim().is_empty()
            || self.runtime.sandbox_id.len() > 256
            || self.runtime.boot_id.trim().is_empty()
            || self.runtime.boot_id.len() > 128
            || self.instance_id.trim().is_empty()
            || self.instance_id.len() > 128
            || [
                &self.runtime.sandbox_id,
                &self.runtime.boot_id,
                &self.instance_id,
            ]
            .iter()
            .any(|value| value.chars().any(char::is_control))
        {
            return Err(crate::AdapterError::Rejected(
                "invalid Sandbox transport ownership token".into(),
            ));
        }
        Ok(())
    }

    pub fn header(&self) -> crate::Result<String> {
        use base64::Engine;
        self.validate()?;
        let bytes = serde_json::to_vec(self).map_err(|_| {
            crate::AdapterError::Rejected("Sandbox ownership token encoding failed".into())
        })?;
        Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes))
    }

    pub fn from_header(value: &str) -> crate::Result<Self> {
        use base64::Engine;
        let invalid = || crate::AdapterError::Rejected("invalid Sandbox ownership header".into());
        if value.len() > 2_048 {
            return Err(invalid());
        }
        let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(value)
            .map_err(|_| invalid())?;
        let owner: Self = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
        owner.validate()?;
        Ok(owner)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxOwnerChallenge {
    pub owner: SandboxTransportOwner,
    pub nonce: String,
    pub valid_for_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxOwnerConfirmation {
    pub owner: SandboxTransportOwner,
    pub nonce: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxOwnerAcknowledgement {
    pub owner: SandboxTransportOwner,
}

/// The authenticated receiver identity and the durable owner found on its Home.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxOwnerWatermark {
    pub receiver: crate::wire::v4::RuntimeIdentity,
    pub record: SandboxOwnerRecord,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum SandboxOwnerRecord {
    #[serde(deserialize_with = "empty_owner_record")]
    Absent,
    Present {
        owner: SandboxTransportOwner,
        retired: bool,
    },
}

// Serde ignores the remaining fields of an internally tagged unit variant.
fn empty_owner_record<'de, D: serde::Deserializer<'de>>(input: D) -> Result<(), D::Error> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Empty {}

    Empty::deserialize(input).map(|_| ())
}

impl SandboxOwnerWatermark {
    pub fn validate_receiver(
        &self,
        receiver: &crate::wire::v4::RuntimeIdentity,
    ) -> crate::Result<()> {
        let invalid = || {
            crate::AdapterError::Rejected(
                "Sandbox ownership watermark names another receiver or Home".into(),
            )
        };
        if &self.receiver != receiver {
            return Err(invalid());
        }
        if let SandboxOwnerRecord::Present { owner, .. } = &self.record {
            owner.validate()?;
            if owner.runtime.sandbox_id != receiver.sandbox_id
                || owner.runtime.home_identity != receiver.home_identity
            {
                return Err(invalid());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "owner_protocol_test_support.rs"]
pub(crate) mod test_support;
