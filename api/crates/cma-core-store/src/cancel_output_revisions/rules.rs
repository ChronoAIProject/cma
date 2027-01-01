//! Decide which earlier revisions a user control may still name after new output of its turn.

use cma_sandbox_domain::status::AgentStatus;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The identity fields of one stored proof.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ProofIdentity<'a> {
    pub created_at: Option<&'a str>,
    pub generation: Option<u64>,
    pub through: Option<u64>,
}

/// The first revision and the turn of one stored proof.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StoredRange {
    pub from: Option<u64>,
    pub turn: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeliveryStage {
    DispatchFenced,
    WriteConfirmed,
    Other,
}

/// The retained operation that the first output of a turn may confirm.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RetainedOperation {
    pub sequence: u64,
    pub turn: u64,
    pub generation: u64,
    pub message: bool,
    pub stage: DeliveryStage,
}

/// The token counters of one turn.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct TurnTokens {
    pub sequence: u64,
    pub input: u64,
    pub output: u64,
}

/// The cumulative token counters of one conversation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct UsageCounters {
    pub input: u64,
    pub output: u64,
    pub turn: Option<TurnTokens>,
}

/// The checkpoint that a usage report follows.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PriorUsage<'a, T> {
    pub counters: UsageCounters,
    pub stored: &'a T,
}

/// The Agent that output alone would leave, beside the published Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RebuiltAgent<'a, T> {
    pub rebuilt: &'a T,
    pub published: &'a T,
}

/// A lone usage event, beside the event that the change of the counters gives.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct UsageReport<'a, T> {
    pub derived: Option<&'a T>,
    pub reported: &'a T,
}

/// What a known runtime mode belongs to.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ModeScope<'a, T> {
    pub generation: Option<u64>,
    pub conversation: Option<&'a str>,
    pub settings: &'a T,
}

/// One conversation event by its own name; `Unlisted` stands for every other one.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputEvent<'a> {
    /// The digest of the reported runtime mode.
    ModeChanged(&'a str),
    UsageUpdated,
    /// The byte length of the added text.
    AgentMessageDelta(usize),
    ToolCallStarted,
    ToolCallUpdated,
    ToolOutputReported,
    ToolExitCodeReported,
    AgentMessage,
    TurnStarted,
    OwnerMessage,
    TurnCompleted,
    TurnInterrupted,
    StatusChanged,
    OperationDeliveryChanged,
    FirstMessageChanged,
    Usage,
    Unlisted,
}

/// One published event, as far as it can move or end a presented range.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresentedEvent<'a> {
    Message,
    Text {
        empty: bool,
    },
    Usage,
    Tool,
    /// The digest of the reported runtime mode.
    Mode(&'a str),
    Boundary,
    Other,
}

/// Whether one batch continues the presented range, and the mode known after it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct PresentedRun<'a> {
    pub extends: bool,
    pub mode: Option<&'a str>,
}

/// The start and the fences of the presented range to store.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PresentedAnchor {
    pub from: u64,
    pub generation: u64,
    pub fence: u64,
}

/// The text range in its stored number type.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextRange {
    pub from: i64,
    pub through: i64,
    pub turn: i64,
    pub generation: i64,
}

/// The stored Agent that a withdrawal of a queued command changes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct WithdrawalState {
    pub replay: bool,
    /// The first revision that presented progress bridges now.
    pub floor: Option<u64>,
    pub turn: Option<u64>,
    pub revision: u64,
    pub fence: Option<u64>,
    pub generation: Option<u64>,
}

/// The new range that starts after a withdrawal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WithdrawalAnchor {
    pub revision: i64,
    pub fence: i64,
    pub turn: i64,
    pub generation: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Withdrawal {
    Fence,
    FenceAndPresentation,
    Restart(WithdrawalAnchor),
    Refused,
}

/// The claimed Interrupt as its worker prepared it on an earlier Agent revision.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ClaimedInterrupt {
    pub claimed: bool,
    pub guarded: bool,
    pub expected_revision: u64,
    pub expected_last_seq: u64,
    pub revision: u64,
    pub last_seq: u64,
    pub reported: Option<u64>,
    pub interrupts: bool,
    pub sequence: u64,
}

