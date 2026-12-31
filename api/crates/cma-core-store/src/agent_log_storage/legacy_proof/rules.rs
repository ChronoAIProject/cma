//! When a stored prefix proves a legacy Agent log, and what a damaged prefix causes.

use crate::agent_log_reader_rules::{
    legacy_prefix_shape, legacy_prefix_state, LegacyPrefixEvidence, LegacyPrefixState,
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
    requires parse.requires(()),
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
pub struct PrefixLimits {
    pub entries: u64,
    pub bytes: usize,
}

/// A proof ahead of its Agent is damaged, and so is a wrong shape. A current proof with a valid
/// checkpoint must also agree with the Agent; an older one is not compared.
#[cfg_attr(verus_keep_ghost, verus_spec(admission =>
    requires checkpoint_agrees.requires(()),
    ensures legacy_prefix_admission_rule(
        &evidence, revision, captured, &limits, checkpoint_valid, checkpoint_agrees, admission),
))]
pub fn prefix_admission<F: FnOnce() -> bool>(
    evidence: LegacyPrefixEvidence,
    revision: u64,
    captured: (u64, u64),
    limits: PrefixLimits,
    checkpoint_valid: bool,
    checkpoint_agrees: F,
) -> PrefixAdmission {
    let (captured_head, captured_revision) = captured;
    let state = legacy_prefix_state(evidence.head, revision, captured_head, captured_revision);
    if matches!(state, LegacyPrefixState::Ahead) {
        return PrefixAdmission::Ahead;
    }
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
    if row.agent != agent || row.sequence != head || row.digest.len() != digest.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= digest.len(), row.digest.len() == digest.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] row.digest@[i] == digest@[i],
        decreases digest.len() - index,
    ))]
    while index < digest.len() {
        if row.digest[index] != digest[index] {
            return false;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(row.digest@ =~= digest@); }
    true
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

/// Only new damage is audited. A quarantined Agent was audited before.
#[cfg_attr(verus_keep_ghost, verus_spec(audited => ensures
    legacy_corruption_audit_rule(quarantined, result, audited),
))]
pub fn audits_corruption(quarantined: bool, result: ProofResult) -> bool {
    !quarantined && matches!(result, ProofResult::Corrupt)
}

/// Damage quarantines the Agent, except when the caller keeps its own disposition.
#[cfg_attr(verus_keep_ghost, verus_spec(quarantine => ensures
    legacy_proof_quarantine_rule(keeps_disposition, result, quarantine),
))]
pub fn quarantines(keeps_disposition: bool, result: ProofResult) -> bool {
    !keeps_disposition && matches!(result, ProofResult::Corrupt)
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
    requires forall |left: &'a A, right: &'a A| #[trigger] equal.requires((left, right)),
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
