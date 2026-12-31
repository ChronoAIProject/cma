#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputPage {
    Invalid,
    Empty,
    Read { end: u64, expected: u64 },
}

// Rule — An admissible read covers exactly the requested prefix of available changes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures output_page_rule(from, limit, maximum, changes, result)))]
pub fn output_page(from: u64, limit: u16, maximum: u16, changes: u64) -> OutputPage {
    if limit == 0 || limit > maximum || from > changes {
        return OutputPage::Invalid;
    }
    let remaining = changes - from;
    if remaining == 0 {
        return OutputPage::Empty;
    }
    let limit = u64::from(limit);
    let expected = if remaining <= limit { remaining } else { limit };
    OutputPage::Read {
        end: from + expected,
        expected,
    }
}

// Rule — Refuse excess rows or bytes before decoding the next ordinal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures output_row_budget_rule(bytes, added, rows, expected, byte_limit, result)))]
pub fn row_budget(
    bytes: usize,
    added: usize,
    rows: u64,
    expected: u64,
    byte_limit: usize,
) -> Option<usize> {
    let total = bytes.checked_add(added)?;
    if total > byte_limit || rows >= expected {
        return None;
    }
    Some(total)
}

// Rule — Every row retains its expected ordinal, turn, and certified upper sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == output_row_identity_rule(ordinal, expected, turn, expected_turn, sequence, through)))]
pub fn row_matches(
    ordinal: u64,
    expected: u64,
    turn: u64,
    expected_turn: u64,
    sequence: u64,
    through: u64,
) -> bool {
    ordinal == expected && turn == expected_turn && sequence <= through
}

// Rule — A page is complete only with exact count, connected transitions, and any required bookends.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == output_page_complete_rule(rows, expected, adjacent, start, end)))]
pub fn page_complete(
    rows: u64,
    expected: u64,
    adjacent: bool,
    start: Option<bool>,
    end: Option<bool>,
) -> bool {
    rows == expected && adjacent && start != Some(false) && end != Some(false)
}
