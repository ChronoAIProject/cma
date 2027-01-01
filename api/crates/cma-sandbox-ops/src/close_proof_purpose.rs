//! Define the retained Agent closure requested by the caller.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseProofPurpose {
    SettleStop,
    AdmitRestart,
}
