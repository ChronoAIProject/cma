//! Decisions for the retained command BSON envelope and Agent reconciliation heads.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("command_row_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const ADMITTED: &str = "admitted";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const PENDING_STARTUP: &str = "pending_startup";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const INTERRUPTED: &str = "interrupted";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RUNNING: &str = "running";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const LEGACY_RUNNING: &str = "in_progress";

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandInteger {
    Int32(i32),
    Int64(i64),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_integer_result(value, result)))]
pub fn command_integer(value: CommandInteger) -> Option<i64> {
    match value {
        CommandInteger::Int32(value) => Some(i64::from(value)),
        CommandInteger::Int64(value) => Some(value),
        CommandInteger::Other => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_optional_unsigned_result(value, result)))]
pub fn command_optional_unsigned(value: Option<Option<u64>>) -> Option<Option<u64>> {
    match value {
        None => Some(None),
        Some(value) => Some(Some(value?)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_status_projection_result(outer, nested, result)))]
pub fn command_status_projection<'a>(outer: &'a str, nested: Option<&str>) -> Option<&'a str> {
    if !matches!(nested, Some(value) if value == outer) {
        return None;
    }
    Some(if outer == ADMITTED || outer == PENDING_STARTUP {
        "queued"
    } else if outer == RUNNING {
        LEGACY_RUNNING
    } else if outer == INTERRUPTED {
        "cancelled"
    } else {
        outer
    })
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_interruption_result(fence, cursor, receipt, timestamp_parsed, has_failure, result)))]
pub fn command_interruption_matches(
    fence: Option<i64>,
    cursor: Option<i64>,
    receipt: u64,
    timestamp_parsed: bool,
    has_failure: bool,
) -> bool {
    matches!(fence, Some(fence) if fence > 0)
        && matches!(cursor, Some(cursor) if cursor >= 0 && cursor as u64 >= receipt)
        && timestamp_parsed
        && !has_failure
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_guarded_input_result(has_input, terminal, dispatched, result)))]
pub fn command_guarded_input(has_input: bool, terminal: bool, dispatched: bool) -> bool {
    has_input && !terminal && !dispatched
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueuedMarker {
    Missing,
    Present(CommandInteger),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_queued_marker_value_result(required, result)))]
pub fn command_queued_marker_value(required: bool) -> Option<i32> {
    if required {
        Some(1)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_queued_marker_result(marker, required, result)))]
pub fn command_queued_marker_matches(marker: QueuedMarker, required: bool) -> bool {
    match marker {
        QueuedMarker::Present(CommandInteger::Int32(1)) => required,
        QueuedMarker::Missing => !required,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CommandFailureKind<B> {
    Budget(B),
    Capacity,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CommandFailureSidecar<B> {
    Budget(B),
    Capacity(&'static str),
    None,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_failure_sidecar_result(kind, &result)))]
pub fn command_failure_sidecar<B: Copy>(kind: CommandFailureKind<B>) -> CommandFailureSidecar<B> {
    match kind {
        CommandFailureKind::Budget(reason) => CommandFailureSidecar::Budget(reason),
        CommandFailureKind::Capacity => {
            CommandFailureSidecar::Capacity("session_capacity_unavailable")
        }
        CommandFailureKind::Other => CommandFailureSidecar::None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StoredFailureSidecar<'a> {
    Budget,
    Capacity(Option<&'a str>),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_failure_restore_result(sidecar, failed, dispatched, legacy_failure, result)))]
pub fn command_failure_restore_allowed(
    sidecar: StoredFailureSidecar<'_>,
    failed: bool,
    dispatched: bool,
    legacy_failure: bool,
) -> bool {
    let recognized = match sidecar {
        StoredFailureSidecar::Budget => true,
        StoredFailureSidecar::Capacity(value) => {
            matches!(value, Some(text) if text == "session_capacity_unavailable")
        }
    };
    recognized && failed && !dispatched && legacy_failure
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CommandMirror {
    Aggregate,
    NormalizedStatus,
    Exact,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_mirror_result(field, result)))]
pub fn command_mirror(field: &str) -> CommandMirror {
    if field == "record" {
        CommandMirror::Aggregate
    } else if field == "status" {
        CommandMirror::NormalizedStatus
    } else {
        CommandMirror::Exact
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_status_mirror_result(stored, projected, result)))]
pub fn command_status_mirror_matches(stored: Option<&str>, projected: &str) -> bool {
    matches!(stored, Some(text) if text == projected)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires
        forall |left: &'a T, right: &'a T| #[trigger] equal.requires((left, right)),
        (expected is Some && stored is Some) ==> crate::rules::single_answer(equal, (expected->Some_0, stored->Some_0)),
    ensures command_exact_mirror_result(expected, stored, equal, result)
))]
pub fn command_exact_mirror_matches<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    expected: Option<&'a T>,
    stored: Option<&'a T>,
    equal: F,
) -> bool {
    match (expected, stored) {
        (Some(expected), Some(stored)) => equal(expected, stored),
        (None, None) => true,
        _ => false,
    }
}

