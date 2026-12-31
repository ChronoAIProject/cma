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

// formal: core — Visit the requested page and accept a fully read tail only with its exact byte count. | Async read port and BSON | Resolve the page, then read the seals, the predecessor and the tail in this order. Each step names its own rule. | agent_log_segments::reads::routing::rules::active_byte_count_matches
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
    let (after, end) = requested_page(&range, head)?;
    // A retained head can outlive source writes in the same transaction.
    if !source_keys_proved {
        reader.prove_source_keys().await?;
    }
    let Some(next) = visit_seals(reader, head, after, end, &mut visit).await? else {
        return Ok(());
    };
    prove_predecessor(reader, head).await?;
    let mut selected = |entry| visit_requested(after, end, entry, &mut visit);
    let Some(bytes) = scan_active(reader, head, next, end, active_proof, &mut selected).await?
    else {
        return Ok(());
    };
    if !active_byte_count_matches(bytes, head.active_bytes) {
        return Err(corrupt().into());
    }
    Ok(())
}

// formal: core — Resolve the requested page against the captured Head. | Caller-supplied range | Report an overflow as corrupt and a page outside the log as a sequence conflict. | agent_log_segments::reads::range::segment_page
fn requested_page(range: &LogRange, head: &Head) -> Result<(i64, i64)> {
    match range::segment_page(
        range.after,
        range.through,
        range.limit,
        head.last_seq,
        MAX_SEQUENCE,
    ) {
        range::SegmentPage::Overflow => Err(corrupt().into()),
        range::SegmentPage::Conflict => Err(SandboxStoreError::SequenceConflict.into()),
        range::SegmentPage::Read { after, end } => Ok((after, end)),
    }
}

// formal: core — Visit the sealed part of the page in order. | Async read port | Return the first active position, or nothing when the page ends inside the seals. | agent_log_segments::reads::routing::rules::page_side
async fn visit_seals<R, F>(
    reader: &mut R,
    head: &Head,
    after: i64,
    end: i64,
    visit: &mut F,
) -> Result<Option<i64>>
where
    R: RangeReads,
    F: FnMut(AgentLogEntry) -> std::result::Result<(), SandboxStoreError> + Send,
{
    let mut next = scan::advance(after);
    loop {
        match page_side(after, end, next, head.active_start_seq) {
            PageSide::Complete => return Ok(None),
            PageSide::Active => return Ok(Some(next)),
            PageSide::Sealed(position) => {
                next = scan::advance(visit_seal(reader, position, end, visit).await?);
            }
        }
    }
}

// formal: core — Visit one seal up to its own end or the end of the page. | Async read port | Read the containing seal, scan it with its own leaves and return the last visited position. | agent_log_segments::reads::routing::rules::sealed_scan_end
async fn visit_seal<R, F>(reader: &mut R, position: i64, end: i64, visit: &mut F) -> Result<i64>
where
    R: RangeReads,
    F: FnMut(AgentLogEntry) -> std::result::Result<(), SandboxStoreError> + Send,
{
    let seal = reader.containing_seal(position).await?;
    let stop = sealed_scan_end(end, seal.end_seq);
    reader
        .scan(
            position..=stop,
            Some((&seal.leaf_digests, seal.start_seq)),
            visit,
        )
        .await?;
    Ok(stop)
}

// formal: core — Check the seal directly before the active segment, if there is one. | Async read port | Pass the preceding ordinal to the reader. | agent_log_segments::active_proof::prepare::rules::preceding_ordinal
async fn prove_predecessor<R: RangeReads>(reader: &mut R, head: &Head) -> Result<()> {
    if let Some(ordinal) = preceding_ordinal(head.active_ordinal) {
        reader.check_predecessor(ordinal).await?;
    }
    Ok(())
}

// formal: core — Visit an active row only inside the requested page. | Caller-supplied visitor | Skip a row that was read only as evidence. | agent_log_reader_rules::requested_row
fn visit_requested<F>(
    after: i64,
    end: i64,
    entry: AgentLogEntry,
    visit: &mut F,
) -> std::result::Result<(), SandboxStoreError>
where
    F: FnMut(AgentLogEntry) -> std::result::Result<(), SandboxStoreError> + Send,
{
    if requested_row(after as u64, end as u64, entry.seq) {
        visit(entry)?;
    }
    Ok(())
}

// formal: core — Read the active part of the page as its proof allows. | Async read port | Return the byte count of a full tail, or nothing when a proof already covers the rows. | agent_log_segments::reads::routing::rules::active_scan
async fn scan_active<R, F>(
    reader: &mut R,
    head: &Head,
    next: i64,
    end: i64,
    active_proof: Option<&Binary>,
    selected: &mut F,
) -> Result<Option<i64>>
where
    R: RangeReads,
    F: FnMut(AgentLogEntry) -> std::result::Result<(), SandboxStoreError> + Send,
{
    match active_scan(
        next,
        end,
        head.active_start_seq,
        head.last_seq,
        head.active_count,
        active_proof,
    ) {
        ActiveScan::Skip => Ok(None),
        ActiveScan::Witness {
            position,
            proof_start,
            proof,
        } => {
            if !reader.prefetched_tail_matches(proof) {
                reader
                    .scan(position..=position, Some((proof, proof_start)), selected)
                    .await?;
            }
            Ok(None)
        }
        ActiveScan::ProvedPage {
            start,
            end,
            proof_start,
            proof,
        } => {
            reader
                .scan(start..=end, Some((proof, proof_start)), selected)
                .await?;
            Ok(None)
        }
        ActiveScan::Full { start, end } => {
            Ok(Some(reader.scan(start..=end, None, selected).await?))
        }
        ActiveScan::Empty => Ok(Some(0)),
    }
}
