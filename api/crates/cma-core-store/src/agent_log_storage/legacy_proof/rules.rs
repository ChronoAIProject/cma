//! When a stored prefix proves a legacy Agent log, and what a damaged prefix causes.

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

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProofStart<P> {
    Quarantined,
    /// No proof is stored for an empty log, which must own no row.
    ProbeEmptyLog,
    Unproved,
    Stored(P),
}

/// A quarantined Agent is refused before its stored proof is decoded.
#[cfg_attr(verus_keep_ghost, verus_spec(start =>
    requires legacy_proof_start_answers_once(quarantined, parse),
    ensures legacy_proof_start_rule(quarantined, head, parse, start),
))]
pub fn proof_start<P, E, F>(quarantined: bool, head: u64, parse: F) -> Result<ProofStart<P>, E>
where
    F: FnOnce() -> Result<Option<P>, E>,
{
    if quarantined {
        return Ok(ProofStart::Quarantined);
    }
    match parse() {
        Ok(Some(proof)) => Ok(ProofStart::Stored(proof)),
        Ok(None) => {
            if head == 0 {
                Ok(ProofStart::ProbeEmptyLog)
            } else {
                Ok(ProofStart::Unproved)
            }
        }
        Err(error) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrefixAdmission {
    Ahead,
    Corrupt,
    Stale,
    Current,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StoredPrefix<'a> {
    pub head: u64,
    pub entries: u64,
    pub bytes: usize,
    pub through: u64,
    pub history: &'a [u8],
    pub head_hash: &'a [u8],
}

#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures legacy_same_digest_rule(left, right, same)))]
pub fn same_digest(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= right.len(), left.len() == right.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] left@[i] == right@[i],
        decreases right.len() - index,
    ))]
    while index < right.len() {
        if left[index] != right[index] {
            return false;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(left@ =~= right@); }
    true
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

/// An empty log without a stored proof owns no row.
#[cfg_attr(verus_keep_ghost, verus_spec(empty => ensures legacy_empty_log_rule(row, empty)))]
pub fn log_is_empty<R>(row: Option<&R>) -> bool {
    row.is_none()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PrefixLimits {
    pub entries: u64,
    pub bytes: usize,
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

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct TailRow<'a> {
    pub agent: &'a str,
    pub sequence: u64,
    pub digest: &'a [u8],
}

/// The last row is proved by its Agent, its sequence and the digest of its stored bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(proved => ensures
    legacy_tail_row_rule(&row, agent, head, digest@, proved),
))]
pub fn tail_proved(row: TailRow<'_>, agent: &str, head: u64, digest: &[u8]) -> bool {
    row.agent == agent && row.sequence == head && same_digest(row.digest, digest)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PrefixOutcome {
    Corrupt,
    Unproved,
    Proved,
}

/// A row after the proved head is damage. Without a valid checkpoint the prefix stays unproved.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures
    legacy_prefix_outcome_rule(successor, checkpoint_valid, outcome),
))]
pub fn prefix_outcome<R>(successor: Option<&R>, checkpoint_valid: bool) -> PrefixOutcome {
    if successor.is_some() {
        PrefixOutcome::Corrupt
    } else if checkpoint_valid {
        PrefixOutcome::Proved
    } else {
        PrefixOutcome::Unproved
    }
}