/// One field of the expected command row beside its stored value.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MirroredField<'a, T> {
    pub name: &'a str,
    pub expected: &'a T,
    /// The expected value, if it is a text.
    pub text: Option<&'a str>,
    pub stored: Option<&'a T>,
}

// Rule — A stored command row agrees exactly when its external event key and each of its mirrored fields agree.
#[cfg_attr(verus_keep_ghost, verus_spec(agree =>
    requires
        forall |left: &'a T, right: &'a T| #[trigger] equal.requires((left, right)),
        (event.0 is Some && event.1 is Some) ==> crate::rules::single_answer(equal, (event.0->Some_0, event.1->Some_0)),
        forall |i: int| 0 <= i < fields@.len() && (#[trigger] fields@[i]).stored is Some
            ==> crate::rules::single_answer(equal, (fields@[i].expected, fields@[i].stored->Some_0)),
    ensures command_mirrors_result(event, fields, projected, equal, agree)
))]
pub fn command_mirrors_agree<'a, T, F: Fn(&'a T, &'a T) -> bool + Copy>(
    event: (Option<&'a T>, Option<&'a T>),
    fields: &[MirroredField<'a, T>],
    projected: &str,
    equal: F,
) -> bool {
    if !command_exact_mirror_matches(event.0, event.1, equal) {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= fields@.len(),
            forall |left: &'a T, right: &'a T| #[trigger] equal.requires((left, right)),
            forall |i: int| 0 <= i < fields@.len() && (#[trigger] fields@[i]).stored is Some
                ==> crate::rules::single_answer(equal, (fields@[i].expected, fields@[i].stored->Some_0)),
            forall |i: int| 0 <= i < index ==> mirrored_field_answer(#[trigger] fields@[i], projected, equal, true),
        decreases fields@.len() - index,
    ))]
    while index < fields.len() {
        let field = &fields[index];
        let agrees = match command_mirror(field.name) {
            CommandMirror::Aggregate => true,
            CommandMirror::NormalizedStatus => command_status_mirror_matches(field.text, projected),
            CommandMirror::Exact => {
                command_exact_mirror_matches(Some(field.expected), field.stored, equal)
            }
        };
        if !agrees {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CommandStatusWrite<'a> {
    Outer {
        field: &'static str,
        status: &'a str,
    },
    Nested {
        record: &'static str,
        field: &'static str,
        status: &'a str,
    },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_status_write_result(status, result)))]
pub fn command_status_writes(status: &str) -> [CommandStatusWrite<'_>; 2] {
    [
        CommandStatusWrite::Outer {
            field: "status",
            status,
        },
        CommandStatusWrite::Nested {
            record: "record",
            field: "status",
            status,
        },
    ]
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reconcile_agent_id_result(id, result)))]
pub fn reconcile_agent_id(id: &str) -> Option<&str> {
    if id.is_empty() {
        None
    } else {
        Some(id)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires
        forall |id: &'a str| #[trigger] shard_for.requires((id,)),
        outer is Some ==> one_shard_answer(shard_for, outer->Some_0),
    ensures reconcile_sandbox_identity_result(outer, nested, shard, shard_for, result)
))]
pub fn reconcile_sandbox_identity<'a, F: Fn(&'a str) -> u16>(
    outer: Option<&'a str>,
    nested: Option<&str>,
    shard: Option<u64>,
    shard_for: F,
) -> Option<&'a str> {
    let id = outer?;
    if id.is_empty() || !matches!(nested, Some(nested) if id == nested) {
        return None;
    }
    if shard == Some(u64::from(shard_for(id))) {
        Some(id)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReconcileApprovalPolicy {
    Absent,
    Policy { approval_present: bool },
    Malformed,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reconcile_working_without_approval_result(working, policy, result)))]
pub fn reconcile_working_without_approval(working: bool, policy: ReconcileApprovalPolicy) -> bool {
    working
        && matches!(
            policy,
            ReconcileApprovalPolicy::Absent
                | ReconcileApprovalPolicy::Policy {
                    approval_present: false
                }
        )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const WAITING_ACTION: &str = "waiting_action";

// Rule — A dispatched command runs under either stored name or waits for an action.
#[cfg_attr(verus_keep_ghost, verus_spec(statuses => ensures dispatched_status_list_rule(statuses)))]
pub fn dispatched_statuses() -> [&'static str; 3] {
    [RUNNING, LEGACY_RUNNING, WAITING_ACTION]
}

// Rule — Work discovery reads queued commands and every dispatched command.
#[cfg_attr(verus_keep_ghost, verus_spec(statuses => ensures runnable_status_list_rule(statuses)))]
pub fn runnable_statuses() -> [&'static str; 4] {
    ["queued", RUNNING, LEGACY_RUNNING, WAITING_ACTION]
}

// Rule — A claim starts from a queued command or from one that waits for an action.
#[cfg_attr(verus_keep_ghost, verus_spec(statuses => ensures claimable_status_list_rule(statuses)))]
pub fn claimable_statuses() -> [&'static str; 2] {
    ["queued", WAITING_ACTION]
}
