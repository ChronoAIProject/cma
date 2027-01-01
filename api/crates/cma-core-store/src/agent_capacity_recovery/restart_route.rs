//! Restart routing from the captured Agent and its retained recovery evidence.

use cma_sandbox_domain::status::AgentStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("restart_route_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestartRoute {
    Ordinary(u64),
    Deferred,
    InvalidEvidence,
    ReadRetained,
}

#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures recovery_restart_route_rule(segmented, work, publication, status, has_failure, revision, route)))]
pub fn recovery_restart_route(
    segmented: bool,
    work: bool,
    publication: bool,
    status: AgentStatus,
    has_failure: bool,
    revision: u64,
) -> RestartRoute {
    if !work && !publication {
        if !segmented
            || (matches!(status, AgentStatus::Ready | AgentStatus::Working | AgentStatus::WaitingApproval)
                && !has_failure)
        {
            return RestartRoute::Ordinary(revision);
        }
        return RestartRoute::Deferred;
    }
    if !segmented {
        return RestartRoute::InvalidEvidence;
    }
    if work {
        RestartRoute::ReadRetained
    } else {
        RestartRoute::Deferred
    }
}