/// The Agent row that this transaction holds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct CurrentProgress {
    pub status: AgentStatus,
    pub revision: u64,
    pub last_seq: u64,
    pub text_floor: Option<u64>,
    pub progress_floor: Option<u64>,
}

/// The place of the Interrupt after the proved progress.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InterruptPosition {
    pub sequence: u64,
    pub revision: u64,
}

// Rule — A stored proof counts only for the same Agent creation, runtime generation and exact revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures output_proof_current_rule(stored, created_at, generation, revision, result)))]
pub fn proof_is_current(
    stored: ProofIdentity<'_>,
    created_at: &str,
    generation: Option<u64>,
    revision: u64,
) -> bool {
    match (stored.created_at, stored.generation, generation) {
        (Some(created), Some(bound), Some(current)) => {
            created == created_at && bound == current && stored.through == Some(revision)
        }
        _ => false,
    }
}

// Rule — Added text bridges only earlier revisions of the active turn.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures output_text_floor_rule(active_turn, turn, stored, revision, result)))]
pub fn text_floor(
    active_turn: Option<u64>,
    turn: u64,
    stored: StoredRange,
    revision: u64,
) -> Option<u64> {
    match stored.from {
        Some(first)
            if active_turn == Some(turn)
                && stored.turn == Some(turn)
                && first >= 1
                && first < revision =>
        {
            Some(first)
        }
        _ => None,
    }
}

// Rule — Presented progress bridges the active turn up to its own revision, only under the same admission fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures output_progress_floor_rule(active_turn, turn, stored, revision, stored_fence, fence, result)))]
pub fn progress_floor(
    active_turn: Option<u64>,
    turn: u64,
    stored: StoredRange,
    revision: u64,
    stored_fence: Option<u64>,
    fence: Option<u64>,
) -> Option<u64> {
    match (stored.from, stored_fence, fence) {
        (Some(first), Some(bound), Some(current))
            if active_turn == Some(turn)
                && stored.turn == Some(turn)
                && first >= 1
                && first <= revision
                && bound == current =>
        {
            Some(first)
        }
        _ => None,
    }
}

// Rule — Output is proved only for a nonempty batch that raises the revision by one and the sequence by its length.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures output_batch_rule(entries, revision, next_revision, last_seq, next_last_seq, result)))]
pub fn consecutive_batch(
    entries: usize,
    revision: u64,
    next_revision: u64,
    last_seq: u64,
    next_last_seq: u64,
) -> bool {
    entries > 0
        && revision.checked_add(1) == Some(next_revision)
        && last_seq.checked_add(entries as u64) == Some(next_last_seq)
}

// Rule — The first output confirms only the fenced or written message of the active turn and runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures output_execution_rule(operation, reported, active_turn, generation, result)))]
pub fn confirms_execution(
    operation: RetainedOperation,
    reported: u64,
    active_turn: Option<u64>,
    generation: Option<u64>,
) -> bool {
    operation.sequence == reported
        && operation.message
        && active_turn == Some(operation.turn)
        && generation == Some(operation.generation)
        && matches!(
            operation.stage,
            DeliveryStage::DispatchFenced | DeliveryStage::WriteConfirmed
        )
}

// Rule — A stored count is the same number, and nothing when it is absent or negative.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures output_stored_count_rule(value, result)))]
pub fn stored_count(value: Option<i64>) -> Option<u64> {
    match value {
        Some(value) if value >= 0 => Some(value as u64),
        _ => None,
    }
}

