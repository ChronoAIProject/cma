//! Turn control decisions after admission, including recovery of a guarded Cancel.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("turn_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimWindow {
    Expired,
    QueueDeadline,
    LeaseDeadline,
}

// Rule — Compare both clock samples to the original deadline. Equality spends the window.
#[cfg_attr(verus_keep_ghost, verus_spec(window =>
    ensures turn_claim_window_result(now, lease_end, deadline, window),
))]
pub fn turn_claim_window(
    now: Option<u64>,
    lease_end: Option<u64>,
    deadline: Option<u64>,
) -> ClaimWindow {
    if let Some(limit) = deadline {
        if let Some(start) = now {
            if start >= limit {
                return ClaimWindow::Expired;
            }
        }
        if let Some(end) = lease_end {
            if end >= limit {
                return ClaimWindow::QueueDeadline;
            }
        }
    }
    ClaimWindow::LeaseDeadline
}

/// Provenance recorded on the control. The command and response have separate IDs.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ControlBinding<'a> {
    pub command: &'a str,
    pub response_command: &'a str,
    pub response: &'a str,
    pub turn: u64,
}

/// An owner ID is scoped by the kind of resource owner.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum TurnOwner<'a> {
    Person(&'a str),
    Organization(&'a str),
}

/// The control's envelope and its optional dispatch.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ControlRecord<'a> {
    pub command: &'a str,
    pub agent: &'a str,
    pub owner: TurnOwner<'a>,
    pub response: Option<&'a str>,
    pub target: Option<u64>,
    pub dispatched_turn: Option<u64>,
}

/// The original message as read from the command ledger.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SourceRecord<'a> {
    pub command: &'a str,
    pub agent: &'a str,
    pub owner: TurnOwner<'a>,
    pub response: Option<&'a str>,
    pub message: bool,
    pub dispatched_turn: Option<u64>,
}

// Rule — Only a control attached to its own source message can replay, even after completion.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures turn_binding_result(binding, control, source, valid),
))]
pub fn turn_binding_matches(
    binding: ControlBinding<'_>,
    control: ControlRecord<'_>,
    source: SourceRecord<'_>,
) -> bool {
    if binding.command != control.command
        || binding.response_command.is_empty()
        || binding.response_command == control.command
        || control.response.is_some()
        || control.target != Some(binding.turn)
        || (control.dispatched_turn.is_some() && control.dispatched_turn != control.target)
    {
        return false;
    }
    let same_owner = match (control.owner, source.owner) {
        (TurnOwner::Person(a), TurnOwner::Person(b))
        | (TurnOwner::Organization(a), TurnOwner::Organization(b)) => a == b,
        _ => false,
    };
    same_owner
        && source.message
        && source.command == binding.response_command
        && source.agent == control.agent
        && source.response == Some(binding.response)
        && source.dispatched_turn == control.target
}

/// The dispatch identity pinned by the conversation transaction.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct TurnDispatch<'a> {
    pub agent: &'a str,
    pub conversation: &'a str,
    pub generation: u64,
    pub turn: u64,
    pub operation: u64,
}

/// The operation present in the fresh Agent snapshot.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ObservedOperation {
    pub sequence: u64,
    pub turn: u64,
    pub generation: u64,
    pub dispatch_fenced: bool,
}

/// Current state observed immediately before writing to the conversation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct TurnSnapshot<'a> {
    pub agent: &'a str,
    pub conversation: Option<&'a str>,
    pub generation: Option<u64>,
    pub turn: Option<u64>,
    pub stop_requested: bool,
    pub agent_live: bool,
    pub capturing: bool,
    pub parent_active: bool,
    pub operation: Option<ObservedOperation>,
}

// Rule — Only the original fenced operation on the live conversation may use the input guard.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures turn_send_result(dispatch, current, allowed),
))]
pub fn turn_send_allowed(dispatch: TurnDispatch<'_>, current: TurnSnapshot<'_>) -> bool {
    if current.agent != dispatch.agent
        || current.conversation != Some(dispatch.conversation)
        || current.generation != Some(dispatch.generation)
        || current.turn != Some(dispatch.turn)
        || current.stop_requested
        || !current.agent_live
        || current.capturing
        || !current.parent_active
    {
        return false;
    }
    match current.operation {
        Some(operation) => {
            operation.sequence == dispatch.operation
                && operation.turn == dispatch.turn
                && operation.generation == dispatch.generation
                && operation.dispatch_fenced
        }
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindDecision {
    Corrupt,
    Conflict,
    WrongGeneration,
    WrongTurn,
    Bind,
}

/// Evidence for a proposed control operation, before writing the dispatch.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ProposedBind<'a> {
    pub last_sequence: u64,
    pub mutation_generation: u64,
    pub appended_at: &'a str,
    pub current_turn: Option<u64>,
    pub next_turn: Option<u64>,
    pub target: Option<u64>,
    pub operation: ObservedOperation,
    pub fenced_at: &'a str,
    pub starts_turn: bool,
}

// Rule — Preserve sequence overflow, generation and target refusal order before binding a control.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_bind_result(proposed, step),
))]
pub fn turn_bind(proposed: ProposedBind<'_>) -> BindDecision {
    let Some(sequence) = proposed.last_sequence.checked_add(1) else {
        return BindDecision::Corrupt;
    };
    let operation = proposed.operation;
    if sequence != operation.sequence {
        return BindDecision::Conflict;
    }
    if proposed.mutation_generation != operation.generation {
        return BindDecision::WrongGeneration;
    }
    if !operation.dispatch_fenced
        || proposed.appended_at != proposed.fenced_at
        || proposed.next_turn != Some(operation.turn)
    {
        return BindDecision::Conflict;
    }
    if proposed.target != Some(operation.turn) || proposed.current_turn != proposed.target {
        return BindDecision::WrongTurn;
    }
    if proposed.starts_turn {
        return BindDecision::Conflict;
    }
    BindDecision::Bind
}

/// A command claim, independent of the receiver's ownership token.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct TurnClaim<'a> {
    pub agent: &'a str,
    pub command: &'a str,
    pub holder: &'a str,
    pub fence: u64,
}

/// Result of the attempted input, before the worker consults durable state.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum TurnAttempt<C> {
    Finished,
    Retry,
    RetryAttachment,
    Reject(C),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnSettlement<C> {
    Corrupt,
    Terminal,
    Reconcile,
    ReadClock,
    Superseded,
    StaleClaim,
    Wait,
    RejectUnclaimed(C),
    RejectClaimed(C),
    TimeoutUnclaimed,
    TimeoutClaimed,
    Release,
    ReleaseForAttachment,
}

/// Clock samples from the existing command scheduler.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct TurnClock {
    pub now: Option<u64>,
    pub deadline: Option<u64>,
}

/// Readback after an input attempt. An inline prediction has no persisted claim.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct TurnReadback<'a> {
    pub same_receipt: bool,
    pub expected_key: &'a str,
    pub key: &'a str,
    pub expected_turn: Option<u64>,
    pub turn: Option<u64>,
    pub terminal: bool,
    pub dispatch: Option<u64>,
    pub claim: Option<TurnClaim<'a>>,
    pub lease: Option<(TurnClaim<'a>, Option<u64>)>,
    pub clock: Option<TurnClock>,
    pub unchanged_record: bool,
    pub queued: bool,
    pub interrupt: bool,
}

// Rule — A retained dispatch permits reconciliation only. A stale worker may never release a successor.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_settlement_result(read, attempt, step),
))]
pub fn turn_settlement<C: Copy>(
    read: TurnReadback<'_>,
    attempt: TurnAttempt<C>,
) -> TurnSettlement<C> {
    if !read.same_receipt || read.expected_key != read.key || read.expected_turn != read.turn {
        return TurnSettlement::Corrupt;
    }
    if read.terminal {
        return TurnSettlement::Terminal;
    }
    if read.dispatch.is_some() {
        return TurnSettlement::Reconcile;
    }
    let Some(clock) = read.clock else {
        return TurnSettlement::ReadClock;
    };
    let expired = matches!((clock.now, clock.deadline), (Some(now), Some(limit)) if now >= limit);
    let Some(claim) = read.claim else {
        if !read.unchanged_record {
            return TurnSettlement::Superseded;
        }
        if expired {
            return TurnSettlement::TimeoutUnclaimed;
        }
        return match attempt {
            TurnAttempt::Reject(code) => TurnSettlement::RejectUnclaimed(code),
            TurnAttempt::Finished => TurnSettlement::Corrupt,
            TurnAttempt::Retry | TurnAttempt::RetryAttachment => TurnSettlement::Wait,
        };
    };
    let Some((held, until)) = read.lease else {
        return TurnSettlement::StaleClaim;
    };
    if claim.agent != held.agent
        || claim.command != held.command
        || claim.holder != held.holder
        || claim.fence != held.fence
    {
        return TurnSettlement::StaleClaim;
    }
    if !matches!((clock.now, until), (Some(now), Some(end)) if now < end) {
        return if read.interrupt && expired && read.queued {
            TurnSettlement::TimeoutUnclaimed
        } else {
            TurnSettlement::StaleClaim
        };
    }
    match attempt {
        TurnAttempt::Finished => TurnSettlement::Corrupt,
        TurnAttempt::Reject(code) => TurnSettlement::RejectClaimed(code),
        TurnAttempt::Retry if expired => TurnSettlement::TimeoutClaimed,
        TurnAttempt::RetryAttachment if expired => TurnSettlement::TimeoutClaimed,
        TurnAttempt::Retry => TurnSettlement::Release,
        TurnAttempt::RetryAttachment => TurnSettlement::ReleaseForAttachment,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Renewal {
    Invalid,
    Corrupt,
    Extend(u64),
}

// Rule — After custody is checked, a shorter renewal loses before revision overflow.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_renewal_result(retained, requested, revision, step),
))]
pub fn turn_renewal(retained: Option<u64>, requested: Option<u64>, revision: u64) -> Renewal {
    let shorter = match (retained, requested) {
        (Some(old), Some(new)) => new < old,
        (Some(_), None) => true,
        _ => false,
    };
    if shorter {
        return Renewal::Invalid;
    }
    match revision.checked_add(1) {
        Some(next) => Renewal::Extend(next),
        None => Renewal::Corrupt,
    }
}

/// A claim selected by the store, after queue ordering and readiness checks.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SelectedCommand<'a> {
    pub id: &'a str,
    pub revision: u64,
}

// Rule — An observed claim may take only the same selected command and revision.
#[cfg_attr(verus_keep_ghost, verus_spec(allow =>
    ensures turn_selection_result(observed, selected, allow),
))]
pub fn turn_selection(
    observed: Option<SelectedCommand<'_>>,
    selected: SelectedCommand<'_>,
) -> bool {
    match observed {
        Some(prior) => prior.id == selected.id && prior.revision == selected.revision,
        None => true,
    }
}

/// Authority and immutable receipt fields returned by the claim write.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ClaimedTurn<'a> {
    pub agent: &'a str,
    pub holder: &'a str,
    pub key: &'a str,
    pub turn: Option<u64>,
    pub revision: u64,
    pub dispatched: bool,
    pub lease_until: Option<u64>,
}

/// Receipt expected from the discovered command and worker.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ExpectedClaim<'a> {
    pub agent: &'a str,
    pub holder: &'a str,
    pub key: &'a str,
    pub turn: Option<u64>,
    pub revision: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimReceipt {
    Corrupt,
    SettleTimeout,
    ReadClock,
    Stale,
    Drive,
}

// Rule — Drive only a new exact claim, checking its receipt before expiry and expiry before live custody.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_claim_receipt_result(expected, observed, same_receipt, clock, step),
))]
pub fn turn_claim_receipt(
    expected: ExpectedClaim<'_>,
    observed: ClaimedTurn<'_>,
    same_receipt: bool,
    clock: Option<TurnClock>,
) -> ClaimReceipt {
    if !same_receipt
        || expected.agent != observed.agent
        || expected.holder != observed.holder
        || expected.key != observed.key
        || expected.turn != observed.turn
        || expected.revision.checked_add(1) != Some(observed.revision)
        || observed.dispatched
    {
        return ClaimReceipt::Corrupt;
    }
    let Some(clock) = clock else {
        return ClaimReceipt::ReadClock;
    };
    if matches!((clock.now, clock.deadline), (Some(at), Some(end)) if at >= end) {
        return ClaimReceipt::SettleTimeout;
    }
    if matches!((clock.now, observed.lease_until), (Some(at), Some(end)) if at < end) {
        ClaimReceipt::Drive
    } else {
        ClaimReceipt::Stale
    }
}

/// The worker asks only for observations that the preceding step authorized.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum InlineObservation {
    NoLaneRead,
    NoLane,
    Lane,
    PlanRefused,
    Planned,
    Busy,
    Claimed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InlineStep {
    ClaimStored,
    ReadLane,
    Plan,
    Predict,
    Wait,
    Execute,
}

// Rule — Only an authorized Interrupt with its original deadline can predict an inline claim.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_inline_result(interrupt, authority, expires_at, deadline, observed, step),
))]
pub fn turn_inline(
    interrupt: bool,
    authority: bool,
    expires_at: &str,
    deadline: &str,
    observed: InlineObservation,
) -> InlineStep {
    if !interrupt || !authority || expires_at != deadline {
        return InlineStep::ClaimStored;
    }
    match observed {
        InlineObservation::NoLaneRead => InlineStep::ReadLane,
        InlineObservation::NoLane | InlineObservation::PlanRefused => InlineStep::ClaimStored,
        InlineObservation::Lane => InlineStep::Plan,
        InlineObservation::Planned => InlineStep::Predict,
        InlineObservation::Busy => InlineStep::Wait,
        InlineObservation::Claimed => InlineStep::Execute,
    }
}

/// Readiness of the issuing snapshot. A fresh approval is still required for every write.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct FollowupTarget {
    pub active_parent: bool,
    pub ready_agent: bool,
    pub blocking_interrupt: bool,
}

/// The reason recorded for a ready append after a missed claim.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AppendWait {
    pub operation: bool,
    pub timeout: bool,
    pub message: bool,
}

/// Observations collected in order after a successful reread.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct MissedClaim {
    pub unchanged: bool,
    pub followup: Option<FollowupTarget>,
    pub recovery: Option<bool>,
    pub ready_append: Option<AppendWait>,
    pub interrupt: bool,
    pub next_check: Option<TurnClock>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MissedStep {
    Changed,
    ReadRecovery,
    Retired,
    PreviousOperation,
    TurnTimeout,
    PreviousMessage,
    LaneUnclaimed,
    ReadClock,
    RecheckControl,
    Prepare,
}

