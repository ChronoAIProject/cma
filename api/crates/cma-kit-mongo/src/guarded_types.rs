#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TransitionOutcome {
    Applied,
    Superseded,
    StaleFence,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum FenceCheck {
    Current,
    Superseded,
    StaleFence,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PreemptionOutcome {
    Applied { fence: u64 },
    Superseded,
    StaleFence,
}
