use cma_sandbox_domain::agent_retirement_stop::{retirement_stop_replays, RetirementStopIdentity};
use cma_sandbox_domain::lease::ActiveOpLease;
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};
use cma_sandbox_domain::store::AgentStopReason;
use vstd::prelude::*;

verus! {

pub fn check_retirement_stop_replay(
    held: &ActiveOpLease, child_owner: &str, parent_owner: &str, parent_id: &str, child_parent: &str,
) {
    let replay = retirement_stop_replays(
        &AgentStopReason::Owner, AgentStatus::Stopping, Some(&AgentStopReason::SandboxRetired),
        Some(held), SandboxStatus::Retiring,
        RetirementStopIdentity { sandbox_id: child_parent, owner: child_owner },
        RetirementStopIdentity { sandbox_id: parent_id, owner: parent_owner },
    );
    assert(replay ==> child_owner@ == parent_owner@); // checks retirement_stop_replay_rule with agent_retirement_stop_client::check_retirement_stop_replay in agent_retirement_stop::retirement_stop_requires_exact_retained_authority
    let stored = held.observe();
    assert(replay == (stored.kind is StopAgent && stored.phase is Executing
        && child_parent@ == parent_id@ && child_owner@ == parent_owner@));

    let first = ActiveOpLease::successor(None, "stop".to_owned(), cma_sandbox_domain::lease::MajorOpKind::StopAgent, "member".to_owned(), 0);
    if let Some(first) = first {
        let accepted = retirement_stop_replays(
            &AgentStopReason::Owner, AgentStatus::Stopping, Some(&AgentStopReason::SandboxRetired),
            Some(&first), SandboxStatus::Retiring,
            RetirementStopIdentity { sandbox_id: "box", owner: "owner" },
            RetirementStopIdentity { sandbox_id: "box", owner: "owner" },
        );
        assert(accepted);
    }
    let missing = retirement_stop_replays(
        &AgentStopReason::Owner, AgentStatus::Stopping, Some(&AgentStopReason::SandboxRetired),
        None, SandboxStatus::Retiring,
        RetirementStopIdentity { sandbox_id: "box", owner: "owner" },
        RetirementStopIdentity { sandbox_id: "box", owner: "owner" },
    );
    assert(!missing);
}

}
