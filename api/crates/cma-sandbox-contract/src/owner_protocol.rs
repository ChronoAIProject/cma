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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReceiverCleanup {
    Acknowledged,
    StoppedAfterPause,
    StoppedBeforeRevive,
    StoppedBeforeImageUpdate,
    StoppedAfterRetirement,
    NoReceiver,
}
