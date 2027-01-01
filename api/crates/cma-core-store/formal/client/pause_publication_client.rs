use cma_core_store::sandbox_transactions::pause_publication::{
    can_publish_pause, PauseAgentObservation,
};
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {

pub fn any_busy_agent_blocks_publication() {
    let starting = PauseAgentObservation {
        sandbox: "sandbox-a", owner: "owner-a", status: AgentStatus::Starting,
        has_active_turn: false, has_turn_timeout: false,
    };
    let paused = PauseAgentObservation {
        sandbox: "sandbox-a", owner: "owner-a", status: AgentStatus::Paused,
        has_active_turn: false, has_turn_timeout: false,
    };
    let terminal = PauseAgentObservation {
        sandbox: "sandbox-a", owner: "owner-a", status: AgentStatus::Stopped,
        has_active_turn: false, has_turn_timeout: true,
    };
    let agents = [starting, paused];
    let quiet = can_publish_pause("sandbox-a", "owner-a", &agents);
    proof {
        assert forall |i: int| 0 <= i < 2 implies
            (#[trigger] agents@[i]).sandbox@ == "sandbox-a"@
            && agents@[i].owner@ == "owner-a"@
            && (agents@[i].status is Starting || agents@[i].status is Paused)
            && !agents@[i].has_active_turn && !agents@[i].has_turn_timeout by {
            assert(i == 0 || i == 1);
        }
    }
    assert(quiet);
    let corrupt = [terminal];
    let timed_out = can_publish_pause("sandbox-a", "owner-a", &corrupt);
    assert(corrupt@[0].has_turn_timeout);
    assert(!timed_out); // checks pause_publication_cohort with pause_publication_client::any_busy_agent_blocks_publication in pause_publication::every_agent_must_be_eligible_for_pause_publication
}

}
