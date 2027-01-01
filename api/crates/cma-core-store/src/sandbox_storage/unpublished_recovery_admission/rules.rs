//! What an unpublished recovery needs, and which parent row it may change.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The runtime, the Home claim and the generation an admitted recovery continues with.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RecoveryEvidence<T, C> {
    pub runtime: T,
    pub claim: C,
    pub generation: u64,
}

/// Rule — A recovery needs the suspended runtime, its retained Home claim and a next generation. It continues with exactly these.
#[cfg_attr(verus_keep_ghost, verus_spec(evidence => ensures recovery_evidence_rule(runtime, claim, generation, evidence)))]
pub fn recovery_evidence<T, C>(
    runtime: Option<T>,
    claim: Option<C>,
    generation: Option<u64>,
) -> Option<RecoveryEvidence<T, C>> {
    match (runtime, claim, generation) {
        (Some(runtime), Some(claim), Some(generation)) => Some(RecoveryEvidence {
            runtime,
            claim,
            generation,
        }),
        _ => None,
    }
}

/// The one parent row an admission may change.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RecoveryParent<'a, L> {
    pub id: &'a str,
    pub status: &'a str,
    pub predecessor: L,
    pub revision: i64,
    pub last_seq: i64,
    pub before_ms: i64,
}

/// Rule — The write binds the captured parent, its lease, revision and event sequence, and the end of the new lease.
#[cfg_attr(verus_keep_ghost, verus_spec(parent => ensures recovery_parent_rule(id, status, predecessor, revision, last_seq, lease_until_ms, parent)))]
pub fn recovery_parent<'a, L>(
    id: &'a str,
    status: &'a str,
    predecessor: L,
    revision: i64,
    last_seq: i64,
    lease_until_ms: i64,
) -> RecoveryParent<'a, L> {
    RecoveryParent {
        id,
        status,
        predecessor,
        revision,
        last_seq,
        before_ms: lease_until_ms,
    }
}

// Rule — The original Sandbox shard and its owner admit a recovery clock read. An unowned shard admits no read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_clock_source_rule(shard, owner, result)))]
pub fn recovery_clock_source<T>(shard: u16, owner: Option<T>) -> Option<(u16, T)> {
    match owner {
        Some(member) => Some((shard, member)),
        None => None,
    }
}
