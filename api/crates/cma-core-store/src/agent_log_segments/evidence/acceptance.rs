//! Final acceptance of one decoded evidence record.

use super::key::agrees;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("acceptance_spec.rs");

/// What the record checks observed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum RecordCheck<'a> {
    /// The output check accepted the record with its seek fields.
    Output,
    /// An output record that the output check did not accept.
    UncheckedOutput,
    Retained {
        /// The stored turn facts or positions fit the head.
        valid: bool,
        stored: (&'a str, &'a str),
        expected: (&'a str, &'a str),
    },
}

// Rule — Output evidence needs its own check. A retained record needs valid positions and the exact kind and key of its content.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures writer_evidence_acceptance_rule(check, accepted)))]
pub fn record_accepted(check: RecordCheck<'_>) -> bool {
    match check {
        RecordCheck::Output => true,
        RecordCheck::UncheckedOutput => false,
        RecordCheck::Retained {
            valid,
            stored,
            expected,
        } => valid && agrees(stored, expected),
    }
}
