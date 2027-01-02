//! Publication decisions over the conversation and command rows read under a writer guard.

use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("turn_publication_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum PublicationLog {
    Input,
    TurnEnd(u64),
    ExternalApproval,
    Other,
}

/// The old and proposed conversation coordinates that identify new input.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct InputChange<'a> {
    pub logs: &'a [PublicationLog],
    pub old_operation: Option<u64>,
    pub new_operation: Option<u64>,
    pub old_queue: &'a [u64],
    pub new_queue: &'a [u64],
    pub old_first_message: Option<(u32, u32)>,
    pub new_first_message: Option<(u32, u32)>,
}

// Rule — Any owner input, new operation or queued sequence, or changed first-message attempt admits input.
#[cfg_attr(verus_keep_ghost, verus_spec(input =>
    ensures claimed_input_result(change, input),
))]
pub fn claimed_input(change: InputChange<'_>) -> bool {
    let mut log = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant log <= change.logs.len(),
            forall|i: int| 0 <= i < log ==> !(#[trigger] change.logs[i] is Input),
        decreases change.logs.len() - log,
    ))]
    while log < change.logs.len() {
        if matches!(change.logs[log], PublicationLog::Input) {
            return true;
        }
        log += 1;
    }
    if let Some(next) = change.new_operation {
        if change.old_operation != Some(next) {
            return true;
        }
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= change.new_queue.len(),
            !log_admits_input(change.logs),
            !operation_admits_input(change.old_operation, change.new_operation),
            forall|i: int| 0 <= i < index ==> queued_sequence_present(
                change.old_queue, #[trigger] change.new_queue[i], true),
        decreases change.new_queue.len() - index,
    ))]
    while index < change.new_queue.len() {
        let current = change.new_queue[index];
        let mut prior = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant prior <= change.old_queue.len(),
                index < change.new_queue.len(),
                current == change.new_queue[index as int],
                !log_admits_input(change.logs),
                !operation_admits_input(change.old_operation, change.new_operation),
                forall|i: int| 0 <= i < index ==> queued_sequence_present(
                    change.old_queue, #[trigger] change.new_queue[i], true),
                forall|i: int| 0 <= i < prior ==> #[trigger] change.old_queue[i] != current,
            decreases change.old_queue.len() - prior,
        ))]
        while prior < change.old_queue.len() && change.old_queue[prior] != current {
            prior += 1;
        }
        if prior == change.old_queue.len() {
            return true;
        }
        #[cfg(verus_keep_ghost)]
        proof! {
            assert(change.old_queue[prior as int] == current);
            assert(queued_sequence_present(change.old_queue, current, true));
        }
        index += 1;
    }
    match change.new_first_message {
        Some((attempt, generation)) => match change.old_first_message {
            Some((old_attempt, old_generation)) => {
                old_attempt != attempt || old_generation != generation
            }
            None => true,
        },
        None => false,
    }
}

// Rule — A dispatch-blocking policy allows only an unchanged policy with no new input.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures claimed_timeout_result(blocks, input, policy_equal, allowed),
))]
pub fn claimed_timeout_allows(blocks: bool, input: bool, policy_equal: bool) -> bool {
    !blocks || (!input && policy_equal)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SkillLog<'a> {
    pub id: &'a str,
    pub pending: bool,
}

/// Observations after the preferences, managed context and settings validators.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ClaimedAdmission<'a> {
    pub work_changed: bool,
    pub skill_admission: bool,
    pub skill: Option<&'a str>,
    pub skill_log: Option<SkillLog<'a>>,
    pub parent_status: Option<SandboxStatus>,
    pub title_changed: bool,
    pub input: bool,
    pub guard: bool,
    pub settings: bool,
    pub execution: bool,
    pub trigger: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimedAdmissionStep {
    Conflict,
    Unguarded,
    CheckParent(bool),
}