// Rule — Recovery precedes readiness, and a missed Interrupt samples its next check only if still eligible.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_missed_result(read, step),
))]
pub fn turn_missed_claim(read: MissedClaim) -> MissedStep {
    if !read.unchanged {
        return MissedStep::Changed;
    }
    if let Some(target) = read.followup {
        if target.active_parent && target.ready_agent && target.blocking_interrupt {
            match read.recovery {
                None => return MissedStep::ReadRecovery,
                Some(true) => return MissedStep::Retired,
                Some(false) => {}
            }
        }
    }
    if let Some(wait) = read.ready_append {
        if wait.operation {
            return MissedStep::PreviousOperation;
        }
        if wait.timeout {
            return MissedStep::TurnTimeout;
        }
        if wait.message {
            return MissedStep::PreviousMessage;
        }
        return MissedStep::LaneUnclaimed;
    }
    if read.interrupt {
        let Some(check) = read.next_check else {
            return MissedStep::ReadClock;
        };
        if matches!((check.now, check.deadline), (Some(next), Some(end)) if next >= end) {
            return MissedStep::RecheckControl;
        }
    }
    MissedStep::Prepare
}

/// A memory row is inspected only after validation. A startup hold always
/// blocks the message queue, even when the held row cannot itself run.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryScan {
    Skip,
    SkipWithHold,
    Hold,
    Readiness,
    Select,
}

// Rule — Hold later messages without suppressing an eligible control. Stop at the first eligible row.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_memory_scan_result(held, startup, holds_messages, message, ready, step),
))]
pub fn turn_memory_scan(
    held: bool,
    startup: bool,
    holds_messages: bool,
    message: bool,
    ready: Option<bool>,
) -> MemoryScan {
    if startup || (message && (held || holds_messages)) {
        return MemoryScan::Hold;
    }
    match ready {
        None => MemoryScan::Readiness,
        Some(true) => MemoryScan::Select,
        Some(false) if held || holds_messages => MemoryScan::SkipWithHold,
        Some(false) => MemoryScan::Skip,
    }
}

/// A fresh answer is charged only for its own dispatch. The pending list
/// carries no clock, and the first matching request owns the answer.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApprovalAnswer {
    Missing,
    KeepWaiting(usize),
    Resume(usize),
}

// Rule — Select the earliest exact approval, resuming work only for the last outstanding request.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_answer_result(pending, requested, step),
))]
pub fn turn_answer(pending: &[Option<&str>], requested: &str) -> ApprovalAnswer {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= pending.len(),
            forall |i: int| 0 <= i < index ==> !#[trigger] turn_approval_at(pending@, requested, i),
        decreases pending.len() - index,
    ))]
    while index < pending.len() {
        if pending[index] == Some(requested) {
            return if pending.len() == 1 {
                ApprovalAnswer::Resume(index)
            } else {
                ApprovalAnswer::KeepWaiting(index)
            };
        }
        #[cfg(verus_keep_ghost)]
        proof! { assert(!turn_approval_at(pending@, requested, index as int)); }
        index += 1;
    }
    ApprovalAnswer::Missing
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApprovalRollback {
    None,
    RestoreStatus,
    RestoreRequest,
    RestoreRequestAndStatus,
}

// Rule — A failed prewrite restores only the original active turn and only its own pending evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_approval_rollback_result(answer, working, waiting, active, turn, step),
))]
pub fn turn_approval_rollback(
    answer: bool,
    working: bool,
    waiting: bool,
    active: Option<u64>,
    turn: u64,
) -> ApprovalRollback {
    if active != Some(turn) {
        return ApprovalRollback::None;
    }
    if working {
        if answer {
            ApprovalRollback::RestoreRequestAndStatus
        } else {
            ApprovalRollback::RestoreStatus
        }
    } else if answer && waiting {
        ApprovalRollback::RestoreRequest
    } else {
        ApprovalRollback::None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenewReply {
    Confirmed,
    TimedOut,
    Unavailable,
    Refused,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenewStep {
    Attempt(u128),
    Stop,
    ReadConfirmation,
    ReadFailureTime,
    ClaimLost,
}

// Rule — A lease can renew only before its confirmed cutoff. Only uncertain replies permit a retry.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_renew_step_result(remaining, maximum, reply, step),
))]
pub fn turn_renew_step(remaining: u128, maximum: u128, reply: Option<RenewReply>) -> RenewStep {
    match reply {
        None if remaining == 0 => RenewStep::Stop,
        None if remaining < maximum => RenewStep::Attempt(remaining),
        None => RenewStep::Attempt(maximum),
        Some(RenewReply::Confirmed) => RenewStep::ReadConfirmation,
        Some(RenewReply::TimedOut | RenewReply::Unavailable) => RenewStep::ReadFailureTime,
        Some(RenewReply::Refused) => RenewStep::ClaimLost,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenewRetry {
    Stop(u32),
    Wait { failures: u32, nanos: u128 },
}

// Rule — Failed renewals do not move the cutoff. Count the failure and wait at most to that cutoff.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_renew_retry_result(remaining, interval, failures, step),
))]
pub fn turn_renew_retry(remaining: u128, interval: u128, failures: u32) -> RenewRetry {
    let failures = failures.saturating_add(1);
    if remaining == 0 {
        return RenewRetry::Stop(failures);
    }
    let nanos = if remaining < interval {
        remaining
    } else {
        interval
    };
    RenewRetry::Wait { failures, nanos }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindRetry {
    ReturnError,
    ReadClock,
    Refresh,
}

// Rule — Use the issuing snapshot only for the requested Agent and its still active turn.
#[cfg_attr(verus_keep_ghost, verus_spec(use_issued =>
    ensures turn_issued_result(requested, observed, stopping, target, active, use_issued),
))]
pub fn turn_issued_target(
    requested: &str,
    observed: &str,
    stopping: bool,
    target: Option<u64>,
    active: Option<u64>,
) -> bool {
    requested == observed && !stopping && target.is_some() && target == active
}

