//! Trusted transcript projection reads for the legacy Agent-log format.
use crate::agent_log_segments::log_store::AgentLogs;
use crate::{
    agent_log_codec::read_entry,
    agent_log_reads::snapshot_session,
    agent_log_segment_reads::{selected, transcript_format},
    agent_log_segments::read_observation::{ReadObservation, ReadPort},
    agent_log_storage::legacy_proof::{read::read_proven_agent, rules::agent_unchanged},
};
use cma_kit_mongo::signed;
use layer2_core::sandbox::{
    store::SandboxStoreError, Agent, AgentLogEntry, AgentLogKind, AgentOperationDelivery,
    AgentOperationKind,
};
use mongodb::{
    bson::{deserialize_from_slice, doc, Document, RawDocumentBuf},
    options::ReadConcern,
};

#[doc(hidden)]
pub mod rules;

use rules::{
    falls_back, is_transcript_kind, transcript_opens, transcript_row, RowRefusal, TranscriptRow,
};

// formal: core — Return the authorized transcript rows of a trusted log, or leave them to the complete reader. | BSON and MongoDB driver | Check the authorized prefix before the format's own reader, and stop at the first row that cannot belong to it. | agent_log_transcript::rules::transcript_row
pub async fn read_transcript_log<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    expected: &Agent,
) -> Result<Option<Vec<AgentLogEntry>>, SandboxStoreError> {
    let mut session = snapshot_session(store).await?;
    // The public segmented transcript uses indexed source pages before
    // this legacy adapter. Retain only its fixed compatibility budget here.
    let (current, segmented) = transcript_format(store, expected, &mut session).await?;
    if segmented {
        // This compatibility port may race a format migration. Only its
        // original exact source can select the segmented fallback.
        if !agent_unchanged(&current, expected, <Agent as PartialEq>::eq) {
            return Err(SandboxStoreError::SequenceConflict);
        }
        let entries = selected(store, expected, &mut session, is_transcript_entry).await;
        return selected_transcript(expected, entries);
    }

    let Some((agent, prefix_proved)) = read_proven_agent(store, &expected.id, &mut session).await?
    else {
        return Err(SandboxStoreError::NotFound);
    };
    if !prefix_proved {
        return Ok(None);
    }

    let through = signed(expected.conversation.last_seq, "transcript high-water mark")
        .map_err(SandboxStoreError::Corrupt)?;
    let mut read = P::find(store.agent_log.name());
    let mut cursor = store
        .agent_log
        .clone_with_type::<RawDocumentBuf>()
        .find(doc! {
            "agent_id": agent.id.as_str(),
            "seq": { "$lte": through },
            "$or": [
                { "record.kind.type": { "$in": transcript_log_types() } },
                {
                    "record.kind.type": "operation_delivery_changed",
                    "record.kind.operation": "steer",
                    "record.kind.state": "dispatch_fenced",
                },
            ],
        })
        .sort(doc! { "seq": 1 })
        .batch_size(200)
        .read_concern(ReadConcern::snapshot())
        .session(&mut session)
        .await
        .map_err(unavailable)?;
    let mut entries: Vec<AgentLogEntry> = Vec::new();
    while let Some(raw) = read
        .next_in_session(&mut cursor, &mut session)
        .await
        .map_err(unavailable)?
    {
        let document: Document =
            deserialize_from_slice(raw.as_bytes()).map_err(|error| unavailable(error.into()))?;
        let entry = match read_entry(&document) {
            Ok(entry) => entry,
            Err(error) if falls_back(row_refusal(&error), false) => {
                read.complete();
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        if !transcript_row(
            agent.id.as_str(),
            entry.agent_id.as_str(),
            entry.seq,
            entries.last().map(|previous| previous.seq),
            expected.conversation.last_seq,
            row_kind(&entry.kind),
        ) {
            read.complete();
            return Ok(None);
        }
        entries.push(entry);
    }
    read.complete();
    Ok(validate_selected(expected, entries))
}

// formal: core — Use the selected rows of a segmented log, or fall back for damage and a full read. | Layer 2 store error | Every other error is returned unchanged. | agent_log_transcript::rules::falls_back
#[doc(hidden)]
pub fn selected_transcript(
    expected: &Agent,
    entries: Result<Option<Vec<AgentLogEntry>>, SandboxStoreError>,
) -> Result<Option<Vec<AgentLogEntry>>, SandboxStoreError> {
    match entries {
        Ok(Some(entries)) => Ok(validate_selected(expected, entries)),
        Ok(None) => Ok(None),
        Err(error) if falls_back(row_refusal(&error), true) => Ok(None),
        Err(error) => Err(error),
    }
}

// formal: no decision — Report a driver error as unavailable.
fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

// formal: blocked — Name one refusal for the fallback rule. | Layer 2 store error | Decided by rules::falls_back from this view. | agent_log_legacy_transcript::the_transcript_rules_see_every_event_and_refusal_as_its_own_kind
#[doc(hidden)]
pub fn row_refusal(error: &SandboxStoreError) -> RowRefusal {
    match error {
        SandboxStoreError::Corrupt(_) => RowRefusal::Corrupt,
        SandboxStoreError::SequenceConflict => RowRefusal::Conflict,
        SandboxStoreError::AgentLogCapacityExceeded => RowRefusal::Exceeded,
        _ => RowRefusal::Other,
    }
}

// formal: core — Accept the rows only with the creation first and the opening of a conversation. | Layer 2 events | Search the opening only for an Agent with a conversation. | agent_log_transcript::rules::transcript_opens
#[doc(hidden)]
pub fn validate_selected(agent: &Agent, entries: Vec<AgentLogEntry>) -> Option<Vec<AgentLogEntry>> {
    let first = entries
        .first()
        .map(|entry| (entry.seq, row_kind(&entry.kind)));
    if !transcript_opens(first, agent.conversation.conversation_id.is_some(), || {
        entries
            .iter()
            .any(|entry| row_kind(&entry.kind) == TranscriptRow::Opened)
    }) {
        return None;
    }
    Some(entries)
}

// formal: no decision — List the stored names of the transcript events.
fn transcript_log_types() -> Vec<&'static str> {
    vec![
        "created",
        "conversation_opened",
        "runtime_generation_retired",
        "turn_started",
        "turn_metadata_set",
        "owner_message",
        "agent_message",
        "turn_completed",
        "turn_failed",
        "turn_interrupted",
        "conversation_gap",
    ]
}

// formal: core — Keep an event only when a transcript is built from it. | Layer 2 event type | Name the event with row_kind. | agent_log_transcript::rules::is_transcript_kind
#[doc(hidden)]
pub fn is_transcript_entry(kind: &AgentLogKind) -> bool {
    is_transcript_kind(row_kind(kind))
}

// formal: blocked — Name one stored event for the transcript rules. | Layer 2 event type | Decided by rules::transcript_row, rules::transcript_opens and rules::is_transcript_kind from this view. | agent_log_legacy_transcript::the_transcript_rules_see_every_event_and_refusal_as_its_own_kind
#[doc(hidden)]
pub fn row_kind(kind: &AgentLogKind) -> TranscriptRow {
    match kind {
        AgentLogKind::Created { .. } => TranscriptRow::Created,
        AgentLogKind::ConversationOpened { .. } => TranscriptRow::Opened,
        AgentLogKind::RuntimeGenerationRetired { .. }
        | AgentLogKind::TurnStarted { .. }
        | AgentLogKind::TurnMetadataSet { .. }
        | AgentLogKind::OwnerMessage { .. }
        | AgentLogKind::AgentMessage { .. }
        | AgentLogKind::TurnCompleted { .. }
        | AgentLogKind::TurnFailed { .. }
        | AgentLogKind::TurnInterrupted { .. }
        | AgentLogKind::ConversationGap { .. }
        | AgentLogKind::OperationDeliveryChanged {
            operation: AgentOperationKind::Steer,
            state: AgentOperationDelivery::DispatchFenced,
            ..
        } => TranscriptRow::Content,
        _ => TranscriptRow::Other,
    }
}
