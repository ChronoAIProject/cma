//! Preserve the three public outcomes of observing the recorded Agent link.

use cma_sandbox_domain::status::AgentStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_callback_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LifecycleCallbackRead<'a> {
    Unknown,
    Missing,
    Observed { status: AgentStatus, agent_id: &'a str },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LifecycleCallback<'a> {
    Unknown,
    Clear,
    Format(&'a str),
}

/// Rule — Absent evidence keeps the link unknown. A confirmed absent or
/// deleted Agent clears it. All other observed states forward that Agent ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_callback_rule(observed, result)))]
pub fn lifecycle_callback(observed: LifecycleCallbackRead<'_>) -> LifecycleCallback<'_> {
    match observed {
        LifecycleCallbackRead::Unknown => LifecycleCallback::Unknown,
        LifecycleCallbackRead::Missing
        | LifecycleCallbackRead::Observed { status: AgentStatus::Deleted, .. } => {
            LifecycleCallback::Clear
        }
        LifecycleCallbackRead::Observed { agent_id, .. } => LifecycleCallback::Format(agent_id),
    }
}