// Rule — Output alone changed the Agent only when the rebuilt Agent is the published one, and a lone usage event is the one its counters give.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires
        forall |left: &'a A, right: &'a A| #[trigger] same_agent.requires((left, right)),
        forall |left: &'a E, right: &'a E| #[trigger] same_event.requires((left, right)),
        forall |left: &'a A, right: &'a A, yes: bool| !(#[trigger] same_agent.ensures((left, right), yes) && same_agent.ensures((left, right), !yes)),
        forall |left: &'a E, right: &'a E, yes: bool| !(#[trigger] same_event.ensures((left, right), yes) && same_event.ensures((left, right), !yes)),
    ensures output_only_rule(agent, usage, same_agent, same_event, result),
))]
pub fn output_only<'a, A, E, F, G>(
    agent: &RebuiltAgent<'a, A>,
    usage: Option<UsageReport<'a, E>>,
    same_agent: F,
    same_event: G,
) -> bool
where
    F: Copy + Fn(&'a A, &'a A) -> bool,
    G: Copy + Fn(&'a E, &'a E) -> bool,
{
    let kept = same_agent(agent.rebuilt, agent.published);
    let explained = match usage {
        None => true,
        Some(report) => match report.derived {
            Some(derived) => same_event(derived, report.reported),
            None => false,
        },
    };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(output_usage_explained(usage, same_event, explained)); }
    kept && explained
}

// Rule — A usage report counts only for the active turn and conversation, when it is new and no counter falls.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires forall |left: &'a T, right: &'a T| #[trigger] equal.requires((left, right)),
        forall |left: &'a T, right: &'a T, yes: bool| !(#[trigger] equal.ensures((left, right), yes) && equal.ensures((left, right), !yes)),
    ensures output_usage_rule(usage, usage_conversation, previous, active_turn, conversation, equal, result),
))]
pub fn usage_advances<'a, T, F: Copy + Fn(&'a T, &'a T) -> bool>(
    usage: &PriorUsage<'a, T>,
    usage_conversation: &str,
    previous: Option<PriorUsage<'a, T>>,
    active_turn: Option<u64>,
    conversation: Option<&str>,
    equal: F,
) -> bool {
    let unchanged = match &previous {
        Some(old) => equal(old.stored, usage.stored),
        None => false,
    };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(output_usage_unchanged(previous, usage.stored, equal, unchanged)); }
    let usage = usage.counters;
    let (Some(turn), Some(conversation)) = (usage.turn, conversation) else {
        return false;
    };
    if active_turn != Some(turn.sequence) || conversation != usage_conversation {
        return false;
    }
    match previous {
        None => true,
        Some(old) => {
            let old = old.counters;
            let turn_falls = match old.turn {
                Some(earlier) => {
                    earlier.sequence == turn.sequence
                        && (earlier.input > turn.input || earlier.output > turn.output)
                }
                None => false,
            };
            !unchanged && old.input <= usage.input && old.output <= usage.output && !turn_falls
        }
    }
}

// Rule — A known mode survives only in the same runtime generation, conversation and settings.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires forall |left: &'a T, right: &'a T| #[trigger] equal.requires((left, right)),
        forall |left: &'a T, right: &'a T, yes: bool| !(#[trigger] equal.ensures((left, right), yes) && equal.ensures((left, right), !yes)),
    ensures output_prior_mode_rule(stored, before, after, equal, result),
))]
pub fn prior_mode<'a, T, F: Copy + Fn(&'a T, &'a T) -> bool>(
    stored: Option<&'a str>,
    before: &ModeScope<'a, T>,
    after: &ModeScope<'a, T>,
    equal: F,
) -> Option<&'a str> {
    let same_settings = equal(before.settings, after.settings);
    let same_conversation = match (before.conversation, after.conversation) {
        (Some(before), Some(after)) => before == after,
        (None, None) => true,
        _ => false,
    };
    match (before.generation, after.generation) {
        (Some(before), Some(after)) if before == after && same_conversation && same_settings => {
            stored
        }
        _ => None,
    }
}

// Rule — Tool output and nonempty text continue a range, a turn or delivery event ends it, and an unlisted event also forgets the mode.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures output_event_rule(event, result)))]
pub fn presented_event<'a>(event: OutputEvent<'a>) -> PresentedEvent<'a> {
    match event {
        OutputEvent::ModeChanged(mode) => PresentedEvent::Mode(mode),
        OutputEvent::UsageUpdated => PresentedEvent::Usage,
        OutputEvent::AgentMessageDelta(bytes) => PresentedEvent::Text { empty: bytes == 0 },
        OutputEvent::ToolCallStarted
        | OutputEvent::ToolCallUpdated
        | OutputEvent::ToolOutputReported
        | OutputEvent::ToolExitCodeReported => PresentedEvent::Tool,
        OutputEvent::AgentMessage => PresentedEvent::Message,
        OutputEvent::TurnStarted
        | OutputEvent::OwnerMessage
        | OutputEvent::TurnCompleted
        | OutputEvent::TurnInterrupted
        | OutputEvent::StatusChanged
        | OutputEvent::OperationDeliveryChanged
        | OutputEvent::FirstMessageChanged
        | OutputEvent::Usage => PresentedEvent::Boundary,
        OutputEvent::Unlisted => PresentedEvent::Other,
    }
}