// Rule — Enforce work, skill and fence shape before deciding whether a claimed mutation needs its parent.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures claimed_admission_result(observed, step)))]
pub fn claimed_admission(observed: ClaimedAdmission<'_>) -> ClaimedAdmissionStep {
    use ClaimedAdmissionStep::*;

    if observed.skill_admission {
        if !matches!(observed.parent_status, Some(SandboxStatus::Active)) {
            return Conflict;
        }
        match (observed.skill, observed.skill_log) {
            (Some(skill), Some(log)) if log.pending && skill == log.id => {}
            _ => return Conflict,
        }
    } else if observed.work_changed {
        return Conflict;
    }
    let admission = observed.skill_admission || observed.title_changed || observed.input;
    if observed.settings
        || (observed.execution && observed.trigger)
        || ((observed.execution || observed.trigger) && (!observed.guard || !admission))
    {
        return Conflict;
    }
    if observed.guard {
        CheckParent(admission)
    } else if admission {
        Conflict
    } else {
        Unguarded
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PublicationScope<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ClaimedParent<'a> {
    pub scope: PublicationScope<'a>,
    pub status: SandboxStatus,
    pub checkpoint_capture: bool,
    pub queue_recovery: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimedParentStep {
    Conflict,
    CheckpointInProgress,
    CheckGuard,
}

// Rule — The exact parent and both backlinks precede the checkpoint refusal and the Active requirement.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures claimed_parent_result(parent, current, proposed, admission, step),
))]
pub fn claimed_parent(
    parent: Option<ClaimedParent<'_>>,
    current: PublicationScope<'_>,
    proposed: PublicationScope<'_>,
    admission: bool,
) -> ClaimedParentStep {
    use ClaimedParentStep::*;

    let Some(parent) = parent else {
        return Conflict;
    };
    if !(admission || parent.queue_recovery)
        || parent.scope.sandbox != current.sandbox
        || parent.scope.owner != current.owner
        || parent.scope.sandbox != proposed.sandbox
        || parent.scope.owner != proposed.owner
    {
        Conflict
    } else if parent.checkpoint_capture {
        CheckpointInProgress
    } else if matches!(parent.status, SandboxStatus::Active) {
        CheckGuard
    } else {
        Conflict
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrdinaryTimeoutStep {
    Accept,
    Conflict,
    Supersede,
}

// Rule — Leave an unchanged policy alone; changing it requires a terminal for its exact active turn.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures ordinary_timeout_result(equal, turn, active, proposed_active, logs, step),
))]
pub fn ordinary_timeout(
    equal: bool,
    turn: Option<u64>,
    active: Option<u64>,
    proposed_active: Option<u64>,
    logs: &[PublicationLog],
) -> OrdinaryTimeoutStep {
    use OrdinaryTimeoutStep::*;

    if equal {
        let mut index = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant index <= logs.len(), equal,
                forall|i: int| 0 <= i < index ==> !(#[trigger] logs[i] is ExternalApproval),
            decreases logs.len() - index,
        ))]
        while index < logs.len() {
            if matches!(logs[index], PublicationLog::ExternalApproval) {
                #[cfg(verus_keep_ghost)]
                proof! {
                    assert(logs[index as int] is ExternalApproval);
                }
                return Conflict;
            }
            index += 1;
        }
        return Accept;
    }
    let Some(original_turn) = turn else {
        return Conflict;
    };
    if active != Some(original_turn) || proposed_active.is_some() {
        return Conflict;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= logs.len(), !equal,
            turn == Some(original_turn), active == turn, proposed_active is None,
            forall|i: int| 0 <= i < index ==> !terminal_for(#[trigger] logs[i], original_turn),
        decreases logs.len() - index,
    ))]
    while index < logs.len() {
        if let PublicationLog::TurnEnd(sequence) = logs[index] {
            if sequence == original_turn {
                #[cfg(verus_keep_ghost)]
                proof! {
                    assert(terminal_for(logs[index as int], original_turn));
                }
                return Supersede;
            }
        }
        index += 1;
    }
    Conflict
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetainedTimeout<'a> {
    pub action: &'a str,
    pub blocks_dispatch: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeoutSettlementStep {
    Replay,
    ReadLane,
    Conflict,
}

