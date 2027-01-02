//! Decisions shared by command dispatch, its memory transaction and approval waits.

use super::turn_rules::{
    turn_approval_wait, turn_bind, turn_bind_gate, turn_log_matches, ApprovalWait, BindDecision,
    BindGate, BindGateStep, BindLog, ProposedBind,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("turn_dispatch_rules_spec.rs");

// Rule — An absent budget contributes no pending operations. A closed turn
// cannot wait even if the recorded approval is still unresolved.
#[cfg_attr(verus_keep_ghost, verus_spec(waiting =>
    ensures turn_external_approval_wait_result(open, rows, waiting),
))]
pub fn turn_external_approval_wait(open: bool, rows: Option<&[ApprovalWait]>) -> bool {
    match rows {
        Some(rows) => turn_approval_wait(open, rows),
        None => false,
    }
}

// Rule — Use the last recorded TurnStarted, even when its sequence is below
// an earlier observation. Other log entries do not supply a turn.
#[cfg_attr(verus_keep_ghost, verus_spec(latest =>
    ensures turn_latest_started_result(entries@, latest),
))]
pub fn turn_latest_started(entries: &[Option<u64>]) -> Option<u64> {
    let mut index = entries.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= entries.len(),
        forall |i: int| index <= i < entries.len() ==> (#[trigger] entries@[i]) is None,
        decreases index,
    ))]
    while index > 0 {
        index -= 1;
        if let Some(turn) = entries[index] {
            return Some(turn);
        }
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PersonalPolicy<E> {
    ReadCommand,
    Conflict,
    Corrupt(E),
}

// Rule — An absent Sandbox and a nonpersonal owner both refuse. A malformed
// owner retains its original error before command lookup or any audit write.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_personal_policy_result(owner, step),
))]
pub fn turn_personal_policy<E>(owner: Option<Result<bool, E>>) -> PersonalPolicy<E> {
    match owner {
        Some(Ok(true)) => PersonalPolicy::ReadCommand,
        Some(Err(error)) => PersonalPolicy::Corrupt(error),
        _ => PersonalPolicy::Conflict,
    }
}

