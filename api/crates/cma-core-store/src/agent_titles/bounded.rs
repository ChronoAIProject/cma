//! The exact first task turn may fit in a fixed, already-proven prefix.
use super::rules::{title_prefix_allowed, title_prefix_bytes, title_prefix_complete};
use super::*;

const PREFIX_ENTRIES: u32 = 200;
const PREFIX_BYTES: usize = 4 * 1024 * 1024;

pub(super) mod indexed;

/// None requests the existing complete fold; it never means that no title is
/// eligible. In particular, setup and long first turns cannot be truncated or
/// replaced with a later turn. This reader does not prepare or repair metadata.
// formal: core — Read the exact first rows of an unchanged and proved log within the byte limit. Otherwise leave the decision to the complete reader. | MongoDB driver, Layer 2 Agent and log entry | Read the Agent and the rows in the same session and pass each fact to its rule. | agent_titles::rules::title_prefix_allowed
pub(super) async fn read(
    port: &impl TitleReadPort,
    expected: &Agent,
    session: &mut ClientSession,
) -> Result<Option<AgentTitleTranscript>, AgentTitleStoreError> {
    if !title_prefix_allowed(
        port.bounded_title_reads(),
        || port.bounded_log_enabled(&expected.id),
        expected.conversation.last_seq,
        PREFIX_ENTRIES,
    ) {
        return Ok(None);
    }
    let (agent, integrity_proved) = port
        .read_proven_agent(&expected.id, session)
        .await
        .map_err(map_store_error)?
        .ok_or(AgentTitleStoreError::NotFound)?;
    match title_read(
        expected,
        &agent,
        Some(integrity_proved),
        |stored, expected| stored == expected,
    ) {
        TitleRead::Changed => return Err(AgentTitleStoreError::SequenceConflict),
        TitleRead::ReadComplete => return Ok(None),
        TitleRead::Read => {}
    }

    let log = port.agent_log();
    let mut read = port.observe_read(log.name());
    let mut cursor = log
        .find(doc! {
            "agent_id": agent.id.as_str(),
            "seq": { "$gte": 1_i64, "$lte": i64::from(PREFIX_ENTRIES) },
        })
        .sort(doc! { "seq": 1 })
        .limit(i64::from(PREFIX_ENTRIES))
        .batch_size(PREFIX_ENTRIES)
        .read_concern(ReadConcern::snapshot())
        .session(&mut *session)
        .await
        .map_err(unavailable)?;
    let mut entries = Vec::new();
    let mut bytes = 0_usize;
    while let Some(row) = read.next(&mut cursor, session).await.map_err(unavailable)? {
        let row_bytes = cursor.current().as_bytes().len();
        let Some(total) = title_prefix_bytes(bytes, row_bytes, PREFIX_BYTES) else {
            // The complete validator still owns the legacy physical limit.
            // Do not turn this optimization's byte budget into a new refusal.
            read.complete();
            return Ok(None);
        };
        bytes = total;
        let entry = port.read_entry(&row).map_err(map_store_error)?;
        match log_row(&agent, &entry, Some(entries.len() as u64)) {
            TitleRow::Keep => {}
            TitleRow::OutOfSequence => return Err(AgentTitleStoreError::SequenceConflict),
            TitleRow::ForeignLineage => return Err(AgentTitleStoreError::Corrupt),
        }
        entries.push(entry);
    }
    if !title_prefix_complete(entries.len(), PREFIX_ENTRIES) {
        return Err(AgentTitleStoreError::SequenceConflict);
    }
    read.complete();
    // This unchanged domain fold returns as soon as the first task turn is
    // complete. A positive prefix result is therefore identical to a full fold.
    Ok(AgentTitleTranscript::from_agent_log(&agent, &entries))
}
