//! Qualification of prepared allocation and retained recovery identities.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("authority_rules_spec.rs");

use cma_operation_runner::receiver::{provider_object_frame_matches, ReceiverQuiescence};

pub use cma_operation_runner::fenced_timeout::create_prepared_rules::{
    prepared_rollback_matches as prepared_rollback, PreparedRollbackBinding, PreparedRollbackTarget,
};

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
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_rollback_matches_rule(observed_sandbox, sandbox, observed_operation, operation, observed_fence, fence, observed_target, target, result)))]
#[allow(clippy::too_many_arguments)]
pub fn retained_rollback_matches(
    observed_sandbox: &str,
    sandbox: &str,
    observed_operation: &str,
    operation: &str,
    observed_fence: u64,
    fence: u64,
    observed_target: ReceiverQuiescence<'_>,
    target: ReceiverQuiescence<'_>,
) -> bool {
    observed_sandbox == sandbox
        && observed_operation == operation
        && observed_fence == fence
        && match (observed_target, target) {
            (
                ReceiverQuiescence::Allocation {
                    id: observed_id,
                    claim: observed_claim,
                    controller: observed_controller,
                },
                ReceiverQuiescence::Allocation {
                    id,
                    claim,
                    controller,
                },
            ) => {
                observed_id == id
                    && provider_object_frame_matches(observed_claim, claim)
                    && provider_object_frame_matches(observed_controller, controller)
            }
            _ => false,
        }
}

pub use cma_sandbox_domain::home_restore_custody::revive_restore_pin as restore_pin;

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
