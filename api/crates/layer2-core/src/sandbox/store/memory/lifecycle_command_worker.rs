use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind},
    status::SandboxStatus,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_command_worker_spec.rs");

/// Take the observed Pause lease even after suspension has settled.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_command_worker_lease_result(status, lease, result)))]
pub fn pause_command_worker_lease(
    status: SandboxStatus,
    lease: Option<&ActiveOpLease>,
) -> Option<&ActiveOpLease> {
    let current = lease?;
    if matches!(status, SandboxStatus::Pausing | SandboxStatus::Paused)
        && matches!(current.observe().kind, MajorOpKind::PauseSandbox)
    {
        Some(current)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CommandKey<'a> {
    pub id: &'a str,
    pub agent: &'a str,
}

/// Lifecycle custody holds only the command named by an exact matching origin or trigger.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_command_worker_result(command, origin, trigger, result)))]
pub fn lifecycle_command_held(
    command: CommandKey<'_>,
    origin: Option<CommandKey<'_>>,
    trigger: Option<CommandKey<'_>>,
) -> bool {
    (matches!(origin, Some(parked) if parked.id == command.id && parked.agent == command.agent))
        || matches!(trigger, Some(parked) if parked.id == command.id && parked.agent == command.agent)
}
