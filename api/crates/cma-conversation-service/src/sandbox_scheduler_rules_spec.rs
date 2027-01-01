verus! {

pub open spec fn sandbox_schedule_wait_rule(
    active: usize, limit: usize, polling: bool, wait: SandboxWait,
) -> bool {
    match wait {
        SandboxWait::ExecutionSlots => active >= limit,
        SandboxWait::Discovery => active < limit && polling,
        SandboxWait::IdleScan => active < limit && !polling,
    }
}

pub open spec fn sandbox_discovery_allowed_rule(
    active: usize, limit: usize, queued: usize, polling: bool, allowed: bool,
) -> bool {
    allowed <==> active < limit && queued == 0 && !polling
}

pub open spec fn sandbox_task_outcome_rule<Page, Error, JoinError>(
    result: &Result<Result<SandboxTaskOutput<Page>, Error>, JoinError>,
    outcome: &SandboxTaskOutcome<Page, Error, JoinError>,
) -> bool {
    match outcome {
        SandboxTaskOutcome::ReplacePage(retained) =>
            result matches Ok(Ok(SandboxTaskOutput::Discovered(page))) && retained == page,
        SandboxTaskOutcome::Finished => result matches Ok(Ok(SandboxTaskOutput::Completed)),
        SandboxTaskOutcome::WorkerError(retained) => result matches Ok(Err(error)) && retained == error,
        SandboxTaskOutcome::Terminated(retained) => result matches Err(error) && retained == error,
    }
}

pub open spec fn sandbox_task_release_rule<Command>(
    kind: &Option<SandboxTaskKind<Command>>, release: &SandboxTaskRelease<Command>,
) -> bool {
    match release {
        SandboxTaskRelease::ClearDiscovery => kind matches Some(SandboxTaskKind::Discover),
        SandboxTaskRelease::RemoveCommand(retained) =>
            kind matches Some(SandboxTaskKind::Command(id)) && retained == id,
        SandboxTaskRelease::Unknown => kind is None,
    }
}

pub open spec fn sandbox_schedule_change_rule(observed: Option<bool>, keeps_running: bool) -> bool {
    keeps_running <==> observed == Some(false)
}

pub open spec fn sandbox_drain_expired_rule<Timeout>(
    drained: &Result<(), Timeout>, abort: bool,
) -> bool {
    abort <==> drained is Err
}

pub open spec fn sandbox_active_id_rule(id: &str, in_flight: Option<&str>, active: bool) -> bool {
    active <==> (in_flight matches Some(retained) && retained@ == id@)
}

}
