use crate::rules::SEGMENT_MAX_SEQUENCE;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("result_rules_spec.rs");

/// Creation identity carried by both an Agent and its original recovery request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RecoveryIdentity<'a> {
    pub agent: &'a str,
    pub key: &'a str,
    pub fingerprint: &'a str,
}

/// The carrier's result must belong to the original creation, never a replacement Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_identity_result(agent, request, result)))]
pub fn recovery_identity_matches(
    agent: RecoveryIdentity<'_>,
    request: RecoveryIdentity<'_>,
) -> bool {
    agent.agent == request.agent
        && agent.key == request.key
        && agent.fingerprint == request.fingerprint
}

/// Core fields of the immutable result witness.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RecoveryResultFacts<'a> {
    pub revision: u64,
    pub through: u64,
    pub published_at: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ResultPhase {
    Admitted,
    Attaching,
    Completed,
    Superseded,
}

/// Check the retained numeric fields and bound the encoded timestamp.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_result_bounds_result(facts, failure_seq, result)))]
pub fn recovery_result_bounds_match(facts: RecoveryResultFacts<'_>, failure_seq: u64) -> bool {
    facts.revision > 0
        && facts.revision <= i64::MAX as u64
        && facts.through >= failure_seq
        && facts.through <= SEGMENT_MAX_SEQUENCE as u64
        && facts.published_at.as_bytes().len() <= 64
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_result_completion_time_result(published_at, phase, completed_at, result)))]
pub fn recovery_result_completion_matches(
    published_at: &str,
    phase: ResultPhase,
    completed_at: Option<&str>,
) -> bool {
    !matches!(phase, ResultPhase::Completed)
        || matches!(completed_at, Some(value) if value == published_at)
}

/// Sequence and revision from the immutable publication read back on the same session.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RecoveryPublication<'a> {
    pub expected_revision: i64,
    pub result_revision: i64,
    pub expected_seq: i64,
    pub last_seq: i64,
    pub appended_at: &'a str,
}

/// Bind the exact successor revision, final sequence and append count to its immutable receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_result_publication_result(result_fields, publication, phase, result)))]
pub fn recovery_result_publication_matches(
    result_fields: RecoveryResultFacts<'_>,
    publication: RecoveryPublication<'_>,
    phase: ResultPhase,
) -> bool {
    publication.result_revision >= 0
        && publication.result_revision as u64 == result_fields.revision
        && publication.last_seq >= 0
        && publication.last_seq as u64 == result_fields.through
        && publication.expected_revision.checked_add(1) == Some(publication.result_revision)
        && publication.appended_at == result_fields.published_at
        && publication
            .expected_seq
            .checked_add(if matches!(phase, ResultPhase::Completed) {
                1
            } else {
                0
            })
            == Some(publication.last_seq)
}

/// Stored log identity and status-change projection for the recovery result.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RecoveryLog<'a> {
    pub agent: &'a str,
    pub sequence: u64,
    pub appended_at: &'a str,
    pub from: &'a str,
    pub to: &'a str,
}

/// Shape of the exact log slice at the original publication boundary.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum RecoveryLogBatch<'a> {
    Empty,
    OneStatus(RecoveryLog<'a>),
    Other,
}

/// Completed work requires one matching Failed-to-native-status log, all other phases need no log.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_result_log_result(facts, phase, agent, active_turn, logs, result)))]
pub fn recovery_result_log_matches(
    facts: RecoveryResultFacts<'_>,
    phase: ResultPhase,
    agent: &str,
    active_turn: Option<u64>,
    logs: RecoveryLogBatch<'_>,
) -> bool {
    if !matches!(phase, ResultPhase::Completed) {
        return matches!(logs, RecoveryLogBatch::Empty);
    }
    let RecoveryLogBatch::OneStatus(log) = logs else {
        return false;
    };
    log.agent == agent
        && log.sequence == facts.through
        && log.appended_at == facts.published_at
        && log.from == "failed"
        && if active_turn.is_none() {
            log.to == "ready"
        } else {
            log.to == "working" || log.to == "waiting_approval"
        }
}

/// Stored digest with its binary type already compared with the generic one.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetainedDigest<'a> {
    pub generic: bool,
    pub bytes: &'a [u8],
}

/// A stored result needs two whole digests, its bounds, a readable time and the completion time, checked in this order.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires recovery_result_time_asked(agent, logs, facts, failure_seq) ==> published.requires(()) && single_time_answer(published),
    ensures recovery_result_accepted_rule(agent, logs, facts, failure_seq, published, phase, completed_at, result)
))]
pub fn recovery_result_accepted<T, P: FnOnce() -> Option<T>>(
    agent: RetainedDigest<'_>,
    logs: RetainedDigest<'_>,
    facts: RecoveryResultFacts<'_>,
    failure_seq: u64,
    published: P,
    phase: ResultPhase,
    completed_at: Option<&str>,
) -> bool {
    agent.generic
        && agent.bytes.len() == 32
        && logs.generic
        && logs.bytes.len() == 32
        && recovery_result_bounds_match(facts, failure_seq)
        && published().is_some()
        && recovery_result_completion_matches(facts.published_at, phase, completed_at)
}

/// The publication belongs to the stored result only with the same digest and the same coordinates.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires equal.requires((stored, computed)) && single_publication_answer(equal, stored, computed),
    ensures recovery_publication_accepted_rule(stored, computed, equal, facts, publication, phase, result)
))]
pub fn recovery_publication_accepted<'a, T, F: FnOnce(&'a T, &'a T) -> bool>(
    stored: &'a T,
    computed: &'a T,
    equal: F,
    facts: RecoveryResultFacts<'_>,
    publication: RecoveryPublication<'_>,
    phase: ResultPhase,
) -> bool {
    equal(stored, computed) && recovery_result_publication_matches(facts, publication, phase)
}
