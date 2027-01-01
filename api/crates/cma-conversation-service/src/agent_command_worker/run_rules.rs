//! Which step a worker takes before it claims a command.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("run_rules_spec.rs");

use super::pacing_rules::Sender;
use super::waiting_rules::{claimable, queue_ended, Waiting, WorkKind, WorkState};
#[cfg(verus_keep_ghost)]
use super::waiting_rules::{claimable_rule, queue_ended_rule};

// Rule — The record that was read must be the command that was asked for.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures found_command_rule(asked, found, same)))]
pub fn found_command(asked: &str, found: &str) -> bool {
    asked == found
}

// Rule — The row of a control scan stands in for a second read only for a Stop that can be claimed before its queue ends.
#[cfg_attr(verus_keep_ghost, verus_spec(usable => ensures scanned_stop_rule(work, now, usable)))]
pub fn scanned_stop(work: Waiting, now: Option<u64>) -> bool {
    matches!(work.kind, WorkKind::Interrupt)
        && claimable(work, now)
        && !queue_ended(work.deadline, now)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RunStep {
    Ended,
    Reconcile,
    /// Seconds until the deferred attempt may be repeated.
    Pause(u64),
    Idle,
    Open,
}

// Rule — An ended command needs no step, and a dispatched one is only reconciled. A deferred attempt waits for its time unless the queue has ended. After that only a command that can be claimed goes on.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures run_step_rule(work, retry_after, now, step)))]
pub fn run_step(work: Waiting, retry_after: Option<u64>, now: Option<u64>) -> RunStep {
    if matches!(work.state, WorkState::Ended) {
        return RunStep::Ended;
    }
    if work.dispatched {
        return RunStep::Reconcile;
    }
    if let (Some(until), Some(at)) = (retry_after, now) {
        if at < until && !queue_ended(work.deadline, now) {
            return RunStep::Pause(until - at);
        }
    }
    if claimable(work, now) {
        RunStep::Open
    } else {
        RunStep::Idle
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OwnerState {
    pub ready: bool,
    /// A write of its own lease is running, or its heartbeat was skipped.
    pub busy: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OwnerStep {
    Open,
    Defer,
    AskLocal,
}

// Rule — Only a Stop or a follow-up in a running queue looks at the owner before its authority is checked. It waits while the owner is not ready or is busy.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures owner_step_rule(work, now, owner, step)))]
pub fn owner_step(work: Waiting, now: Option<u64>, owner: Option<OwnerState>) -> OwnerStep {
    if matches!(work.kind, WorkKind::Other) || queue_ended(work.deadline, now) {
        return OwnerStep::Open;
    }
    match owner {
        None => OwnerStep::Open,
        Some(owner) if owner.ready && !owner.busy => OwnerStep::AskLocal,
        Some(_) => OwnerStep::Defer,
    }
}

// Rule — A message waits when its owner has too little time left to start a prompt. Other commands and a worker without an owner do not wait for it.
#[cfg_attr(verus_keep_ghost, verus_spec(waits => ensures prompt_waits_rule(sender, can_start, waits)))]
pub fn prompt_waits(sender: Sender, can_start: Option<bool>) -> bool {
    match can_start {
        Some(can_start) => sender.message && !can_start,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Proof {
    Absent,
    Execute,
    Revive { same_command: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProofUse {
    Without,
    Use,
    Refuse,
}

// Rule — A claim runs only with a proof to execute. A proof to revive the Sandbox never executes a command.
#[cfg_attr(verus_keep_ghost, verus_spec(used => ensures claim_proof_rule(held, used)))]
pub fn claim_proof(held: Proof) -> ProofUse {
    match held {
        Proof::Absent => ProofUse::Without,
        Proof::Execute => ProofUse::Use,
        Proof::Revive { .. } => ProofUse::Refuse,
    }
}

// Rule — A Sandbox is revived only with the proof that was given for exactly this command. A proof to execute never revives it.
#[cfg_attr(verus_keep_ghost, verus_spec(used => ensures revival_proof_rule(held, used)))]
pub fn revival_proof(held: Proof) -> ProofUse {
    match held {
        Proof::Absent => ProofUse::Without,
        Proof::Revive { same_command: true } => ProofUse::Use,
        Proof::Revive {
            same_command: false,
        }
        | Proof::Execute => ProofUse::Refuse,
    }
}

// Rule — A command is prepared only while it can be claimed and its queue has not ended.
#[cfg_attr(verus_keep_ghost, verus_spec(open => ensures preparable_rule(work, now, open)))]
pub fn preparable(work: Waiting, now: Option<u64>) -> bool {
    claimable(work, now) && !queue_ended(work.deadline, now)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Readiness {
    Ready,
    Preparation,
    ActiveTurn,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReadinessReport {
    Nothing,
    Stop,
    NotReady,
}

// Rule — A Stop is reported when its check was slow or did not end ready. Another command is reported unless it is ready, needs preparation or waits for a running turn.
#[cfg_attr(verus_keep_ghost, verus_spec(report => ensures readiness_report_rule(kind, elapsed_ms, readiness, report)))]
pub fn readiness_report(kind: WorkKind, elapsed_ms: u128, readiness: Readiness) -> ReadinessReport {
    match (kind, readiness) {
        (WorkKind::Interrupt, Readiness::Ready) if elapsed_ms < 100 => ReadinessReport::Nothing,
        (WorkKind::Interrupt, _) => ReadinessReport::Stop,
        (_, Readiness::Other) => ReadinessReport::NotReady,
        _ => ReadinessReport::Nothing,
    }
}

// Rule — A command that was not found is looked at again after the pause while model funding is in use, because funding may still name it.
#[cfg_attr(verus_keep_ghost, verus_spec(wait => ensures unseen_pause_rule(funded, pause, wait)))]
pub fn unseen_pause(funded: bool, pause: u128) -> u128 {
    if funded {
        pause
    } else {
        0
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FundingAnswer {
    Settled,
    Refused,
    /// The settlement did not answer in time.
    Late,
}

// Rule — Only an answer that the money is settled ends the work. After a refusal or a late answer the command is looked at again after the pause.
#[cfg_attr(verus_keep_ghost, verus_spec(wait => ensures funding_pause_rule(answer, pause, wait)))]
pub fn funding_pause(answer: FundingAnswer, pause: u128) -> u128 {
    match answer {
        FundingAnswer::Settled => 0,
        FundingAnswer::Refused | FundingAnswer::Late => pause,
    }
}

// Rule — Model funding is settled for a command that has ended or was dispatched.
#[cfg_attr(verus_keep_ghost, verus_spec(due => ensures funding_due_rule(work, due)))]
pub fn funding_due(work: Waiting) -> bool {
    matches!(work.state, WorkState::Ended) || work.dispatched
}

// Rule — A write to the Agent needs its owner when ownership is in use. Every other write goes to the ledger alone.
#[cfg_attr(verus_keep_ghost, verus_spec(needed => ensures owner_needed_rule(owned, writes_agent, needed)))]
pub fn owner_needed(owned: bool, writes_agent: bool) -> bool {
    owned && writes_agent
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReconcileEnd {
    Done,
    StaleClaim,
    Refused,
}

// Rule — A reconciliation that found a stale claim is repeated under the owner only for a continuation.
#[cfg_attr(verus_keep_ghost, verus_spec(again => ensures reconcile_again_rule(end, owned, continued, again)))]
pub fn reconcile_again(end: ReconcileEnd, owned: bool, continued: bool) -> bool {
    matches!(end, ReconcileEnd::StaleClaim) && owned && continued
}

// Rule — A dispatched command is checked again after the configured pause until it has ended.
#[cfg_attr(verus_keep_ghost, verus_spec(wait => ensures dispatched_pause_rule(state, configured, wait)))]
pub fn dispatched_pause(state: WorkState, configured: u128) -> u128 {
    if matches!(state, WorkState::Ended) {
        0
    } else {
        configured
    }
}
