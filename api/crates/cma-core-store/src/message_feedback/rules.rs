#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — Closing admission preserves the expanded shape of a retained row.
#[cfg_attr(verus_keep_ghost, verus_spec(expanded => ensures feedback_expanded_rule(writer_allows, previous, expanded)))]
pub fn feedback_expanded(writer_allows: bool, previous: Option<bool>) -> bool {
    writer_allows || matches!(previous, Some(true))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct FeedbackPredecessor<V> {
    pub version: u64,
    pub vote: V,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum VersionFence {
    LegacyOrMissing {
        alternatives: &'static str,
        zero: i32,
        exists: &'static str,
        present: bool,
    },
    Exact(i64),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct FeedbackReplacement<'a, V> {
    pub id_field: &'static str,
    pub id: &'a str,
    pub schema_field: &'static str,
    pub schema: i64,
    pub version_field: &'static str,
    pub version: VersionFence,
    pub vote_field: &'static str,
    pub vote: V,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum FeedbackWritePlan<'a, V> {
    Insert,
    Replace(FeedbackReplacement<'a, V>),
    InvalidVersion,
}

// Rule — A replacement checks the original vote and either the legacy version or the exact positive version.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures feedback_write_plan_rule(id, schema, previous, result)))]
pub fn feedback_write_plan<V>(
    id: &str,
    schema: i64,
    previous: Option<FeedbackPredecessor<V>>,
) -> FeedbackWritePlan<'_, V> {
    let Some(previous) = previous else {
        return FeedbackWritePlan::Insert;
    };
    if previous.version > i64::MAX as u64 {
        return FeedbackWritePlan::InvalidVersion;
    }
    let version = if previous.version == 0 {
        VersionFence::LegacyOrMissing {
            alternatives: "$or",
            zero: 0,
            exists: "$exists",
            present: false,
        }
    } else {
        VersionFence::Exact(previous.version as i64)
    };
    FeedbackWritePlan::Replace(FeedbackReplacement {
        id_field: "_id",
        id,
        schema_field: "document_schema_version",
        schema,
        version_field: "version",
        version,
        vote_field: "vote",
        vote: previous.vote,
    })
}

// Rule — A replacement succeeds only when exactly one row matched.
#[cfg_attr(verus_keep_ghost, verus_spec(applied => ensures feedback_write_matched_rule(matched, applied)))]
pub fn feedback_write_matched(matched: u64) -> bool {
    matched == 1
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct FeedbackSubject<'a> {
    pub key: &'a str,
    pub owner: &'a str,
    pub agent: &'a str,
    pub sequence: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StoredFeedbackSubject<'a> {
    pub key: &'a str,
    pub owner: &'a str,
    pub agent: &'a str,
    pub sequence: i64,
    pub schema: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum FeedbackRead {
    Missing,
    Accept,
    Corrupt,
}

// Rule — Absence stays absent. A stored record must match the requested owner, Agent, sequence and key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures feedback_read_scope_rule(requested, stored, schema, result)))]
pub fn feedback_read_scope(
    requested: FeedbackSubject<'_>,
    stored: Option<StoredFeedbackSubject<'_>>,
    schema: i64,
) -> FeedbackRead {
    let Some(row) = stored else {
        return FeedbackRead::Missing;
    };
    if row.schema == schema
        && row.owner == requested.owner
        && row.agent == requested.agent
        && row.sequence >= 0
        && row.sequence as u64 == requested.sequence
        && row.key == requested.key
    {
        FeedbackRead::Accept
    } else {
        FeedbackRead::Corrupt
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct FeedbackListQuery<'a> {
    pub owner_field: &'static str,
    pub owner: &'a str,
    pub agent_field: &'static str,
    pub agent: &'a str,
    pub sequence_field: &'static str,
    pub after_operator: &'static str,
    pub after: i64,
    pub through_operator: &'static str,
    pub through: i64,
    pub vote_field: &'static str,
    pub vote_operator: &'static str,
    pub up: &'static str,
    pub down: &'static str,
    pub sort: i32,
    pub limit: i64,
}

// Rule — Scan visible votes in sequence order within the original exclusive and inclusive bounds.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures feedback_list_query_rule(owner, agent, after, through, limit, plan)))]
pub fn feedback_list_query<'a>(
    owner: &'a str,
    agent: &'a str,
    after: u64,
    through: u64,
    limit: u16,
) -> FeedbackListQuery<'a> {
    FeedbackListQuery {
        owner_field: "owner",
        owner,
        agent_field: "agent_id",
        agent,
        sequence_field: "sequence",
        after_operator: "$gt",
        after: after.min(i64::MAX as u64) as i64,
        through_operator: "$lte",
        through: through.min(i64::MAX as u64) as i64,
        vote_field: "vote",
        vote_operator: "$in",
        up: "up",
        down: "down",
        sort: 1,
        limit: limit as i64,
    }
}

// Rule — Only a positive sequence in the expected schema and scope can reach the identity check.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures feedback_list_sequence_rule(owner, agent, schema, row, result)))]
pub fn feedback_list_sequence(
    owner: &str,
    agent: &str,
    schema: i64,
    row: &StoredFeedbackSubject<'_>,
) -> Option<u64> {
    if row.schema == schema && row.sequence > 0 && row.owner == owner && row.agent == agent {
        Some(row.sequence as u64)
    } else {
        None
    }
}

// Rule — Return the original vote only for a row whose key matches its reconstructed identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures feedback_list_item_rule(expected_key, stored_key, vote, result)))]
pub fn feedback_list_item<V>(expected_key: &str, stored_key: &str, vote: Option<V>) -> Option<V> {
    if expected_key == stored_key {
        vote
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoredVote {
    Up,
    Down,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum FeedbackVoteAttempt {
    Unchanged,
    ObserveAdmission,
}

// Rule — An unchanged vote returns before observing writer admission or performing a write.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures feedback_vote_attempt_rule(current, requested, result)))]
pub fn feedback_vote_attempt(
    current: Option<StoredVote>,
    requested: Option<StoredVote>,
) -> FeedbackVoteAttempt {
    match (current, requested) {
        (None, None)
        | (Some(StoredVote::Up), Some(StoredVote::Up))
        | (Some(StoredVote::Down), Some(StoredVote::Down)) => FeedbackVoteAttempt::Unchanged,
        _ => FeedbackVoteAttempt::ObserveAdmission,
    }
}

// Rule — A changed vote may use the legacy writer only if it is nonempty and the predecessor is not expanded.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures feedback_vote_replacement_rule(requested, writer_allows, previous_expanded, allowed)))]
pub fn feedback_vote_replacement(
    requested: Option<StoredVote>,
    writer_allows: bool,
    previous_expanded: Option<bool>,
) -> bool {
    writer_allows || (requested.is_some() && previous_expanded != Some(true))
}

// Rule — There are exactly 32 allowed attempts, with contention retrying only the successor attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures feedback_vote_retry_rule(completed, next)))]
pub fn feedback_vote_retry(completed: u8) -> Option<u8> {
    if completed < 32 {
        Some(completed + 1)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum FeedbackReasonAttempt {
    Replay,
    Changed,
}

// Rule — After a successful domain transition, an unchanged version denotes the exact accepted replay.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures feedback_reason_attempt_rule(stored_version, proposed_version, result)))]
pub fn feedback_reason_attempt(
    stored_version: u64,
    proposed_version: u64,
) -> FeedbackReasonAttempt {
    if stored_version == proposed_version {
        FeedbackReasonAttempt::Replay
    } else {
        FeedbackReasonAttempt::Changed
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum FeedbackReasonAdmission {
    Write,
    Forbidden,
}

// Rule — Changed reason data requires the observed writer capability.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures feedback_reason_admission_rule(writer_allows, result)))]
pub fn feedback_reason_admission(writer_allows: bool) -> FeedbackReasonAdmission {
    if writer_allows {
        FeedbackReasonAdmission::Write
    } else {
        FeedbackReasonAdmission::Forbidden
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum FeedbackReasonWrite {
    ReturnProposed,
    ReadStored,
}

// Rule — Return the proposed row only after a successful write; otherwise read the stored row once.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures feedback_reason_write_rule(applied, result)))]
pub fn feedback_reason_write(applied: bool) -> FeedbackReasonWrite {
    if applied {
        FeedbackReasonWrite::ReturnProposed
    } else {
        FeedbackReasonWrite::ReadStored
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum FeedbackReasonReadback {
    ReturnStored,
    Conflict,
}

// Rule — After losing the replacement, return the reread row only for the accepted replay.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures feedback_reason_readback_rule(stored_version, proposed_version, result)))]
pub fn feedback_reason_readback(
    stored_version: u64,
    proposed_version: u64,
) -> FeedbackReasonReadback {
    if stored_version == proposed_version {
        FeedbackReasonReadback::ReturnStored
    } else {
        FeedbackReasonReadback::Conflict
    }
}

// Rule — Project only the original five optional detail columns in their stored order.
#[cfg_attr(verus_keep_ghost, verus_spec(fields => ensures feedback_detail_fields_rule(fields@)))]
pub fn feedback_detail_fields() -> [&'static str; 5] {
    [
        "version",
        "reasons",
        "comment",
        "updated_at",
        "last_request",
    ]
}

// Rule — A single present detail column identifies expanded storage, even when its value is null.
#[cfg_attr(verus_keep_ghost, verus_spec(expanded => ensures feedback_detail_presence_rule(present@, expanded)))]
pub fn feedback_detail_presence(present: [bool; 5]) -> bool {
    present[0] || present[1] || present[2] || present[3] || present[4]
}

// Rule — Expanded records retain all serialized fields; legacy removal is limited to these detail columns.
#[cfg_attr(verus_keep_ghost, verus_spec(fields => ensures feedback_legacy_encoding_rule(expanded, fields)))]
pub fn feedback_legacy_encoding(expanded: bool) -> Option<[&'static str; 5]> {
    if expanded {
        None
    } else {
        Some(feedback_detail_fields())
    }
}

// Rule — Feed the original owner, Agent and sequence to the feedback identity digest in order.
#[cfg_attr(verus_keep_ghost, verus_spec(parts => ensures feedback_identity_parts_rule(owner, agent, sequence, parts)))]
pub fn feedback_identity_parts<'a, O, A>(
    owner: &'a O,
    agent: &'a A,
    sequence: u64,
) -> (&'a O, &'a A, u64) {
    (owner, agent, sequence)
}

// Rule — The two votes stay apart: an up vote is compared as up, a down vote as down.
#[cfg_attr(verus_keep_ghost, verus_spec(vote => ensures stored_vote_rule(up, vote)))]
pub fn stored_vote(up: bool) -> StoredVote {
    if up {
        StoredVote::Up
    } else {
        StoredVote::Down
    }
}