// Rule — Binding and Guild authority require an execution fence before a missing
// claim can be reported. Other authority keeps the ordinary claim path.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_dispatch_claim_result(authority, execution, claimed, step),
))]
pub fn turn_dispatch_claim(authority: &[u8], execution: bool, claimed: bool) -> BindGateStep {
    let needs_execution =
        authority.starts_with(b"binding:") || authority.starts_with(b"guild-launch:");
    turn_bind_gate(BindGate::Claim {
        needs_execution,
        execution,
        claimed,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FirstPermission {
    Admit,
    VerifyTrigger,
    Refuse,
}

// Rule — Only an unfinished first message needs a matching trigger. Check
// trigger custody only after a trigger fence has actually been supplied.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_first_permission_result(terminal, trigger, bound, step),
))]
pub fn turn_first_permission(
    terminal: Option<bool>,
    trigger: bool,
    bound: Option<bool>,
) -> FirstPermission {
    if terminal != Some(false) {
        return FirstPermission::Admit;
    }
    if !trigger {
        return FirstPermission::Refuse;
    }
    match bound {
        None => FirstPermission::VerifyTrigger,
        Some(true) => FirstPermission::Admit,
        Some(false) => FirstPermission::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum DispatchOrder {
    Append,
    AfterTurn(Option<u64>),
    AfterLatestTurn(u64),
    InterruptAfterTurn(u64),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DispatchCommand<'a, I, M, A> {
    Message(&'a I, DispatchOrder, &'a M),
    Steer(&'a I),
    Interrupt,
    Answer(&'a str, &'a A),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DispatchAction<'a, I, M, A> {
    Message(&'a I, Option<u64>, &'a M),
    Steer(&'a I),
    Interrupt,
    Answer(&'a str, &'a A),
    Refuse(BindDecision),
}

// Rule — The ordinary message uses only the explicit AfterTurn predecessor.
// All controls require the same live target before choosing their payload.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures turn_dispatch_action_result(command, proposed, action),
))]
pub fn turn_dispatch_action<'a, I, M, A>(
    command: DispatchCommand<'a, I, M, A>,
    proposed: ProposedBind<'_>,
) -> DispatchAction<'a, I, M, A> {
    match command {
        DispatchCommand::Message(input, order, metadata) => {
            let after = match order {
                DispatchOrder::AfterTurn(turn) => turn,
                _ => None,
            };
            DispatchAction::Message(input, after, metadata)
        }
        control => {
            match turn_bind(proposed) {
                BindDecision::Bind => {}
                refusal => return DispatchAction::Refuse(refusal),
            }
            let action = match control {
                DispatchCommand::Steer(input) => DispatchAction::Steer(input),
                DispatchCommand::Interrupt => DispatchAction::Interrupt,
                DispatchCommand::Answer(id, decision) => DispatchAction::Answer(id, decision),
                DispatchCommand::Message(input, _, metadata) => {
                    DispatchAction::Message(input, None, metadata)
                }
            };
            action
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum DispatchLog<'a> {
    Fence(Option<BindLog<'a>>),
    Start(Option<BindLog<'a>>),
    Answer(&'a [Option<BindLog<'a>>]),
}

// Rule — Only the first fence and second start qualify their respective
// stages. An approval answer may appear anywhere in the original log.
#[cfg_attr(verus_keep_ghost, verus_spec(found =>
    ensures turn_dispatch_log_result(check, found),
))]
pub fn turn_dispatch_log(check: DispatchLog<'_>) -> bool {
    match check {
        DispatchLog::Fence(Some(log @ BindLog::Fence { .. }))
        | DispatchLog::Start(Some(log @ BindLog::Start { .. })) => turn_log_matches(log),
        DispatchLog::Answer(rows) => {
            let mut index = 0;
            #[cfg_attr(verus_keep_ghost, verus_spec(invariant
                index <= rows.len(), check == DispatchLog::Answer(rows),
                forall |i: int| 0 <= i < index ==> !#[trigger] recorded_answer(rows@[i]),
                decreases rows.len() - index,
            ))]
            while index < rows.len() {
                if let Some(log @ BindLog::Answer { .. }) = rows[index] {
                    if turn_log_matches(log) {
                        #[cfg(verus_keep_ghost)]
                        proof! {
                            assert(recorded_answer(rows@[index as int]));
                            assert(has_recorded_answer(rows@));
                            assert(check == DispatchLog::Answer(rows));
                            assert(turn_dispatch_log_result(check, true));
                        }
                        return true;
                    }
                }
                index += 1;
            }
            false
        }
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DispatchTask<'a, T, I> {
    Keep(&'a T),
    Bind(&'a I),
}

// Rule — Use the exact task intent if supplied. Otherwise retain the complete
// previous task, including its absence.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_dispatch_task_result(previous, accepted, step),
))]
pub fn turn_dispatch_task<'a, T, I>(
    previous: &'a T,
    accepted: Option<&'a I>,
) -> DispatchTask<'a, T, I> {
    match accepted {
        Some(intent) => DispatchTask::Bind(intent),
        None => DispatchTask::Keep(previous),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum DispatchDelivery {
    Queued,
    Fenced,
    Delivered,
    RecoveryRequired,
}

// Rule — A queued, fenced or recovery-required message blocks a fresh
// message. Only delivery clears the entire queue for a new turn.
#[cfg_attr(verus_keep_ghost, verus_spec(blocked =>
    ensures turn_dispatch_pending_result(entries@, blocked),
))]
pub fn turn_dispatch_pending(entries: &[DispatchDelivery]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= entries.len(),
        forall |i: int| 0 <= i < index ==> (#[trigger] entries@[i]) is Delivered,
        decreases entries.len() - index,
    ))]
    while index < entries.len() {
        if !matches!(entries[index], DispatchDelivery::Delivered) {
            #[cfg(verus_keep_ghost)]
            proof! { assert(!(entries@[index as int] is Delivered)); }
            return true;
        }
        index += 1;
    }
    false
}

// Rule — Keep every present log value in the original order, including
// repeats. No later record can hide an earlier owner text or metadata row.
#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures turn_dispatch_records_result(entries@, selected@),
))]
pub fn turn_dispatch_records<T: Copy>(entries: &[Option<T>]) -> Vec<T> {
    let mut selected = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= entries.len(),
        selected@ == dispatch_record_prefix(entries@, index as int),
        selected.len() <= index,
        decreases entries.len() - index,
    ))]
    while index < entries.len() {
        if let Some(value) = entries[index] {
            selected.push(value);
        }
        #[cfg(verus_keep_ghost)]
        proof! {
            reveal_with_fuel(dispatch_record_prefix, 2);
            assert(selected@ == dispatch_record_prefix(entries@, index as int + 1));
        }
        index += 1;
    }
    selected
}
