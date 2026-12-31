vstd::prelude::verus! {

pub open spec fn pause_fences_result(operation: u64, work: u64, result: Option<(u64, u64)>) -> bool {
    match result {
        Some((next_operation, next_work)) =>
            next_operation as int == operation as int + 1 && next_work as int == work as int + 1,
        None => operation == u64::MAX || work == u64::MAX,
    }
}

pub open spec fn pause_parking_guard_rule(
    observed: Option<u64>, recorded: u64, operation: u64, work: u64, result: PauseParkingGuard,
) -> bool {
    let actual = match observed { Some(tail) => tail, None => 0u64 };
    let exact = actual == recorded;
    match result {
        PauseParkingGuard::TailMismatch => !exact,
        PauseParkingGuard::FenceOverflow => exact && (operation == u64::MAX || work == u64::MAX),
        PauseParkingGuard::Stage { tail, operation_fence, work_fence } => exact && tail == actual
            && operation_fence as int == operation as int + 1
            && work_fence as int == work as int + 1,
    }
}

pub open spec fn pause_parking_status_rule(prior: AgentStatus, result: (AgentStatus, AgentStatus)) -> bool {
    result == (prior, AgentStatus::Paused)
}

pub open spec fn memory_lifecycle_publication_rule(
    mode: MemoryLifecycleWriteMode, admitted_pause: bool,
    publication: Option<ForwardPublication>, result: Option<ForwardPublication>,
) -> bool {
    ((result matches Some(step) && step is Pause) <==>
        (publication matches Some(step) && step is Pause) && (mode is Numbered || admitted_pause))
    && ((result matches Some(step) && step is Revive) <==>
        (publication matches Some(step) && step is Revive) && mode is Numbered)
}

pub open spec fn pause_cohort_starts_rule(
    mode: MemoryLifecycleWriteMode, prior: SandboxStatus, proposed: SandboxStatus, result: bool,
) -> bool {
    result == (mode is Numbered && (prior, proposed) == (SandboxStatus::Active, SandboxStatus::Pausing))
}

pub open spec fn pause_cohort_agent_rule(prior: AgentStatus, proposed: AgentStatus, fence: u64, result: PauseCohortAgent) -> bool {
    let parks = prior != AgentStatus::Paused && proposed == AgentStatus::Paused;
    match result {
        PauseCohortAgent::Unchanged => !parks,
        PauseCohortAgent::FenceOverflow => parks && fence == u64::MAX,
        PauseCohortAgent::Parked(successor) => parks && successor as int == fence as int + 1,
    }
}

} // verus!
