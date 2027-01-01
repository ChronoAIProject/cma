//! Authority to record replacement output before a reopened conversation is published.

use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};
use cma_sandbox_domain::OpExecPhase;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reopen_guard_spec.rs");

/// The delivery state of the Agent's latest operation, as stored.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReopenDelivery {
    DispatchFenced,
    WriteConfirmed,
    ExecutionObserved,
    PreWriteFailed,
    RecoveryRequired,
    RuntimeLost,
}

/// The stored Agent whose conversation is reopened.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReopenAgent<'a> {
    pub id: &'a str,
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub status: AgentStatus,
    pub leased: bool,
    pub operation_fence: u64,
    pub stop_requested: bool,
    pub active_turn: Option<u64>,
    pub delivery: Option<ReopenDelivery>,
    pub conversation: Option<&'a str>,
    pub generation: Option<u64>,
}

/// The restart operation that owns the replacement output.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReopenRestart<'a> {
    pub agent: &'a str,
    /// The Agent still holds exactly this lease.
    pub lease_held: bool,
    pub kind: MajorOpKind,
    pub phase: OpExecPhase,
    pub operation: &'a str,
    pub lease_operation: &'a str,
    pub open_operation: &'a str,
    /// The open operation key derived from the held lease.
    pub lease_open_operation: &'a str,
    pub request_sha256: &'a str,
}

/// The coordinates that the reopened output was recorded for.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReopenAuthority<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub operation_fence: u64,
    pub conversation: &'a str,
    pub generation: u64,
    pub restart: Option<ReopenRestart<'a>>,
}

// Rule — A request digest is 64 lowercase hexadecimal characters.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures reopen_digest_rule(digest, valid)))]
pub fn valid_reopen_digest(digest: &str) -> bool {
    digest.as_bytes().len() == 64
        && !digest.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(other: bool =>
                ensures other == !reopen_hex(scalar),
            ))]
            |scalar: char| !(scalar.is_ascii_digit() || ('a'..='f').contains(&scalar)),
        )
}

// Rule — Work is reopened by the exact executing restart of the next generation, or on a paused Agent without a lease.
#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures reopen_work_rule(agent, authority, held)))]
pub fn reopen_work_held(agent: ReopenAgent<'_>, authority: ReopenAuthority<'_>) -> bool {
    match authority.restart {
        Some(restart) => {
            agent.id == restart.agent
                && matches!(agent.status, AgentStatus::Restarting)
                && restart.lease_held
                && matches!(restart.kind, MajorOpKind::RestartAgent)
                && matches!(restart.phase, OpExecPhase::Executing)
                && restart.operation == restart.lease_operation
                && restart.open_operation == restart.lease_open_operation
                && valid_reopen_digest(restart.request_sha256)
                && match agent.generation {
                    Some(prior) => {
                        prior < authority.generation && authority.generation - prior == 1
                    }
                    None => false,
                }
        }
        None => matches!(agent.status, AgentStatus::Paused) && !agent.leased,
    }
}

// Rule — Replacement output belongs to the same idle Agent, Sandbox, owner, fence and conversation, at a later generation. An operation that is fenced for dispatch or needs recovery refuses it.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures reopen_agent_rule(agent, authority, allowed)))]
pub fn reopen_agent_allowed(agent: ReopenAgent<'_>, authority: ReopenAuthority<'_>) -> bool {
    agent.sandbox == authority.sandbox
        && agent.owner == authority.owner
        && reopen_work_held(agent, authority)
        && agent.operation_fence == authority.operation_fence
        && !agent.stop_requested
        && agent.active_turn.is_none()
        && !matches!(
            agent.delivery,
            Some(ReopenDelivery::DispatchFenced | ReopenDelivery::RecoveryRequired)
        )
        && match agent.conversation {
            Some(conversation) => conversation == authority.conversation,
            None => false,
        }
        && match agent.generation {
            Some(prior) => prior < authority.generation,
            None => false,
        }
}

/// The lease that the Sandbox holds while its Agents reopen.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReopenLease<'a> {
    pub operation: &'a str,
    pub kind: MajorOpKind,
    pub phase: OpExecPhase,
    pub lease_until_ms: i64,
    pub deadline_at_ms: i64,
}

/// The runtime reservation of the Sandbox, named by its operation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReopenReservation<'a> {
    pub operation: &'a str,
    pub generation: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReopenParent<'a> {
    /// The Sandbox is unchanged since the authority was captured.
    pub unchanged: bool,
    pub status: SandboxStatus,
    pub lease: Option<ReopenLease<'a>>,
    pub runtime_generation: Option<u64>,
    pub reservation: Option<ReopenReservation<'a>>,
}

// Rule — The published runtime names the target generation. Without one, only a Revive may use the reservation of its own operation.
#[cfg_attr(verus_keep_ghost, verus_spec(target => ensures reopen_generation_rule(parent, lease, target)))]
pub fn reopen_generation(parent: ReopenParent<'_>, lease: ReopenLease<'_>) -> Option<u64> {
    if let Some(generation) = parent.runtime_generation {
        return Some(generation);
    }
    if !matches!(parent.status, SandboxStatus::Reviving)
        || !matches!(lease.kind, MajorOpKind::ReviveSandbox)
    {
        return None;
    }
    match parent.reservation {
        Some(reservation) if reservation.operation == lease.operation => {
            Some(reservation.generation)
        }
        _ => None,
    }
}

/// The two expiry times of the Agent restart lease.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReopenExpiry {
    pub lease_until_ms: i64,
    pub deadline_at_ms: i64,
}

// Rule — A restart needs the unchanged active Sandbox and its live lease. Otherwise the Sandbox itself must hold a live executing Revive or image update of the target generation.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures reopen_parent_rule(parent, restart, generation, now_ms, allowed),
))]
pub fn reopen_parent_allowed(
    parent: ReopenParent<'_>,
    restart: Option<ReopenExpiry>,
    generation: u64,
    now_ms: i64,
) -> bool {
    if !parent.unchanged {
        return false;
    }
    if let Some(expiry) = restart {
        return matches!(parent.status, SandboxStatus::Active)
            && now_ms < expiry.lease_until_ms
            && now_ms < expiry.deadline_at_ms;
    }
    let Some(lease) = parent.lease else {
        return false;
    };
    matches!(lease.phase, OpExecPhase::Executing)
        && now_ms < lease.lease_until_ms
        && now_ms < lease.deadline_at_ms
        && matches!(
            (parent.status, lease.kind),
            (SandboxStatus::Reviving, MajorOpKind::ReviveSandbox)
                | (SandboxStatus::Rotating, MajorOpKind::UpdateSandboxImage)
        )
        && match reopen_generation(parent, lease) {
            Some(target) => target == generation,
            None => false,
        }
}
