#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reopen_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReopenOperation {
    Revive,
    Update,
    Other,
}

/// The action distinguishes the target image from the anchored rollback image.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ReopenAttempt {
    Revive,
    UpdateTarget,
    UpdateRollback { deadline_at_ms: i64 },
}

// Rule — CLAUDE.md §5, Runtime identity and persistent homes. Rollback has its own deadline and phase, and remains part of the numbered update.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reopen_attempt_policy_rule(attempt, operation_deadline_ms, result)))]
pub fn reopen_attempt_policy(
    attempt: ReopenAttempt,
    operation_deadline_ms: i64,
) -> (ReopenOperation, bool, i64) {
    match attempt {
        ReopenAttempt::Revive => (ReopenOperation::Revive, true, operation_deadline_ms),
        ReopenAttempt::UpdateTarget => (ReopenOperation::Update, true, operation_deadline_ms),
        ReopenAttempt::UpdateRollback { deadline_at_ms } => {
            (ReopenOperation::Update, false, deadline_at_ms)
        }
    }
}

// Rule — CLAUDE.md §5, The database is the only authority. Keep the durable effect key separate for each authorized reopen leg.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reopen_action_rule(operation, executing, result)))]
pub fn reopen_action(operation: ReopenOperation, executing: bool) -> Option<&'static str> {
    match (operation, executing) {
        (ReopenOperation::Revive, true) => Some("revive.restore_reopen_batch"),
        (ReopenOperation::Update, true) => Some("update.target.restore_reopen_batch"),
        (ReopenOperation::Update, false) => Some("update.rollback.restore_reopen_batch"),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReopenAdmission<'a> {
    pub operation_matches: bool,
    pub phase_matches: bool,
    pub now_ms: i64,
    pub lease_until_ms: i64,
    pub attempt_deadline_ms: i64,
    pub owner_epoch: u64,
    pub sandbox_id: &'a str,
    pub generation: u64,
    pub boot_id: &'a [u8],
    pub home_valid: bool,
}

// Rule — CLAUDE.md §5, The database is the only authority. Reopen needs live custody for this leg and a fully identified replacement boot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reopen_admission_rule(facts, result)))]
#[allow(clippy::manual_range_contains, clippy::manual_is_ascii_check)]
pub fn admits_reopen(facts: ReopenAdmission<'_>) -> bool {
    if !facts.operation_matches
        || !facts.phase_matches
        || facts.now_ms >= facts.lease_until_ms
        || facts.now_ms >= facts.attempt_deadline_ms
        || facts.owner_epoch == 0
        || facts.sandbox_id.is_empty()
        || facts.generation == 0
        || facts.boot_id.len() != 32
        || !facts.home_valid
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        facts.boot_id.len() == 32,
        0 <= index <= facts.boot_id.len(),
        forall|j: int| 0 <= j < index ==> crate::rules::lower_hex(facts.boot_id@[j]),
        decreases facts.boot_id.len() - index,
    ))]
    while index < facts.boot_id.len() {
        let byte = facts.boot_id[index];
        if !(b'0' <= byte && byte <= b'9' || b'a' <= byte && byte <= b'f') {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — CLAUDE.md §5, The database is the only authority. Use the durable operation key under its original positive fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reopen_origin_rule(originating_fence, recorded, requested, result)))]
pub fn reopen_origin_matches(originating_fence: u64, recorded: &str, requested: &str) -> bool {
    originating_fence != 0 && recorded == requested
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReopenSlot<'a> {
    pub sandbox_id: &'a str,
    pub agent_id: &'a str,
    pub paused: bool,
    pub conversation: Option<&'a str>,
}

// Rule — CLAUDE.md §5, Runtime identity and persistent homes. A batch reopens each selected paused Agent with its original conversation, once.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reopen_slot_rule(slot, sandbox, agent, conversation, previous, result)))]
pub fn admits_reopen_slot(
    slot: ReopenSlot<'_>,
    sandbox: &str,
    agent: &str,
    conversation: &str,
    previous: Option<&str>,
) -> bool {
    slot.sandbox_id == sandbox
        && slot.paused
        && slot.agent_id == agent
        && !conversation.is_empty()
        && slot.conversation == Some(conversation)
        && previous != Some(slot.agent_id)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReopenPosition<'a> {
    pub agent_id: &'a str,
    pub owner: &'a str,
    pub workspace: &'a str,
    pub worktree: &'a str,
    pub revision: u64,
    pub conversation: Option<&'a str>,
    pub sequence: u64,
    pub generation: Option<u64>,
}

