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

// Rule — A connection is 1–128 UTF-8 bytes without Unicode whitespace. Any connection or grant requires sealed issuance, and a grant time is positive.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sealed_credential_entry_rule(connection, grant_time, issuance, result)))]
pub fn sealed_credential_entry(
    connection: Option<&str>,
    grant_time: Option<u64>,
    issuance: bool,
) -> bool {
    let connection_valid = match connection {
        None => true,
        Some(reference) => {
            let bytes = reference.as_bytes().len();
            bytes > 0
                && bytes <= 128
                && !reference.chars().any(
                    #[cfg_attr(verus_keep_ghost, verus_spec(whitespace: bool => ensures whitespace == scalar.is_whitespace()))]
                    |scalar: char| scalar.is_whitespace(),
                )
        }
    };
    connection_valid
        && match grant_time {
            Some(time) => time > 0,
            None => true,
        }
        && (issuance || (connection.is_none() && grant_time.is_none()))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SealedIssuanceTarget<'a> {
    Key(&'a str),
    Mint {
        operation: &'a str,
        provider: &'a str,
        digest: &'a str,
    },
}

// Rule — Return the target's exact provider for a positive signed generation. A Mint must retain its recorded operation and request digest.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures sealed_issuance_provider_rule(target, issuance_operation, issuance_digest, generation, selected)))]
pub fn sealed_issuance_provider<'a>(
    target: SealedIssuanceTarget<'a>,
    issuance_operation: &str,
    issuance_digest: &str,
    generation: u64,
) -> Option<&'a str> {
    if generation == 0 || generation > i64::MAX as u64 {
        return None;
    }
    match target {
        SealedIssuanceTarget::Key(provider) => Some(provider),
        SealedIssuanceTarget::Mint {
            operation,
            provider,
            digest,
        } => {
            if operation == issuance_operation && digest == issuance_digest {
                Some(provider)
            } else {
                None
            }
        }
    }
}

// Rule — A prepared Home may record settlement only when released and with no uncleared native cleanup.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_home_released_rule(released, cleanup, result)))]
pub fn prepared_home_released(released: bool, cleanup: Option<bool>) -> bool {
    released && matches!(cleanup, None | Some(true))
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
