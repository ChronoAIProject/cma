//! Decisions shared by successful and failed Sandbox Create publication.

use cma_conversation_types::sandbox::agent_io::AgentResponseStatus;
use cma_operation_runner::fenced_timeout::RollbackCause;
use cma_sandbox_domain::{lease::OpExecPhase, status::SandboxStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Return the next revision only for the selected, executing provisioning
/// parent and its generation-one credential.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures create_success_revision_result(sandbox, target, status, phase, generation, revision, result)))]
pub fn create_success_revision(
    sandbox: &str,
    target: &str,
    status: SandboxStatus,
    phase: OpExecPhase,
    generation: u64,
    revision: u64,
) -> Option<u64> {
    if sandbox != target
        || !matches!(status, SandboxStatus::Provisioning)
        || !matches!(phase, OpExecPhase::Executing)
        || generation != 1
    {
        return None;
    }
    revision.checked_add(1)
}

/// Select the public failure class and detail for the recorded rollback cause.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures create_failure_description_result(cause, result)))]
pub fn create_failure_description(cause: RollbackCause) -> (&'static str, &'static str) {
    match cause {
        RollbackCause::Deadline => (
            "sandbox_create_timeout",
            "Sandbox creation did not complete",
        ),
        RollbackCause::EffectRefused => (
            "sandbox_create_refused",
            "Sandbox creation did not complete",
        ),
        RollbackCause::CreateCredentialExpiry => (
            "terminal_security",
            "The managed Sandbox credential expires within the safety margin",
        ),
    }
}

/// Pin the nonzero generation shared by the runtime and Claim. A warm receiver
/// contributes its next write fence, and the historical absent fence starts at one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_create_custody_result(runtime, claim, warm, result)))]
pub fn prepared_create_custody(
    runtime: Option<u64>,
    claim: u64,
    warm: Option<u64>,
) -> Option<(u64, u64)> {
    let generation = runtime?;
    if generation == 0 || generation != claim {
        return None;
    }
    match warm {
        None => Some((generation, 1)),
        Some(fence) if 0 < fence && fence < i64::MAX as u64 - 1 => Some((generation, fence + 1)),
        Some(_) => None,
    }
}

/// Prepared Workspace custody retains its historical origin-one case. Other
/// admissions use the prior parent fence, with a floor of two.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_child_fence_result(origin, result)))]
pub fn prepared_child_fence(origin: u64) -> u64 {
    if origin == 1 {
        1
    } else if origin <= 3 {
        2
    } else {
        origin - 1
    }
}

/// An incumbent keeps its epoch. A new member advances the positive epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_claim_epoch_result(old, new, epoch, result)))]
pub fn prepared_claim_epoch(old: &str, new: &str, epoch: u64) -> Option<u64> {
    if new.is_empty() || epoch == 0 || epoch > i64::MAX as u64 {
        return None;
    }
    if old == new {
        Some(epoch)
    } else if epoch < i64::MAX as u64 {
        Some(epoch + 1)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PreparedMarker {
    Superseded,
    Corrupt,
    Replay(RollbackCause),
    Install(RollbackCause),
}

/// The first cause controls rollback. A deadline cause needs an expired effect
/// budget, and both installation and readback require live write custody.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_rollback_marker_result(phase, until, deadline, now, stored, requested, result)))]
pub fn prepared_rollback_marker(
    phase: OpExecPhase,
    until: i64,
    deadline: i64,
    now: i64,
    stored: Option<RollbackCause>,
    requested: Option<RollbackCause>,
) -> PreparedMarker {
    if now >= until {
        return PreparedMarker::Superseded;
    }
    match (phase, stored, requested) {
        (OpExecPhase::FencingRollback, Some(cause), _) => PreparedMarker::Replay(cause),
        (OpExecPhase::FencingRollback, None, _) | (OpExecPhase::Executing, Some(_), _) => {
            PreparedMarker::Corrupt
        }
        (OpExecPhase::Executing, None, Some(RollbackCause::Deadline)) if now < deadline => {
            PreparedMarker::Superseded
        }
        (OpExecPhase::Executing, None, Some(cause)) => PreparedMarker::Install(cause),
        (OpExecPhase::Executing, None, None) => PreparedMarker::Superseded,
    }
}

/// A terminal write must still own the stored lease. Forward publication also
/// needs the original effect budget, whereas rollback can settle after it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_terminal_live_result(phase, requested, until, deadline, now, result)))]
pub fn prepared_terminal_live(
    phase: OpExecPhase,
    requested: OpExecPhase,
    until: i64,
    deadline: i64,
    now: i64,
) -> bool {
    now < until
        && match (phase, requested) {
            (OpExecPhase::Executing, OpExecPhase::Executing) => now < deadline,
            (OpExecPhase::FencingRollback, OpExecPhase::FencingRollback) => true,
            _ => false,
        }
}

/// The identities a Prepared child must share with the claimed hierarchy.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreparedChildIdentity<'a> {
    pub lifecycle: Option<&'a str>,
    pub owner: &'a str,
    pub workspace: &'a str,
    pub worktree: &'a str,
    pub agent: &'a str,
}

/// Admit only the original child of the same numbered lifecycle operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_admission_lineage_result(reserved, requested, result)))]
pub fn prepared_admission_lineage(
    reserved: PreparedChildIdentity<'_>,
    requested: PreparedChildIdentity<'_>,
) -> bool {
    let (Some(parent_op), Some(agent_op)) = (reserved.lifecycle, requested.lifecycle) else {
        return false;
    };
    parent_op == agent_op
        && reserved.owner == requested.owner
        && reserved.workspace == requested.workspace
        && reserved.worktree == requested.worktree
        && reserved.agent == requested.agent
}

/// Accept a ready directory and pin its stage event and saved profile digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_stage_inputs_result(directory, ready, claimed_at, requested_at, profile_digest, computed_digest, result)))]
pub fn prepared_stage_inputs(
    directory: Option<&str>,
    ready: bool,
    claimed_at: &str,
    requested_at: &str,
    profile_digest: &str,
    computed_digest: &str,
) -> bool {
    ready && directory.is_some() && claimed_at == requested_at && profile_digest == computed_digest
}

/// The observations that distinguish an untouched command from working or tried work.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreparedCommandWork {
    pub deferred_attempts: usize,
    pub leased: bool,
    pub dispatched: bool,
    pub failed: bool,
    pub observed: bool,
}

/// Advance only the original queued command still held in its reserved slot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_command_revision_result(command, slot, status, revision, release_fence, interrupted, work, result)))]
pub fn prepared_command_revision(
    command: &str,
    slot: Option<&str>,
    status: AgentResponseStatus,
    revision: u64,
    release_fence: Option<u64>,
    interrupted: bool,
    work: PreparedCommandWork,
) -> Option<u64> {
    let occupying = slot?;
    if command != occupying
        || !matches!(status, AgentResponseStatus::Queued)
        || release_fence.is_some()
        || interrupted
        || work.deferred_attempts != 0
        || work.leased
        || work.dispatched
        || work.failed
        || work.observed
    {
        return None;
    }
    revision.checked_add(1)
}

/// A cleanup member carries all three identifiers read from one provider row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreparedCleanupMember<'a> {
    pub name: &'a str,
    pub sandbox_uid: &'a str,
    pub pvc_uid: Option<&'a str>,
}

