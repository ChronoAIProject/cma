//! Select and check the recorded log for a numbered startup sign-in notice.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("startup_notice_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeLogStep<'a, Entry, Kind> {
    ReadSegments { after: u64, through: u64 },
    ReadLegacy(u64),
    Inspect(&'a Entry),
    Digest(&'a Kind),
    Recorded,
    Refused,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct NoticeLogEntry<'a, Kind> {
    pub agent: &'a str,
    pub sequence: u64,
    pub sign_in_kind: Option<&'a Kind>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct NoticeLog<'a, Entry, Kind> {
    pub expected_agent: &'a str,
    pub expected_digest: &'a str,
    pub witness_digest: Option<&'a str>,
    pub witness_sequence: Option<i64>,
    pub log_head: u64,
    /// Outer absence means the segment read has yet to run. Inner absence enables legacy lookup.
    pub segmented: Option<Option<&'a [Entry]>>,
    pub legacy: Option<Option<&'a Entry>>,
    pub entry: Option<NoticeLogEntry<'a, Kind>>,
    pub entry_digest: Option<&'a str>,
}

// Rule — Bind the notice digest and position before selecting the first segment entry or the legacy entry. Hash only a sign-in entry at that exact Agent and position.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures startup_notice_log_rule(facts, step)))]
pub fn startup_notice_log_step<'a, Entry, Kind>(
    facts: &NoticeLog<'a, Entry, Kind>,
) -> NoticeLogStep<'a, Entry, Kind> {
    if !matches!(facts.witness_digest, Some(digest) if digest == facts.expected_digest) {
        return NoticeLogStep::Refused;
    }
    let Some(position) = facts.witness_sequence else {
        return NoticeLogStep::Refused;
    };
    if position <= 0 || position as u64 > facts.log_head {
        return NoticeLogStep::Refused;
    }
    let position = position as u64;
    let found = match facts.segmented {
        None => {
            return NoticeLogStep::ReadSegments {
                after: position - 1,
                through: position,
            }
        }
        Some(Some(entries)) => entries.first(),
        Some(None) => match facts.legacy {
            None => return NoticeLogStep::ReadLegacy(position),
            Some(entry) => entry,
        },
    };
    let Some(found) = found else {
        return NoticeLogStep::Refused;
    };
    let Some(ref entry) = facts.entry else {
        return NoticeLogStep::Inspect(found);
    };
    let Some(kind) = entry.sign_in_kind else {
        return NoticeLogStep::Refused;
    };
    if entry.agent != facts.expected_agent || entry.sequence != position {
        return NoticeLogStep::Refused;
    }
    match facts.entry_digest {
        None => NoticeLogStep::Digest(kind),
        Some(digest) if digest == facts.expected_digest => NoticeLogStep::Recorded,
        Some(_) => NoticeLogStep::Refused,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeRevision<'a> {
    Numbered {
        operation: &'a str,
        origin: i64,
        prior: i64,
        revision: i64,
        sequence: i64,
    },
    InvalidPrior,
    RevisionOverflow,
    InvalidHead,
    SequenceOverflow,
    InvalidOrigin,
}

// Rule — Select the claim revision or the exact numbered notice of that claim. Refuse unsupported revision, log position or origin in that order.
#[cfg_attr(verus_keep_ghost, verus_spec(numbers => ensures startup_notice_revision_rule(operation, origin, revision, log_head, numbers)))]
pub fn startup_notice_revision(
    operation: &str,
    origin: u64,
    revision: u64,
    log_head: u64,
) -> NoticeRevision<'_> {
    if revision > i64::MAX as u64 {
        return NoticeRevision::InvalidPrior;
    }
    let prior = revision as i64;
    let Some(revision) = prior.checked_add(1) else {
        return NoticeRevision::RevisionOverflow;
    };
    if log_head > i64::MAX as u64 {
        return NoticeRevision::InvalidHead;
    }
    let Some(sequence) = (log_head as i64).checked_add(1) else {
        return NoticeRevision::SequenceOverflow;
    };
    if origin > i64::MAX as u64 {
        return NoticeRevision::InvalidOrigin;
    }
    NoticeRevision::Numbered {
        operation,
        origin: origin as i64,
        prior,
        revision,
        sequence,
    }
}

/// Rule — A notice's original Open digest must match before accepting its adjusted startup record.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures startup_notice_open_digest_rule(stored, expected, matches)))]
pub fn startup_notice_open_digest(stored: Option<&str>, expected: &str) -> bool {
    matches!(stored, Some(digest) if digest == expected)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum NoticeClaimCoordinate<'a> {
    Operation {
        stored: Option<&'a str>,
        expected: &'a str,
    },
    Revision {
        stored: Option<i64>,
        expected: i64,
    },
}

/// Rule — An absent or different claim coordinate leaves the original starting Agent in place.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures startup_notice_claim_coordinate_rule(coordinate, matches)))]
pub fn startup_notice_claim_coordinate(coordinate: NoticeClaimCoordinate<'_>) -> bool {
    match coordinate {
        NoticeClaimCoordinate::Operation { stored, expected } => {
            matches!(stored, Some(operation) if operation == expected)
        }
        NoticeClaimCoordinate::Revision { stored, expected } => stored == Some(expected),
    }
}
