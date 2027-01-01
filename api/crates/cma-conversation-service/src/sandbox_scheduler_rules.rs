//! Keep Sandbox command scheduling decisions independent of Store and Tokio effects.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sandbox_scheduler_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SandboxWait {
    ExecutionSlots,
    Discovery,
    IdleScan,
}

// Rule — Report slot pressure before an active discovery read and report idle only when both are absent.
#[cfg_attr(verus_keep_ghost, verus_spec(wait => ensures sandbox_schedule_wait_rule(active, limit, polling, wait)))]
pub fn sandbox_schedule_wait(active: usize, limit: usize, polling: bool) -> SandboxWait {
    if active >= limit {
        SandboxWait::ExecutionSlots
    } else if polling {
        SandboxWait::Discovery
    } else {
        SandboxWait::IdleScan
    }
}

// Rule — Start a read only with room to execute, no queued command and no outstanding read.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures sandbox_discovery_allowed_rule(active, limit, queued, polling, allowed)))]
pub fn sandbox_discovery_allowed(
    active: usize,
    limit: usize,
    queued: usize,
    polling: bool,
) -> bool {
    !polling && queued == 0 && active < limit
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SandboxTaskOutput<Page> {
    Discovered(Page),
    Completed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SandboxTaskOutcome<Page, Error, JoinError> {
    ReplacePage(Page),
    Finished,
    WorkerError(Error),
    Terminated(JoinError),
}

// Rule — Only successful discovery replaces the queue and cursor. Preserve the exact page or failure object.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures sandbox_task_outcome_rule(&result, &outcome)))]
pub fn sandbox_task_outcome<Page, Error, JoinError>(
    result: Result<Result<SandboxTaskOutput<Page>, Error>, JoinError>,
) -> SandboxTaskOutcome<Page, Error, JoinError> {
    match result {
        Ok(Ok(SandboxTaskOutput::Discovered(page))) => SandboxTaskOutcome::ReplacePage(page),
        Ok(Ok(SandboxTaskOutput::Completed)) => SandboxTaskOutcome::Finished,
        Ok(Err(error)) => SandboxTaskOutcome::WorkerError(error),
        Err(error) => SandboxTaskOutcome::Terminated(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SandboxTaskKind<Command> {
    Discover,
    Command(Command),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SandboxTaskRelease<Command> {
    ClearDiscovery,
    RemoveCommand(Command),
    Unknown,
}

// Rule — Observe the original task kind. Release only the discovery flag or the exact tracked command.
#[cfg_attr(verus_keep_ghost, verus_spec(release => ensures sandbox_task_release_rule(&kind, &release)))]
pub fn sandbox_task_release<Command>(
    kind: Option<SandboxTaskKind<Command>>,
) -> SandboxTaskRelease<Command> {
    match kind {
        Some(SandboxTaskKind::Discover) => SandboxTaskRelease::ClearDiscovery,
        Some(SandboxTaskKind::Command(id)) => SandboxTaskRelease::RemoveCommand(id),
        None => SandboxTaskRelease::Unknown,
    }
}

// Rule — A successful update continues only with an open shutdown signal whose latest value is false.
#[cfg_attr(verus_keep_ghost, verus_spec(keeps_running => ensures sandbox_schedule_change_rule(observed, keeps_running)))]
pub fn sandbox_schedule_change(observed: Option<bool>) -> bool {
    matches!(observed, Some(false))
}

// Rule — A completed drain keeps the task set settled. A timed-out drain requires shutdown of remaining tasks.
#[cfg_attr(verus_keep_ghost, verus_spec(abort => ensures sandbox_drain_expired_rule(&drained, abort)))]
pub fn sandbox_drain_expired<Timeout>(drained: Result<(), Timeout>) -> bool {
    drained.is_err()
}

// Rule — Exclude a command only when the active-set lookup returned its complete ID.
#[cfg_attr(verus_keep_ghost, verus_spec(active => ensures sandbox_active_id_rule(id, in_flight, active)))]
pub fn sandbox_active_id(id: &str, in_flight: Option<&str>) -> bool {
    match in_flight {
        Some(active) => active == id,
        None => false,
    }
}
