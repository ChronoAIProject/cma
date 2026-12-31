use super::{corrupt, range, scan, Head, LogRange, Result, SandboxStoreError, Seal};
use crate::agent_log_reader_rules::requested_row;
use crate::agent_log_segments::{active_proof::prepare::rules::preceding_ordinal, MAX_SEQUENCE};
use layer2_core::sandbox::AgentLogEntry;
use mongodb::bson::Binary;
use std::{future::Future, ops::RangeInclusive};

pub mod rules;

use rules::{
    active_byte_count_matches, active_scan, page_side, sealed_scan_end, ActiveScan, PageSide,
};

pub trait RangeReads {
    fn prove_source_keys(&mut self) -> impl Future<Output = Result<()>> + Send;
    fn containing_seal(&mut self, position: i64) -> impl Future<Output = Result<Seal>> + Send;
    fn check_predecessor(&mut self, ordinal: i64) -> impl Future<Output = Result<()>> + Send;
    fn prefetched_tail_matches(&self, proof: &Binary) -> bool;
    fn scan<F>(
        &mut self,
        range: RangeInclusive<i64>,
        proof: Option<(&Binary, i64)>,
        visit: &mut F,
    ) -> impl Future<Output = Result<i64>> + Send
    where
        F: FnMut(AgentLogEntry) -> std::result::Result<(), SandboxStoreError> + Send;
}

// formal: core — Apply the certified page and tail plans to the original ordered reads. | Async read port and BSON | Take the page from segment_page, each side from page_side and the tail from active_scan, and require the exact byte count. | agent_log_segments::reads::routing::rules::page_side
pub async fn visit_with_reader<R, F>(
    reader: &mut R,
    head: &Head,
    range: LogRange,
    active_proof: Option<&Binary>,
    source_keys_proved: bool,
    mut visit: F,
) -> Result<()>
where
    R: RangeReads,
    F: FnMut(AgentLogEntry) -> std::result::Result<(), SandboxStoreError> + Send,
{
    let (after, end) = match range::segment_page(
        range.after,
        range.through,
        range.limit,
        head.last_seq,
        MAX_SEQUENCE,
    ) {
        range::SegmentPage::Overflow => return Err(corrupt().into()),
        range::SegmentPage::Conflict => return Err(SandboxStoreError::SequenceConflict.into()),
        range::SegmentPage::Read { after, end } => (after, end),
    };
    // A retained head can outlive source writes in the same transaction.
    if !source_keys_proved {
        reader.prove_source_keys().await?;
    }
    let mut next = advance(after);
    loop {
        match page_side(after, end, next, head.active_start_seq) {
            PageSide::Complete => return Ok(()),
            PageSide::Active => break,
            PageSide::Sealed(position) => {
                let seal = reader.containing_seal(position).await?;
                let stop = sealed_scan_end(end, seal.end_seq);
                reader
                    .scan(
                        position..=stop,
                        Some((&seal.leaf_digests, seal.start_seq)),
                        &mut visit,
                    )
                    .await?;
                next = advance(stop);
            }
        }
    }
    if let Some(ordinal) = preceding_ordinal(head.active_ordinal) {
        reader.check_predecessor(ordinal).await?;
    }
    let mut selected = |entry: AgentLogEntry| {
        if requested_row(after as u64, end as u64, entry.seq) {
            visit(entry)?;
        }
        Ok(())
    };
    let bytes = match active_scan(
        next,
        end,
        head.active_start_seq,
        head.last_seq,
        head.active_count,
        active_proof,
    ) {
        ActiveScan::Skip => return Ok(()),
        ActiveScan::Witness {
            position,
            proof_start,
            proof,
        } => {
            if !reader.prefetched_tail_matches(proof) {
                reader
                    .scan(
                        position..=position,
                        Some((proof, proof_start)),
                        &mut selected,
                    )
                    .await?;
            }
            return Ok(());
        }
        ActiveScan::ProvedPage {
            start,
            end,
            proof_start,
            proof,
        } => {
            reader
                .scan(start..=end, Some((proof, proof_start)), &mut selected)
                .await?;
            return Ok(());
        }
        ActiveScan::Full { start, end } => reader.scan(start..=end, None, &mut selected).await?,
        ActiveScan::Empty => 0,
    };
    if !active_byte_count_matches(bytes, head.active_bytes) {
        return Err(corrupt().into());
    }
    Ok(())
}

// formal: core — Advance a validated page coordinate and preserve overflow behavior for invalid direct inputs. | Caller-supplied Head and Seal | Keep the original overflow behavior for a direct caller. | agent_log_segments::reads::scan::rules::next_position
fn advance(position: i64) -> i64 {
    scan::rules::next_position(position).unwrap_or_else(|| position + 1)
}
