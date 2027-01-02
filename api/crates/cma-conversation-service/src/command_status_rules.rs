use cma_types::{SubjectId, resource_access::ResourceOwner};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("command_status_rules_spec.rs");

// Rule — The current command response must still be the exact one originally qualified.
#[cfg_attr(verus_keep_ghost, verus_spec(current =>
    ensures command_receipt_identity_rule(expected, observed, current),
))]
pub fn command_receipt_identity(expected: &str, observed: Option<&str>) -> bool {
    match observed {
        Some(value) => value == expected,
        None => false,
    }
}

// Rule — A private command review flag is visible only to its exact personal owner.
#[cfg_attr(verus_keep_ghost, verus_spec(visible =>
    ensures personal_command_review_rule(owner, caller, review, visible),
))]
pub fn personal_command_review(owner: &ResourceOwner, caller: &SubjectId, review: bool) -> bool {
    let personal_owner = match owner {
        ResourceOwner::Person { subject } => subject.as_str() == caller.as_str(),
        ResourceOwner::Organization { .. } => false,
    };
    review && personal_owner
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ImmutableCommandReceipt<'a, Receipt> {
    pub record: &'a Receipt,
    pub key: &'a str,
    pub turn: Option<u64>,
}

// Rule — Recheck the entire original receipt, then its key digest and exact optional target turn.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    requires crate::environment_release_rules::exact_record_comparison(compare, original.record, current.record),
    ensures immutable_command_receipt_rule(&original, &current, same),
))]
pub fn immutable_command_receipt<'a, Receipt>(
    original: ImmutableCommandReceipt<'a, Receipt>,
    current: ImmutableCommandReceipt<'a, Receipt>,
    compare: impl FnOnce(&'a Receipt, &'a Receipt) -> bool,
) -> bool {
    compare(original.record, current.record)
        && original.key == current.key
        && original.turn == current.turn
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CommandReadFailure {
    Absent,
    Forbidden,
    Membership,
    OtherAccess,
    OtherCommand,
}

// Rule — Concealed absence and refusal are quiet. Other failures expose only the fixed diagnostic stage.
#[cfg_attr(verus_keep_ghost, verus_spec(stage =>
    ensures concealed_command_read_stage_rule(reason, stage),
))]
pub fn concealed_command_read_stage(reason: CommandReadFailure) -> Option<&'static str> {
    match reason {
        CommandReadFailure::Absent | CommandReadFailure::Forbidden => None,
        CommandReadFailure::Membership => Some("membership"),
        CommandReadFailure::OtherAccess => Some("resource_access"),
        CommandReadFailure::OtherCommand => Some("command_read"),
    }
}

// Rule — The read is authorized only for the exact retained personal or organization owner.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    ensures command_status_owner_rule(expected, current, same),
))]
pub fn command_status_owner(expected: &ResourceOwner, current: &ResourceOwner) -> bool {
    match (expected, current) {
        (ResourceOwner::Person { subject: expected }, ResourceOwner::Person { subject: current })
        | (ResourceOwner::Organization { subject: expected }, ResourceOwner::Organization { subject: current }) =>
            expected.as_str() == current.as_str(),
        _ => false,
    }
}
