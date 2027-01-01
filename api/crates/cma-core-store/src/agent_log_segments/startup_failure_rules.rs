//! Decide whether a failed startup still owns its Agent and the parents of that Agent.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("startup_failure_rules_spec.rs");

/// What the publication of a failed startup does next.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureCustody {
    Superseded,
    PinParents,
    Held,
}

// Rule — A startup fails only for the Agent that it claimed and only after the parents of this Agent are pinned. Another Agent never has its parents pinned.
#[cfg_attr(verus_keep_ghost, verus_spec(custody => ensures startup_failure_custody_rule(claimed, pinned, custody)))]
pub fn failure_custody(claimed: bool, pinned: Option<bool>) -> FailureCustody {
    if !claimed {
        return FailureCustody::Superseded;
    }
    match pinned {
        None => FailureCustody::PinParents,
        Some(true) => FailureCustody::Held,
        Some(false) => FailureCustody::Superseded,
    }
}
