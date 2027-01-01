//! Decide when an ended command fails the first message of its Agent and what proves it afterwards.

use crate::compared::rules::{same_values, Compared};
use cma_sandbox_domain::first_message_shape::FirstMessageDelivery;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The ended command beside the first message of its Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct EndedCommand {
    pub terminal: bool,
    pub dispatched: bool,
    pub first_message: bool,
    /// The state of the stored first message, once it is read.
    pub delivery: Option<FirstMessageDelivery>,
}

// Rule — Only a command that ended before its dispatch fails a first message, and only one that still waits.
#[cfg_attr(verus_keep_ghost, verus_spec(fails => ensures log_terminal_message_rule(command, fails)))]
pub fn first_message_fails(command: EndedCommand) -> bool {
    command.terminal
        && !command.dispatched
        && command.first_message
        && matches!(command.delivery, None | Some(FirstMessageDelivery::Queued))
}

/// Who writes the end of the first message.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClosingWriter {
    /// The Agent is gone.
    Nobody,
    Unsegmented,
    Segmented,
}

// Rule — The format of the stored Agent selects the writer. An absent Agent needs none.
#[cfg_attr(verus_keep_ghost, verus_spec(writer => ensures terminal_writer_rule(segmented, writer)))]
pub fn closing_writer(segmented: Option<bool>) -> ClosingWriter {
    match segmented {
        None => ClosingWriter::Nobody,
        Some(false) => ClosingWriter::Unsegmented,
        Some(true) => ClosingWriter::Segmented,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClosingPosition {
    /// The Agent has no further revision.
    RevisionFull,
    /// Its log has no further sequence.
    SequenceFull,
    Next {
        revision: u64,
        sequence: u64,
    },
}

// Rule — The failed first message advances the Agent and its log by exactly one.
#[cfg_attr(verus_keep_ghost, verus_spec(position => ensures terminal_position_rule(revision, sequence, position)))]
pub fn closing_position(revision: u64, sequence: u64) -> ClosingPosition {
    if revision == u64::MAX {
        ClosingPosition::RevisionFull
    } else if sequence == u64::MAX {
        ClosingPosition::SequenceFull
    } else {
        ClosingPosition::Next {
            revision: revision + 1,
            sequence: sequence + 1,
        }
    }
}

/// What the snapshot after the commit has shown of one expected row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RowEvidence {
    /// This receipt names no such row.
    Unneeded,
    Unread,
    Absent,
    Other,
    Same,
}

// Rule — A read row is the expected one, another one or absent.
#[cfg_attr(verus_keep_ghost, verus_spec(row =>
    requires stored matches Some(actual) ==> one_answer(Compared { actual, expected, equal }),
    ensures terminal_row_rule(stored, expected, equal, row),
))]
pub fn read_row<'a, T, E: Fn(&'a T, &'a T) -> bool>(
    stored: Option<&'a T>,
    expected: &'a T,
    equal: E,
) -> RowEvidence {
    let Some(actual) = stored else {
        return RowEvidence::Absent;
    };
    if same_values(Compared {
        actual,
        expected,
        equal,
    }) {
        RowEvidence::Same
    } else {
        RowEvidence::Other
    }
}

/// Everything that is known about one uncertain commit so far.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct TerminalFacts {
    pub receipt: bool,
    pub committed_at: bool,
    /// Whether the log has exactly the recorded publication.
    pub recorded: Option<bool>,
    pub related: RowEvidence,
    pub command: RowEvidence,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TerminalEvidence {
    /// Nothing contradicts the commit, but a row is still to be read.
    Open,
    /// The commit stays unknown.
    Unproved,
    /// The immutable command has another content.
    Corrupt,
    Exact,
}

// Rule — A commit is proved by its publication and all its rows together. A missing one leaves it unknown.
#[cfg_attr(verus_keep_ghost, verus_spec(evidence => ensures terminal_evidence_rule(facts, evidence)))]
pub fn terminal_evidence(facts: TerminalFacts) -> TerminalEvidence {
    if !facts.receipt || !facts.committed_at {
        return TerminalEvidence::Unproved;
    }
    match facts.recorded {
        Some(true) => {}
        Some(false) => return TerminalEvidence::Unproved,
        None => return TerminalEvidence::Open,
    }
    match facts.related {
        RowEvidence::Unneeded | RowEvidence::Same => {}
        RowEvidence::Unread => return TerminalEvidence::Open,
        RowEvidence::Absent | RowEvidence::Other => return TerminalEvidence::Unproved,
    }
    match facts.command {
        RowEvidence::Same => TerminalEvidence::Exact,
        RowEvidence::Unread => TerminalEvidence::Open,
        RowEvidence::Other => TerminalEvidence::Corrupt,
        RowEvidence::Absent | RowEvidence::Unneeded => TerminalEvidence::Unproved,
    }
}