// Rule — Refresh only after a bind conflict. An admitted command spends its original deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_bind_retry_result(conflict, admitted, clock, step),
))]
pub fn turn_bind_retry(conflict: bool, admitted: bool, clock: Option<TurnClock>) -> BindRetry {
    if !conflict {
        return BindRetry::ReturnError;
    }
    if admitted {
        let Some(sample) = clock else {
            return BindRetry::ReadClock;
        };
        if let (Some(now), Some(deadline)) = (sample.now, sample.deadline) {
            if now >= deadline {
                return BindRetry::ReturnError;
            }
        }
    }
    BindRetry::Refresh
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ReadinessProbe {
    Interrupt { interrupt: bool },
    Envelope { continuation: bool, guarded: bool },
    Target { interactive: bool, interrupt: bool },
    Pin { target: bool, unique: bool },
    Append { ordinary: bool, startup: bool },
    ReadyAppend { ready: bool, active: bool },
}

// Rule — Gate each observation before borrowing an issued target or pinning its Interrupt.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures turn_readiness_result(probe, allowed),
))]
pub fn turn_readiness(probe: ReadinessProbe) -> bool {
    match probe {
        ReadinessProbe::Interrupt { interrupt } => interrupt,
        ReadinessProbe::Envelope { continuation, guarded } => !continuation && !guarded,
        ReadinessProbe::Target { interactive, interrupt } => interactive || interrupt,
        ReadinessProbe::Pin { target, unique } => target && unique,
        ReadinessProbe::Append { ordinary, startup } => ordinary && !startup,
        ReadinessProbe::ReadyAppend { ready, active } => ready && active,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum InputObservation {
    Failure { continuation: bool, unavailable: bool },
    Snapshot(Option<bool>),
    Fence(bool),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputStep {
    Refuse,
    Unavailable,
    CheckFence,
    Send,
}

// Rule — A matching snapshot permits one last authority check before the guarded input.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_input_result(observed, step),
))]
pub fn turn_input_guard(observed: InputObservation) -> InputStep {
    match observed {
        InputObservation::Failure { continuation, unavailable } => {
            if continuation && unavailable {
                return InputStep::Unavailable;
            }
        }
        InputObservation::Snapshot(Some(true)) => return InputStep::CheckFence,
        InputObservation::Snapshot(Some(false)) | InputObservation::Snapshot(None) => {}
        InputObservation::Fence(current) => {
            if current {
                return InputStep::Send;
            }
        }
    }
    InputStep::Refuse
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum BindGate<'a> {
    Claim {
        needs_execution: bool,
        execution: bool,
        claimed: bool,
    },
    Lane {
        same_lease: bool,
        order: u64,
        last_order: u64,
        execution: bool,
        trigger: bool,
    },
    Personal {
        first: bool,
        channel_actor: bool,
        channel_source: bool,
        owner: TurnOwner<'a>,
        subject: &'a str,
    },
    Queue {
        guarded: bool,
        before_restart: bool,
        restarting: bool,
        queued: bool,
        dispatched: bool,
        expired: bool,
        agent: &'a str,
        proposed: &'a str,
        command: &'a str,
        stopping: bool,
        blocked: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindGateStep {
    Authorization,
    Invalid,
    ValidateClaim,
    Corrupt,
    Execution,
    Trigger,
    Personal,
    Conflict,
    Expired,
    InspectOperation,
}

// Rule — Check custody before routing the fence and preserve the first binding refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_bind_gate_result(gate, step),
))]
pub fn turn_bind_gate(gate: BindGate<'_>) -> BindGateStep {
    match gate {
        BindGate::Claim { needs_execution, execution, claimed } => {
            if needs_execution && !execution {
                return BindGateStep::Authorization;
            }
            if !claimed {
                return BindGateStep::Invalid;
            }
            BindGateStep::ValidateClaim
        }
        BindGate::Lane { same_lease, order, last_order, execution, trigger } => {
            if !same_lease || order > last_order {
                return BindGateStep::Corrupt;
            }
            if execution {
                return BindGateStep::Execution;
            }
            if trigger {
                return BindGateStep::Trigger;
            }
            BindGateStep::Personal
        }
        BindGate::Personal { first, channel_actor, channel_source, owner, subject } => {
            if first || channel_actor || channel_source {
                return BindGateStep::Conflict;
            }
            match owner {
                TurnOwner::Person(person) if person == subject => BindGateStep::Personal,
                _ => BindGateStep::Conflict,
            }
        }
        BindGate::Queue {
            guarded, before_restart, restarting, queued, dispatched, expired,
            agent, proposed, command, stopping, blocked,
        } => {
            if !guarded || before_restart || restarting || !queued || dispatched {
                return BindGateStep::Conflict;
            }
            if expired {
                return BindGateStep::Expired;
            }
            if proposed != agent || command != agent || stopping || blocked {
                return BindGateStep::Conflict;
            }
            BindGateStep::InspectOperation
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum BindEvidence<'a> {
    Header {
        last: u64,
        generation: u64,
        operation: ObservedOperation,
        fenced_at: &'a str,
        appended_at: &'a str,
        active: Option<u64>,
        first_log: bool,
    },
    Task { matches: bool },
    Payload {
        intent: bool,
        text: bool,
        metadata: bool,
        revision: u64,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindWrite {
    Corrupt,
    Conflict,
    WrongGeneration,
    CheckTask,
    CheckTarget,
    Write(u64),
}

// Rule — Check the fence log before the target and the entire payload before advancing revision.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_bind_write_result(evidence, step),
))]
pub fn turn_bind_write(evidence: BindEvidence<'_>) -> BindWrite {
    match evidence {
        BindEvidence::Header {
            last, generation, operation, fenced_at, appended_at, active, first_log,
        } => {
            let Some(next) = last.checked_add(1) else {
                return BindWrite::Corrupt;
            };
            if operation.sequence != next {
                return BindWrite::Conflict;
            }
            if operation.generation != generation {
                return BindWrite::WrongGeneration;
            }
            if !operation.dispatch_fenced || fenced_at != appended_at
                || active != Some(operation.turn) || !first_log
            {
                return BindWrite::Conflict;
            }
            BindWrite::CheckTask
        }
        BindEvidence::Task { matches } => {
            if matches {
                BindWrite::CheckTarget
            } else {
                BindWrite::Conflict
            }
        }
        BindEvidence::Payload { intent, text, metadata, revision } => {
            if !intent || !text || !metadata {
                return BindWrite::Conflict;
            }
            match revision.checked_add(1) {
                Some(next) => BindWrite::Write(next),
                None => BindWrite::Corrupt,
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum DriveObservation<A> {
    Start { remaining: u128 },
    Poll { renewal_ended: bool, attempt: DriveAttempt<A> },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum DriveAttempt<A> {
    Unobserved,
    TimedOut,
    Completed(A),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriveStep<A> {
    Abort,
    Execute,
    Retry,
    Settle(A),
}

// Rule — An exhausted lease prevents execution. A finished renewal wins even against a ready attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_drive_result(observed, step),
))]
pub fn turn_drive<A: Copy>(observed: DriveObservation<A>) -> DriveStep<A> {
    match observed {
        DriveObservation::Start { remaining } => {
            if remaining == 0 {
                DriveStep::Abort
            } else {
                DriveStep::Execute
            }
        }
        DriveObservation::Poll { renewal_ended, attempt } => {
            if renewal_ended {
                return DriveStep::Retry;
            }
            match attempt {
                DriveAttempt::Completed(attempt) => DriveStep::Settle(attempt),
                DriveAttempt::TimedOut | DriveAttempt::Unobserved => DriveStep::Retry,
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum BindInput {
    Message {
        ready: bool,
        has_turn: bool,
        undelivered: bool,
        first_permits: Option<bool>,
        targeted: bool,
        sequence: u64,
        turn: u64,
        after: Option<u64>,
        latest: Option<u64>,
        second_log: Option<bool>,
        metadata: bool,
    },
    Answer { resolved: bool },
    Text { converted: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindInputStep {
    Conflict,
    Corrupt,
    NotAdmissible,
    Message,
    MessageWithMetadata,
    CheckFirst,
    CheckSecond,
    Answer,
    Text,
}

// Rule — A new message must start the next turn. An answer needs its own resolution log.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_bind_input_result(input, step),
))]
pub fn turn_bind_input(input: BindInput) -> BindInputStep {
    match input {
        BindInput::Message {
            ready, has_turn, undelivered, first_permits, targeted, sequence, turn,
            after, latest, second_log, metadata,
        } => {
            if !ready || has_turn || undelivered {
                return BindInputStep::Conflict;
            }
            let Some(first) = first_permits else {
                return BindInputStep::CheckFirst;
            };
            if !first || targeted {
                return BindInputStep::Conflict;
            }
            let Some(next) = sequence.checked_add(1) else {
                return BindInputStep::Corrupt;
            };
            if next != turn || (after.is_some() && after != latest) {
                return BindInputStep::Conflict;
            }
            let Some(log) = second_log else {
                return BindInputStep::CheckSecond;
            };
            if !log {
                return BindInputStep::Conflict;
            }
            if metadata {
                BindInputStep::MessageWithMetadata
            } else {
                BindInputStep::Message
            }
        }
        BindInput::Answer { resolved } => {
            if resolved {
                BindInputStep::Answer
            } else {
                BindInputStep::Conflict
            }
        }
        BindInput::Text { converted } => {
            if converted {
                BindInputStep::Text
            } else {
                BindInputStep::NotAdmissible
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum MemoryWork {
    Lane { live: Option<bool> },
    Mutation { same_lease: bool },
    Release { revision: u64 },
    Refuse { startup: bool },
    Readback { dispatched: bool, terminal: bool },
    RetryAuthority { deferred: bool },
    Evidence { changed: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryWorkStep {
    Skip,
    Scan,
    Corrupt,
    Update,
    Release(u64),
    Stale,
    Refuse,
    Return,
    Fold,
    VerifyRetry,
    Apply,
    Publish,
}

// Rule — Fold only bound nonterminal work. Publish changes only under the observed custody.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_memory_work_result(work, step),
))]
pub fn turn_memory_work(work: MemoryWork) -> MemoryWorkStep {
    match work {
        MemoryWork::Lane { live } => {
            if live == Some(false) {
                MemoryWorkStep::Scan
            } else {
                MemoryWorkStep::Skip
            }
        }
        MemoryWork::Mutation { same_lease } => {
            if same_lease {
                MemoryWorkStep::Update
            } else {
                MemoryWorkStep::Corrupt
            }
        }
        MemoryWork::Release { revision } => match revision.checked_add(1) {
            Some(next) => MemoryWorkStep::Release(next),
            None => MemoryWorkStep::Corrupt,
        },
        MemoryWork::Refuse { startup } => {
            if startup {
                MemoryWorkStep::Stale
            } else {
                MemoryWorkStep::Refuse
            }
        }
        MemoryWork::Readback { dispatched, terminal } => {
            if !dispatched || terminal {
                MemoryWorkStep::Return
            } else {
                MemoryWorkStep::Fold
            }
        }
        MemoryWork::RetryAuthority { deferred } => {
            if deferred {
                MemoryWorkStep::VerifyRetry
            } else {
                MemoryWorkStep::Apply
            }
        }
        MemoryWork::Evidence { changed } => {
            if changed {
                MemoryWorkStep::Publish
            } else {
                MemoryWorkStep::Return
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum RefusalFacts {
    Claimed { queued: bool, dispatched: bool },
    Unclaimed {
        valid_clock: bool,
        expected: u64,
        revision: u64,
        queued: bool,
        dispatched: bool,
        live: bool,
    },
    Record {
        timeout: bool,
        expired: bool,
        revision: u64,
        precise: bool,
        legacy_differs: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefusalStep {
    Conflict,
    Invalid,
    Stale,
    Corrupt,
    Record,
    Write { revision: u64, precise: bool, warn: bool },
}

// Rule — Refuse only unbound work, preserving revision, expiry and the durable failure code.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_refusal_result(facts, step),
))]
pub fn turn_refusal(facts: RefusalFacts) -> RefusalStep {
    match facts {
        RefusalFacts::Claimed { queued, dispatched } => {
            if dispatched || !queued {
                return RefusalStep::Conflict;
            }
        }
        RefusalFacts::Unclaimed {
            valid_clock, expected, revision, queued, dispatched, live,
        } => {
            if !valid_clock {
                return RefusalStep::Invalid;
            }
            if expected != revision || !queued || dispatched || live {
                return RefusalStep::Stale;
            }
        }
        RefusalFacts::Record { timeout, expired, revision, precise, legacy_differs } => {
            if timeout && !expired {
                return RefusalStep::Invalid;
            }
            let Some(next) = revision.checked_add(1) else {
                return RefusalStep::Corrupt;
            };
            return RefusalStep::Write { revision: next, precise, warn: legacy_differs };
        }
    }
    RefusalStep::Record
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum FoldEvidence<'a> {
    Snapshot {
        agent: &'a str,
        claimed_agent: &'a str,
        last: u64,
        cursor: u64,
        fence_seen: bool,
        turn_seen: bool,
        same_dispatch: bool,
        previous: Option<u64>,
        closed_approval: bool,
        live: bool,
        generation: Option<u64>,
        dispatched_generation: u64,
        terminal: bool,
        message: bool,
        active: Option<u64>,
        turn: u64,
    },
    Approval {
        bound: bool,
        command: &'a str,
        dispatched_command: &'a str,
        operation: u64,
        dispatched_operation: u64,
        waiting: bool,
    },
    Release { terminal: bool, delivered: bool, same_claim: bool },
    Publish { unchanged: bool, revision: u64 },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FoldStep {
    Corrupt,
    RuntimeLost,
    CheckApproval,
    Waiting,
    Continue,
    Retain,
    ClearCommand,
    ClearBoth,
    Unchanged,
    Write(u64),
}

// Rule — Fold only exact dispatch evidence and clear the lane only for its own claim.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_evidence_result(facts, step),
))]
pub fn turn_evidence(facts: FoldEvidence<'_>) -> FoldStep {
    match facts {
        FoldEvidence::Snapshot {
            agent, claimed_agent, last, cursor, fence_seen, turn_seen, same_dispatch, previous,
            closed_approval, live, generation, dispatched_generation, terminal, message, active, turn,
        } => {
            if agent != claimed_agent || last != cursor || !fence_seen || !turn_seen || !same_dispatch {
                return FoldStep::Corrupt;
            }
            if let Some(prior) = previous {
                if prior > cursor {
                    return FoldStep::Corrupt;
                }
            }
            let lost = !live || generation != Some(dispatched_generation);
            if closed_approval && !lost {
                return FoldStep::Corrupt;
            }
            if !terminal && lost {
                return FoldStep::RuntimeLost;
            }
            if !terminal && message {
                if active != Some(turn) {
                    return FoldStep::Corrupt;
                }
                return FoldStep::CheckApproval;
            }
            FoldStep::Continue
        }
        FoldEvidence::Approval {
            bound, command, dispatched_command, operation, dispatched_operation, waiting,
        } => {
            if bound && command == dispatched_command && operation == dispatched_operation && waiting {
                FoldStep::Waiting
            } else {
                FoldStep::Continue
            }
        }
        FoldEvidence::Release { terminal, delivered, same_claim } => {
            if !terminal && !delivered {
                return FoldStep::Retain;
            }
            if same_claim {
                FoldStep::ClearBoth
            } else {
                FoldStep::ClearCommand
            }
        }
        FoldEvidence::Publish { unchanged, revision } => {
            if unchanged {
                return FoldStep::Unchanged;
            }
            match revision.checked_add(1) {
                Some(next) => FoldStep::Write(next),
                None => FoldStep::Corrupt,
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LedgerDelivery {
    DispatchFenced,
    WriteConfirmed,
    ExecutionObserved,
    PreWriteFailed,
    RecoveryRequired,
    RuntimeLost,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeliveryStep {
    Corrupt,
    Complete,
    Wait,
    Resume,
    PreWriteFailure,
    RuntimeLost,
    Keep,
}

// Rule — Keep the delivery transition and its effect on the command outcome together.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_delivery_result(previous, next, message, trigger, terminal, pending, step),
))]
pub fn turn_delivery(
    previous: LedgerDelivery,
    next: LedgerDelivery,
    message: bool,
    trigger: bool,
    terminal: bool,
    pending: bool,
) -> DeliveryStep {
    use LedgerDelivery::*;
    if !matches!(
        (previous, next),
        (DispatchFenced, _)
            | (RecoveryRequired, RecoveryRequired | WriteConfirmed | ExecutionObserved | PreWriteFailed | RuntimeLost)
            | (WriteConfirmed, WriteConfirmed | ExecutionObserved)
            | (ExecutionObserved, ExecutionObserved)
            | (PreWriteFailed, PreWriteFailed)
            | (RuntimeLost, RuntimeLost)
    ) {
        return DeliveryStep::Corrupt;
    }
    match next {
        WriteConfirmed | ExecutionObserved => {
            if !message {
                DeliveryStep::Complete
            } else if trigger && !terminal && !pending {
                DeliveryStep::Resume
            } else {
                DeliveryStep::Keep
            }
        }
        RecoveryRequired if trigger && !terminal => DeliveryStep::Wait,
        PreWriteFailed => DeliveryStep::PreWriteFailure,
        RuntimeLost => DeliveryStep::RuntimeLost,
        _ => DeliveryStep::Keep,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FinishStep {
    Keep,
    Corrupt,
    RetainFailure,
    Apply,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FinishStatus {
    Queued,
    InProgress,
    WaitingAction,
    Completed,
    Failed,
    Cancelled,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FinishFailure {
    RuntimeLost,
    Other,
}

// Rule — Runtime loss takes precedence over interruption in either observation order.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_finish_result(previous, next, retained, incoming, step),
))]
pub fn turn_finish(
    previous: FinishStatus,
    next: FinishStatus,
    retained: Option<FinishFailure>,
    incoming: Option<FinishFailure>,
) -> FinishStep {
    use FinishStatus::*;
    if matches!((previous, retained, next), (Failed, Some(FinishFailure::RuntimeLost), Cancelled)) {
        return FinishStep::Keep;
    }
    let accepted = matches!(
        (previous, next, incoming),
        (Queued | InProgress | WaitingAction, _, _)
            | (Completed, Completed, _)
            | (Failed, Failed, _)
            | (Cancelled, Cancelled, _)
            | (Cancelled, Failed, Some(FinishFailure::RuntimeLost))
    );
    if !accepted {
        return FinishStep::Corrupt;
    }
    if retained.is_some() {
        FinishStep::RetainFailure
    } else {
        FinishStep::Apply
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct TurnLease<'a> {
    pub claim: TurnClaim<'a>,
    pub expires_at: &'a str,
}

// Rule — A lane and its command must carry the same claim and the same retained deadline bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(equal =>
    ensures turn_lease_result(lane, command, equal),
))]
pub fn turn_lease_matches(lane: Option<TurnLease<'_>>, command: Option<TurnLease<'_>>) -> bool {
    match (lane, command) {
        (None, None) => true,
        (Some(lane), Some(command)) => {
            lane.claim.agent == command.claim.agent
                && lane.claim.command == command.claim.command
                && lane.claim.holder == command.claim.holder
                && lane.claim.fence == command.claim.fence
                && lane.expires_at == command.expires_at
        }
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum BindLog<'a> {
    Fence {
        sequence: u64,
        expected: u64,
        kind: &'a str,
        expected_kind: &'a str,
        fenced: bool,
    },
    Start {
        turn: u64,
        expected: u64,
        model: Option<&'a str>,
        expected_model: &'a str,
        origin: Option<&'a str>,
        expected_origin: &'a str,
    },
    Answer {
        approval: &'a str,
        expected: &'a str,
        decision: &'a str,
        expected_decision: &'a str,
    },
}

// Rule — Verify the exact operation, turn origin or approval recorded in the proposed log.
#[cfg_attr(verus_keep_ghost, verus_spec(equal =>
    ensures turn_log_result(log, equal),
))]
pub fn turn_log_matches(log: BindLog<'_>) -> bool {
    match log {
        BindLog::Fence { sequence, expected, kind, expected_kind, fenced } =>
            sequence == expected && kind == expected_kind && fenced,
        BindLog::Start { turn, expected, model, expected_model, origin, expected_origin } =>
            turn == expected && model == Some(expected_model) && origin == Some(expected_origin),
        BindLog::Answer { approval, expected, decision, expected_decision } =>
            approval == expected && decision == expected_decision,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct IntentFields<'a> {
    pub kind: &'a str,
    pub value: Option<&'a str>,
    pub decision: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct MetadataFields<'a> {
    pub turn: u64,
    pub items: &'a [(&'a str, &'a str)],
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum BindPayload<'a> {
    Intent { expected: IntentFields<'a>, observed: IntentFields<'a> },
    Text { expected: Option<&'a str>, observed: &'a [&'a str] },
    Metadata { expected: Option<MetadataFields<'a>>, observed: &'a [MetadataFields<'a>] },
}

// Rule — Compare the exact command intent, ordered text and metadata at the recorded turn.
#[cfg_attr(verus_keep_ghost, verus_spec(equal =>
    ensures turn_payload_result(payload, equal),
))]
pub fn turn_payload_matches(payload: BindPayload<'_>) -> bool {
    match payload {
        BindPayload::Intent { expected, observed } => {
            expected.kind == observed.kind
                && (match (expected.value, observed.value) {
                (Some(a), Some(b)) => a == b,
                (None, None) => true,
                _ => false,
            })
                && (match (expected.decision, observed.decision) {
                (Some(a), Some(b)) => a == b,
                (None, None) => true,
                _ => false,
            })
        }
        BindPayload::Text { expected, observed } => match expected {
            None => observed.is_empty(),
            Some(text) => observed.len() == 1 && observed[0] == text,
        },
        BindPayload::Metadata { expected, observed } => {
            let Some(wanted) = expected else {
                return observed.is_empty();
            };
            if observed.len() != 1 {
                return false;
            }
            let actual = observed[0];
            if wanted.turn != actual.turn || wanted.items.len() != actual.items.len() {
                return false;
            }
            let mut index = 0;
            #[cfg_attr(verus_keep_ghost, verus_spec(
                invariant
                    payload == (BindPayload::Metadata { expected, observed }),
                    expected == Some(wanted),
                    index <= wanted.items.len(),
                    observed.len() == 1,
                    actual == observed[0],
                    wanted.turn == actual.turn,
                    wanted.items.len() == actual.items.len(),
                    forall |i: int| 0 <= i < index ==> #[trigger] turn_metadata_at(wanted, actual, i),
                decreases wanted.items.len() - index,
            ))]
            while index < wanted.items.len() {
                let left = wanted.items[index];
                let right = actual.items[index];
                if left.0 != right.0 || left.1 != right.1 {
                    #[cfg(verus_keep_ghost)]
                    proof! {
                        assert(!turn_metadata_at(wanted, actual, index as int));
                        assert(!(forall |i: int| 0 <= i < wanted.items@.len() ==>
                            #[trigger] turn_metadata_at(wanted, actual, i)));
                    }
                    return false;
                }
                #[cfg(verus_keep_ghost)]
                proof! { assert(turn_metadata_at(wanted, actual, index as int)); }
                index += 1;
            }
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(index == wanted.items@.len());
                assert(forall |i: int| 0 <= i < wanted.items@.len() ==>
                    #[trigger] turn_metadata_at(wanted, observed@[0], i));
                assert(turn_payload_result(payload, true));
            }
            true
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct DispatchStamp<'a> {
    pub sequence: u64,
    pub turn: u64,
    pub generation: u64,
    pub fenced_at: &'a str,
    pub delivery: LedgerDelivery,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct EvidenceKey<'a> {
    pub claim: TurnClaim<'a>,
    pub dispatch: Option<DispatchStamp<'a>>,
}

// Rule — Match the entire retained claim and, when published, the exact dispatch evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(equal =>
    ensures turn_evidence_key_result(expected, observed, equal),
))]
pub fn turn_evidence_key(expected: EvidenceKey<'_>, observed: Option<EvidenceKey<'_>>) -> bool {
    observed.is_some() && evidence_key_matches(expected, observed)
}

// Rule — Compare the retained claim and optional publication against an observed key.
#[cfg_attr(verus_keep_ghost, verus_spec(equal =>
    ensures evidence_key_matches_result(expected, observed, equal),
))]
pub fn evidence_key_matches(expected: EvidenceKey<'_>, observed: Option<EvidenceKey<'_>>) -> bool {
    let Some(current) = observed else {
        return false;
    };
    if current.claim.agent != expected.claim.agent
        || current.claim.command != expected.claim.command
        || current.claim.holder != expected.claim.holder
        || current.claim.fence != expected.claim.fence
    {
        return false;
    }
    match (expected.dispatch, current.dispatch) {
        (None, None) => true,
        (Some(left), Some(right)) => left.sequence == right.sequence && left.turn == right.turn
            && left.generation == right.generation && left.fenced_at == right.fenced_at
            && matches!(
                (left.delivery, right.delivery),
                (LedgerDelivery::DispatchFenced, LedgerDelivery::DispatchFenced)
                    | (LedgerDelivery::WriteConfirmed, LedgerDelivery::WriteConfirmed)
                    | (LedgerDelivery::ExecutionObserved, LedgerDelivery::ExecutionObserved)
                    | (LedgerDelivery::PreWriteFailed, LedgerDelivery::PreWriteFailed)
                    | (LedgerDelivery::RecoveryRequired, LedgerDelivery::RecoveryRequired)
                    | (LedgerDelivery::RuntimeLost, LedgerDelivery::RuntimeLost)
            ),
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum LogObservation<'a> {
    Entry {
        sealed: bool,
        agent: &'a str,
        expected: &'a str,
        cursor: u64,
        sequence: u64,
        valid_clock: bool,
    },
    Start {
        sequence: u64,
        turn: u64,
        expected: u64,
        message: bool,
        origin: Option<&'a str>,
        expected_origin: &'a str,
    },
    Fence {
        sequence: u64,
        expected: u64,
        at: &'a str,
        fenced_at: &'a str,
        exact_log: bool,
        message: bool,
        active: Option<u64>,
        turn: u64,
    },
    Delivery {
        sequence: u64,
        expected: u64,
        kind: &'a str,
        expected_kind: &'a str,
        state: LedgerDelivery,
    },
    End {
        turn: u64,
        expected: u64,
        active: Option<u64>,
        message: bool,
        interrupt: bool,
        interrupted: bool,
        failed: bool,
        delivery: LedgerDelivery,
    },
    Approval {
        message: bool,
        terminal: bool,
        active: Option<u64>,
        turn: u64,
    },
    Deferred {
        source: bool,
        prewrite: bool,
        prior: Option<(u64, &'a str)>,
        sequence: u64,
        at: &'a str,
        expected: Option<&'a str>,
        detail: &'a str,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogStep {
    Corrupt,
    BadOrigin,
    Ignore,
    Advance,
    Start,
    StartExpected,
    Fence,
    ApplyDelivery,
    KeepAmbiguity,
    PreWrite,
    Complete,
    Cancel,
    Fail,
    Missed,
    Approval,
    Deferred,
}

// Rule — Admit only ordered evidence and preserve the exact terminal and ambiguous write paths.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_log_observation_result(event, step),
))]
pub fn turn_log_observation(event: LogObservation<'_>) -> LogStep {
    match event {
        LogObservation::Entry { sealed, agent, expected, cursor, sequence, valid_clock } => {
            if sealed || agent != expected || cursor.checked_add(1) != Some(sequence) || !valid_clock {
                return LogStep::Corrupt;
            }
            LogStep::Advance
        }
        LogObservation::Start { sequence, turn, expected, message, origin, expected_origin } => {
            if turn != sequence {
                return LogStep::Corrupt;
            }
            if turn != expected {
                return LogStep::Start;
            }
            if message && origin != Some(expected_origin) {
                return LogStep::BadOrigin;
            }
            LogStep::StartExpected
        }
        LogObservation::Fence { sequence, expected, at, fenced_at, exact_log, message, active, turn } => {
            if sequence != expected {
                return LogStep::Ignore;
            }
            if at != fenced_at || !exact_log || (!message && active != Some(turn)) {
                return LogStep::Corrupt;
            }
            LogStep::Fence
        }
        LogObservation::Delivery { sequence, expected, kind, expected_kind, state } => {
            if sequence != expected {
                return LogStep::Ignore;
            }
            if kind != expected_kind {
                return LogStep::Corrupt;
            }
            match state {
                LedgerDelivery::RecoveryRequired => LogStep::KeepAmbiguity,
                LedgerDelivery::PreWriteFailed => LogStep::PreWrite,
                _ => LogStep::ApplyDelivery,
            }
        }
        LogObservation::End {
            turn, expected, active, message, interrupt, interrupted, failed, delivery,
        } => {
            if turn != expected {
                return LogStep::Ignore;
            }
            if message {
                if interrupted {
                    return LogStep::Cancel;
                }
                if failed {
                    return LogStep::Fail;
                }
                return LogStep::Complete;
            }
            if !interrupted && interrupt && active == Some(turn)
                && matches!(delivery, LedgerDelivery::WriteConfirmed
                    | LedgerDelivery::DispatchFenced | LedgerDelivery::RecoveryRequired)
            {
                return LogStep::Missed;
            }
            LogStep::Ignore
        }
        LogObservation::Approval { message, terminal, active, turn } => {
            if message && !terminal && active == Some(turn) {
                LogStep::Approval
            } else {
                LogStep::Ignore
            }
        }
        LogObservation::Deferred { source, prewrite, prior, sequence, at, expected, detail } => {
            if source && prewrite && expected == Some(detail) {
                if let Some((last, recorded)) = prior {
                    if last.checked_add(1) == Some(sequence) && recorded == at {
                        return LogStep::Deferred;
                    }
                }
            }
            LogStep::Ignore
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ResolutionObservation<C> {
    Approval { remaining: usize },
    Failure { retained: Option<C>, fallback: C },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResolutionStep<C> {
    Resume,
    Keep,
    Record(C),
}

// Rule — Resume only after the last approval and preserve the first failure code.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_resolution_result(observed, step),
))]
pub fn turn_resolution<C: Copy>(observed: ResolutionObservation<C>) -> ResolutionStep<C> {
    match observed {
        ResolutionObservation::Approval { remaining } => {
            if remaining == 0 {
                ResolutionStep::Resume
            } else {
                ResolutionStep::Keep
            }
        }
        ResolutionObservation::Failure { retained, fallback } => {
            ResolutionStep::Record(retained.unwrap_or(fallback))
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttachmentStep {
    Immediate,
    Control,
    ReadDelay,
    Append(u128),
}

// Rule — Only an attachment wait on an ordinary append needs the five-second fallback.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_attachment_result(waiting, append, delay, floor, step),
))]
pub fn turn_attachment(waiting: bool, append: bool, delay: Option<u128>, floor: u128) -> AttachmentStep {
    if !waiting {
        return AttachmentStep::Immediate;
    }
    if !append {
        return AttachmentStep::Control;
    }
    let Some(nanos) = delay else {
        return AttachmentStep::ReadDelay;
    };
    if nanos < floor {
        AttachmentStep::Append(floor)
    } else {
        AttachmentStep::Append(nanos)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct HeldCommand<'a> {
    pub agent: &'a str,
    pub command: &'a str,
    pub terminal: bool,
    pub lease: Option<(TurnClaim<'a>, Option<u64>)>,
}

// Rule — Only a live claim attached to the same nonterminal command can change the row.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures turn_held_result(record, claim, now, allowed),
))]
pub fn turn_held(record: HeldCommand<'_>, claim: TurnClaim<'_>, now: Option<u64>) -> bool {
    if record.agent != claim.agent || record.command != claim.command || record.terminal {
        return false;
    }
    let Some((held, Some(end))) = record.lease else {
        return false;
    };
    let Some(at) = now else {
        return false;
    };
    held.agent == claim.agent && held.command == claim.command
        && held.holder == claim.holder && held.fence == claim.fence && at < end
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum PacingInput {
    Append {
        interactive_source: bool,
        ordinary_actor: bool,
        message: bool,
        now: Option<u64>,
        deadline: Option<u64>,
        admitted: Option<u64>,
    },
    Cooldown {
        interrupt: bool,
        requested: u128,
        remaining: u128,
        control: u128,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PacingStep {
    OneSecond,
    FiveSeconds,
    Normal,
    Requested,
    Remaining,
    Control,
}

// Rule — Age the original append and clamp a retry to the remaining queue window.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_pacing_result(input, step),
))]
pub fn turn_pacing(input: PacingInput) -> PacingStep {
    match input {
        PacingInput::Append { interactive_source, ordinary_actor, message, now, deadline, admitted } => {
            if !interactive_source || !ordinary_actor || !message {
                return PacingStep::Normal;
            }
            let (Some(at), Some(limit), Some(start)) = (now, deadline, admitted) else {
                return PacingStep::Normal;
            };
            if at >= limit || at < start {
                return PacingStep::Normal;
            }
            let age = at - start;
            if age < 30 {
                PacingStep::OneSecond
            } else if age < 120 {
                PacingStep::FiveSeconds
            } else {
                PacingStep::Normal
            }
        }
        PacingInput::Cooldown { interrupt, requested, remaining, control } => {
            if requested < remaining {
                return PacingStep::Requested;
            }
            if interrupt && control < remaining {
                return PacingStep::Control;
            }
            PacingStep::Remaining
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PolicyStamp<'a> {
    pub sandbox: &'a str,
    pub created_at: &'a str,
    pub revision: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum AuthorityCheck<'a> {
    Window { remaining: u128, credit: bool },
    Source { continuation: bool, guard: bool },
    Revoked,
    Unavailable,
    RenewalRequired,
    GuardTimeout,
    SnapshotTimeout,
    Policy { original: PolicyStamp<'a>, current: PolicyStamp<'a> },
    Scope { exact: bool },
    Lineage { exact: bool, credit: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthorityStep {
    Revalidate,
    Resource,
    Credit,
    NotFound,
    Unavailable,
    CheckSource,
    ReadSnapshot,
    Conflict,
    ReadScope,
    CheckLineage,
    Accept,
}

// Rule — Check authority before source custody, then policy, scope and exact ancestry.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_authority_result(check, step),
))]
pub fn turn_authority(check: AuthorityCheck<'_>) -> AuthorityStep {
    match check {
        AuthorityCheck::Window { remaining, credit } => {
            if remaining == 0 {
                return AuthorityStep::Revalidate;
            }
            if credit {
                AuthorityStep::Credit
            } else {
                AuthorityStep::Resource
            }
        }
        AuthorityCheck::Source { continuation, guard } => {
            if guard {
                return AuthorityStep::CheckSource;
            }
            if continuation {
                return AuthorityStep::NotFound;
            }
            AuthorityStep::ReadSnapshot
        }
        AuthorityCheck::Revoked => AuthorityStep::NotFound,
        AuthorityCheck::Unavailable | AuthorityCheck::RenewalRequired | AuthorityCheck::GuardTimeout =>
            AuthorityStep::Unavailable,
        AuthorityCheck::SnapshotTimeout => AuthorityStep::Revalidate,
        AuthorityCheck::Policy { original, current } => {
            if original.sandbox != current.sandbox || original.created_at != current.created_at
                || original.revision != current.revision
            {
                return AuthorityStep::Conflict;
            }
            AuthorityStep::ReadScope
        }
        AuthorityCheck::Scope { exact } => {
            if exact {
                AuthorityStep::CheckLineage
            } else {
                AuthorityStep::Conflict
            }
        }
        AuthorityCheck::Lineage { exact, credit } => {
            if !exact {
                return AuthorityStep::Conflict;
            }
            if credit {
                AuthorityStep::Credit
            } else {
                AuthorityStep::Accept
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct TurnScope<'a> {
    pub sandbox: &'a str,
    pub agent: Option<&'a str>,
    pub owner: TurnOwner<'a>,
    pub isolated: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct TurnLineage<'a> {
    pub agent: &'a str,
    pub created: &'a str,
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub workspace: &'a str,
    pub worktree: &'a str,
    pub agent_revision: u64,
    pub workspace_id: &'a str,
    pub workspace_created: &'a str,
    pub workspace_revision: u64,
    pub worktree_id: &'a str,
    pub path: &'a str,
    pub branch: &'a str,
    pub base: &'a str,
    pub assigned: Option<&'a str>,
    pub worktree_revision: u64,
}

// Rule — An execution scope must still identify the same owner, Agent and isolation.
#[cfg_attr(verus_keep_ghost, verus_spec(equal =>
    ensures turn_scope_result(original, observed, equal),
))]
pub fn turn_scope(original: TurnScope<'_>, observed: TurnScope<'_>) -> bool {
    let owner = match (original.owner, observed.owner) {
        (TurnOwner::Person(left), TurnOwner::Person(right))
        | (TurnOwner::Organization(left), TurnOwner::Organization(right)) => left == right,
        _ => false,
    };
    owner && original.sandbox == observed.sandbox
        && (match (original.agent, observed.agent) {
                (Some(a), Some(b)) => a == b,
                (None, None) => true,
                _ => false,
            })
        && original.isolated == observed.isolated
}

// Rule — Revalidate the original Agent, Workspace and Worktree. Only revisions may advance.
#[cfg_attr(verus_keep_ghost, verus_spec(equal =>
    ensures turn_lineage_result(original, observed, profile_matches, equal),
))]
pub fn turn_lineage(
    original: Option<TurnLineage<'_>>,
    observed: Option<TurnLineage<'_>>,
    profile_matches: bool,
) -> bool {
    let (Some(left), Some(right)) = (original, observed) else {
        return false;
    };
    left.agent == right.agent && left.created == right.created && left.owner == right.owner
        && left.sandbox == right.sandbox && left.workspace == right.workspace && left.worktree == right.worktree
        && profile_matches && right.agent_revision >= left.agent_revision
        && left.workspace_id == right.workspace_id && left.workspace_created == right.workspace_created
        && right.workspace_revision >= left.workspace_revision
        && left.worktree_id == right.worktree_id && left.path == right.path
        && left.branch == right.branch && left.base == right.base
        && (match (left.assigned, right.assigned) {
                (Some(a), Some(b)) => a == b,
                (None, None) => true,
                _ => false,
            })
        && right.worktree_revision >= left.worktree_revision
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum PreparationCheck<C> {
    Row {
        queued: bool,
        dispatched: bool,
        lease_until: Option<u64>,
        now: Option<u64>,
        deadline: Option<u64>,
    },
    Authority {
        supplied: bool,
        exact_revival: bool,
    },
    Outcome {
        rejection: Option<C>,
    },
    Delay {
        channel_actor: bool,
        channel_source: bool,
        priority: u8,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreparationStep<C> {
    Stop,
    CheckAuthority,
    PrepareQueued,
    PrepareRevival,
    Corrupt,
    Reject(C),
    Recheck,
    Fast,
    ReadAge,
}

// Rule — Prepare only eligible work and preserve the original refusal and polling order.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_preparation_result(check, step),
))]
pub fn turn_preparation<C: Copy>(check: PreparationCheck<C>) -> PreparationStep<C> {
    match check {
        PreparationCheck::Row { queued, dispatched, lease_until, now, deadline } => {
            let busy = matches!((now, lease_until), (Some(at), Some(end)) if at < end);
            let expired = matches!((now, deadline), (Some(at), Some(end)) if at >= end);
            if !queued || dispatched || busy || expired {
                PreparationStep::Stop
            } else {
                PreparationStep::CheckAuthority
            }
        }
        PreparationCheck::Authority { supplied, exact_revival } => {
            if !supplied {
                PreparationStep::PrepareQueued
            } else if exact_revival {
                PreparationStep::PrepareRevival
            } else {
                PreparationStep::Corrupt
            }
        }
        PreparationCheck::Outcome { rejection } => match rejection {
            Some(code) => PreparationStep::Reject(code),
            None => PreparationStep::Recheck,
        },
        PreparationCheck::Delay { channel_actor, channel_source, priority } => {
            if (channel_actor && channel_source) || priority == 0 {
                PreparationStep::Fast
            } else {
                PreparationStep::ReadAge
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ClaimAccess<'a> {
    Source { allowed: bool },
    Ledger { valid: bool },
    Envelope { allowed: bool },
    Personal {
        caller: &'a str,
        owner: TurnOwner<'a>,
        direct_subject: Option<&'a str>,
        continuation: bool,
    },
    Lease { present: bool },
    Held { valid: bool, dispatched: bool },
    Effective { valid: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimAccessStep {
    Forbidden,
    Corrupt,
    Conflict,
    ValidateLedger,
    CheckAuthority,
    ReadLease,
    CheckLease,
    Fund,
    Execute,
}

// Rule — Preserve claim validation and authority order before the input can reach execution.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_claim_access_result(check, step),
))]
pub fn turn_claim_access(check: ClaimAccess<'_>) -> ClaimAccessStep {
    use ClaimAccessStep::*;
    match check {
        ClaimAccess::Source { allowed } => if allowed { ValidateLedger } else { Forbidden },
        ClaimAccess::Ledger { valid } => if valid { CheckAuthority } else { Corrupt },
        ClaimAccess::Envelope { allowed } => if allowed { ReadLease } else { Forbidden },
        ClaimAccess::Personal { caller, owner, direct_subject, continuation } => {
            if !continuation && matches!(owner, TurnOwner::Person(subject) if subject == caller)
                && matches!(direct_subject, Some(subject) if subject == caller)
            {
                ReadLease
            } else {
                Forbidden
            }
        }
        ClaimAccess::Lease { present } => if present { CheckLease } else { Conflict },
        ClaimAccess::Held { valid, dispatched } => if valid && !dispatched { Fund } else { Conflict },
        ClaimAccess::Effective { valid } => if valid { Execute } else { Conflict },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum InterruptMode {
    Working,
    WaitingApproval,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum FirstSend {
    Queued,
    DispatchFenced,
    RecoveryRequired,
    WriteConfirmed,
    ExecutionObserved,
    Completed,
    Failed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum InterruptCheck {
    Status { mode: InterruptMode, turn: Option<u64> },
    First { delivery: Option<FirstSend> },
    Operation { installing: bool, dispatch: Option<(LedgerDelivery, u64)> },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InterruptStep {
    StatusConflict,
    NoActiveTurn,
    RequestProof,
    FirstReserved,
    CheckOperation,
    InProgress(u64),
    RecoveryRequired(u64),
    CheckParent,
}

// Rule — Require an active turn before asking for send proof, then preserve dispatch refusal order.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_interrupt_gate_result(check, step),
))]
pub fn turn_interrupt_gate(check: InterruptCheck) -> InterruptStep {
    use InterruptStep::*;
    match check {
        InterruptCheck::Status { mode, turn } => {
            if matches!(mode, InterruptMode::Other) {
                return StatusConflict;
            }
            if matches!(turn, Some(active) if active > 0) { RequestProof } else { NoActiveTurn }
        }
        InterruptCheck::First { delivery } => match delivery {
            Some(FirstSend::Queued | FirstSend::DispatchFenced | FirstSend::RecoveryRequired) =>
                FirstReserved,
            _ => CheckOperation,
        },
        InterruptCheck::Operation { installing, dispatch } => {
            if installing {
                return StatusConflict;
            }
            match dispatch {
                Some((LedgerDelivery::DispatchFenced, sequence)) => InProgress(sequence),
                Some((LedgerDelivery::RecoveryRequired, sequence)) => RecoveryRequired(sequence),
                _ => CheckParent,
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum MemoryBind {
    Start { claim: bool },
    Custody { lane: bool, agent: bool },
    Policy { execution: bool, policy: bool },
    Personal { sandbox: bool, personal: Option<bool> },
    Parent { continuation: bool, retained: bool },
    Bound { execution: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryBindStep {
    Done,
    ReadCustody,
    Conflict,
    ReadPolicy,
    ValidateExecution,
    ReadPersonal,
    Corrupt,
    ReadCommand,
    ValidateParent,
    Bind,
    Audit,
}

// Rule — Preserve memory custody, authority and continuation checks before binding and auditing.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_memory_bind_result(check, step),
))]
pub fn turn_memory_bind(check: MemoryBind) -> MemoryBindStep {
    use MemoryBindStep::*;
    match check {
        MemoryBind::Start { claim } => if claim { ReadCustody } else { Done },
        MemoryBind::Custody { lane, agent } => if lane && agent { ReadPolicy } else { Conflict },
        MemoryBind::Policy { execution, policy } => {
            if execution {
                ValidateExecution
            } else if policy {
                ReadPersonal
            } else {
                ReadCommand
            }
        }
        MemoryBind::Personal { sandbox, personal } => {
            if !sandbox {
                return Conflict;
            }
            match personal {
                None => Corrupt,
                Some(false) => Conflict,
                Some(true) => ReadCommand,
            }
        }
        MemoryBind::Parent { continuation, retained } => {
            if !continuation {
                Bind
            } else if retained {
                ValidateParent
            } else {
                Conflict
            }
        }
        MemoryBind::Bound { execution } => if execution { Audit } else { Done },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReconcileHint<'a> {
    pub agent: &'a str,
    pub dispatch_agent: &'a str,
    pub live: bool,
    pub working: bool,
    pub generation: Option<u64>,
    pub dispatched_generation: u64,
    pub active_turn: Option<u64>,
    pub dispatched_turn: u64,
    pub cursor: u64,
    pub head: u64,
    pub delivery: LedgerDelivery,
    pub terminal: bool,
    pub in_progress: bool,
    pub failure: bool,
    pub leased: bool,
    pub message: bool,
    pub ordinary_append: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReconcileHintStep {
    Read,
    Current,
    Streaming,
}

// Rule — Only a current head or an executing append may defer a full reconciliation read.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_reconcile_hint_result(observed, step),
))]
pub fn turn_reconcile_hint(observed: Option<ReconcileHint<'_>>) -> ReconcileHintStep {
    use ReconcileHintStep::*;
    let Some(row) = observed else {
        return Read;
    };
    if row.failure || row.agent != row.dispatch_agent || !row.live
        || row.generation != Some(row.dispatched_generation)
    {
        return Read;
    }
    let same_turn = row.active_turn == Some(row.dispatched_turn);
    if row.cursor == row.head {
        if row.terminal || (row.message && !same_turn)
            || (row.leased && matches!(row.delivery, LedgerDelivery::WriteConfirmed | LedgerDelivery::ExecutionObserved))
        {
            return Read;
        }
        return Current;
    }
    if row.cursor < row.head && row.ordinary_append && row.in_progress && !row.leased
        && matches!(row.delivery, LedgerDelivery::ExecutionObserved) && row.working && same_turn
    {
        Streaming
    } else {
        Read
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum OwnershipCheck {
    Scope { configured: bool, needs_agent: bool },
    Prompt { owned: bool, message: bool, can_start: Option<bool> },
    Reconcile { stale: bool, configured: bool, continuation: bool },
    Readback { missing: bool, terminal: bool },
    Refusal { available: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnershipStep {
    Ledger,
    Acquire,
    CheckPrompt,
    Ready,
    Cooldown,
    RetryOwned,
    UseResult,
    Stop,
    Pace,
    Write,
    Wait,
}

// Rule — Acquire only the required owner, then preserve the original recovery and refusal paths.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_ownership_result(check, step),
))]
pub fn turn_ownership(check: OwnershipCheck) -> OwnershipStep {
    use OwnershipStep::*;
    match check {
        OwnershipCheck::Scope { configured, needs_agent } => {
            if configured && needs_agent { Acquire } else { Ledger }
        }
        OwnershipCheck::Prompt { owned, message, can_start } => {
            if !owned || !message {
                return Ready;
            }
            match can_start {
                None => CheckPrompt,
                Some(false) => Cooldown,
                Some(true) => Ready,
            }
        }
        OwnershipCheck::Reconcile { stale, configured, continuation } => {
            if stale && configured && continuation { RetryOwned } else { UseResult }
        }
        OwnershipCheck::Readback { missing, terminal } => {
            if missing || terminal { Stop } else { Pace }
        }
        OwnershipCheck::Refusal { available } => if available { Write } else { Wait },
    }
}

// Rule — Only a working Agent without an actual external approval wait can coalesce streaming.
#[cfg_attr(verus_keep_ghost, verus_spec(open =>
    ensures turn_reconcile_head_result(working, external_wait, open),
))]
pub fn turn_reconcile_head(working: bool, external_wait: Option<bool>) -> bool {
    working && !matches!(external_wait, Some(true))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum AcquisitionReply {
    Granted,
    TimedOut,
    Missing,
    Stale,
    Incompatible,
    Invalid,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AcquisitionStep {
    Owned,
    Wait(&'static str),
}

// Rule — Keep the precise acquisition diagnostic unless the coordinator supplied a more specific refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_acquisition_result(reply, refusal, step),
))]
pub fn turn_acquisition(reply: AcquisitionReply, refusal: Option<&'static str>) -> AcquisitionStep {
    let reason = match reply {
        AcquisitionReply::Granted => return AcquisitionStep::Owned,
        AcquisitionReply::TimedOut => return AcquisitionStep::Wait("ownership_timeout"),
        AcquisitionReply::Missing => "no_local_owner",
        AcquisitionReply::Stale => "stale_authority",
        AcquisitionReply::Incompatible => "incompatible_protocol",
        AcquisitionReply::Invalid => "invalid_ownership_record",
        AcquisitionReply::Unavailable => "ownership_unavailable",
    };
    AcquisitionStep::Wait(refusal.unwrap_or(reason))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ApprovalWait {
    pub started_at_ms: Option<i64>,
    pub resolved: bool,
}

// Rule — Only an open turn with a started, unresolved external approval is waiting.
#[cfg_attr(verus_keep_ghost, verus_spec(waiting =>
    ensures turn_approval_wait_result(open, rows, waiting),
))]
pub fn turn_approval_wait(open: bool, rows: &[ApprovalWait]) -> bool {
    if !open {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            open,
            index <= rows.len(),
            forall |i: int| 0 <= i < index ==> !#[trigger] turn_waiting_at(rows@, i),
        decreases rows.len() - index,
    ))]
    while index < rows.len() {
        let operation = rows[index];
        if operation.started_at_ms.is_some() && !operation.resolved {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(turn_waiting_at(rows@, index as int));
                assert(exists |i: int| 0 <= i < rows@.len() && #[trigger] turn_waiting_at(rows@, i));
            }
            return true;
        }
        #[cfg(verus_keep_ghost)]
        proof! { assert(!turn_waiting_at(rows@, index as int)); }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum RenewalObservation {
    Wake { scheduled: u128, remaining: u128 },
    Confirmed { failures: u32 },
    Transient { reply: RenewReply },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenewalAction {
    Poll,
    SleepUntilScheduled,
    SleepUntilCutoff,
    Schedule,
    Recovered(u32),
    Timeout,
    Unavailable,
    Stop,
}

// Rule — Select the next wakeup and preserve recovery counts and transient failure reasons.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_renew_schedule_result(observed, step),
))]
pub fn turn_renew_schedule(observed: RenewalObservation) -> RenewalAction {
    use RenewalAction::*;
    match observed {
        RenewalObservation::Wake { scheduled, remaining } => {
            if scheduled == 0 {
                Poll
            } else if scheduled <= remaining {
                SleepUntilScheduled
            } else {
                SleepUntilCutoff
            }
        }
        RenewalObservation::Confirmed { failures } => {
            if failures > 0 { Recovered(failures) } else { Schedule }
        }
        RenewalObservation::Transient { reply } => match reply {
            RenewReply::TimedOut => Timeout,
            RenewReply::Unavailable => Unavailable,
            _ => Stop,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum TaskPart<'a> {
    Header {
        task: &'a str,
        version: u8,
        turn: u64,
        verdict: &'a str,
        reason: Option<u8>,
        history_incomplete: bool,
    },
    Requirement {
        id: &'a str,
        required: bool,
        kind: &'a str,
        value: &'a str,
        revision: Option<u64>,
    },
    Step { id: &'a str },
    Delivery { id: &'a str, answer: &'a str, delivery: &'a str, verified_at: &'a str },
}

// Rule — Verify the complete proposed task, including the retained evidence and every requirement.
#[cfg_attr(verus_keep_ghost, verus_spec(equal =>
    ensures turn_task_result(expected, proposed, equal),
))]
pub fn turn_task_matches(expected: &[TaskPart<'_>], proposed: &[TaskPart<'_>]) -> bool {
    if expected.len() != proposed.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= expected.len(),
            expected.len() == proposed.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] turn_task_at(expected@, proposed@, i),
        decreases expected.len() - index,
    ))]
    while index < expected.len() {
        let same = match (expected[index], proposed[index]) {
            (TaskPart::Header { task, version, turn, verdict, reason, history_incomplete },
                TaskPart::Header { task: other, version: observed_version, turn: observed_turn,
                    verdict: observed_verdict, reason: observed_reason, history_incomplete: incomplete }) =>
                task == other && version == observed_version && turn == observed_turn
                    && verdict == observed_verdict && reason == observed_reason && history_incomplete == incomplete,
            (TaskPart::Requirement { id, required, kind, value, revision },
                TaskPart::Requirement { id: other, required: observed_required, kind: observed_kind,
                    value: observed_value, revision: observed_revision }) =>
                id == other && required == observed_required && kind == observed_kind
                    && value == observed_value && revision == observed_revision,
            (TaskPart::Step { id }, TaskPart::Step { id: other }) => id == other,
            (TaskPart::Delivery { id, answer, delivery, verified_at },
                TaskPart::Delivery { id: other, answer: observed_answer, delivery: observed_delivery,
                    verified_at: observed_at }) =>
                id == other && answer == observed_answer && delivery == observed_delivery && verified_at == observed_at,
            _ => false,
        };
        if !same {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(!turn_task_at(expected@, proposed@, index as int));
                assert(!(forall |i: int| 0 <= i < expected@.len() ==> #[trigger] turn_task_at(expected@, proposed@, i)));
            }
            return false;
        }
        #[cfg(verus_keep_ghost)]
        proof! { assert(turn_task_at(expected@, proposed@, index as int)); }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum InterruptEvidence<'a> {
    Missed {
        completed: bool,
        delivery: LedgerDelivery,
        active: Option<u64>,
        turn: u64,
    },
    Ended {
        interrupt: bool,
        operation: DispatchStamp<'a>,
        retained: DispatchStamp<'a>,
        observed: LedgerDelivery,
        target: Option<u64>,
        status: FinishStatus,
        failure: bool,
        observation: Option<LedgerDelivery>,
        lease: TurnClaim<'a>,
        claim: TurnClaim<'a>,
        now: Option<u64>,
        expiry: Option<u64>,
        ready: bool,
        active: Option<u64>,
        runtime: Option<u64>,
        turn: Option<u64>,
    },
    Verified {
        missed: bool,
        status: Option<FinishStatus>,
    },
}

// Rule — Require exact evidence of a missed or ended Interrupt before publishing its cutoff.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures turn_interrupt_evidence_result(evidence, accepted),
))]
pub fn turn_interrupt_evidence(evidence: InterruptEvidence<'_>) -> bool {
    use LedgerDelivery::*;
    match evidence {
        InterruptEvidence::Missed { completed, delivery, active, turn } =>
            completed && matches!(delivery, WriteConfirmed) && active != Some(turn),
        InterruptEvidence::Ended {
            interrupt, operation, retained, observed, target, status, failure, observation,
            lease, claim, now, expiry, ready, active, runtime, turn,
        } => {
            let delivery = matches!((operation.delivery, observed),
                (DispatchFenced, DispatchFenced) | (RecoveryRequired, RecoveryRequired));
            let compatible = match observation {
                None | Some(DispatchFenced) => true,
                Some(value) => matches!((value, observed), (RecoveryRequired, RecoveryRequired)),
            };
            interrupt && delivery && operation.sequence == retained.sequence
                && operation.fenced_at == retained.fenced_at && operation.generation == retained.generation
                && operation.turn == retained.turn && matches!(retained.delivery, DispatchFenced)
                && target == Some(operation.turn) && matches!(status, FinishStatus::InProgress)
                && !failure && compatible
                && evidence_key_matches(EvidenceKey { claim, dispatch: None },
                    Some(EvidenceKey { claim: lease, dispatch: None }))
                && matches!((now, expiry), (Some(at), Some(end)) if at >= end)
                && ready && active.is_none() && runtime == Some(operation.generation)
                && turn == Some(operation.turn)
        }
        InterruptEvidence::Verified { missed, status } =>
            matches!((missed, status),
                (true, Some(FinishStatus::Completed)) | (false, Some(FinishStatus::InProgress))),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum DeferredSource {
    Remaining { retry: Option<u64>, now: Option<u64> },
    Retry {
        allowed: bool,
        clock: TurnClock,
        stopping: bool,
        ready: bool,
        active: Option<u64>,
        attempts: usize,
        limit: usize,
        dispatch: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeferredAction {
    Wait(u64),
    Revoked,
    Expired,
    AgentUnavailable,
    AuthorityUnavailable,
    Corrupt,
    Requeue(u64),
}

// Rule — Preserve the first refusal and the original bounded backoff for a deferred source.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures turn_deferred_result(source, action),
))]
pub fn turn_deferred(source: DeferredSource) -> DeferredAction {
    use DeferredAction::*;
    match source {
        DeferredSource::Remaining { retry, now } => {
            match (retry, now) {
                (Some(until), Some(at)) if until > at => Wait(until - at),
                _ => Wait(0),
            }
        }
        DeferredSource::Retry { allowed, clock, stopping, ready, active, attempts, limit, dispatch } => {
            if !allowed {
                Revoked
            } else if matches!((clock.now, clock.deadline), (Some(at), Some(end)) if at >= end) {
                Expired
            } else if stopping || !ready || active.is_some() {
                AgentUnavailable
            } else if attempts >= limit {
                AuthorityUnavailable
            } else if !dispatch {
                Corrupt
            } else {
                Requeue(match attempts {
                    0 => 2,
                    1 => 4,
                    2 => 8,
                    3 => 16,
                    4 => 32,
                    5 => 64,
                    6 => 128,
                    _ => 256,
                })
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum WorkerReadiness<C> {
    Ready,
    NeedsPreparation,
    WaitingForActiveTurn,
    WaitingForAttachment,
    Retry,
    Reject(C),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkerCheck<'a, C> {
    Pickup {
        interrupt: bool,
        status: FinishStatus,
        dispatch: bool,
        lease: Option<u64>,
        clock: TurnClock,
    },
    Missing { funding: bool },
    Identity { expected: &'a str, observed: &'a str },
    Retained { status: FinishStatus, dispatch: bool },
    Deferred { delay: u64, expired: bool },
    Awaiting { status: FinishStatus, dispatch: bool, lease: Option<u64>, now: Option<u64> },
    Owner { followup: bool, interrupt: bool, expired: bool, configured: bool },
    Adoption { ready: bool, deferred: bool },
    Readiness { expired: bool },
    Checked { reply: WorkerReadiness<C> },
    Authority { revival: bool },
    Scope { available: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkerStep<C> {
    UsePickup,
    Read,
    Stop,
    RecheckFunding,
    Corrupt,
    Funding,
    Terminal,
    Reconcile,
    CheckDelay,
    Wait(u64),
    CheckClaim,
    CheckOwner,
    InspectOwner,
    CheckLocal,
    Cooldown,
    CheckReadiness,
    Timeout,
    Authorize,
    Prepare,
    WaitForTurn,
    Retry,
    Reject(C),
    Acquire,
    Drive,
}

// Rule — Route the exact observed command through funding, ownership and readiness before a claim.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_worker_result(check, step),
))]
pub fn turn_worker<C: Copy>(check: WorkerCheck<'_, C>) -> WorkerStep<C> {
    use WorkerStep::*;
    match check {
        WorkerCheck::Pickup { interrupt, status, dispatch, lease, clock } => {
            let busy = matches!((clock.now, lease), (Some(at), Some(end)) if at < end);
            let expired = matches!((clock.now, clock.deadline), (Some(at), Some(end)) if at >= end);
            if interrupt && matches!(status, FinishStatus::Queued) && !dispatch && !busy && !expired {
                UsePickup
            } else {
                Read
            }
        }
        WorkerCheck::Missing { funding } => if funding { RecheckFunding } else { Stop },
        WorkerCheck::Identity { expected, observed } => if expected == observed { Funding } else { Corrupt },
        WorkerCheck::Retained { status, dispatch } => {
            if matches!(status, FinishStatus::Completed | FinishStatus::Failed | FinishStatus::Cancelled) {
                Terminal
            } else if dispatch {
                Reconcile
            } else {
                CheckDelay
            }
        }
        WorkerCheck::Deferred { delay, expired } => {
            if delay > 0 && !expired { Wait(delay) } else { CheckClaim }
        }
        WorkerCheck::Awaiting { status, dispatch, lease, now } => {
            let held = matches!((now, lease), (Some(at), Some(end)) if at < end);
            if matches!(status, FinishStatus::Queued) && !dispatch && !held { CheckOwner } else { Stop }
        }
        WorkerCheck::Owner { followup, interrupt, expired, configured } => {
            if (followup || interrupt) && !expired && configured { InspectOwner } else { CheckReadiness }
        }
        WorkerCheck::Adoption { ready, deferred } => {
            if !ready || deferred { Cooldown } else { CheckLocal }
        }
        WorkerCheck::Readiness { expired } => if expired { Timeout } else { Authorize },
        WorkerCheck::Checked { reply } => match reply {
            WorkerReadiness::Ready => Acquire,
            WorkerReadiness::NeedsPreparation => Prepare,
            WorkerReadiness::WaitingForActiveTurn | WorkerReadiness::WaitingForAttachment => WaitForTurn,
            WorkerReadiness::Retry => Retry,
            WorkerReadiness::Reject(code) => Reject(code),
        },
        WorkerCheck::Authority { revival } => if revival { Corrupt } else { Acquire },
        WorkerCheck::Scope { available } => if available { Drive } else { Cooldown },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReadbackPair<'a, T> {
    Receipt {
        original: &'a T,
        observed: &'a T,
        admitted: &'a str,
        actual_admission: &'a str,
        order: u64,
        actual_order: u64,
        cursor: u64,
        actual_cursor: u64,
    },
    Command {
        original: &'a T,
        observed: &'a T,
        key: &'a str,
        actual_key: &'a str,
        revision: u64,
        actual_revision: u64,
        target: Option<u64>,
        actual_target: Option<u64>,
    },
}

// Rule — Compare readback coordinates and the original complete receipt or command without encoding it.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    requires turn_readback_single_answer(pair, equal),
    ensures turn_readback_result(pair, equal, matches),
))]
pub fn turn_readback<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    pair: ReadbackPair<'a, T>,
    equal: F,
) -> bool {
    match pair {
        ReadbackPair::Receipt {
            original, observed, admitted, actual_admission, order, actual_order, cursor, actual_cursor,
        } => admitted == actual_admission && order == actual_order && cursor == actual_cursor
            && equal(original, observed),
        ReadbackPair::Command {
            original, observed, key, actual_key, revision, actual_revision, target, actual_target,
        } => key == actual_key && revision == actual_revision && target == actual_target
            && equal(original, observed),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum Verification<'a> {
    Prefix { message: bool, first: bool, sequence: u64, turn: u64 },
    Status {
        agent: &'a str,
        last: u64,
        cursor: u64,
        fence_seen: bool,
        turn_seen: bool,
        expected: EvidenceKey<'a>,
        observed: Option<EvidenceKey<'a>>,
        previous: Option<u64>,
        deferred: bool,
    },
    Terminal {
        status: FinishStatus,
        stored: FinishStatus,
        failure: Option<(u8, &'a str)>,
        recorded: Option<(u8, &'a str)>,
        delivery: LedgerDelivery,
        observation: Option<LedgerDelivery>,
    },
    Pending { status: FinishStatus },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VerificationStep {
    Invalid,
    Corrupt,
    Start(u64),
    Verified,
    Match,
    Mismatch,
    Retain,
    Apply,
}

// Rule — Authenticate a complete event stream and its terminal observation before using it.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_verification_result(facts, step),
))]
pub fn turn_verification(facts: Verification<'_>) -> VerificationStep {
    use VerificationStep::*;
    match facts {
        Verification::Prefix { message, first, sequence, turn } => {
            if !message || first || sequence.checked_add(1) != Some(turn) {
                return Invalid;
            }
            match sequence.checked_sub(1) {
                Some(cursor) => Start(cursor),
                None => Corrupt,
            }
        }
        Verification::Status {
            agent, last, cursor, fence_seen, turn_seen, expected, observed, previous, deferred,
        } => {
            if agent != expected.claim.agent || last != cursor || !fence_seen || !turn_seen
                || observed.is_none() || !evidence_key_matches(expected, observed)
                || matches!(previous, Some(prior) if prior > cursor) || deferred
            {
                Corrupt
            } else {
                Verified
            }
        }
        Verification::Terminal { status, stored, failure, recorded, delivery, observation } => {
            let terminal = matches!((status, stored),
                (FinishStatus::Completed, FinishStatus::Completed)
                    | (FinishStatus::Failed, FinishStatus::Failed)
                    | (FinishStatus::Cancelled, FinishStatus::Cancelled));
            let same_failure = match (failure, recorded) {
                (None, None) => true,
                (Some((code, at)), Some((other, time))) => code == other && at == time,
                _ => false,
            };
            let exact = matches!((delivery, observation),
                (LedgerDelivery::DispatchFenced, Some(LedgerDelivery::DispatchFenced))
                    | (LedgerDelivery::WriteConfirmed, Some(LedgerDelivery::WriteConfirmed))
                    | (LedgerDelivery::ExecutionObserved, Some(LedgerDelivery::ExecutionObserved))
                    | (LedgerDelivery::PreWriteFailed, Some(LedgerDelivery::PreWriteFailed))
                    | (LedgerDelivery::RecoveryRequired, Some(LedgerDelivery::RecoveryRequired))
                    | (LedgerDelivery::RuntimeLost, Some(LedgerDelivery::RuntimeLost)));
            if terminal && same_failure && exact { Match } else { Mismatch }
        }
        Verification::Pending { status } => {
            if matches!(status, FinishStatus::Completed) { Retain } else { Apply }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ProfileSkill<'a> {
    pub source: u8,
    pub id: &'a str,
    pub version: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct TurnProfile<'a> {
    pub id: &'a str,
    pub revision: u32,
    pub digest: &'a str,
    pub isolated: bool,
    pub model: Option<&'a str>,
    pub effort: u8,
    pub permission: u8,
    pub prompt: &'a str,
    pub skills: &'a [ProfileSkill<'a>],
}

// Rule — Preserve the pinned profile and ordered skill versions across execution authority checks.
#[cfg_attr(verus_keep_ghost, verus_spec(equal =>
    ensures turn_profile_result(expected, observed, equal),
))]
pub fn turn_profile(expected: TurnProfile<'_>, observed: TurnProfile<'_>) -> bool {
    let model = match (expected.model, observed.model) {
        (Some(left), Some(right)) => left == right,
        (None, None) => true,
        _ => false,
    };
    if expected.id != observed.id || expected.revision != observed.revision
        || expected.digest != observed.digest || expected.isolated != observed.isolated
        || !model || expected.effort != observed.effort || expected.permission != observed.permission
        || expected.prompt != observed.prompt || expected.skills.len() != observed.skills.len()
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= expected.skills.len(),
            expected.skills.len() == observed.skills.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] turn_profile_skill(expected, observed, i),
        decreases expected.skills.len() - index,
    ))]
    while index < expected.skills.len() {
        let left = expected.skills[index];
        let right = observed.skills[index];
        let version = match (left.version, right.version) {
            (Some(a), Some(b)) => a == b,
            (None, None) => true,
            _ => false,
        };
        if left.source != right.source || left.id != right.id || !version {
            #[cfg(verus_keep_ghost)]
            proof! { assert(!turn_profile_skill(expected, observed, index as int)); }
            return false;
        }
        #[cfg(verus_keep_ghost)]
        proof! { assert(turn_profile_skill(expected, observed, index as int)); }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ExecutionProof<'a> {
    Actor {
        valid: bool,
        api: bool,
        ui: bool,
        sandbox: bool,
        binding_only: bool,
        binding: bool,
        subject: Option<&'a str>,
        caller: &'a str,
        delegated: bool,
        delegation_authority: bool,
    },
    Personal { owner: TurnOwner<'a>, caller: &'a str, delegated: bool },
    Guild { valid: bool, launch: bool, message: bool, interrupt: bool },
    Grant { admits: bool, interrupts: bool },
    Owner { scope: TurnOwner<'a>, envelope: TurnOwner<'a> },
    Binding { proof: bool, binding: bool, launch: bool, guild: bool },
}

