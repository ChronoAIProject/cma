//! Workspace lease route and result mapping over the existing Runner plans.

use cma_operation_runner::{claim::Probe, writer::LeasePlan};
use cma_sandbox_domain::lease::ActiveOpLease;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lease_choice_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CreationRead<T> {
    Start,
    Decode(T),
    Decline,
}

#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures workspace_creation_read(probe, operation, read)))]
pub fn creation_read<T>(probe: Probe, operation: Option<T>) -> CreationRead<T> {
    match (probe, operation) {
        (Probe::Start, None) => CreationRead::Start,
        (Probe::Decode, Some(value)) => CreationRead::Decode(value),
        _ => CreationRead::Decline,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CreationId<'a> {
    pub prefix: &'static str,
    pub workspace: &'a str,
    pub suffix: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures workspace_creation_id(workspace, plan)))]
pub fn creation_id(workspace: &str) -> CreationId<'_> {
    CreationId {
        prefix: "workspace:",
        workspace,
        suffix: ":create",
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_creation_result(plan, incumbent, result)))]
pub fn creation_result(
    plan: LeasePlan,
    incumbent: Option<ActiveOpLease>,
) -> Result<Option<ActiveOpLease>, ()> {
    match plan {
        LeasePlan::Replace(lease) => Ok(Some(lease)),
        LeasePlan::Resume => match incumbent {
            Some(lease) => Ok(Some(lease)),
            None => Err(()),
        },
        LeasePlan::Decline => Ok(None),
        LeasePlan::Conflict | LeasePlan::Restart(_) => Err(()),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_removal_result(plan, result)))]
pub fn removal_result(plan: LeasePlan) -> Result<Option<ActiveOpLease>, ()> {
    match plan {
        LeasePlan::Replace(lease) | LeasePlan::Restart(lease) => Ok(Some(lease)),
        LeasePlan::Decline => Ok(None),
        LeasePlan::Conflict | LeasePlan::Resume => Err(()),
    }
}
