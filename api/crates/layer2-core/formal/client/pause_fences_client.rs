use cma_operation_runner::fenced_timeout::revive_rules::ForwardPublication as MemoryTerminal;
use cma_sandbox_domain::status::{AgentStatus as CohortAgentStatus, SandboxStatus as CohortSandboxStatus};
use layer2_core::sandbox::store::pause_fences::{pause_cohort_agent, pause_cohort_starts, PauseCohortAgent};
use layer2_core::sandbox::store::pause_fences::{advance_pause_fences, pause_parking_guard, pause_parking_status, PauseParkingGuard};
use layer2_core::sandbox::store::pause_fences::{memory_lifecycle_publication, MemoryLifecycleWriteMode};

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

pub fn check_pause_cohort_starts(mode: MemoryLifecycleWriteMode, prior: CohortSandboxStatus, proposed: CohortSandboxStatus) {
    let observed = pause_cohort_starts(mode, prior, proposed);
    let fresh = pause_cohort_starts(MemoryLifecycleWriteMode::Numbered, CohortSandboxStatus::Active, CohortSandboxStatus::Pausing);
    let ordinary = pause_cohort_starts(MemoryLifecycleWriteMode::Ordinary, CohortSandboxStatus::Active, CohortSandboxStatus::Pausing);
    let repeat = pause_cohort_starts(MemoryLifecycleWriteMode::Numbered, CohortSandboxStatus::Pausing, CohortSandboxStatus::Pausing);
    let cancellation = pause_cohort_starts(MemoryLifecycleWriteMode::Numbered, CohortSandboxStatus::Pausing, CohortSandboxStatus::Active);
    assert(observed == (mode is Numbered && prior is Active && proposed is Pausing) && fresh && !ordinary && !repeat && !cancellation); // checks pause_cohort_starts_rule with check_pause_cohort_starts in pause_cohort_uses_only_newly_parked_agents
}

pub fn check_pause_cohort_agent(prior: CohortAgentStatus, proposed: CohortAgentStatus, fence: u64) {
    let observed = pause_cohort_agent(prior, proposed, fence);
    let parked = pause_cohort_agent(CohortAgentStatus::Ready, CohortAgentStatus::Paused, 7);
    let keep = pause_cohort_agent(CohortAgentStatus::Paused, CohortAgentStatus::Paused, u64::MAX);
    let skipped = pause_cohort_agent(CohortAgentStatus::Ready, CohortAgentStatus::Ready, u64::MAX);
    let overflow = pause_cohort_agent(CohortAgentStatus::Ready, CohortAgentStatus::Paused, u64::MAX);
    let ghost selected = prior != CohortAgentStatus::Paused && proposed == CohortAgentStatus::Paused;
    let ghost exact = match observed {
        PauseCohortAgent::Unchanged => !selected,
        PauseCohortAgent::FenceOverflow => selected && fence == u64::MAX,
        PauseCohortAgent::Parked(successor) => selected && successor as int == fence as int + 1,
    };
    assert(exact && parked == PauseCohortAgent::Parked(8u64) && keep == PauseCohortAgent::Unchanged && skipped == PauseCohortAgent::Unchanged && overflow == PauseCohortAgent::FenceOverflow); // checks pause_cohort_agent_rule with check_pause_cohort_agent in pause_cohort_uses_only_newly_parked_agents
}

pub fn check_pause_parking_guard(observed: Option<u64>, recorded: u64, op: u64, work: u64) {
    let actual = pause_parking_guard(observed, recorded, op, work);
    let mismatch = pause_parking_guard(None, 1, u64::MAX, 12);
    let overflow = pause_parking_guard(Some(7), 7, 4, u64::MAX);
    let checked = pause_parking_guard(Some(7), 7, 4, 12);
    let ghost actual_tail = match observed { Some(tail) => tail, None => 0u64 };
    let ghost exact = match actual {
        PauseParkingGuard::TailMismatch => actual_tail != recorded,
        PauseParkingGuard::FenceOverflow => actual_tail == recorded && (op == u64::MAX || work == u64::MAX),
        PauseParkingGuard::Stage { tail, operation_fence, work_fence } => tail == actual_tail && tail == recorded
            && operation_fence as int == op as int + 1 && work_fence as int == work as int + 1,
    };
    assert(exact && mismatch is TailMismatch && overflow is FenceOverflow && checked == (PauseParkingGuard::Stage { tail: 7, operation_fence: 5, work_fence: 13 })); // checks pause_parking_guard_rule with check_pause_parking_guard in pause_parking_guard_keeps_tail_and_fence_order
}

pub fn check_pause_parking_status(prior: CohortAgentStatus) {
    let actual = pause_parking_status(prior);
    let working = pause_parking_status(CohortAgentStatus::Working);
    let ready = pause_parking_status(CohortAgentStatus::Ready);
    assert(actual.0 == prior && actual.1 is Paused && working == (CohortAgentStatus::Working, CohortAgentStatus::Paused) && ready == (CohortAgentStatus::Ready, CohortAgentStatus::Paused)); // checks pause_parking_status_rule with check_pause_parking_status in pause_parking_status_preserves_the_original_status
}

pub fn check_memory_lifecycle_publication(
    mode: MemoryLifecycleWriteMode, admitted: bool, terminal: Option<MemoryTerminal>,
) {
    let ghost pause_requested = match &terminal { Some(MemoryTerminal::Pause) => true, _ => false };
    let ghost revive_requested = match &terminal { Some(MemoryTerminal::Revive) => true, _ => false };
    let actual = memory_lifecycle_publication(mode, admitted, terminal);
    let historical = memory_lifecycle_publication(MemoryLifecycleWriteMode::Ordinary, false, Some(MemoryTerminal::Pause));
    let admitted_pause = memory_lifecycle_publication(MemoryLifecycleWriteMode::Ordinary, true, Some(MemoryTerminal::Pause));
    let numbered_revive = memory_lifecycle_publication(MemoryLifecycleWriteMode::Numbered, false, Some(MemoryTerminal::Revive));
    let ordinary_revive = memory_lifecycle_publication(MemoryLifecycleWriteMode::Ordinary, true, Some(MemoryTerminal::Revive));
    let ghost exact = match actual {
        Some(MemoryTerminal::Pause) => pause_requested && (mode is Numbered || admitted),
        Some(MemoryTerminal::Revive) => revive_requested && mode is Numbered,
        None => !(pause_requested && (mode is Numbered || admitted))
            && !(revive_requested && mode is Numbered),
    };
    assert(exact && historical is None && admitted_pause->Some_0 is Pause && numbered_revive->Some_0 is Revive && ordinary_revive is None && admitted_pause is Some && numbered_revive is Some); // checks memory_lifecycle_publication_rule with check_memory_lifecycle_publication in memory_publication_keeps_admitted_pause_custody
}

} // verus!