// Rule — Only the original blocking action with a failed command can replay without comparing the original command.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    requires timeout_command_one_answer(timeout, action, failed, recorded, expected, equal),
    ensures timeout_settlement_result(timeout, action, failed, recorded, expected, equal, step),
))]
pub fn timeout_settlement<'a, T, Eq: Fn(&'a T, &'a T) -> bool>(
    timeout: Option<RetainedTimeout<'_>>,
    action: &str,
    failed: bool,
    recorded: &'a T,
    expected: &'a T,
    equal: Eq,
) -> TimeoutSettlementStep {
    use TimeoutSettlementStep::*;

    if let Some(timeout) = timeout {
        if timeout.blocks_dispatch && timeout.action == action && failed {
            return Replay;
        }
    }
    #[cfg(verus_keep_ghost)]
    proof! {
        assert(!timeout_is_replay(timeout, action, failed));
        assert(equal.requires((recorded, expected)));
    }
    if equal(recorded, expected) {
        ReadLane
    } else {
        Conflict
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PublicationPosition<'a> {
    pub status: AgentStatus,
    pub revision: u64,
    pub sequence: u64,
    pub conversation: Option<&'a str>,
    pub generation: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ClaimedPosition<'a> {
    pub current: PublicationPosition<'a>,
    pub next: PublicationPosition<'a>,
    pub log_tail: u64,
    pub expected_revision: u64,
    pub expected_sequence: u64,
    pub count: Option<u64>,
    pub timestamp: Option<u64>,
    pub generation: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimedPositionStep {
    SequenceConflict,
    Conflict,
    CheckAgent,
}

// Rule — Report the original tail and count failures before revision overflow, then sequence overflow before snapshot mismatch.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures claimed_position_result(position, step)))]
pub fn claimed_position(position: ClaimedPosition<'_>) -> ClaimedPositionStep {
    use ClaimedPositionStep::*;

    if position.log_tail != position.current.sequence {
        return SequenceConflict;
    }
    let Some(count) = position.count else {
        return SequenceConflict;
    };
    let Some(revision) = position.expected_revision.checked_add(1) else {
        return Conflict;
    };
    let Some(sequence) = position.expected_sequence.checked_add(count) else {
        return SequenceConflict;
    };
    let same_conversation = match (position.current.conversation, position.next.conversation) {
        (Some(current), Some(next)) => current == next,
        (None, None) => true,
        _ => false,
    };
    if position.timestamp.is_none()
        || position.generation == 0
        || count == 0
        || !position.current.status.is_live()
        || !position.next.status.is_live()
        || position.current.revision != position.expected_revision
        || position.next.revision != revision
        || position.current.sequence != position.expected_sequence
        || position.next.sequence != sequence
        || !same_conversation
        || position.current.generation != Some(position.generation)
        || position.next.generation != Some(position.generation)
    {
        Conflict
    } else {
        CheckAgent
    }
}

// Rule — Require both records and compare their complete content.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    requires publication_record_one_answer(expected, proposed, equal),
    ensures publication_record_matches_result(expected, proposed, equal, matches),
))]
pub fn publication_record_matches<'a, T, Eq: Fn(&'a T, &'a T) -> bool>(
    expected: Option<&'a T>,
    proposed: Option<&'a T>,
    equal: Eq,
) -> bool {
    match (expected, proposed) {
        (Some(expected_value), Some(proposed_value)) => {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(equal.requires((expected_value, proposed_value)));
            }
            equal(expected_value, proposed_value)
        }
        _ => false,
    }
}

