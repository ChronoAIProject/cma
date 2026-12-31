//! Only a completed or uncertain commit can have a current certificate.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prepare_command_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CommitDisposition {
    Committed,
    Unknown,
    Refused,
}

#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures active_prepare_readback_rule(disposition, read)))]
pub fn permits_readback(disposition: CommitDisposition) -> bool {
    matches!(
        disposition,
        CommitDisposition::Committed | CommitDisposition::Unknown
    )
}