// Rule — Keep the exact actor, resource owner and authority class when issuing an execution fence.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures turn_execution_proof_result(facts, allowed),
))]
pub fn turn_execution_proof(facts: ExecutionProof<'_>) -> bool {
    match facts {
        ExecutionProof::Actor {
            valid, api, ui, sandbox, binding_only, binding, subject, caller, delegated,
            delegation_authority,
        } => valid && (api || ui) && (sandbox || (binding_only && binding && api))
            && matches!(subject, Some(actor) if actor == caller)
            && (!delegated || (api && delegation_authority)),
        ExecutionProof::Personal { owner, caller, delegated } =>
            matches!(owner, TurnOwner::Person(person) if person == caller) && !delegated,
        ExecutionProof::Guild { valid, launch, message, interrupt } =>
            valid && launch && (message || interrupt),
        ExecutionProof::Grant { admits, interrupts } => admits || interrupts,
        ExecutionProof::Owner { scope, envelope } => match (scope, envelope) {
            (TurnOwner::Person(left), TurnOwner::Person(right))
            | (TurnOwner::Organization(left), TurnOwner::Organization(right)) => left == right,
            _ => false,
        },
        ExecutionProof::Binding { proof, binding, launch, guild } =>
            proof || (!binding && launch == guild),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ApprovalDisposition {
    Dormant,
    Armed,
    Terminal,
    Superseded,
}

// Rule — An approval wait belongs only to an open timeout disposition.
#[cfg_attr(verus_keep_ghost, verus_spec(open =>
    ensures turn_timeout_open_result(disposition, open),
))]
pub fn turn_timeout_open(disposition: ApprovalDisposition) -> bool {
    matches!(disposition, ApprovalDisposition::Dormant | ApprovalDisposition::Armed)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetainedClaim<'a> {
    pub identity: TurnClaim<'a>,
    pub holder_has_text: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetainedDispatch<'a> {
    pub claim: RetainedClaim<'a>,
    pub sequence: u64,
    pub turn: u64,
    pub generation: u64,
    pub timestamp: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetainedWork<'a> {
    pub agent: &'a str,
    pub command: &'a str,
    pub status: FinishStatus,
    pub observation: Option<u64>,
    pub lease: Option<(RetainedClaim<'a>, Option<u64>)>,
    pub dispatch: Option<RetainedDispatch<'a>>,
    pub failure: Option<Option<u64>>,
}

// Rule — Validate a retained command's observation, lease, dispatch and failure in ledger order.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures turn_retained_work_result(work, valid),
))]
pub fn turn_retained_work(work: RetainedWork<'_>) -> bool {
    if let Some(cursor) = work.observation {
        match work.dispatch {
            Some(dispatch) if cursor >= dispatch.sequence => {}
            _ => return false,
        }
    }
    if let Some((claim, expires)) = work.lease {
        if claim.identity.fence == 0 || !claim.holder_has_text
            || claim.identity.agent != work.agent || claim.identity.command != work.command
            || expires.is_none()
            || matches!(work.status, FinishStatus::Completed | FinishStatus::Failed | FinishStatus::Cancelled)
        {
            return false;
        }
    }
    if let Some(dispatch) = work.dispatch {
        if dispatch.claim.identity.agent != work.agent || dispatch.claim.identity.command != work.command
            || dispatch.claim.identity.fence == 0 || !dispatch.claim.holder_has_text
            || dispatch.sequence == 0 || dispatch.turn == 0 || dispatch.generation == 0
            || dispatch.timestamp.is_none()
        {
            return false;
        }
    }
    if matches!(work.status, FinishStatus::Queued) && (work.dispatch.is_some() || work.failure.is_some()) {
        return false;
    }
    !matches!(work.failure, Some(None))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetainedAttempt<'a> {
    pub claim: TurnClaim<'a>,
    pub generation: u64,
    pub delivery: LedgerDelivery,
    pub operation: u64,
    pub turn: u64,
    pub cursor: u64,
    pub fingerprint: &'a str,
    pub fenced_at: Option<u64>,
    pub failed_at: Option<u64>,
    pub retry_at: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AttemptHistory<'a> {
    pub agent: &'a str,
    pub command: &'a str,
    pub fingerprint: &'a str,
    pub limit: usize,
    pub continuation: bool,
    pub attempts: &'a [RetainedAttempt<'a>],
    pub current_operation: Option<u64>,
}

