//! Select the retained lifecycle transitions that require current write custody.

use super::pause_rules::pause_publication_needs_current_custody;
use cma_sandbox_domain::status::SandboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("revive_rules_spec.rs");

/// The forward lifecycle transition to publish under current custody.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ForwardPublication {
    Pause,
    Revive,
}

// Rule — Only Pause and Revive forward completions require the terminal write-time custody check.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures forward_publication_result(before, after, plan)))]
pub fn forward_publication(
    before: SandboxStatus,
    after: SandboxStatus,
) -> Option<ForwardPublication> {
    if pause_publication_needs_current_custody(before, after) {
        Some(ForwardPublication::Pause)
    } else if matches!((before, after), (SandboxStatus::Reviving, SandboxStatus::Active)) {
        Some(ForwardPublication::Revive)
    } else {
        None
    }
}
