use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};
use layer2_core::sandbox::store::pause_fences::{pause_cohort_agent, pause_cohort_starts, PauseCohortAgent};
use layer2_core::sandbox::store::pause_fences::advance_pause_fences;

verus! {

pub fn check_pause_fences(operation: u64, work: u64) {
    let actual = advance_pause_fences(operation, work);
    let selected = advance_pause_fences(8, 23);
    assert(selected == Some((9u64, 24u64))); // checks pause_fences_result with check_pause_fences in pause_fence_advancement_keeps_independent_fields_and_refuses_overflow
    let overflow = advance_pause_fences(0, u64::MAX);
    assert(overflow is None);
    match actual {
        Some((next_operation, next_work)) => {
            assert(next_operation as int == operation as int + 1);
            assert(next_work as int == work as int + 1);
        }
        None => assert(operation == u64::MAX || work == u64::MAX),
    }
}

pub fn check_pause_cohort_starts(prior: SandboxStatus, proposed: SandboxStatus) {
    let observed = pause_cohort_starts(prior, proposed);
    let fresh = pause_cohort_starts(SandboxStatus::Active, SandboxStatus::Pausing);
    let repeat = pause_cohort_starts(SandboxStatus::Pausing, SandboxStatus::Pausing);
    let cancellation = pause_cohort_starts(SandboxStatus::Pausing, SandboxStatus::Active);
    assert(observed == (prior == SandboxStatus::Active && proposed == SandboxStatus::Pausing) && fresh && !repeat && !cancellation); // checks pause_cohort_starts_rule with check_pause_cohort_starts in pause_cohort_uses_only_newly_parked_agents
}

pub fn check_pause_cohort_agent(prior: AgentStatus, proposed: AgentStatus, fence: u64) {
    let observed = pause_cohort_agent(prior, proposed, fence);
    let parked = pause_cohort_agent(AgentStatus::Ready, AgentStatus::Paused, 7);
    let keep = pause_cohort_agent(AgentStatus::Paused, AgentStatus::Paused, u64::MAX);
    let skipped = pause_cohort_agent(AgentStatus::Ready, AgentStatus::Ready, u64::MAX);
    let overflow = pause_cohort_agent(AgentStatus::Ready, AgentStatus::Paused, u64::MAX);
    let ghost selected = prior != AgentStatus::Paused && proposed == AgentStatus::Paused;
    let ghost exact = match observed {
        PauseCohortAgent::Unchanged => !selected,
        PauseCohortAgent::FenceOverflow => selected && fence == u64::MAX,
        PauseCohortAgent::Parked(successor) => selected && successor as int == fence as int + 1,
    };
    assert(exact && parked == PauseCohortAgent::Parked(8u64) && keep == PauseCohortAgent::Unchanged && skipped == PauseCohortAgent::Unchanged && overflow == PauseCohortAgent::FenceOverflow); // checks pause_cohort_agent_rule with check_pause_cohort_agent in pause_cohort_uses_only_newly_parked_agents
}

} // verus!
