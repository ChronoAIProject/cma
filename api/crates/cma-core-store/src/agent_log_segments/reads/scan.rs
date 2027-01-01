use super::{
    corrupt, read_entry, validate_source_row, AgentLogEntry, Head, Result, SandboxStoreError,
    MAX_BYTES,
};
use crate::agent_log_reader_rules::{charge_segment_row, permits_segment_scan};
use crate::agent_log_segments::{digest, MAX_ENTRIES};
use mongodb::bson::{Binary, Document, RawDocumentBuf};
use std::future::Future;
use std::ops::RangeInclusive;

pub mod rules;

/// The cursor and read observation of one original bounded scan.
pub trait SegmentRows {
    fn next(&mut self) -> impl Future<Output = Result<Option<RawDocumentBuf>>> + Send;
    fn complete(&mut self);
}

// formal: core — Use the original proof position and BSON bytes in the leaf digest. | BSON and SHA-256 | Hash the original bytes; the comparison at that position alone accepts or refuses the row. | rules::check_leaf_bytes
pub(super) fn check_original_leaf(
    head: &Head,
    position: i64,
    raw: &RawDocumentBuf,
    leaves: &Binary,
    first: i64,
) -> Result<()> {
    let actual = digest::leaf(&head.agent_id, &head.incarnation, position, raw.as_bytes());
    Ok(digest::check_leaf_at(leaves, first, position, &actual)?)
}

// formal: core — Refuse a reversed or oversized range before any row is read. | Caller-supplied range | Report either one as corrupt. | agent_log_reader_rules::permits_segment_scan
pub(super) fn check_range(start: i64, end: i64) -> std::result::Result<(), SandboxStoreError> {
    if !permits_segment_scan(start, end, MAX_ENTRIES) {
        return Err(corrupt());
    }
    Ok(())
}

// formal: core — Charge the encoded size of one original row against the caller's limit. | BSON | Count the raw bytes and report an overrun or an unrepresentable size as corrupt. | agent_log_reader_rules::charge_segment_row
pub(in crate::agent_log_segments) fn charge_row(
    bytes: i64,
    raw: &RawDocumentBuf,
    limit: i64,
) -> std::result::Result<i64, SandboxStoreError> {
    let size = i64::try_from(raw.as_bytes().len()).map_err(|_| corrupt())?;
    charge_segment_row(bytes, size, limit).ok_or_else(corrupt)
}

// formal: core — Advance a validated position and preserve overflow behavior for invalid direct inputs. | Caller-supplied Head, Seal and limits | Keep the original overflow behavior for a direct caller. | agent_log_segments::reads::scan::rules::next_position
pub(in crate::agent_log_segments) fn advance(position: i64) -> i64 {
    rules::next_position(position).unwrap_or_else(|| position + 1)
}

// formal: core — Return the exact byte count only for a complete range of checked rows. | raw BSON and async cursor | Check the range first, and each position, size and leaf before the visit. Each of these checks names its own rule. | agent_log_segments::reads::scan::rules::scan_complete
pub async fn consume_rows<R, F>(
    rows: &mut R,
    head: &Head,
    range: RangeInclusive<i64>,
    proof: Option<(&Binary, i64)>,
    visit: &mut F,
) -> Result<i64>
where
    R: SegmentRows,
    F: FnMut(AgentLogEntry) -> std::result::Result<(), SandboxStoreError> + Send,
{
    let (start, end) = (*range.start(), *range.end());
    check_range(start, end)?;
    let mut expected = start;
    let mut bytes = 0_i64;
    while let Some(raw) = rows.next().await? {
        let entry = read_entry(&Document::try_from(&raw).map_err(|_| corrupt())?)?;
        validate_source_row(head, &entry, expected, end)?;
        bytes = charge_row(bytes, &raw, MAX_BYTES)?;
        if let Some((leaves, first)) = proof {
            check_original_leaf(head, expected, &raw, leaves, first)?;
        }
        visit(entry)?;
        expected = advance(expected);
    }
    let complete = if end == i64::MAX {
        // As above, retain the pre-existing overflow behavior for invalid direct inputs.
        expected == end + 1
    } else {
        rules::scan_complete(expected, end)
    };
    if !complete {
        return Err(SandboxStoreError::SequenceConflict.into());
    }
    rows.complete();
    Ok(bytes)
}
