//! Compensation retirement publication and stored settlement qualifications.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_settlement_rules_spec.rs");

// Rule — The stored envelope must retain both deterministic debt keys, exact Sandbox shard, and a nonnegative attempt counter.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures debt_envelope_rule(id, key, expected, shard, expected_shard, attempts, result)))]
pub fn debt_envelope(
    id: &str,
    key: &str,
    expected: &str,
    shard: i64,
    expected_shard: i64,
    attempts: i64,
) -> bool {
    id == expected && key == expected && shard == expected_shard && attempts >= 0
}

// Rule — A native origin's Sandbox resource must match its Sandbox, and both fences must be positive and ordered.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures debt_origin_lineage_rule(resource, same_sandbox, admitted, write, result)))]
pub fn debt_origin_lineage(resource: bool, same_sandbox: bool, admitted: u64, write: u64) -> bool {
    (!resource || same_sandbox) && admitted > 0 && write >= admitted
}

// Rule — Captured credential authority retains the exact owner and Sandbox and a nonempty, duplicate-free roster of the exact targets.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sealed_credential_roster_rule(owner, sandbox, unique, entries, exact_targets, result)))]
pub fn sealed_credential_roster(
    owner: bool,
    sandbox: bool,
    unique: usize,
    entries: usize,
    exact_targets: bool,
) -> bool {
    owner && sandbox && unique > 0 && unique == entries && exact_targets
}

// Rule — A supplemental connection or grant requires a sealed issuance; any captured grant has a positive grant timestamp.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sealed_credential_entry_rule(connection_valid, grant_time, issuance, has_connection, result)))]
pub fn sealed_credential_entry(
    connection_valid: bool,
    grant_time: Option<u64>,
    issuance: bool,
    has_connection: bool,
) -> bool {
    connection_valid
        && match grant_time {
            Some(time) => time > 0,
            None => true,
        }
        && (issuance || (!has_connection && grant_time.is_none()))
}

// Rule — A prepared Home may record settlement only when released and with no uncleared native cleanup.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_home_released_rule(released, cleanup, result)))]
pub fn prepared_home_released(released: bool, cleanup: Option<bool>) -> bool {
    released && (cleanup.is_none() || cleanup == Some(true))
}

// Rule — The original slot release remains valid across a newer operation only if its fence precedes the new admission, and an unchanged operation must retain the exact admission fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures slot_release_lineage_rule(same_operation, released, admitted, current, result)))]
pub fn slot_release_lineage(
    same_operation: bool,
    released: u64,
    admitted: u64,
    current: u64,
) -> bool {
    admitted <= current
        && if same_operation {
            released == admitted
        } else {
            released < admitted
        }
}

// Rule — A migrated mint is payable only when it is exact, has no additional key debt and is not unobserved.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures migrated_mint_payable_rule(mint, keys, unobserved, result)))]
pub fn migrated_mint_payable(mint: bool, keys: usize, unobserved: bool) -> bool {
    mint && keys == 0 && !unobserved
}

// Rule — A skipped reservation fence is within the half-open range from the first skipped fence to retirement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_reservation_fence_rule(first, retire, reference, result)))]
pub fn retirement_reservation_fence(first: u64, retire: u64, reference: u64) -> bool {
    first <= reference && reference < retire
}

// Rule — A failed dispatched Home settlement must prove the exact original Sandbox, operation, fence and both durable markers.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures failed_home_dispatch_rule(sandbox, op, fence, marker, single_send, result)))]
pub fn failed_home_dispatch(
    sandbox: bool,
    op: bool,
    fence: bool,
    marker: bool,
    single_send: bool,
) -> bool {
    sandbox && op && fence && marker && single_send
}
