//! Validate capacity recovery candidates and the order of their pages.

use crate::agent_capacity_recovery::carrier_key::recovery_carrier_key_matches;
use crate::agent_capacity_recovery::lineage_cursor::recovery_lineage_cursor_advances;
use crate::agent_capacity_recovery::observations::rules::Phase;
use crate::agent_log_segments::writer_projection::rows::compare_key_bytes;
use std::cmp::Ordering;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    Admitted,
    ExpiredLease,
}

/// A position after which the next page starts.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct SeekPoint<'a> {
    pub stream: Stream,
    pub at_seconds: Option<u64>,
    pub key: &'a [u8],
}

/// The stored identity fields of one candidate row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct CandidateRow<'a> {
    pub format: Option<i64>,
    pub key: Option<&'a str>,
    pub agent: Option<&'a str>,
    pub phase: Option<&'a str>,
    pub revision: Option<i64>,
}

/// The identity derived from the candidate's own request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct CandidateRequest<'a> {
    pub key: &'a str,
    pub agent: &'a str,
}

// Rule — Each stream reads its own phase, due field and index.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_stream_fields_rule(stream, result)))]
pub fn stream_fields(stream: Stream) -> (&'static str, &'static str, &'static str) {
    match stream {
        Stream::Admitted => ("admitted", "work.ready_at", "agent_capacity_recovery_due"),
        Stream::ExpiredLease => (
            "attaching",
            "work.lease.expires_at",
            "agent_capacity_recovery_expired",
        ),
    }
}

// Rule — The query of each stream is measured under its own phase.
#[cfg_attr(verus_keep_ghost, verus_spec(phase => ensures recovery_query_phase_rule(stream, phase)))]
pub fn query_phase(stream: Stream) -> Phase {
    match stream {
        Stream::Admitted => Phase::AdmittedQuery,
        Stream::ExpiredLease => Phase::ExpiredQuery,
    }
}

// Rule — A page starts at a canonical time and continues only after a canonical position of the same stream.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_seek_rule(now_seconds, stream, after, result)))]
pub fn seek_accepted(
    now_seconds: Option<u64>,
    stream: Stream,
    after: Option<SeekPoint<'_>>,
) -> bool {
    if now_seconds.is_none() {
        return false;
    }
    match after {
        None => true,
        Some(point) => {
            matches!(
                (point.stream, stream),
                (Stream::Admitted, Stream::Admitted) | (Stream::ExpiredLease, Stream::ExpiredLease)
            ) && point.at_seconds.is_some()
                && recovery_carrier_key_matches(point.key)
        }
    }
}

// Rule — A stored candidate names its own request under format 2 with a positive revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_candidate_identity_rule(request, row, result)))]
pub fn candidate_identity(request: &CandidateRequest<'_>, row: &CandidateRow<'_>) -> bool {
    let revision = match row.revision {
        Some(revision) => revision >= 1,
        None => false,
    };
    matches!(row.format, Some(2))
        && row.key == Some(request.key)
        && row.agent == Some(request.agent)
        && revision
}

// Rule — A due candidate is in the stream's phase and its canonical due time is not after the page time.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_candidate_due_rule(request, row, phase, at, at_seconds, now, result)))]
pub fn candidate_due(
    request: &CandidateRequest<'_>,
    row: &CandidateRow<'_>,
    phase: &str,
    at: &[u8],
    at_seconds: Option<u64>,
    now: &[u8],
) -> bool {
    candidate_identity(request, row)
        && row.phase == Some(phase)
        && at_seconds.is_some()
        && !matches!(compare_key_bytes(at, now), Ordering::Greater)
}

// Rule — Each candidate follows the previous position by due time and then by key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_position_rule(previous, at, key, result)))]
pub fn position_advances(previous: Option<(&[u8], &[u8])>, at: &[u8], key: &[u8]) -> bool {
    match previous {
        None => true,
        Some((prior_at, prior_key)) => match compare_key_bytes(prior_at, at) {
            Ordering::Less => true,
            Ordering::Equal => matches!(compare_key_bytes(prior_key, key), Ordering::Less),
            Ordering::Greater => false,
        },
    }
}

// Rule — A page accepts another candidate only below its fixed size.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_page_room_rule(found, result)))]
pub fn page_has_room(found: usize) -> bool {
    found < 32
}

// Rule — A per-Agent lookup needs a nonempty identity of at most 512 bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_agent_lookup_rule(agent@, result)))]
pub fn agent_lookup_accepted(agent: &[u8]) -> bool {
    agent.len() != 0 && agent.len() <= 512
}

// Rule — A per-Agent lookup keeps at most 128 KiB of stored rows.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_agent_bytes_rule(total, size, result)))]
pub fn agent_page_bytes(total: usize, size: usize) -> Option<usize> {
    let bytes = total.checked_add(size)?;
    if bytes <= 131_072 {
        Some(bytes)
    } else {
        None
    }
}

// Rule — A per-Agent candidate belongs to the requested Agent and is in a stored recovery phase.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_agent_candidate_rule(agent, request, row, result)))]
pub fn agent_candidate(
    agent: &str,
    request: &CandidateRequest<'_>,
    row: &CandidateRow<'_>,
) -> bool {
    request.agent == agent
        && candidate_identity(request, row)
        && (row.phase == Some("admitted")
            || row.phase == Some("attaching")
            || row.phase == Some("completed")
            || row.phase == Some("superseded"))
}

// Rule — A page of one Agent goes on only with a stored candidate of this Agent whose key follows the previous one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_agent_order_rule(agent, request, row, previous, key, result)))]
pub fn agent_candidate_follows(
    agent: &str,
    request: &CandidateRequest<'_>,
    row: &CandidateRow<'_>,
    previous: Option<&[u8]>,
    key: &[u8],
) -> bool {
    agent_candidate(agent, request, row) && recovery_lineage_cursor_advances(previous, key)
}
