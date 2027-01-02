//! Order the observed Restart receiver, rollback Stop and predecessor Relay decisions.

use super::stop_agent_rules::StopReply;
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::{SandboxStatus, WorkspaceStatus, WorktreeStatus},
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("restart_receiver_rules_spec.rs");

// Rule — Retain only the actual Restart acknowledgement selected by the receipt variant.
#[cfg_attr(verus_keep_ghost, verus_spec(receipt => ensures restart_receipt_variant_rule(observed, receipt)))]
pub fn restart_receipt_variant<R, O>(observed: Result<R, O>) -> Option<R> {
    match observed {
        Ok(receipt) => Some(receipt),
        Err(_) => None,
    }
}

// Rule — Reconnection must report the exact reopened conversation.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures restart_reconnected_rule(expected, observed, accepted)))]
pub fn restart_reconnected(expected: &str, observed: Option<&str>) -> bool {
    matches!(observed, Some(conversation) if conversation == expected)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RuntimeRead<'a, S> {
    Refuse,
    Inspect(&'a S),
    Fetch,
}

// Rule — Only an idle active Sandbox with Ready parents may use a cached or fresh process observation.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures restart_runtime_read_rule(sandbox, flight, workspace, worktree, cached, step)))]
pub fn restart_runtime_read<'a, S, O>(
    sandbox: SandboxStatus,
    flight: Option<&O>,
    workspace: WorkspaceStatus,
    worktree: WorktreeStatus,
    cached: Option<&'a S>,
) -> RuntimeRead<'a, S> {
    if !matches!(sandbox, SandboxStatus::Active)
        || flight.is_some()
        || !matches!(workspace, WorkspaceStatus::Ready)
        || !matches!(worktree, WorktreeStatus::Ready)
    {
        RuntimeRead::Refuse
    } else {
        match cached {
            Some(status) => RuntimeRead::Inspect(status),
            None => RuntimeRead::Fetch,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RollbackRuntimeStep {
    ReadHome,
    Refuse,
    Proceed,
}

// Rule — Verify the retained rollback boot, generation and checkout before reading the Home.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures rollback_runtime_rule(expected_boot, generation, revision, runtime, checkout, expected_home, home, step)))]
pub fn rollback_runtime(
    expected_boot: &str,
    generation: u64,
    revision: u64,
    runtime: Option<(Option<&str>, Option<u64>)>,
    checkout: u64,
    expected_home: &str,
    home: Option<Option<&str>>,
) -> RollbackRuntimeStep {
    if !matches!(runtime, Some((Some(boot), Some(observed)))
        if boot == expected_boot && observed == generation)
        || checkout != revision
    {
        return RollbackRuntimeStep::Refuse;
    }
    match home {
        None => RollbackRuntimeStep::ReadHome,
        Some(Some(identity)) if identity == expected_home => RollbackRuntimeStep::Proceed,
        Some(_) => RollbackRuntimeStep::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RollbackStopAction<R, E> {
    Validate(R),
    Stale,
    WarnFailure(E),
    WarnTimeout,
    Pending,
}

// Rule — A rollback Stop validates a successful reply, preserves stale authority, and remains pending after other refusals or timeout.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures rollback_stop_reply_rule(reply, step)))]
pub fn rollback_stop_reply<R, E>(reply: StopReply<R, E>) -> RollbackStopAction<R, E> {
    match reply {
        StopReply::Accepted(reply) => RollbackStopAction::Validate(reply),
        StopReply::StaleFence => RollbackStopAction::Stale,
        StopReply::Failed(error) => RollbackStopAction::WarnFailure(error),
        StopReply::TimedOut => RollbackStopAction::WarnTimeout,
        StopReply::AccessRevoked => RollbackStopAction::Pending,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RelayWriter<'a> {
    pub kind: MajorOpKind,
    pub phase: OpExecPhase,
    pub until_ms: i64,
    pub deadline_ms: i64,
    pub operation: &'a str,
    pub fence: u64,
    pub origin: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RelayPin<'a> {
    pub operation: &'a str,
    pub fence: u64,
    pub origin: u64,
}

// Rule — Only the exact live Restart writer and caller fence may inspect the pinned attachment.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures relay_writer_rule(writer, pin, fence, now, valid)))]
pub fn relay_writer(writer: RelayWriter<'_>, pin: RelayPin<'_>, fence: u64, now: i64) -> bool {
    matches!(writer.kind, MajorOpKind::RestartAgent)
        && matches!(writer.phase, OpExecPhase::Executing)
        && writer.until_ms > now
        && writer.deadline_ms > now
        && pin.operation == writer.operation
        && pin.fence == fence
        && pin.fence == writer.fence
        && pin.origin == writer.origin
}

// Rule — Compare the observed requested Open and runtime qualification before checking its boot, generation and retained conversation.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    requires super::control_helper_rules::control_comparison((pinned, requested), equal),
    ensures relay_attachment_rule(pinned, requested, equal, runtime_matches, workspace, expected_workspace, boot, generation, source_boot, source_generation, resume, conversation, valid)
))]
pub fn relay_attachment<'a, A, F: FnOnce(&'a A, &'a A) -> bool>(
    pinned: &'a A,
    requested: &'a A,
    equal: F,
    runtime_matches: bool,
    workspace: Option<&str>,
    expected_workspace: &str,
    boot: Option<&str>,
    generation: Option<u64>,
    source_boot: &str,
    source_generation: u64,
    resume: Option<&str>,
    conversation: &str,
) -> bool {
    equal(pinned, requested)
        && runtime_matches
        && matches!(workspace, Some(workspace) if workspace == expected_workspace)
        && matches!(boot, Some(boot) if boot == source_boot)
        && generation == Some(source_generation)
        && matches!(resume, Some(id) if id == conversation)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RelayPredecessor {
    Refuse,
    Original,
    Numbered(u64),
}

// Rule — The first incarnation has the original hosted Open identity. Every later predecessor is numbered.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures relay_predecessor_rule(next, step)))]
pub fn relay_predecessor(next: u64) -> RelayPredecessor {
    match next.checked_sub(1) {
        Some(1) => RelayPredecessor::Original,
        Some(previous) if previous > 1 => RelayPredecessor::Numbered(previous),
        _ => RelayPredecessor::Refuse,
    }
}

// Rule — Preserve the Relay only when the confirmed record carries the requested predecessor Open, conversation and boot.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    requires observed matches Some((_, record, _, _)) ==> super::control_helper_rules::control_comparison((record, expected), equal),
    ensures relay_retained_rule(observed, expected, equal, conversation, boot, valid)
))]
pub fn relay_retained<'a, A, F: FnOnce(&'a A, &'a A) -> bool>(
    observed: Option<(bool, &'a A, Option<&str>, Option<&str>)>,
    expected: &'a A,
    equal: F,
    conversation: Option<&str>,
    boot: Option<&str>,
) -> bool {
    let Some((confirmed, record, saved_conversation, saved_boot)) = observed else {
        return false;
    };
    confirmed
        && equal(record, expected)
        && match (saved_conversation, conversation) {
            (None, None) => true,
            (Some(saved), Some(expected)) => saved == expected,
            _ => false,
        }
        && match (saved_boot, boot) {
            (None, None) => true,
            (Some(saved), Some(expected)) => saved == expected,
            _ => false,
        }
}