/// Select the first cleanup row for the exact admitted Sandbox and PVC.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_cleanup_member_result(target, members, result)))]
pub fn prepared_cleanup_member(
    target: (&str, &str, &str),
    members: &[PreparedCleanupMember<'_>],
) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= members@.len(),
        forall|i: int| 0 <= i < index ==> !cleanup_member_at(target, members@, i),
        decreases members@.len() - index,
    ))]
    while index < members.len() {
        let member = members[index];
        if member.name == target.0
            && member.sandbox_uid == target.1
            && matches!(member.pvc_uid, Some(observed) if observed == target.2)
        {
            return Some(index);
        }
        index += 1;
    }
    None
}

/// The original terminal reply or rollback authority retained by Prepared Create.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone)]
pub enum PreparedTerminal<C, R, H> {
    Succeeded { credential: C, resources: R },
    RolledBack { cause: RollbackCause, release: H },
}

/// Forward replay must read the complete saved reply from an Active parent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_forward_readback_result(status, terminal, result)))]
pub fn prepared_forward_readback<C, R, H>(
    status: SandboxStatus,
    terminal: &PreparedTerminal<C, R, H>,
) -> Option<(&C, &R)> {
    match (status, terminal) {
        (
            SandboxStatus::Active,
            PreparedTerminal::Succeeded {
                credential,
                resources,
            },
        ) => Some((credential, resources)),
        _ => None,
    }
}

/// Rollback replay needs a Failed parent and the saved first cause.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_rollback_readback_result(status, terminal, cause, result)))]
pub fn prepared_rollback_readback<C, R, H>(
    status: SandboxStatus,
    terminal: &PreparedTerminal<C, R, H>,
    cause: RollbackCause,
) -> bool {
    match (status, terminal) {
        (
            SandboxStatus::Failed,
            PreparedTerminal::RolledBack {
                cause: recorded, ..
            },
        ) => matches!(
            (recorded, cause),
            (RollbackCause::Deadline, RollbackCause::Deadline)
                | (RollbackCause::EffectRefused, RollbackCause::EffectRefused)
                | (
                    RollbackCause::CreateCredentialExpiry,
                    RollbackCause::CreateCredentialExpiry
                )
        ),
        _ => false,
    }
}
