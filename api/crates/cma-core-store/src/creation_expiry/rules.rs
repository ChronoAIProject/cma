//! Query and row-selection rules for creation recovery.

use crate::rules::lower_hex_64;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RECOVERY_BATCH: i64 = 32;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct FailedLinkedScan<'a> {
    pub epoch: &'a str,
    pub after: Option<&'a str>,
    pub id_format: &'static str,
    pub after_operator: &'static str,
    pub status: &'static str,
    pub hint: &'static str,
    pub projection: [&'static str; 3],
    pub sort: &'static str,
    pub limit: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ExpiredUnlinkedScan<'a> {
    pub deployment: &'a str,
    pub epoch: &'a str,
    pub id_format: &'static str,
    pub generation_format: &'static str,
    pub state: &'static str,
    pub operations: [&'static str; 2],
    pub deadline: (&'static str, &'static str, &'static str),
    pub projection: [&'static str; 4],
    pub sort: [&'static str; 2],
    pub limit: i64,
}

/// Rule — Select the bounded indexed scan for this epoch and exclusive continuation.
#[cfg_attr(verus_keep_ghost, verus_spec(query => ensures failed_linked_scan_rule(enabled, epoch, after, query)))]
pub fn failed_linked_scan<'a>(
    enabled: bool,
    epoch: &'a str,
    after: Option<&'a str>,
) -> Option<FailedLinkedScan<'a>> {
    if !enabled {
        return None;
    }
    Some(FailedLinkedScan {
        epoch,
        after,
        id_format: "^[0-9a-f]{32}$",
        after_operator: "$gt",
        status: "failed",
        hint: "creation_terminal_recovery",
        projection: ["_id", "owner", "creation_fence"],
        sort: "_id",
        limit: RECOVERY_BATCH,
    })
}

/// Rule — Select expired pending directly submitted evidence by database clock for this deployment and epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(query => ensures expired_unlinked_scan_rule(enabled, deployment, epoch, query)))]
pub fn expired_unlinked_scan<'a>(
    enabled: bool,
    deployment: &'a str,
    epoch: &'a str,
) -> Option<ExpiredUnlinkedScan<'a>> {
    if !enabled {
        return None;
    }
    Some(ExpiredUnlinkedScan {
        deployment,
        epoch,
        id_format: "^[0-9a-f]{64}$",
        generation_format: "^[0-9a-f]{32}$",
        state: "pending",
        operations: ["sandbox", "agent_bootstrap"],
        deadline: ("$lte", "$lease_until", "$$NOW"),
        projection: ["_id", "owner", "identity", "generation"],
        sort: ["lease_until", "_id"],
        limit: RECOVERY_BATCH,
    })
}

/// Rule — Confirm the same epoch and the retained Creation identity grammar.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures failed_creation_evidence_rule(owner, record@, generation@, expected, epoch, valid)))]
pub fn failed_creation_evidence(
    owner: &str,
    record: &[u8],
    generation: &[u8],
    expected: &str,
    epoch: &str,
) -> bool {
    creation_expiry_coordinates(owner, record, generation) && expected == epoch
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ExpiredIdentity<'a> {
    pub id: &'a str,
    pub owner: &'a str,
    pub identity: &'a str,
    pub generation: &'a str,
}

/// Rule — Preserve the exact four captured fields used to settle expired evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures expired_creation_identity_rule(id, owner, identity, generation, selected)))]
pub fn expired_creation_identity<'a>(
    id: Option<&'a str>,
    owner: Option<&'a str>,
    identity: Option<&'a str>,
    generation: Option<&'a str>,
) -> Option<ExpiredIdentity<'a>> {
    let (Some(id), Some(owner), Some(identity), Some(generation)) =
        (id, owner, identity, generation)
    else {
        return None;
    };
    if creation_expiry_coordinates(owner, identity.as_bytes(), generation.as_bytes()) {
        Some(ExpiredIdentity {
            id,
            owner,
            identity,
            generation,
        })
    } else {
        None
    }
}

/// Rule — A candidate has a nonempty owner, a 64-digit identity and a 32-digit generation.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures creation_expiry_coordinates_rule(owner, identity@, generation@, valid)))]
pub fn creation_expiry_coordinates(owner: &str, identity: &[u8], generation: &[u8]) -> bool {
    if owner.is_empty() || !lower_hex_64(identity) || generation.len() != 32 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= generation.len(), generation.len() == 32,
            forall |i: int| 0 <= i < index ==> crate::rules::lower_hex_digit(#[trigger] generation@[i]),
        decreases generation.len() - index
    ))]
    while index < generation.len() {
        if !matches!(generation[index], b'0'..=b'9' | b'a'..=b'f') {
            return false;
        }
        index += 1;
    }
    true
}

/// Rule — Exhaustion before the scan limit restarts the next scan at the beginning.
#[cfg_attr(verus_keep_ghost, verus_spec(reset => ensures failed_creation_scan_complete_rule(rows, reset)))]
pub fn failed_creation_scan_complete(rows: i64) -> bool {
    rows < RECOVERY_BATCH
}

/// Rule — Only a single matched durable row reports a recovered terminal outcome.
#[cfg_attr(verus_keep_ghost, verus_spec(settled => ensures expired_creation_settled_rule(count, settled)))]
pub fn expired_creation_settled(count: u64) -> bool {
    count == 1
}
