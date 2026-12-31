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
mod evidence;
mod failure;
pub use authority::RevokeQualificationFault;
pub use authority::TransportAuthority;
pub use evidence::{FirstOwnershipFailure, Negotiation, OwnershipEvidence, OwnershipReceiver};
pub use failure::{OwnershipFailure, OwnershipFailureReason, OwnershipPhase, ReceiverRevocationSource};