// Rule — CLAUDE.md §5, A sandbox in progress is never interrupted. Publication must preserve the admitted Agent lineage and exact output position.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reopen_position_rule(expected, observed, result)))]
pub fn reopen_position_matches(expected: ReopenPosition<'_>, observed: ReopenPosition<'_>) -> bool {
    expected.agent_id == observed.agent_id
        && expected.owner == observed.owner
        && expected.workspace == observed.workspace
        && expected.worktree == observed.worktree
        && expected.revision == observed.revision
        && expected.conversation == observed.conversation
        && expected.sequence == observed.sequence
        && expected.generation == observed.generation
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReopenClaim<'a> {
    pub fence: u64,
    pub operation_id: &'a str,
    pub owner: &'a str,
    pub deadline_ms: i64,
    pub epoch: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReopenCustody {
    Current,
    StaleFence(u64),
    Changed,
}

// Rule — CLAUDE.md §5, The database is the only authority. Refuse a changed fence first. A renewed expiry may extend the original authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reopen_custody_rule(admitted, current, leg_matches, runtime_matches, now_ms, lease_until_ms, attempt_deadline_ms, result)))]
pub fn reopen_custody(
    admitted: ReopenClaim<'_>,
    current: ReopenClaim<'_>,
    leg_matches: bool,
    runtime_matches: bool,
    now_ms: i64,
    lease_until_ms: i64,
    attempt_deadline_ms: i64,
) -> ReopenCustody {
    if current.fence != admitted.fence {
        return ReopenCustody::StaleFence(current.fence);
    }
    if current.operation_id != admitted.operation_id
        || current.owner != admitted.owner
        || current.deadline_ms != admitted.deadline_ms
        || current.epoch != admitted.epoch
        || !leg_matches
        || !runtime_matches
        || now_ms >= lease_until_ms
        || now_ms >= attempt_deadline_ms
    {
        return ReopenCustody::Changed;
    }
    ReopenCustody::Current
}

// Rule — CLAUDE.md §5, The database is the only authority. Replay may send only the payload recorded for this exact runtime handle.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reopen_dispatch_rule(recorded, requested, result)))]
pub fn reopen_dispatch_matches(recorded: (&str, &str), requested: (&str, &str)) -> bool {
    recorded.0 == requested.0 && recorded.1 == requested.1
}

// Rule — CLAUDE.md §5, Runtime identity and persistent homes. Reopen publication needs the expected serving boot with no restore left pending.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reopen_receiver_rule(expected_boot, observed_boot, installed, credentials_ready, restore_pending, result)))]
pub fn reopen_receiver_ready(
    expected_boot: &str,
    observed_boot: &str,
    installed: bool,
    credentials_ready: bool,
    restore_pending: bool,
) -> bool {
    expected_boot == observed_boot && installed && credentials_ready && !restore_pending
}

// Rule — CLAUDE.md §5, A sandbox in progress is never interrupted. Publish only against the complete paused participant set.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reopen_participants_rule(admitted_count, paused_count, positions_match, result)))]
pub fn reopen_participants_match(
    admitted_count: usize,
    paused_count: usize,
    positions_match: bool,
) -> bool {
    admitted_count == paused_count && positions_match
}

// Rule — CLAUDE.md §5, Runtime identity and persistent homes. Only the dispatched runtime handle can publish its reopen receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reopen_handle_rule(dispatched, current, result)))]
pub fn reopen_handle_matches(dispatched: &str, current: &str) -> bool {
    dispatched == current
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReopenReceiver<'a> {
    pub sandbox: &'a str,
    pub generation: u64,
    pub home: &'a str,
    pub boot: &'a str,
    pub originating_fence: u64,
}

// Rule — CLAUDE.md §5, Runtime identity and persistent homes. A receipt's original dispatch must name the current runtime and the same originating fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reopen_provenance_rule(recorded, observed, result)))]
pub fn reopen_provenance_matches(
    recorded: Option<ReopenReceiver<'_>>,
    observed: ReopenReceiver<'_>,
) -> bool {
    let Some(recorded) = recorded else {
        return false;
    };
    recorded.sandbox == observed.sandbox
        && recorded.generation == observed.generation
        && recorded.home == observed.home
        && recorded.boot == observed.boot
        && recorded.originating_fence == observed.originating_fence
}

// Rule — CLAUDE.md §5, Runtime identity and persistent homes. A native reopen can restore choices only for the exact receipt of an idle, unapplied Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_reopen_choice_rule(expected, runtime_operation, fence, application_revision, active_turn, result)))]
pub fn native_reopen_choices(
    expected: Option<(u64, &str)>,
    runtime_operation: &str,
    fence: u64,
    application_revision: Option<u64>,
    active_turn: Option<u64>,
) -> bool {
    match expected {
        Some((lease_fence, operation_key)) => {
            lease_fence == fence
                && operation_key == runtime_operation
                && application_revision.is_none()
                && active_turn.is_none()
        }
        None => false,
    }
}