// Rule — A flushed message ahead of other output is skipped only when no text follows it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures output_flushed_message_rule(events@, result)))]
pub fn flushed_message(events: &[PresentedEvent<'_>]) -> bool {
    if events.len() < 2 || !matches!(events[0], PresentedEvent::Message) {
        return false;
    }
    let mut index = 1;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            1 <= index <= events.len(),
            forall |i: int| 1 <= i < index ==> !(#[trigger] events@[i] is Text),
        decreases events.len() - index
    ))]
    while index < events.len() {
        if matches!(events[index], PresentedEvent::Text { .. }) {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Only tool output, added text, a lone usage report and the known mode continue a presented range.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures output_presented_run_rule(prior, same_state, events@, result)))]
pub fn presented_run<'a>(
    prior: Option<&'a str>,
    same_state: bool,
    events: &[PresentedEvent<'a>],
) -> PresentedRun<'a> {
    let first = if flushed_message(events) { 1 } else { 0 };
    let mut run = PresentedRun {
        extends: same_state,
        mode: prior,
    };
    let mut index = first;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            first <= index <= events.len(),
            first == output_run_start(events@),
            output_run_view(run) == output_run_after(prior, same_state, events@, index as int),
        decreases events.len() - index
    ))]
    while index < events.len() {
        match events[index] {
            PresentedEvent::Tool | PresentedEvent::Text { empty: false } => {}
            PresentedEvent::Usage if events.len() == 1 => {}
            PresentedEvent::Mode(reported) => {
                let known = match run.mode {
                    Some(mode) => mode == reported,
                    None => false,
                };
                run.extends = run.extends && known;
                run.mode = Some(reported);
            }
            PresentedEvent::Message | PresentedEvent::Usage | PresentedEvent::Boundary => {
                run.extends = false;
            }
            _ => {
                run.extends = false;
                run.mode = None;
            }
        }
        index += 1;
    }
    run
}

// Rule — A continued range keeps its start and every other range starts at this revision; without a turn and a mode nothing is stored.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures output_presented_anchor_rule(run, turn, floor, revision, generation, fence, result)))]
pub fn presented_anchor(
    run: PresentedRun<'_>,
    turn: Option<u64>,
    floor: Option<u64>,
    revision: u64,
    generation: Option<u64>,
    fence: Option<u64>,
) -> Option<PresentedAnchor> {
    let (Some(generation), Some(fence)) = (generation, fence) else {
        return None;
    };
    if turn.is_none() && run.mode.is_none() {
        return None;
    }
    let from = match (turn, floor) {
        (Some(_), Some(first)) if run.extends => first,
        _ => revision,
    };
    Some(PresentedAnchor {
        from,
        generation,
        fence,
    })
}

// Rule — The text range grows only when the batch added nothing but nonempty text.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures output_text_only_rule(same_state, events@, result)))]
pub fn text_only(same_state: bool, events: &[PresentedEvent<'_>]) -> bool {
    if !same_state {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= events.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] events@[i] == (PresentedEvent::Text { empty: false }),
        decreases events.len() - index
    ))]
    while index < events.len() {
        if !matches!(events[index], PresentedEvent::Text { empty: false }) {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — A stored number keeps its exact value or is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures output_stored_number_rule(value, result)))]
pub fn stored_number(value: u64) -> Option<i64> {
    if value <= 0x7fff_ffff_ffff_ffff {
        Some(value as i64)
    } else {
        None
    }
}

