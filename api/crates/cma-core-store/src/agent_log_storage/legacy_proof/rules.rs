//! When a stored prefix proves a legacy Agent log.

use crate::{
    agent_log_reader_rules::{
        legacy_prefix_shape, legacy_prefix_state, LegacyPrefixEvidence, LegacyPrefixState,
    },
    agent_log_segments::publication::rules::same_fingerprint,
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What a stored prefix proves for the Agent of its row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrefixAdmission {
    Ahead,
    Corrupt,
    Stale,
    Current,
}

/// The stored counters, identity and head digest of a prefix.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StoredPrefix<'a> {
    pub head: u64,
    pub entries: u64,
    pub bytes: usize,
    pub through: u64,
    pub history: &'a [u8],
    pub head_hash: &'a [u8],
}

/// The largest log that the physical layout can hold.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PrefixLimits {
    pub entries: u64,
    pub bytes: usize,
}

// Rule — The digest of an empty log is zero in every byte.
#[cfg_attr(verus_keep_ghost, verus_spec(zero => ensures legacy_zero_digest_rule(digest, zero)))]
pub fn zero_digest(digest: &[u8]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= digest.len(), forall |i: int| 0 <= i < index ==> #[trigger] digest@[i] == 0,
        decreases digest.len() - index,
    ))]
    while index < digest.len() {
        if digest[index] != 0 {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — A proof ahead of its Agent is damaged, and its history is not asked. Another history or a wrong shape is damage for an older proof as well. Only a current proof with a valid checkpoint is compared with the Agent, and it must agree.
#[cfg_attr(verus_keep_ghost, verus_spec(admission =>
    requires own_history.requires(()), one_history(own_history), checkpoint_agrees.requires(()), one_checkpoint_answer(checkpoint_agrees),
    ensures legacy_prefix_admission_rule(&stored, own_history, revision, captured, &limits, checkpoint_valid, checkpoint_agrees, admission),
))]
pub fn prefix_admission<const N: usize, H: FnOnce() -> [u8; N], F: FnOnce() -> bool>(
    stored: StoredPrefix<'_>,
    own_history: H,
    revision: u64,
    captured: (u64, u64),
    limits: PrefixLimits,
    checkpoint_valid: bool,
    checkpoint_agrees: F,
) -> PrefixAdmission {
    let (captured_head, captured_revision) = captured;
    let state = legacy_prefix_state(stored.head, revision, captured_head, captured_revision);
    if matches!(state, LegacyPrefixState::Ahead) {
        return PrefixAdmission::Ahead;
    }
    let history = own_history();
    let evidence = LegacyPrefixEvidence {
        head: stored.head,
        entries: stored.entries,
        bytes: stored.bytes,
        through: stored.through,
        history_matches: same_fingerprint(stored.history, history.as_slice()),
        zero_head_hash: zero_digest(stored.head_hash),
    };
    if !legacy_prefix_shape(evidence, limits.entries, limits.bytes) {
        return PrefixAdmission::Corrupt;
    }
    if matches!(state, LegacyPrefixState::Stale) {
        return PrefixAdmission::Stale;
    }
    if checkpoint_valid && !checkpoint_agrees() {
        return PrefixAdmission::Corrupt;
    }
    PrefixAdmission::Current
}
