//! Conditions and write order for publishing an acknowledged Restart.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("restart_ready_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const READY: &str = "ready";

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadyFence {
    Current,
    Stale,
    Superseded,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ReadyFacts<'a, R, W, H> {
    pub fence: Option<ReadyFence>,
    pub running: Option<Option<&'a R>>,
    pub prepared: Option<&'a W>,
    pub matched: Option<bool>,
    pub history: Option<Option<&'a H>>,
    pub effect_fenced: bool,
    pub lineage_fenced: bool,
    pub settled: Option<ReadyFence>,
    pub event_written: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReadyStep<'a, R, W, H> {
    CheckFence,
    ReadRunning,
    Prepare(&'a R),
    MatchRow(&'a W),
    Record(&'a W),
    FenceEffect,
    FenceLineage,
    Settle(&'a W),
    AppendEvent,
    Published(&'a W, &'a H),
    Stale,
    Superseded,
    SequenceConflict,
}

// Rule — Require the live fence, running Restart and matching row before recording history. Fence the effect and lineage before settlement, then append one event.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures restart_settle_step_rule(facts, step)))]
pub fn ready_step<'a, R, W, H>(facts: &ReadyFacts<'a, R, W, H>) -> ReadyStep<'a, R, W, H> {
    match facts.fence {
        None => return ReadyStep::CheckFence,
        Some(ReadyFence::Stale) => return ReadyStep::Stale,
        Some(ReadyFence::Superseded) => return ReadyStep::Superseded,
        Some(ReadyFence::Current) => {}
    }
    let running = match facts.running {
        None => return ReadyStep::ReadRunning,
        Some(None) => return ReadyStep::Superseded,
        Some(Some(running)) => running,
    };
    let write = match facts.prepared {
        None => return ReadyStep::Prepare(running),
        Some(write) => write,
    };
    match facts.matched {
        None => return ReadyStep::MatchRow(write),
        Some(false) => return ReadyStep::Superseded,
        Some(true) => {}
    }
    let history = match facts.history {
        None => return ReadyStep::Record(write),
        Some(None) => return ReadyStep::SequenceConflict,
        Some(Some(history)) => history,
    };
    if !facts.effect_fenced {
        return ReadyStep::FenceEffect;
    }
    if !facts.lineage_fenced {
        return ReadyStep::FenceLineage;
    }
    match facts.settled {
        None => return ReadyStep::Settle(write),
        Some(ReadyFence::Stale) => return ReadyStep::Stale,
        Some(ReadyFence::Superseded) => return ReadyStep::Superseded,
        Some(ReadyFence::Current) => {}
    }
    if !facts.event_written {
        return ReadyStep::AppendEvent;
    }
    ReadyStep::Published(write, history)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunningStep {
    ReadLease,
    Superseded,
    Conflict,
    Running,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct ReadyLease {
    pub renewed: bool,
    pub held: u64,
    pub fence: u64,
    pub updated: Option<u64>,
    pub published: Option<u64>,
}

// Rule — A missing source or a changed Agent, runtime or dispatch supersedes the Restart before the stored lease is read. Only then can a bad lease or time cause Conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures restart_running_step_rule(source, idle, continues, lease, step)))]
pub fn running_step(
    source: bool,
    idle: bool,
    continues: bool,
    lease: Option<ReadyLease>,
) -> RunningStep {
    if !source || !idle || !continues {
        return RunningStep::Superseded;
    }
    let Some(lease) = lease else {
        return RunningStep::ReadLease;
    };
    if !lease.renewed || lease.held > lease.fence {
        return RunningStep::Conflict;
    }
    match (lease.updated, lease.published) {
        (Some(updated), Some(published)) if updated <= published => RunningStep::Running,
        _ => RunningStep::Conflict,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadyPlan {
    Conflict,
    SequenceConflict,
    Publish {
        opened: u64,
        ready: u64,
        incarnation: u64,
        fence: u64,
        clear_debt: bool,
    },
}

// Rule — A refused transition wins over log exhaustion. A successful Restart clears cleanup debt and appends the conversation before its Ready status.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures restart_ready_plan_rule(transitioned, last, incarnation, fence, plan)))]
pub fn ready_plan(transitioned: bool, last: u64, incarnation: u64, fence: u64) -> ReadyPlan {
    if !transitioned {
        return ReadyPlan::Conflict;
    }
    let Some(ready) = last.checked_add(2) else {
        return ReadyPlan::SequenceConflict;
    };
    ReadyPlan::Publish {
        opened: ready - 1,
        ready,
        incarnation,
        fence,
        clear_debt: true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct ReadyWitness<'a, T> {
    pub agent: &'a str,
    pub operation: &'a T,
    pub finality: &'a T,
    pub attachment: &'a T,
    pub dispatch: &'a T,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadyReadback<'a, T> {
    Read {
        agent: &'a str,
        status: &'static str,
        operation: &'a T,
        finality: &'a T,
        attachment: &'a T,
        dispatch: &'a T,
    },
    Unconfirmed,
    VerifyHistory,
    Applied,
}

// Rule — After an unknown commit, read the exact Ready witness and verify the same history before reporting application.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures restart_ready_readback_rule(witness, found, history_verified, step)))]
pub fn ready_readback<'a, T>(
    witness: ReadyWitness<'a, T>,
    found: Option<bool>,
    history_verified: bool,
) -> ReadyReadback<'a, T> {
    match found {
        None => ReadyReadback::Read {
            agent: witness.agent,
            status: READY,
            operation: witness.operation,
            finality: witness.finality,
            attachment: witness.attachment,
            dispatch: witness.dispatch,
        },
        Some(false) => ReadyReadback::Unconfirmed,
        Some(true) if !history_verified => ReadyReadback::VerifyHistory,
        Some(true) => ReadyReadback::Applied,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ReadyHierarchy<'a> {
    pub renewed_agent: bool,
    pub stop_requested: bool,
    pub active_turn: bool,
    pub worktree: u64,
    pub source_worktree: u64,
    pub sandbox_active: bool,
    pub retained_runtime: bool,
    pub workspace_ready: bool,
    pub worktree_ready: bool,
    pub provenance: (&'a str, u64, &'a str, &'a str),
    pub runtime: (&'a str, u64, &'a str, &'a str),
    pub reopened: &'a str,
    pub source_conversation: &'a str,
    pub current_conversation: Option<&'a str>,
    pub resume: Option<&'a str>,
    pub pinned: bool,
}

// Rule — Ready requires the unchanged idle Agent and hierarchy, the retained runtime and conversation, and the exact pinned dispatch.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures restart_ready_hierarchy_rule(row, valid)))]
pub fn ready_hierarchy(row: ReadyHierarchy<'_>) -> bool {
    row.renewed_agent
        && !row.stop_requested
        && !row.active_turn
        && row.worktree == row.source_worktree
        && row.sandbox_active
        && row.retained_runtime
        && row.workspace_ready
        && row.worktree_ready
        && row.provenance.0 == row.runtime.0
        && row.provenance.1 == row.runtime.1
        && row.provenance.2 == row.runtime.2
        && row.provenance.3 == row.runtime.3
        && row.reopened == row.source_conversation
        && matches!(row.current_conversation, Some(id) if id == row.reopened)
        && matches!(row.resume, Some(id) if id == row.source_conversation)
        && row.pinned
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadySnapshot<T> {
    ReadAt(T),
    Unconfirmed,
}

// Rule — A lost Ready commit may only open its snapshot at the transaction operation time.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures restart_ready_snapshot_rule(time, step)))]
pub fn ready_snapshot<T>(time: Option<T>) -> ReadySnapshot<T> {
    match time {
        Some(time) => ReadySnapshot::ReadAt(time),
        None => ReadySnapshot::Unconfirmed,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ReadyReceipt<'a> {
    pub writer: u64,
    pub original: u64,
    pub workspace: Option<&'a str>,
    pub agent: &'a str,
    pub effect: &'a str,
    pub runtime: (&'a str, u64, &'a str, &'a str),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ReadyDispatch<'a> {
    pub operation: &'a str,
    pub writer: u64,
    pub original: u64,
    pub workspace: Option<&'a str>,
    pub runtime: (&'a str, u64, &'a str, &'a str),
    pub effect: &'a str,
    pub attachment_effect: &'a str,
    pub attachment_sealed: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ReadyAuthority<'a> {
    pub restart: bool,
    pub executing: bool,
    pub writer: u64,
    pub original: u64,
    pub agent: &'a str,
    pub workspace: &'a str,
    pub operation: &'a str,
    pub effect: &'a str,
}

// Rule — A Ready writer needs the exact executing Restart, its acknowledged receiver and an unchanged sealed dispatch.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures restart_ready_receipt_rule(authority, receipt, dispatch, valid)))]
pub fn ready_receipt(
    authority: ReadyAuthority<'_>,
    receipt: ReadyReceipt<'_>,
    dispatch: ReadyDispatch<'_>,
) -> bool {
    authority.restart
        && authority.executing
        && authority.writer != 0
        && receipt.writer == authority.writer
        && receipt.agent == authority.agent
        && receipt.effect == authority.effect
        && receipt.original == authority.original
        && matches!(receipt.workspace, Some(id) if id == authority.workspace)
        && dispatch.operation == authority.operation
        && dispatch.writer == authority.writer
        && dispatch.original == receipt.original
        && matches!(dispatch.workspace, Some(id) if id == authority.workspace)
        && dispatch.runtime.0 == receipt.runtime.0
        && dispatch.runtime.1 == receipt.runtime.1
        && dispatch.runtime.2 == receipt.runtime.2
        && dispatch.runtime.3 == receipt.runtime.3
        && dispatch.effect == receipt.effect
        && dispatch.attachment_effect == receipt.effect
        && dispatch.attachment_sealed
}

// Rule — A qualified Restart gives log capture the Agent read in its transaction.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures restart_ready_capture_source_rule(stage, observed, source)))]
pub fn ready_capture_source<A>(stage: RunningStep, observed: &A) -> Option<&A> {
    match stage {
        RunningStep::Running => Some(observed),
        _ => None,
    }
}
