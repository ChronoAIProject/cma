//! Qualification of prepared allocation and retained recovery identities.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("authority_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreparedRollbackFacts<'a> {
    pub prepared_operation: bool,
    pub admitted_sandbox: &'a str,
    pub parent_sandbox: &'a str,
    pub admitted_allocation: &'a str,
    pub derived_allocation: &'a str,
    pub observed_claim_uid: &'a str,
    pub admitted_claim_uid: &'a str,
    pub observed_claim_revision: &'a str,
    pub admitted_claim_revision: &'a str,
    pub claim_generation: u64,
    pub admitted_generation: u64,
    pub binding_generation: Option<u64>,
    pub boot_bound: bool,
}

// Rule — A prepared rollback request addresses only the admitted operation, allocation, exact Claim UID/version and bound runtime generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_rollback_rule(facts, result)))]
pub fn prepared_rollback(facts: PreparedRollbackFacts<'_>) -> bool {
    facts.prepared_operation
        && facts.admitted_sandbox == facts.parent_sandbox
        && facts.admitted_allocation == facts.derived_allocation
        && facts.observed_claim_uid == facts.admitted_claim_uid
        && facts.observed_claim_revision == facts.admitted_claim_revision
        && facts.claim_generation == facts.admitted_generation
        && facts.binding_generation == Some(facts.admitted_generation)
        && facts.boot_bound
}

// Rule — The original member is selected only from a Home whose recorded native origin names the exact assigned Claim and member.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_member_rule(origin_uid, claim_uid, origin_name, claim_name, origin_member, assigned, result)))]
pub fn prepared_member(
    origin_uid: &str,
    claim_uid: &str,
    origin_name: &str,
    claim_name: &str,
    origin_member: Option<&str>,
    assigned: &str,
) -> bool {
    origin_uid == claim_uid && origin_name == claim_name && origin_member == Some(assigned)
}

// Rule — Nonexecuting recovery requires no retained boot, observed process absence and no conversation history.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nonexecuting_source_rule(boot_present, process_absent, no_conversations, result)))]
pub fn nonexecuting_source(
    boot_present: bool,
    process_absent: bool,
    no_conversations: bool,
) -> bool {
    !boot_present && process_absent && no_conversations
}

// Rule — A retained rollback receipt may be used only by the same Sandbox, operation, fence and allocation quiescence target.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_rollback_matches_rule(observed_sandbox, sandbox, observed_operation, operation, observed_fence, fence, target_matches, allocation, result)))]
#[allow(clippy::too_many_arguments)]
pub fn retained_rollback_matches(
    observed_sandbox: &str,
    sandbox: &str,
    observed_operation: &str,
    operation: &str,
    observed_fence: u64,
    fence: u64,
    target_matches: bool,
    allocation: bool,
) -> bool {
    observed_sandbox == sandbox
        && observed_operation == operation
        && observed_fence == fence
        && target_matches
        && allocation
}

// Rule — A retained restoration pins this revive when it has not received a receipt yet or the receipt belongs to this operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures restore_pin_rule(restore, operation, result)))]
pub fn restore_pin(restore: Option<(&str, bool)>, operation: &str) -> bool {
    match restore {
        Some((recorded_operation, receipt)) => !receipt || recorded_operation == operation,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReceiverCoordinates<'a> {
    pub sandbox: &'a str,
    pub generation: u64,
    pub home: &'a str,
    pub boot: &'a str,
}

// Rule — A durable reopen payload must name the exact observed replacement receiver, including its Sandbox, generation, Home and boot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_matches_rule(recorded, observed, result)))]
pub fn receiver_matches(
    recorded: Option<ReceiverCoordinates<'_>>,
    observed: ReceiverCoordinates<'_>,
) -> bool {
    let Some(recorded) = recorded else {
        return false;
    };
    recorded.sandbox == observed.sandbox
        && recorded.generation == observed.generation
        && recorded.home == observed.home
        && recorded.boot == observed.boot
}

// Rule — A scheduled record must name the exact target Sandbox and expected custodian.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_matches_rule(observed_sandbox, sandbox, observed_owner, owner, result)))]
pub fn claim_matches(
    observed_sandbox: &str,
    sandbox: &str,
    observed_owner: &str,
    owner: &str,
) -> bool {
    observed_sandbox == sandbox && observed_owner == owner
}

// Rule — General discovery may run any admitted operation. Explicit rollback may run only the named operation while it is fencing rollback.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rollback_requested_rule(expected, operation, fencing, result)))]
pub fn rollback_requested(expected: Option<&str>, operation: &str, fencing: bool) -> bool {
    match expected {
        Some(id) => id == operation && fencing,
        None => true,
    }
}

// Rule — The acquired lifecycle roster fits the store's inclusive capacity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_roster_fits_rule(count, limit, result)))]
pub fn lifecycle_roster_fits(count: usize, limit: usize) -> bool {
    count <= limit
}
