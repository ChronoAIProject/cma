//! The stored Agent cohort that can accompany Pause publication.

use cma_sandbox_domain::status::AgentStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("pause_publication_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PauseAgentObservation<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub status: AgentStatus,
    pub has_active_turn: bool,
    pub has_turn_timeout: bool,
}

// Rule — Every stored Agent must match the Sandbox and owner, have no active turn or timeout, and be Starting, Paused or non-live.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_publication_cohort(sandbox, owner, agents@, result)))]
pub fn can_publish_pause(
    sandbox: &str,
    owner: &str,
    agents: &[PauseAgentObservation<'_>],
) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= agents.len(),
            forall |i: int| 0 <= i < index ==> pause_publication_agent(sandbox, owner, #[trigger] agents@[i]),
        decreases agents.len() - index
    ))]
    while index < agents.len() {
        let agent = &agents[index];
        if agent.sandbox != sandbox
            || agent.owner != owner
            || (agent.status.is_live()
                && !matches!(agent.status, AgentStatus::Starting | AgentStatus::Paused))
            || agent.has_active_turn
            || agent.has_turn_timeout
        {
            return false;
        }
        index += 1;
    }
    true
}