// Rule — Validate each retained deferred attempt and leave the next dispatch beyond its last failure.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures turn_attempt_history_result(history, valid),
))]
pub fn turn_attempt_history(history: AttemptHistory<'_>) -> bool {
    if history.attempts.len() > history.limit || (!history.attempts.is_empty() && !history.continuation) {
        return false;
    }
    let mut index = 0;
    let mut previous = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= history.attempts.len(),
            history.attempts.len() <= history.limit,
            history.attempts.len() == 0 || history.continuation,
            previous == attempt_predecessor(history, index as int),
            forall |i: int| 0 <= i < index ==> #[trigger] turn_retained_attempt(history, i),
        decreases history.attempts.len() - index,
    ))]
    while index < history.attempts.len() {
        let row = history.attempts[index];
        let timestamps = match (row.fenced_at, row.failed_at, row.retry_at) {
            (Some(fence), Some(failed), Some(retry)) =>
                fence <= failed && retry > failed && retry.saturating_sub(failed) <= 300,
            _ => false,
        };
        if row.claim.command != history.command || row.claim.agent != history.agent
            || row.claim.fence == 0 || row.claim.holder.is_empty() || row.generation == 0
            || !matches!(row.delivery, LedgerDelivery::DispatchFenced)
            || row.operation <= previous || row.operation.checked_add(1) != Some(row.turn)
            || row.cursor <= row.turn || row.fingerprint != history.fingerprint || !timestamps
        {
            #[cfg(verus_keep_ghost)]
            proof! { assert(!turn_retained_attempt(history, index as int)); }
            return false;
        }
        #[cfg(verus_keep_ghost)]
        proof! { assert(turn_retained_attempt(history, index as int)); }
        previous = row.cursor;
        index += 1;
    }
    !matches!(history.current_operation, Some(operation) if operation <= previous)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetainedMessage {
    pub append: bool,
    pub external_event: bool,
    pub has_metadata: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum RetainedRecord<'a> {
    Continuation {
        valid: bool,
        grant: Option<u64>,
        binding_generation: u64,
        binding_authority: bool,
        command: Option<RetainedMessage>,
    },
    Envelope {
        schema: u16,
        expected_schema: u16,
        command: &'a str,
        agent: &'a str,
        correlation_len: usize,
        correlation_has_text: bool,
        authority_has_text: bool,
        policy: u64,
        grant: Option<u64>,
        replay_principal: bool,
    },
    Fingerprint { stored: &'a str, canonical: &'a str },
    Receipt { order: u64, admission: Option<u64>, message: bool, response: Option<&'a str> },
    Lifetime {
        key: &'a [u8],
        revision: u64,
        admission: Option<u64>,
        deadline: Option<u64>,
        source_expiry: Option<u64>,
    },
}

// Rule — Validate retained envelope, receipt and lifetime with the original fingerprint and clock.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures turn_retained_record_result(record, valid),
))]
pub fn turn_retained_record(record: RetainedRecord<'_>) -> bool {
    match record {
        RetainedRecord::Continuation {
            valid, grant, binding_generation, binding_authority, command,
        } => valid && grant == Some(binding_generation) && binding_authority
            && matches!(command, Some(RetainedMessage { append: true, external_event: false, has_metadata: false })),
        RetainedRecord::Envelope {
            schema, expected_schema, command, agent, correlation_len, correlation_has_text,
            authority_has_text, policy, grant, replay_principal,
        } => schema == expected_schema && !command.is_empty() && !agent.is_empty()
            && correlation_has_text && correlation_len <= 256 && authority_has_text
            && policy > 0 && grant != Some(0) && replay_principal,
        RetainedRecord::Fingerprint { stored, canonical } => stored == canonical,
        RetainedRecord::Receipt { order, admission, message, response } => {
            order > 0 && admission.is_some()
                && match response {
                    Some(id) => !id.is_empty(),
                    None => !message,
                }
        }
        RetainedRecord::Lifetime { key, revision, admission, deadline, source_expiry } => {
            if key.len() != 64 || revision == 0 {
                return false;
            }
            if !retained_key_matches(key) {
                return false;
            }
            match (admission, deadline) {
                (Some(start), Some(end)) =>
                    end > start && (match source_expiry {
                        Some(source) => end <= source && end.saturating_sub(start) <= 86_400,
                        None => true,
                    }),
                _ => false,
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum TurnParentPhase {
    Active,
    Paused,
    Transition,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum AttachmentReply {
    NotFound,
    StaleGeneration,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RuntimeConversation<'a> {
    pub id: &'a str,
    pub has_text: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum PromptPhase {
    Ready,
    Paused,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum TurnExecution<'a> {
    Parent {
        checkpoint: bool,
        claimed: bool,
        phase: TurnParentPhase,
        operation: Option<bool>,
    },
    ParentIdentity {
        agent_parent: &'a str,
        agent_owner: &'a str,
        parent: Option<(&'a str, &'a str)>,
    },
    First { delivery: Option<FirstSend>, dispatch_only: bool },
    Dispatch { installing: bool, delivery: Option<(LedgerDelivery, u64)> },
    Active { permitted: bool, turn: Option<u64> },
    Predecessor { expected: Option<u64>, observed: Option<u64> },
    Runtime { conversation: Option<RuntimeConversation<'a>>, generation: Option<u64> },
    Attachment { claimed: bool, reply: AttachmentReply },
    Prompt { phase: PromptPhase, linear: bool },
    Message { phase: PromptPhase, queues: bool, funded: bool, metadata: bool, task: bool },
    BindReply { conflict: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnExecutionStep<'a> {
    Checkpoint,
    Status,
    ReadOperation,
    CorruptParent,
    Queue,
    Ready,
    ExactParent,
    Reserved,
    DispatchInProgress(u64),
    DispatchRecovery(u64),
    NoActiveTurn,
    ActiveTurn(u64),
    PreviousTurnConflict,
    MissingConversation,
    MissingGeneration,
    Target(&'a str, u64),
    RecoverAttachment,
    RuntimeUnavailable,
    Bind,
    MetadataUnsupported,
    RetryBind,
    ReturnError,
}

// Rule — Preserve the original parent, first-message, exact turn and runtime attachment decisions.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_execution_result(check, step),
))]
pub fn turn_execution(check: TurnExecution<'_>) -> TurnExecutionStep<'_> {
    use TurnExecutionStep::*;
    match check {
        TurnExecution::Parent { checkpoint, claimed, phase, operation } => {
            if checkpoint {
                return Checkpoint;
            }
            if claimed && !matches!(phase, TurnParentPhase::Active) {
                return Status;
            }
            match phase {
                TurnParentPhase::Active => Ready,
                TurnParentPhase::Paused => Queue,
                TurnParentPhase::Transition => match operation {
                    None => ReadOperation,
                    Some(false) => CorruptParent,
                    Some(true) => Queue,
                },
                TurnParentPhase::Other => Status,
            }
        }
        TurnExecution::ParentIdentity { agent_parent, agent_owner, parent } => match parent {
            Some((id, owner)) if id == agent_parent && owner == agent_owner => ExactParent,
            _ => CorruptParent,
        },
        TurnExecution::First { delivery, dispatch_only } => {
            match delivery {
                None | Some(FirstSend::Completed) | Some(FirstSend::Failed) => Ready,
                Some(FirstSend::WriteConfirmed) | Some(FirstSend::ExecutionObserved) => {
                    if dispatch_only { Ready } else { Reserved }
                }
                Some(FirstSend::Queued) | Some(FirstSend::DispatchFenced) | Some(FirstSend::RecoveryRequired) => Reserved,
            }
        }
        TurnExecution::Dispatch { installing, delivery } => {
            if installing {
                return Status;
            }
            match delivery {
                Some((LedgerDelivery::DispatchFenced, sequence)) => DispatchInProgress(sequence),
                Some((LedgerDelivery::RecoveryRequired, sequence)) => DispatchRecovery(sequence),
                _ => Ready,
            }
        }
        TurnExecution::Active { permitted, turn } => {
            if !permitted {
                return Status;
            }
            match turn {
                Some(active) if active > 0 => ActiveTurn(active),
                _ => NoActiveTurn,
            }
        }
        TurnExecution::Predecessor { expected, observed } => {
            if expected == observed { Ready } else { PreviousTurnConflict }
        }
        TurnExecution::Runtime { conversation, generation } => match conversation {
            Some(record) if record.has_text => match generation {
                Some(generation) if generation > 0 => Target(record.id, generation),
                _ => MissingGeneration,
            },
            _ => MissingConversation,
        },
        TurnExecution::Prompt { phase, linear } => {
            if matches!(phase, PromptPhase::Ready) || (!linear && matches!(phase, PromptPhase::Paused)) {
                Ready
            } else {
                Status
            }
        }
        TurnExecution::Message { phase, queues, funded, metadata, task } => {
            let queued = queues || matches!(phase, PromptPhase::Paused);
            if queued && funded {
                Checkpoint
            } else if queued && (metadata || task) {
                MetadataUnsupported
            } else {
                match phase {
                    PromptPhase::Ready => if queues { Queue } else { Bind },
                    PromptPhase::Paused => Queue,
                    PromptPhase::Other => Status,
                }
            }
        }
        TurnExecution::BindReply { conflict } => if conflict { RetryBind } else { ReturnError },
        TurnExecution::Attachment { claimed, reply } => match reply {
            AttachmentReply::NotFound | AttachmentReply::StaleGeneration => {
                if claimed { RecoverAttachment } else { RuntimeUnavailable }
            }
            AttachmentReply::Unavailable => RuntimeUnavailable,
        },
    }
}

/// A completion is identified by the actual log variant and its original coordinates.
// Rule — Return the original Agent and turn only for the exact completion variant.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires turn_completed_entry_single_answer(observed, completed, same_kind),
    ensures turn_completed_entry_result(agent, turn, observed, completed, same_kind, result),
))]
pub fn turn_completed_entry<'entry, 'tag, T, F: Fn(&'tag T, &'tag T) -> bool>(
    agent: &'entry str,
    turn: Option<u64>,
    observed: &'tag T,
    completed: &'tag T,
    same_kind: F,
) -> Option<(&'entry str, u64)> {
    if same_kind(observed, completed) {
        match turn {
            Some(sequence) => Some((agent, sequence)),
            None => None,
        }
    } else {
        None
    }
}

// Rule — Require exactly 64 lowercase hexadecimal bytes in a retained key.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures retained_key_matches_result(key, valid),
))]
pub fn retained_key_matches(key: &[u8]) -> bool {
    if key.len() != 64 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= key.len(),
            key.len() == 64,
            forall |i: int| 0 <= i < index ==> #[trigger] retained_key_byte(key@[i]),
        decreases key.len() - index,
    ))]
    while index < key.len() {
        let byte = key[index];
        if !matches!(byte, b'0'..=b'9' | b'a'..=b'f') {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(!retained_key_byte(key@[index as int]));
                assert(!(forall |i: int| 0 <= i < key@.len() ==> #[trigger] retained_key_byte(key@[i])));
            }
            return false;
        }
        #[cfg(verus_keep_ghost)]
        proof! { assert(retained_key_byte(key@[index as int])); }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ContinuationValidation<'a> {
    Header {
        parent: &'a str,
        response: &'a str,
        fingerprint: &'a [u8],
        binding_generation: u64,
        source_generation: Option<u64>,
        source_expiry: i64,
        artifact: &'a [u8],
        proof_object: bool,
    },
    Encoded(Option<usize>),
}

// Rule — Require the stored continuation header and a bounded encoded proof object.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures turn_continuation_validation_result(input, valid),
))]
pub fn turn_continuation_validation(input: ContinuationValidation<'_>) -> bool {
    match input {
        ContinuationValidation::Header {
            parent, response, fingerprint, binding_generation, source_generation,
            source_expiry, artifact, proof_object,
        } => {
            if parent.is_empty() || response.is_empty()
                || fingerprint.len() != 64 || !retained_key_matches(fingerprint)
                || binding_generation == 0 || source_generation == Some(0) || source_expiry <= 0
                || artifact.is_empty() || artifact.len() > 128
            {
                return false;
            }
            let mut index = 0;
            #[cfg_attr(verus_keep_ghost, verus_spec(
                invariant
                    input == (ContinuationValidation::Header {
                        parent, response, fingerprint, binding_generation, source_generation,
                        source_expiry, artifact, proof_object,
                    }),
                    continuation_fields(parent, response, fingerprint, binding_generation,
                        source_generation, source_expiry, artifact),
                    index <= artifact.len(),
                    forall |i: int| 0 <= i < index ==> !#[trigger] artifact_control_at(artifact, i),
                decreases artifact.len() - index,
            ))]
            while index < artifact.len() {
                let byte = artifact[index];
                // Unicode Cc comprises U+0000..U+001F and U+007F..U+009F.
                // In UTF-8 the non-ASCII range is C2 followed by 80..9F.
                let control = matches!(byte, 0..=31 | 127)
                    || (byte == 0xc2 && index + 1 < artifact.len()
                        && matches!(artifact[index + 1], 0x80..=0x9f));
                #[cfg(verus_keep_ghost)]
                proof! { assert(control == artifact_control_at(artifact, index as int)); }
                if control {
                    #[cfg(verus_keep_ghost)]
                    proof! { assert(exists |i: int| 0 <= i < artifact@.len()
                        && #[trigger] artifact_control_at(artifact, i)); }
                    return false;
                }
                index += 1;
            }
            proof_object
        }
        ContinuationValidation::Encoded(bytes) => matches!(bytes, Some(bytes) if bytes <= 16_384),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum CanonicalOrder {
    Append,
    At(Option<u64>),
    Latest(u64),
    Interrupted(u64),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum CanonicalInput<'a> {
    Metadata(&'a [(usize, usize)]),
    Order(CanonicalOrder),
    Steer { task: bool, external: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CanonicalRefusal {
    Metadata,
    PreviousTurn,
    InterruptedTurn,
    SteerTask,
    SteerEvent,
}

// Rule — Refuse oversized metadata, invalid queue coordinates and unsupported Steer content.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures turn_canonical_command_result(input, result),
))]
pub fn turn_canonical_command(input: CanonicalInput<'_>) -> Result<(), CanonicalRefusal> {
    match input {
        CanonicalInput::Metadata(entries) => {
            if entries.len() > 16 {
                return Err(CanonicalRefusal::Metadata);
            }
            let mut index = 0;
            #[cfg_attr(verus_keep_ghost, verus_spec(
                invariant
                    input == CanonicalInput::Metadata(entries),
                    index <= entries.len(),
                    entries.len() <= 16,
                    forall |i: int| 0 <= i < index ==> #[trigger] canonical_metadata_at(entries, i),
                decreases entries.len() - index,
            ))]
            while index < entries.len() {
                let (key, value) = entries[index];
                if key > 64 || value > 512 {
                    #[cfg(verus_keep_ghost)]
                    proof! {
                        assert(!canonical_metadata_at(entries, index as int));
                        assert(!(forall |i: int| 0 <= i < entries@.len() ==> #[trigger] canonical_metadata_at(entries, i)));
                    }
                    return Err(CanonicalRefusal::Metadata);
                }
                #[cfg(verus_keep_ghost)]
                proof! { assert(canonical_metadata_at(entries, index as int)); }
                index += 1;
            }
            Ok(())
        }
        CanonicalInput::Order(CanonicalOrder::At(Some(0))) =>
            Err(CanonicalRefusal::PreviousTurn),
        CanonicalInput::Order(CanonicalOrder::Latest(sequence)) => {
            if sequence == 0 || sequence > i64::MAX as u64 {
                Err(CanonicalRefusal::PreviousTurn)
            } else {
                Ok(())
            }
        }
        CanonicalInput::Order(CanonicalOrder::Interrupted(sequence)) => {
            if sequence == 0 || sequence > i64::MAX as u64 {
                Err(CanonicalRefusal::InterruptedTurn)
            } else {
                Ok(())
            }
        }
        CanonicalInput::Order(_) => Ok(()),
        CanonicalInput::Steer { task, external } => {
            if task {
                Err(CanonicalRefusal::SteerTask)
            } else if external {
                Err(CanonicalRefusal::SteerEvent)
            } else {
                Ok(())
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum AnswerContextCheck<'a> {
    Stored { answer: Option<&'a str>, predecessor: Option<u64> },
    Decimal { stored: &'a str, decoded: Option<(u64, &'a str)> },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnswerContextStep<'a> {
    Absent,
    Invalid,
    Parse { turn: u64, value: &'a str },
    Validate(u64),
}

// Rule — Only an explicit predecessor permits the original answer reference; accept only its exact decimal rendering.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_answer_context_result(check, step),
))]
pub fn turn_answer_context(check: AnswerContextCheck<'_>) -> AnswerContextStep<'_> {
    use AnswerContextStep::*;
    match check {
        AnswerContextCheck::Stored { answer, predecessor } => match (answer, predecessor) {
            (None, _) => Absent,
            (Some(value), Some(turn)) => Parse { turn, value },
            (Some(_), None) => Invalid,
        },
        AnswerContextCheck::Decimal { stored, decoded } => match decoded {
            Some((sequence, canonical)) if stored == canonical => Validate(sequence),
            _ => Invalid,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ClaimedLedger<T, E> {
    Validated { validation: Result<(), E>, value: T },
    Lease(Option<T>),
    Held { validation: Result<(), E>, claim: T, dispatched: bool },
    Effective(Result<T, E>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimedLedgerRefusal {
    Corrupt,
    Conflict,
}

// Rule — Preserve the actual held claim and effective command, and return the original refusal class at each stage.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures turn_claimed_ledger_result(&check, result),
))]
pub fn turn_claimed_ledger<T, E>(check: ClaimedLedger<T, E>) -> Result<T, ClaimedLedgerRefusal> {
    match check {
        ClaimedLedger::Validated { validation: Ok(()), value } => Ok(value),
        ClaimedLedger::Validated { validation: Err(_), .. } => Err(ClaimedLedgerRefusal::Corrupt),
        ClaimedLedger::Lease(Some(claim)) => Ok(claim),
        ClaimedLedger::Held { validation: Ok(()), claim, dispatched: false } => Ok(claim),
        ClaimedLedger::Effective(Ok(command)) => Ok(command),
        _ => Err(ClaimedLedgerRefusal::Conflict),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeferredRefusals<C> {
    pub revoked: C,
    pub expired: C,
    pub agent: C,
    pub authority: C,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DeferredWrite<'a, C, D> {
    Decision { action: DeferredAction, codes: DeferredRefusals<C>, now: &'a str },
    Taken(Option<D>),
    Attempt {
        dispatch: D,
        failure: Option<u64>,
        original_time: &'a str,
        fingerprint: &'a str,
        cursor: u64,
        delay: u64,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DeferredWritePlan<'a, C, D> {
    Record { code: C, at: &'a str },
    ReadAttempt(u64),
    ReadFailure(D),
    Append { dispatch: D, at: &'a str, fingerprint: &'a str, cursor: u64, retry_at: u64 },
    Corrupt,
}

// Rule — Publish the exact refusal, or preserve the retained attempt and add its bounded delay to the original failure.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures turn_deferred_write_result(&input, plan),
))]
pub fn turn_deferred_write<'a, C, D>(input: DeferredWrite<'a, C, D>) -> DeferredWritePlan<'a, C, D> {
    use DeferredAction::*;
    use DeferredWritePlan::{Append, ReadAttempt, ReadFailure, Record};
    match input {
        DeferredWrite::Decision { action, codes, now } => {
            let code = match action {
                Revoked => codes.revoked,
                Expired => codes.expired,
                AgentUnavailable => codes.agent,
                AuthorityUnavailable => codes.authority,
                Requeue(delay) => return ReadAttempt(delay),
                Corrupt | Wait(_) => return DeferredWritePlan::Corrupt,
            };
            Record { code, at: now }
        }
        DeferredWrite::Taken(dispatch) => match dispatch {
            Some(dispatch) => ReadFailure(dispatch),
            None => DeferredWritePlan::Corrupt,
        },
        DeferredWrite::Attempt { dispatch, failure, original_time, fingerprint, cursor, delay } => {
            match failure {
                Some(at) => match at.checked_add(delay) {
                    Some(retry_at) => Append { dispatch, at: original_time, fingerprint, cursor, retry_at },
                    None => DeferredWritePlan::Corrupt,
                },
                None => DeferredWritePlan::Corrupt,
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetainedCreditRead<T, E> {
    Decode(Result<T, E>),
    RequireBinding(Result<Option<T>, E>),
    Identity { matches: bool, value: T },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetainedCreditRefusal<E> {
    Corrupt,
    Binding(E),
}

// Rule — An invalid private record is corrupt; preserve an exact existing binding refusal or the original accepted value.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures turn_retained_credit_result(&read, result),
))]
pub fn turn_retained_credit<T, E>(read: RetainedCreditRead<T, E>) -> Result<T, RetainedCreditRefusal<E>> {
    use RetainedCreditRefusal::*;
    match read {
        RetainedCreditRead::Decode(Ok(value)) | RetainedCreditRead::RequireBinding(Ok(Some(value))) =>
            Ok(value),
        RetainedCreditRead::RequireBinding(Err(error)) => Err(Binding(error)),
        RetainedCreditRead::Identity { matches: true, value } => Ok(value),
        _ => Err(Corrupt),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum InterruptObservation {
    MissedWrite,
    EndedDispatch,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum EvidenceCustody<T, E> {
    Prefix { original: T, choice: VerificationStep },
    Status { original: T, choice: VerificationStep },
    Qualified { source: T, allowed: bool },
    End { source: T, observed: Result<FinishStatus, E>, kind: InterruptObservation },
    Pending { fold: T, choice: Result<VerificationStep, E> },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum EvidenceCustodyPlan<T, E> {
    Prefix { original: T, cursor: u64 },
    Verified(T),
    Refused(E),
    Invalid,
    Corrupt,
    None,
    Retain,
    Apply(T),
}

// Rule — Carry the original fold, status or source into the exact evidence continuation.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures turn_evidence_custody_result(&input, plan),
))]
pub fn turn_evidence_custody<T, E>(input: EvidenceCustody<T, E>) -> EvidenceCustodyPlan<T, E> {
    use EvidenceCustodyPlan::*;
    match input {
        EvidenceCustody::Prefix { original, choice } => match choice {
            VerificationStep::Start(cursor) => Prefix { original, cursor },
            VerificationStep::Invalid => Invalid,
            _ => Corrupt,
        },
        EvidenceCustody::Status { original, choice: VerificationStep::Verified } => Verified(original),
        EvidenceCustody::Status { .. } => Corrupt,
        EvidenceCustody::Qualified { source, allowed } => {
            if allowed { Verified(source) } else { None }
        }
        EvidenceCustody::End { source, observed, kind } => {
            match (observed, kind) {
                (Ok(FinishStatus::Completed), InterruptObservation::MissedWrite)
                | (Ok(FinishStatus::InProgress), InterruptObservation::EndedDispatch) => Verified(source),
                (Err(original), _) => Refused(original),
                (Ok(_), _) => None,
            }
        }
        EvidenceCustody::Pending { fold, choice } => match choice {
            Ok(VerificationStep::Retain) => Retain,
            Ok(_) => Apply(fold),
            Err(original) => Refused(original),
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum TurnSkillState {
    Pending,
    Installed,
    Failed,
}

// Rule — Only an actual pending skill installation blocks conversation execution.
#[cfg_attr(verus_keep_ghost, verus_spec(blocked =>
    ensures turn_pending_skill_result(rows, blocked),
))]
pub fn turn_pending_skill(rows: &[TurnSkillState]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= rows.len(),
            forall |i: int| 0 <= i < index ==> !(#[trigger] turn_pending_skill_at(rows, i)),
        decreases rows.len() - index,
    ))]
    while index < rows.len() {
        if matches!(rows[index], TurnSkillState::Pending) {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(turn_pending_skill_at(rows, index as int));
                assert(exists |i: int| 0 <= i < rows@.len() && #[trigger] turn_pending_skill_at(rows, i));
            }
            return true;
        }
        #[cfg(verus_keep_ghost)]
        proof! { assert(!turn_pending_skill_at(rows, index as int)); }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContentState {
    pub bytes: usize,
    pub meaningful: bool,
    pub external: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ContentCheck<'a> {
    Count(usize),
    Text { state: ContentState, text_bytes: usize, meaningful: Option<bool>, follows_text: bool, limit: usize },
    Event(ContentState),
    EventBytes { state: ContentState, reference_bytes: usize },
    Attachment { state: ContentState, id_ok: bool, media_ok: bool, has_slash: bool, fingerprint: &'a [u8], size: u64 },
    Finish { state: ContentState, task: bool, limit: usize },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContentAction {
    Read,
    InvalidCount,
    TooLarge,
    ReadText,
    Merge(ContentState),
    Append(ContentState),
    RepeatedEvent,
    InvalidAttachment,
    Empty,
    EventTask,
    ValidateTask,
}

// Rule — Validate and assemble retained input in its original order, preserving the first refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures turn_canonical_content_result(check, action),
))]
pub fn turn_canonical_content(check: ContentCheck<'_>) -> ContentAction {
    use ContentAction::*;
    match check {
        ContentCheck::Count(count) => {
            if count == 0 || count > 32 { InvalidCount } else { Read }
        }
        ContentCheck::Text { state, text_bytes, meaningful, follows_text, limit } => {
            let Some(bytes) = state.bytes.checked_add(text_bytes) else {
                return TooLarge;
            };
            if bytes > limit {
                return TooLarge;
            }
            let Some(meaningful) = meaningful else {
                return ReadText;
            };
            let next = ContentState { bytes, meaningful: state.meaningful || meaningful, external: state.external };
            if follows_text { Merge(next) } else { Append(next) }
        }
        ContentCheck::Event(state) => {
            if state.external { RepeatedEvent } else { Read }
        }
        ContentCheck::EventBytes { state, reference_bytes } => {
            match state.bytes.checked_add(reference_bytes) {
                Some(bytes) => Append(ContentState { bytes, meaningful: state.meaningful, external: true }),
                None => TooLarge,
            }
        }
        ContentCheck::Attachment { state, id_ok, media_ok, has_slash, fingerprint, size } => {
            if id_ok && media_ok && has_slash && fingerprint.len() == 64
                && retained_key_matches(fingerprint) && size > 0
            {
                Append(ContentState { meaningful: true, ..state })
            } else {
                InvalidAttachment
            }
        }
        ContentCheck::Finish { state, task, limit } => {
            if state.bytes > limit {
                TooLarge
            } else if !state.meaningful {
                Empty
            } else if state.external && task {
                EventTask
            } else {
                ValidateTask
            }
        }
    }
}
