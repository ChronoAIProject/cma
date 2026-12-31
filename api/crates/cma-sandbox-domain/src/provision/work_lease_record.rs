use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("work_schedule_spec.rs");

/// Finite ownership of one lifecycle step.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct SandboxWorkLease {
    pub holder: String,
    pub fence: u64,
    pub expires_at: String,
}

/// Reset scheduling while the remaining work and operation authority stay with the caller.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures sandbox_work_schedule_reset_rule(
    final(ready_at)@, *final(attempts), final(lease), at@,
)))]
pub fn reset_sandbox_work_schedule(
    ready_at: &mut String,
    attempts: &mut u32,
    lease: &mut Option<SandboxWorkLease>,
    at: String,
) {
    *ready_at = at;
    *attempts = 0;
    *lease = None;
}

/// Reset the Revive candidate's schedule and stamp the credential update once.
#[cfg_attr(verus_keep_ghost, verus_spec(applied => ensures revive_credential_schedule_rule(
    old(ready_at)@, *old(attempts), old(lease), old(updated_at)@, *old(revision),
    final(ready_at)@, *final(attempts), final(lease), final(updated_at)@, *final(revision),
    at@, applied,
)))]
pub fn apply_revive_credential_schedule(
    ready_at: &mut String,
    attempts: &mut u32,
    lease: &mut Option<SandboxWorkLease>,
    updated_at: &mut String,
    revision: &mut u64,
    at: String,
) -> bool {
    let next_revision = match revision.checked_add(1) {
        Some(next_revision) => next_revision,
        None => return false,
    };
    reset_sandbox_work_schedule(ready_at, attempts, lease, at.clone());
    *updated_at = at;
    *revision = next_revision;
    true
}
