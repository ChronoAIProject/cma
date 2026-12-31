//! Which Agents need a title and which log rows may supply it.

use crate::agent_title_state::mutation::rules::Source;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — A title page has a limit from one to the maximum and never an empty cursor. One extra row shows whether more follow.
#[cfg_attr(verus_keep_ghost, verus_spec(lookahead => ensures title_page_rule(limit, maximum, cursor, lookahead)))]
pub fn title_page_lookahead(limit: u16, maximum: u16, cursor: Option<&str>) -> Option<i64> {
    if limit == 0 || limit > maximum || matches!(cursor, Some(cursor) if cursor.is_empty()) {
        return None;
    }
    Some(limit as i64 + 1)
}

/// The stored generation attempt of one Agent row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum TitleAttempt<'a> {
    Legacy,
    Ready,
    /// An old writer called the generator and kept no evidence.
    LegacyUnknown,
    /// The retained attempt and the title that it accepted, if any.
    Retained(Option<&'a str>),
}

/// The stored title state of one Agent row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct TitleCandidate<'a> {
    pub attempt: TitleAttempt<'a>,
    pub retry_due: bool,
    /// Who selected the stored title.
    pub stored: Option<Source>,
}

// Rule — An Agent needs a title while it has none or only the fallback, and its attempt retained a title or a retry is due. An attempt without a known result blocks a replacement of a stored title.
#[cfg_attr(verus_keep_ghost, verus_spec(needed => ensures title_candidate_rule(candidate, needed)))]
pub fn title_candidate_needed(candidate: TitleCandidate<'_>) -> bool {
    let (unresolved, accepted) = match candidate.attempt {
        TitleAttempt::Legacy | TitleAttempt::Ready => (false, false),
        TitleAttempt::LegacyUnknown | TitleAttempt::Retained(None) => (true, false),
        TitleAttempt::Retained(Some(_)) => (false, true),
    };
    let replaceable = match candidate.stored {
        None => true,
        Some(Source::Fallback) => !unresolved,
        Some(Source::Generated | Source::User) => false,
    };
    replaceable && (accepted || candidate.retry_due)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitleSource {
    Indexed,
    PrefixThenComplete,
}

// Rule — A segmented log is read only through its certified index. Any other log tries the bounded prefix and then the complete log.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures title_source_rule(segmented, source)))]
pub fn title_source(segmented: bool) -> TitleSource {
    if segmented {
        TitleSource::Indexed
    } else {
        TitleSource::PrefixThenComplete
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitleRead {
    Read,
    ReadComplete,
    Changed,
}

// Rule — A changed Agent refuses the read before its proof is judged. A read that needs the integrity proof leaves an unproved log to the complete reader.
#[cfg_attr(verus_keep_ghost, verus_spec(read =>
    requires forall |left: &'a A, right: &'a A| #[trigger] same.requires((left, right)),
    ensures title_read_rule(expected, stored, needed_proof, same, read),
))]
pub fn title_read<'a, A, F: Fn(&'a A, &'a A) -> bool>(
    expected: &'a A,
    stored: &'a A,
    needed_proof: Option<bool>,
    same: F,
) -> TitleRead {
    if !same(stored, expected) {
        TitleRead::Changed
    } else if matches!(needed_proof, Some(false)) {
        TitleRead::ReadComplete
    } else {
        TitleRead::Read
    }
}

/// The Workspace and Worktree that a creation row names.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct TitleLineage<'a> {
    pub workspace: &'a str,
    pub worktree: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitleRow {
    Keep,
    OutOfSequence,
    ForeignLineage,
}

// Rule — Keep only rows of the same Agent. A creation row is the first row and names the exact Workspace and Worktree. A prefix, which counts the rows it has read, has no gap and must begin with that creation row.
#[cfg_attr(verus_keep_ghost, verus_spec(row =>
    ensures title_row_rule(agent, row_agent, sequence, read, created, lineage, row),
))]
pub fn title_row(
    agent: &str,
    row_agent: &str,
    sequence: u64,
    read: Option<u64>,
    created: Option<TitleLineage<'_>>,
    lineage: TitleLineage<'_>,
) -> TitleRow {
    let next = match read {
        Some(read) => sequence > 0 && sequence - 1 == read,
        None => true,
    };
    if row_agent != agent || !next {
        return TitleRow::OutOfSequence;
    }
    let accepted = match created {
        Some(created) => {
            sequence == 1
                && created.workspace == lineage.workspace
                && created.worktree == lineage.worktree
        }
        None => read.is_none() || sequence != 1,
    };
    if accepted {
        TitleRow::Keep
    } else {
        TitleRow::ForeignLineage
    }
}

// Rule — The prefix read needs the bounded reader, its selection of this Agent and a log longer than the prefix. The selection is asked only when the reader is on.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    requires bounded ==> selected.requires(()),
    ensures title_prefix_gate_rule(bounded, selected, last_sequence, entries, allowed),
))]
pub fn title_prefix_allowed<F: FnOnce() -> bool>(
    bounded: bool,
    selected: F,
    last_sequence: u64,
    entries: u32,
) -> bool {
    bounded && selected() && last_sequence > entries as u64
}

// Rule — Count each stored row and stop the prefix read above its byte limit.
#[cfg_attr(verus_keep_ghost, verus_spec(total => ensures title_prefix_bytes_rule(read, row, maximum, total)))]
pub fn title_prefix_bytes(read: usize, row: usize, maximum: usize) -> Option<usize> {
    match read.checked_add(row) {
        Some(total) if total <= maximum => Some(total),
        _ => None,
    }
}

// Rule — Only a full prefix is certified.
#[cfg_attr(verus_keep_ghost, verus_spec(complete => ensures title_prefix_complete_rule(rows, entries, complete)))]
pub fn title_prefix_complete(rows: usize, entries: u32) -> bool {
    rows as u64 == entries as u64
}

/// The store failures that a title caller can distinguish.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreFailure {
    NotFound,
    Duplicate,
    SequenceConflict,
    LogCapacity,
    InvalidPage,
    Corrupt,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitleFailure {
    NotFound,
    Duplicate,
    SequenceConflict,
    LogCapacity,
    InvalidPage,
    Corrupt,
    Unavailable,
}

// Rule — Six store failures keep their meaning. Every other failure is an unavailable store.
#[cfg_attr(verus_keep_ghost, verus_spec(title => ensures title_failure_rule(failure, title)))]
pub fn title_failure(failure: StoreFailure) -> TitleFailure {
    match failure {
        StoreFailure::NotFound => TitleFailure::NotFound,
        StoreFailure::Duplicate => TitleFailure::Duplicate,
        StoreFailure::SequenceConflict => TitleFailure::SequenceConflict,
        StoreFailure::LogCapacity => TitleFailure::LogCapacity,
        StoreFailure::InvalidPage => TitleFailure::InvalidPage,
        StoreFailure::Corrupt => TitleFailure::Corrupt,
        StoreFailure::Other => TitleFailure::Unavailable,
    }
}
