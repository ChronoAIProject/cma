#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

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

#[cfg_attr(verus_keep_ghost, verus_verify)]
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

use crate::receiver_settlement::ReceiverSettlementFailure;
use cma_runtime_wire::owner_protocol::TransportOwner;

mod authority;
mod failure;
pub use authority::{RevokeQualificationFault, TransportAuthority};
pub use failure::{
    ownership_settlement_class, OwnershipFailure, OwnershipFailureReason, OwnershipPhase,
    ReceiverRevocationSource,
};
pub mod decision_rules;
mod evidence;
pub use evidence::{
    admit_owned_receiver, admitted_receiver, capture_receiver, FirstOwnershipFailure, Negotiation,
    OwnershipEvidence, OwnershipReceiver,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("owner_evidence_exports_spec.rs");
