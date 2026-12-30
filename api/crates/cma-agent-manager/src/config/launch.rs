//! Operator choice of Launch admission policy.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("launch_spec.rs");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LaunchAllowance {
    Baseline,
    Visitor,
}

// Rule — Admit visitor Launch only when the operator enabled visitor admission.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_allowance_rule(allow_visitor, result)))]
pub fn launch_allowance(allow_visitor: bool) -> LaunchAllowance {
    if allow_visitor {
        LaunchAllowance::Visitor
    } else {
        LaunchAllowance::Baseline
    }
}