// Rule — A text range names the active turn and runtime, and runs from its retained start to this revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures output_text_range_rule(floor, revision, next_revision, turn, generation, result)))]
pub fn text_range(
    floor: Option<u64>,
    revision: u64,
    next_revision: u64,
    turn: Option<u64>,
    generation: Option<u64>,
) -> Option<TextRange> {
    let (Some(turn), Some(generation)) = (turn, generation) else {
        return None;
    };
    let first = match floor {
        Some(first) => first,
        None => revision,
    };
    match (
        stored_number(first),
        stored_number(next_revision),
        stored_number(turn),
        stored_number(generation),
    ) {
        (Some(from), Some(through), Some(turn), Some(generation)) => Some(TextRange {
            from,
            through,
            turn,
            generation,
        }),
        _ => None,
    }
}

// Rule — The first withdrawal in a turn starts a new range at the next revision and fence; a replay moves only the fences.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures output_withdrawal_rule(state, result)))]
pub fn withdrawal(state: WithdrawalState) -> Withdrawal {
    let Some(turn) = state.turn else {
        return Withdrawal::Fence;
    };
    if state.replay {
        return if state.floor.is_some() {
            Withdrawal::FenceAndPresentation
        } else {
            Withdrawal::Fence
        };
    }
    let (Some(fence), Some(generation)) = (state.fence, state.generation) else {
        return Withdrawal::Refused;
    };
    match (
        stored_number(state.revision),
        stored_number(fence),
        stored_number(turn),
        stored_number(generation),
    ) {
        (Some(revision), Some(fence), Some(turn), Some(generation))
            if revision < i64::MAX && fence < i64::MAX =>
        {
            Withdrawal::Restart(WithdrawalAnchor {
                revision: revision + 1,
                fence: fence + 1,
                turn,
                generation,
            })
        }
        _ => Withdrawal::Refused,
    }
}

// Rule — A claimed Interrupt may follow only proved progress since its own revision, and takes the next sequence and revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures output_interrupt_rule(request, current, result)))]
pub fn interrupt_position(
    request: ClaimedInterrupt,
    current: CurrentProgress,
) -> Option<InterruptPosition> {
    let first = match (current.text_floor, current.progress_floor) {
        (Some(text), Some(progress)) => {
            if text < progress {
                text
            } else {
                progress
            }
        }
        (Some(text), None) => text,
        (None, Some(progress)) => progress,
        (None, None) => return None,
    };
    if !request.claimed
        || !request.guarded
        || !matches!(current.status, AgentStatus::Working)
        || request.expected_revision >= current.revision
        || request.expected_last_seq >= current.last_seq
        || request.expected_revision < first
        || !request.interrupts
        || request.reported != Some(request.sequence)
        || request.last_seq != request.sequence
        || request.expected_last_seq.checked_add(1) != Some(request.sequence)
        || request.expected_revision.checked_add(1) != Some(request.revision)
    {
        return None;
    }
    match (
        current.last_seq.checked_add(1),
        current.revision.checked_add(1),
    ) {
        (Some(sequence), Some(revision)) => Some(InterruptPosition { sequence, revision }),
        _ => None,
    }
}

// Rule — The Interrupt takes over newer usage only when that progress is presented since its own revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures output_interrupt_usage_rule(progressed, progress_floor, expected_revision, result)))]
pub fn takes_usage(progressed: bool, progress_floor: Option<u64>, expected_revision: u64) -> bool {
    match progress_floor {
        Some(first) => progressed && first <= expected_revision,
        None => false,
    }
}

// Rule — The moved Interrupt is accepted only when the current Agent with its own four fields is the Agent it prepared.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires forall |left: &'a T, right: &'a T| #[trigger] equal.requires((left, right)),
        forall |left: &'a T, right: &'a T, yes: bool| !(#[trigger] equal.ensures((left, right), yes) && equal.ensures((left, right), !yes)),
    ensures output_interrupt_alone_rule(agent, equal, result),
))]
pub fn interrupt_alone<'a, T, F: Copy + Fn(&'a T, &'a T) -> bool>(
    agent: &RebuiltAgent<'a, T>,
    equal: F,
) -> bool {
    equal(agent.rebuilt, agent.published)
}