/// Settlement reads the tail only for a proof of exactly this head and revision.
#[cfg_attr(verus_keep_ghost, verus_spec(current => ensures
    legacy_anchor_current_rule(stored, captured, current),
))]
pub fn anchor_current(stored: Option<(u64, u64)>, captured: (u64, u64)) -> bool {
    match stored {
        Some((head, revision)) => head == captured.0 && revision == captured.1,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProofResult {
    Proved,
    Unproved,
    Corrupt,
    Refused,
}

/// Rule — A prefix check is proved, unproved, corrupt or refused. Only a corrupt log counts as corruption.
#[cfg_attr(verus_keep_ghost, verus_spec(named => ensures legacy_prefix_result_rule(checked, named)))]
pub fn prefix_result(
    checked: Result<bool, Option<crate::store_error_name::StoreErrorName>>,
) -> ProofResult {
    match checked {
        Ok(true) => ProofResult::Proved,
        Ok(false) => ProofResult::Unproved,
        Err(Some(crate::store_error_name::StoreErrorName::Corrupt)) => ProofResult::Corrupt,
        Err(_) => ProofResult::Refused,
    }
}

/// Only new damage is audited. A quarantined Agent was audited before.
#[cfg_attr(verus_keep_ghost, verus_spec(audited => ensures
    legacy_corruption_audit_rule(quarantined, result, audited),
))]
pub fn audits_corruption(quarantined: bool, result: ProofResult) -> bool {
    !quarantined && matches!(result, ProofResult::Corrupt)
}

/// Damage quarantines the Agent for every caller but the one that keeps its own disposition.
#[cfg_attr(verus_keep_ghost, verus_spec(quarantine =>
    requires legacy_proof_quarantine_answers_once(caller, exception, equal, result),
    ensures legacy_proof_quarantine_rule(caller, exception, equal, result, quarantine),
))]
pub fn quarantines<'a, C, F: Fn(&'a C, &'a C) -> bool>(
    caller: &'a C,
    exception: &'a C,
    equal: F,
    result: ProofResult,
) -> bool {
    matches!(result, ProofResult::Corrupt) && !equal(caller, exception)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ScanNote {
    Avoided,
    Fallback,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct Disclosure {
    pub summary: bool,
    pub scan: Option<ScanNote>,
}

/// A proof is used and counted only for an Agent with bounded reads.
#[cfg_attr(verus_keep_ghost, verus_spec(disclosure => ensures
    legacy_proof_disclosure_rule(bounded, result, &disclosure),
))]
pub fn disclosure(bounded: bool, result: ProofResult) -> Disclosure {
    if !bounded {
        return Disclosure {
            summary: false,
            scan: None,
        };
    }
    Disclosure {
        summary: matches!(result, ProofResult::Proved),
        scan: match result {
            ProofResult::Proved => Some(ScanNote::Avoided),
            ProofResult::Unproved => Some(ScanNote::Fallback),
            ProofResult::Corrupt | ProofResult::Refused => None,
        },
    }
}

/// A quarantined Agent is counted only when its reads are bounded.
#[cfg_attr(verus_keep_ghost, verus_spec(noted => ensures
    legacy_quarantine_note_rule(bounded, quarantined, noted),
))]
pub fn notes_quarantine(bounded: bool, quarantined: bool) -> bool {
    bounded && quarantined
}

/// A proof or capture uses only the unchanged Agent of its row.
#[cfg_attr(verus_keep_ghost, verus_spec(unchanged =>
    requires legacy_agent_unchanged_answers_once(stored, agent, equal),
    ensures legacy_agent_unchanged_rule(stored, agent, equal, unchanged),
))]
pub fn agent_unchanged<'a, A, F: Fn(&'a A, &'a A) -> bool>(
    stored: &'a A,
    agent: &'a A,
    equal: F,
) -> bool {
    equal(stored, agent)
}

/// This reader proves only a log without a segmented format.
#[cfg_attr(verus_keep_ghost, verus_spec(legacy => ensures
    legacy_reader_format_rule(format, legacy),
))]
pub fn reads_legacy<T>(format: Option<&T>) -> bool {
    format.is_none()
}

/// A legacy row serves an audit only with the unchanged Agent and without a segmented format.
#[cfg_attr(verus_keep_ghost, verus_spec(serves => ensures
    legacy_row_rule(unchanged, format, serves),
))]
pub fn unchanged_legacy<T>(unchanged: bool, format: Option<&T>) -> bool {
    unchanged && reads_legacy(format)
}
