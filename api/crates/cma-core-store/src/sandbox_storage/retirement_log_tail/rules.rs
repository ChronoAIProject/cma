//! Legacy retirement tail verification and append bounds.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TailRead {
    Empty,
    Single,
    Refuse,
}

/// Rule — An empty head requires no retained rows. A nonempty head requires exactly one.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures retirement_tail_read_rule(head, rows, route)))]
pub fn retirement_tail_read(head: u64, rows: usize) -> TailRead {
    match (head, rows) {
        (0, 0) => TailRead::Empty,
        (0, _) => TailRead::Refuse,
        (_, 1) => TailRead::Single,
        _ => TailRead::Refuse,
    }
}

/// Rule — The original terminal row must reproduce the stored raw head digest.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures retirement_tail_digest_rule(stored@, actual@, valid)))]
pub fn retirement_tail_digest(stored: &[u8; 32], actual: &[u8; 32]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= 32,
            forall |i: int| 0 <= i < index ==> stored@[i] == actual@[i],
        decreases 32 - index
    ))]
    while index < 32 {
        if stored[index] != actual[index] {
            return false;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(stored@ =~= actual@);
    }
    true
}

/// Rule — Both stored BSON mirrors must identify the requested Agent and log row.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures retirement_tail_header_rule(row, agent, expected_row, expected_agent, valid)))]
pub fn retirement_tail_header(
    row: Option<&str>,
    agent: Option<&str>,
    expected_row: &str,
    expected_agent: &str,
) -> bool {
    matches!(row, Some(id) if id == expected_row)
        && matches!(agent, Some(id) if id == expected_agent)
}

/// Rule — The decoded terminal row retains the original Agent and head sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures retirement_tail_entry_rule(agent, sequence, expected_agent, head, valid)))]
pub fn retirement_tail_entry(agent: &str, sequence: u64, expected_agent: &str, head: u64) -> bool {
    agent == expected_agent && sequence == head
}

/// The tail proves the log only with its indexed header and its decoded entry. `None` is a row that cannot be decoded.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures retirement_tail_row_rule(header, entry, valid)))]
pub fn retirement_tail_row(header: bool, entry: Option<bool>) -> bool {
    header && matches!(entry, Some(true))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppendRefusal {
    Sequence,
    Capacity,
    Checkpoint,
}

/// Rule — The appended row must follow the existing head at its exact offset and belong to the original Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures retirement_append_entry_rule(agent, expected_agent, head, offset, sequence, valid)))]
pub fn retirement_append_entry(
    agent: &str,
    expected_agent: &str,
    head: u64,
    offset: u64,
    sequence: u64,
) -> bool {
    agent == expected_agent
        && match head.checked_add(offset) {
            Some(predecessor) => predecessor.checked_add(1) == Some(sequence),
            None => false,
        }
}

/// Rule — Each encoded document fits MongoDB's 16 MiB BSON limit and the cumulative pending count cannot overflow.
#[cfg_attr(verus_keep_ghost, verus_spec(total => ensures retirement_append_bytes_rule(pending, document, total)))]
pub fn retirement_append_bytes(pending: usize, document: usize) -> Option<usize> {
    // MongoDB limits BSON documents to 16 MiB: https://www.mongodb.com/docs/manual/reference/limits/#bson-document-size
    const MAX_DOCUMENT: usize = 16 * 1024 * 1024;
    if document > MAX_DOCUMENT {
        return None;
    }
    pending.checked_add(document)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppendTotals {
    pub head: u64,
    pub bytes: usize,
}

/// Rule — Refuse sequence overflow, then exhausted physical capacity, then a checkpoint at the wrong head.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_append_totals_rule(head, count, bytes, pending, max_entries, max_bytes, checkpoint, result)))]
pub fn retirement_append_totals(
    head: u64,
    count: u64,
    bytes: usize,
    pending: usize,
    max_entries: u64,
    max_bytes: usize,
    checkpoint: u64,
) -> Result<AppendTotals, AppendRefusal> {
    let head = head.checked_add(count).ok_or(AppendRefusal::Sequence)?;
    if head > max_entries {
        return Err(AppendRefusal::Capacity);
    }
    let bytes = bytes.checked_add(pending).ok_or(AppendRefusal::Capacity)?;
    if bytes > max_bytes {
        return Err(AppendRefusal::Capacity);
    }
    if checkpoint != head {
        return Err(AppendRefusal::Checkpoint);
    }
    Ok(AppendTotals { head, bytes })
}
