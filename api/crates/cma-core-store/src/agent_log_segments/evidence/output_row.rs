//! Check the domain verdict, key and seek fields of one output evidence row.

use super::key::agrees;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("output_row_spec.rs");

/// What a decoded record holds about output, with its domain check and canonical key.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum OutputRow<'a> {
    Index {
        valid: bool,
        /// The Agent of the index and the Agent of the row.
        agent: (&'a str, &'a str),
        last: u64,
        key: &'a str,
    },
    Change {
        valid: bool,
        turn: u64,
        ordinal: u64,
        source: u64,
        key: &'a str,
    },
    Tool {
        valid: bool,
        key: &'a str,
    },
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputRowVerdict {
    Checked,
    NoOutput,
    Refused,
}

// Rule — An output row needs its domain check, its exact kind and key, and a position within the head. Only a change stores its turn and ordinal as seek fields; every other record must leave both empty.
#[cfg_attr(verus_keep_ghost, verus_spec(verdict => ensures output_evidence_row_rule(row, through, stored, seek, verdict)))]
pub fn output_row_verdict(
    row: OutputRow<'_>,
    through: u64,
    stored: (&str, &str),
    seek: (Option<i64>, Option<i64>),
) -> OutputRowVerdict {
    let unsought = seek.0.is_none() && seek.1.is_none();
    let sound = match row {
        OutputRow::Index {
            valid,
            agent,
            last,
            key,
        } => {
            valid
                && agent.0 == agent.1
                && last <= through
                && unsought
                && agrees(stored, ("turn_output", key))
        }
        OutputRow::Change {
            valid,
            turn,
            ordinal,
            source,
            key,
        } => {
            valid
                && source <= through
                && match seek {
                    (Some(at), Some(position)) => {
                        at >= 0 && at as u64 == turn && position >= 0 && position as u64 == ordinal
                    }
                    _ => false,
                }
                && agrees(stored, ("output_change", key))
        }
        OutputRow::Tool { valid, key } => valid && unsought && agrees(stored, ("tool_output", key)),
        OutputRow::Other => {
            return if unsought {
                OutputRowVerdict::NoOutput
            } else {
                OutputRowVerdict::Refused
            };
        }
    };
    if sound {
        OutputRowVerdict::Checked
    } else {
        OutputRowVerdict::Refused
    }
}
