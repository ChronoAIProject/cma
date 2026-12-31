use super::{
    corrupt, read_entry, validate_source_row, AgentLogEntry, Head, Result, SandboxStoreError,
    MAX_BYTES, MAX_ENTRIES,
};
use crate::agent_log_reader_rules::{charge_segment_row, permits_segment_scan};
use crate::agent_log_segments::digest;
use mongodb::bson::{Binary, Document, RawDocumentBuf};
use std::future::Future;
use std::ops::RangeInclusive;

pub mod rules;

/// The cursor and read observation of one original bounded scan.
pub trait SegmentRows {
    fn next(&mut self) -> impl Future<Output = Result<Option<RawDocumentBuf>>> + Send;
    fn complete(&mut self);
}

// formal: core — Use the original proof position and BSON bytes in the leaf digest. | BSON and SHA-256 | Compare the digest of the original bytes at that offset with check_leaf_bytes. | agent_log_segments::reads::scan::rules::leaf_offset
pub(super) fn check_original_leaf(
    head: &Head,
    position: i64,
    raw: &RawDocumentBuf,
    leaves: &Binary,
    first: i64,
) -> Result<()> {
    let actual = digest::leaf(&head.agent_id, &head.incarnation, position, raw.as_bytes());
    // A validated Head or Seal keeps these coordinates in the safe integer range.
    // Preserve the original arithmetic on a direct caller's invalid coordinates.
    let offset = rules::leaf_offset(position, first).unwrap_or_else(|| position - first);
    digest::check_leaf(leaves, offset, &actual)?;
    Ok(())
}

// formal: core — Enforce exact source custody, byte limits and leaf evidence before visiting the decoded row. | raw BSON and async cursor | Check the range, each position, size and leaf before the visit, and require scan_complete at the end. | agent_log_segments::reads::source::check_source_row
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
    if !permits_segment_scan(start, end, MAX_ENTRIES) {
        return Err(corrupt().into());
    }
    let mut expected = start;
    let mut bytes = 0_i64;
    while let Some(raw) = rows.next().await? {
        let entry = read_entry(&Document::try_from(&raw).map_err(|_| corrupt())?)?;
        validate_source_row(head, &entry, expected, end)?;
        let size = i64::try_from(raw.as_bytes().len()).map_err(|_| corrupt())?;
        bytes = charge_segment_row(bytes, size, MAX_BYTES).ok_or_else(corrupt)?;
        if let Some((leaves, first)) = proof {
            check_original_leaf(head, expected, &raw, leaves, first)?;
        }
        visit(entry)?;
        expected = rules::next_position(expected).unwrap_or_else(|| expected + 1);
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
