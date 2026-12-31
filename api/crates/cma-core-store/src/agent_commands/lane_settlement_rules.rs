//! Require the retained operation to own destructive command settlement.

use cma_sandbox_domain::{lease::MajorOpKind, status::AgentStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("lane_settlement_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures destructive_lane_settlement_rule(requested, retained, kind, status, allowed)
))]
pub fn allows_destructive_settlement(
    requested: &str,
    retained: &str,
    kind: MajorOpKind,
    status: AgentStatus,
) -> bool {
    !requested.is_empty()
        && requested == retained
        && matches!(
            (kind, status),
            (
                MajorOpKind::StopAgent,
                AgentStatus::Stopping | AgentStatus::Stopped
            ) | (
                MajorOpKind::DeleteAgent
                    | MajorOpKind::RemoveWorkspace
                    | MajorOpKind::RetireSandbox,
                AgentStatus::Deleting | AgentStatus::Deleted
            )
        )
}
