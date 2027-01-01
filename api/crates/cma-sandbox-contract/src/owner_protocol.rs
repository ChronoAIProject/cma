#[derive(Default)]
pub struct CommittedReceiverStop {
    pub paused_generation: Option<u64>,
    pub replacement: Option<ReceiverReplacement>,
    pub retired: bool,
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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReceiverCleanup {
    Acknowledged,
    StoppedAfterPause,
    StoppedBeforeRevive,
    StoppedBeforeImageUpdate,
    StoppedAfterRetirement,
    NoReceiver,
}

pub use cma_runtime_wire::owner_protocol::TransportOwner;

mod exchange_failure;
mod failure;
pub use exchange_failure::OwnershipExchangeFailure;
pub use failure::{
    ownership_settlement_class, OwnershipFailure, OwnershipFailureReason, OwnershipPhase,
    ReceiverRevocationSource,
};
pub mod decision_rules;
mod evidence;
pub use evidence::{
    admit_owned_receiver, admitted_receiver, borrow_recorded_receiver, capture_receiver,
    FirstOwnershipFailure, Negotiation, OwnershipEvidence, OwnershipReceiver,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("owner_evidence_exports_spec.rs");

mod authority;
mod revocation;
pub mod authority_rules;
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub mod test_support;
pub use authority::*;
