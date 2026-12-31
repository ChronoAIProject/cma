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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct CursorRead {
    pub first: i64,
    pub exclusive: i64,
    pub end: u64,
    pub expected: u64,
    pub row_limit: i64,
    pub batch_size: u32,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum OutputCursor {
    Invalid,
    Empty,
    Read(CursorRead),
}

// Rule — Reserve one excess-row probe in both the cursor limit and the requested batch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures output_cursor_rule(from, limit, maximum, changes, result)))]
pub fn output_cursor(from: u64, limit: u16, maximum: u16, changes: u64) -> OutputCursor {
    match output_page(from, limit, maximum, changes) {
        OutputPage::Invalid => OutputCursor::Invalid,
        OutputPage::Empty => OutputCursor::Empty,
        OutputPage::Read { end, expected } => OutputCursor::Read(CursorRead {
            first: from as i64,
            exclusive: end as i64,
            end,
            expected,
            row_limit: expected as i64 + 1,
            batch_size: u32::from(limit) + 1,
        }),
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

/// All counters of the decoded output totals, including the three text counters.
pub type OutputTotals = [u64; 8];

// Rule — A required bookend matches only when its row is present and all counters agree.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures output_totals_match_rule(observed, required, result)))]
pub fn totals_match(observed: Option<OutputTotals>, required: OutputTotals) -> bool {
    let Some(actual) = observed else {
        return false;
    };
    let mut field = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            observed == Some(actual),
            field <= 8,
            forall|index: int| 0 <= index < field ==> #[trigger] actual@[index] == required@[index],
        decreases 8 - field,
    ))]
    while field < 8 {
        if actual[field] != required[field] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(actual@[field as int] != required@[field as int]);
                assert(!(actual@ =~= required@));
            }
            return false;
        }
        field += 1;
    }
    true
}

// Rule — Only a page starting at zero or reaching the captured count bears the respective bookend.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures output_page_bookends_rule(from, end, changes, first, last, captured, result)))]
pub fn page_bookends(
    from: u64,
    end: u64,
    changes: u64,
    first: Option<OutputTotals>,
    last: Option<OutputTotals>,
    captured: OutputTotals,
) -> (Option<bool>, Option<bool>) {
    let start = if from == 0 {
        Some(totals_match(first, [0, 0, 0, 0, 0, 0, 0, 0]))
    } else {
        None
    };
    let tail = if end == changes {
        Some(totals_match(last, captured))
    } else {
        None
    };
    (start, tail)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct OutputTransition {
    pub before: OutputTotals,
    pub after: OutputTotals,
}

// Rule — The observed rows fill the planned interval, connect in order, and meet its required bookends.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures output_observed_page_rule(observed@, expected, from, end, changes, captured, result)))]
pub fn observed_page_complete(
    observed: &[OutputTransition],
    expected: u64,
    from: u64,
    end: u64,
    changes: u64,
    captured: OutputTotals,
) -> bool {
    let count = observed.len() as u64;
    if count != expected {
        return false;
    }
    let mut next = 1;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            count == observed.len() as u64,
            count == expected,
            1 <= next,
            forall|i: int| 0 < i < next && i < observed@.len()
                ==> (#[trigger] observed@[i]).before@ =~= observed@[i - 1].after@,
        decreases observed.len() - next
    ))]
    while next < observed.len() {
        if !totals_match(Some(observed[next - 1].after), observed[next].before) {
            return false;
        }
        next += 1;
    }
    let (first, last) = if observed.is_empty() {
        (None, None)
    } else {
        (
            Some(observed[0].before),
            Some(observed[observed.len() - 1].after),
        )
    };
    let (start, tail) = page_bookends(from, end, changes, first, last, captured);
    page_complete(count, expected, true, start, tail)
}

/// One admitted row of an output page.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutputRow {
    pub bytes: usize,
    pub ordinal: u64,
}

// Rule — A row within the budget has the ordinal that follows the rows already read.
#[cfg_attr(verus_keep_ghost, verus_spec(row =>
    ensures output_row_rule(from, bytes, added, rows, expected, byte_limit, row),
))]
pub fn output_row(
    from: u64,
    bytes: usize,
    added: usize,
    rows: u64,
    expected: u64,
    byte_limit: usize,
) -> Option<OutputRow> {
    let bytes = row_budget(bytes, added, rows, expected, byte_limit)?;
    let ordinal = from.checked_add(rows)?;
    Some(OutputRow { bytes, ordinal })
}
