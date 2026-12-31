//! Retained terminal phase selection before a capacity recovery claim.

use super::result_rules::ResultPhase;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("settlement_claim_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(terminal => ensures recovery_claim_terminal_rule(phase, terminal)))]
pub fn recovery_claim_is_terminal(phase: ResultPhase) -> bool {
    matches!(phase, ResultPhase::Completed | ResultPhase::Superseded)
}