// Rule — The expected external approval events must be present with every payload in their original order.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    requires approval_answers(expected, recorded, equal),
    ensures approval_publication_result(expected, recorded, equal, matches),
))]
pub fn approval_publication_matches<'a, T, Eq: Fn(&'a T, &'a T) -> bool>(
    expected: &'a [&'a T],
    recorded: &'a [&'a T],
    equal: Eq,
) -> bool {
    if expected.len() != recorded.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= expected.len(),
            recorded.len() == expected.len(),
            approval_answers(expected, recorded, equal),
            approval_prefix(expected, recorded, equal, index as int),
        decreases expected.len() - index,
    ))]
    while index < expected.len() {
        let old = expected[index];
        let new = recorded[index];
        #[cfg(verus_keep_ghost)]
        proof! {
            assert(equal.requires((expected[index as int], recorded[index as int])));
        }
        if !equal(old, new) {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(!equal.ensures((expected[index as int], recorded[index as int]), true));
            }
            return false;
        }
        index += 1;
    }
    true
}

// Rule — The first undelivered entry in the ordered queue owns recovery.
#[cfg_attr(verus_keep_ghost, verus_spec(sequence =>
    ensures claimed_queue_head_result(queue, sequence),
))]
pub fn claimed_queue_head(queue: &[Option<u64>]) -> Option<u64> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= queue.len(),
            forall|i: int| 0 <= i < index ==> (#[trigger] queue[i] is None),
        decreases queue.len() - index,
    ))]
    while index < queue.len() {
        if let Some(sequence) = queue[index] {
            return Some(sequence);
        }
        index += 1;
    }
    None
}

// Rule — Accept recovery only for the complete reconstructed Agent and its single expected log.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    requires claimed_queue_answers(expected, proposed, log, observed, same_agent, same_log),
    ensures claimed_queue_postimage_result(expected, proposed, log, observed, same_agent, same_log, matches),
))]
pub fn claimed_queue_postimage<'a, A, L, AgentEq, LogEq>(
    expected: &'a A,
    proposed: &'a A,
    log: &'a L,
    observed: &'a [L],
    same_agent: AgentEq,
    same_log: LogEq,
) -> bool
where
    AgentEq: Fn(&'a A, &'a A) -> bool,
    LogEq: Fn(&'a L, &'a L) -> bool,
{
    if !same_agent(expected, proposed) || observed.len() != 1 {
        return false;
    }
    #[cfg(verus_keep_ghost)]
    proof! {
        assert(same_log.requires((log, &observed[0int])));
    }
    same_log(log, &observed[0])
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ContextOperation {
    pub refresh: bool,
    pub dispatch_fenced: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ContextCommand<'a> {
    pub agent: &'a str,
    pub terminal: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimedContextStep {
    Bind,
    ReadCommands,
    Conflict,
}

// Rule — A guarded context refresh requires a roster with no live command of this Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures claimed_context_result(guard, operation, agent, commands, step),
))]
pub fn claimed_context(
    guard: bool,
    operation: Option<ContextOperation>,
    agent: &str,
    commands: Option<&[ContextCommand<'_>]>,
) -> ClaimedContextStep {
    use ClaimedContextStep::*;

    if !guard || !matches!(operation, Some(op) if op.refresh && op.dispatch_fenced) {
        return Bind;
    }
    let Some(rows) = commands else {
        return ReadCommands;
    };
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows.len(), commands == Some(rows),
            guarded_context_refresh(guard, operation),
            forall|i: int| 0 <= i < index ==> !blocks_context(#[trigger] rows[i], agent),
        decreases rows.len() - index,
    ))]
    while index < rows.len() {
        let command = rows[index];
        if command.agent == agent && !command.terminal {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(context_has_blocker(rows, agent)) by {
                    assert(blocks_context(rows[index as int], agent));
                }
            }
            return Conflict;
        }
        index += 1;
    }
    Bind
}
