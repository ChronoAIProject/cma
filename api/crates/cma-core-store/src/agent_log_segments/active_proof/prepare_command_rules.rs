//! Only a completed or uncertain commit can have a current certificate.

use cma_kit_mongo::transactions::CommitResolution;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prepare_command_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures active_prepare_readback_rule(outcome, read)))]
pub fn permits_readback<E>(outcome: &CommitResolution<E>) -> bool {
    matches!(
        outcome,
        CommitResolution::Committed | CommitResolution::Unknown(_)
    )
}
