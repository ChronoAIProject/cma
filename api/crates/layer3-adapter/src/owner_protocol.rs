//! Layer 3 compatibility exports for the canonical transport authority.
pub use cma_sandbox_contract::owner_protocol::{
    current_authority, current_header, observe_inspection_failure, scope, CommittedReceiverStop,
    FirstOwnershipFailure, InspectionRefusal, OwnerAcknowledgement, OwnerChallenge,
    OwnerConfirmation, OwnershipEvidence, OwnershipFailure, OwnershipFailureReason,
    OwnershipPhase, OwnershipReceiver, ReceiverCleanup, ReceiverConfirmationCustody,
    ReceiverPauseLookup, ReceiverReplacement, ReceiverRevocation, ReceiverRevocationSource,
    ReceiverSettlementFailure, ReceiverSettlementWatch, SandboxOwnerAcknowledgement,
    SandboxOwnerChallenge, SandboxOwnerConfirmation, SandboxOwnerRecord, SandboxOwnerWatermark,
    SandboxTransportOwner, StagingInspectionRefusal, TransportAuthority, TransportOwner,
    OWNER_HEADER, OWNER_PROTOCOL_VERSION, RECEIVER_LEASE_MS, SANDBOX_OWNER_CHALLENGE_PATH,
    SANDBOX_OWNER_CONFIRM_PATH, SANDBOX_OWNER_HEADER, SANDBOX_OWNER_REVOKE_PATH,
    SANDBOX_OWNER_WATERMARK_PATH, SANDBOX_RECEIVER_LEASE_MS,
    sandbox_receiver_offer, SandboxReceiverLease, SANDBOX_STARTUP_RECEIVER_LEASE_MS,
};
#[cfg(feature = "qualification-hooks")]
pub use cma_sandbox_contract::owner_protocol::RevokeQualificationFault;
pub(crate) use cma_sandbox_contract::owner_protocol::{
    record_inspection_refusal, staging_inspection_refused, OwnershipExchangeFailure,
};
#[cfg(test)]
pub(crate) use cma_sandbox_contract::owner_protocol::test_support;
