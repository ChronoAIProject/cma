//! BSON envelope helpers shared by the Agent-log readers and writers.

use layer2_core::ids::AgentId;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{AgentLogEntry, AgentLogKind, AgentPreparationStage, TypedFailure};
use mongodb::bson::{self, doc, Bson, Document};
use serde::Deserialize;

use cma_kit_mongo::{read_record, record_bson, signed};

use crate::retained_agent_reads::{
    observed_historical_log_tag, observed_turn_coordinates, RetainedRecordRead,
};
use crate::stored_value::{document as stored_document, text, StoredNull, StoredValue};
use crate::DOCUMENT_SCHEMA_VERSION;

pub mod historical;
pub mod key;
pub mod turn;

// formal: core — Render the exact Agent log key from the original Agent ID and sequence. | layer2_core AgentId | Pass the original text ID and sequence to the proved key encoder. | agent_log_codec::key::agent_log_key
pub fn log_id(id: &AgentId, seq: u64) -> String {
    key::agent_log_key(id.as_str(), seq)
}

// formal: core — Encode the original ordered Agent log envelope. | BSON and layer2_core AgentLogEntry | Use the proved key and signed conversion and preserve the original record and BSON field order. | agent_log_codec::key::agent_log_key
pub fn log_document(entry: &AgentLogEntry) -> Result<Document, SandboxStoreError> {
    Ok(doc! {
        "_id": log_id(&entry.agent_id, entry.seq),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "agent_id": entry.agent_id.as_str(),
        "seq": signed(entry.seq, "agent log sequence").map_err(SandboxStoreError::Corrupt)?,
        "record": record_bson(entry).map_err(SandboxStoreError::Corrupt)?,
    })
}

// formal: core — Write the planned turn coordinates and apply the cursor after BSON encoding. | BSON and layer2_core AgentLogEntry | Only an indexed event carries coordinates and moves the cursor. | agent_log_codec::turn::turn_write
pub fn turn_log_document(
    entry: &AgentLogEntry,
    active_turn: &mut Option<u64>,
) -> Result<Document, SandboxStoreError> {
    let mut row = log_document(entry)?;
    match turn::turn_write(*active_turn, entry.seq, turn_event(&entry.kind)) {
        turn::TurnWrite::Conflict => return Err(SandboxStoreError::SequenceConflict),
        turn::TurnWrite::Legacy => {}
        turn::TurnWrite::Indexed {
            turn,
            ordinal,
            next,
        } => {
            insert_turn_coordinates(&mut row, turn, ordinal)?;
            *active_turn = next;
        }
    }
    Ok(row)
}

// formal: core — Store the canonical text of the turn beside its ordinal. | BSON Document | The ordinal keeps the signed width check of cma_kit_mongo. | agent_log_codec::turn::turn_digits
fn insert_turn_coordinates(
    row: &mut Document,
    turn: u64,
    ordinal: u64,
) -> Result<(), SandboxStoreError> {
    row.insert("turn_id", turn::turn_digits(turn));
    row.insert(
        "seq_no",
        signed(ordinal, "turn log sequence").map_err(SandboxStoreError::Corrupt)?,
    );
    Ok(())
}

// formal: core — Decode the original BSON envelope and require the indexed identity of its record. | BSON and layer2_core AgentLogEntry | The optional turn coordinates are checked afterwards on the same row. | agent_log_codec::key::header_matches
pub fn read_entry(document: &Document) -> Result<AgentLogEntry, SandboxStoreError> {
    let entry = read_historical_entry(document)?.map_or_else(
        || read_record(document, DOCUMENT_SCHEMA_VERSION).map_err(SandboxStoreError::Corrupt),
        Ok,
    )?;
    let seq = signed(entry.seq, "agent log sequence").map_err(SandboxStoreError::Corrupt)?;
    if !key::header_matches(
        entry.agent_id.as_str(),
        seq,
        document.get_str("_id").ok(),
        document.get_str("agent_id").ok(),
        document.get_i64("seq").ok(),
    ) {
        return Err(SandboxStoreError::Corrupt(
            "agent log query fields disagree with its record".into(),
        ));
    }
    require_turn_coordinates(document, seq, &entry.kind)?;
    Ok(entry)
}

// formal: core — Refuse a row whose stored turn coordinates contradict its position or event. | BSON integers | Read the ordinal by its type and the turn as text. | retained_agent_reads::observed_turn_coordinates
fn require_turn_coordinates(
    document: &Document,
    seq: i64,
    kind: &AgentLogKind,
) -> Result<(), SandboxStoreError> {
    if !observed_turn_coordinates(
        seq,
        stored_ordinal(document.get("seq_no")),
        text(document.get("turn_id"), StoredNull::IsMalformed),
        turn_event(kind),
    ) {
        return Err(SandboxStoreError::SequenceConflict);
    }
    Ok(())
}

#[doc(hidden)]
// formal: blocked — Name the stored ordinal by its BSON type. | BSON value type | Decided by stored_turn_read and row_membership from this view. | agent_log_bson_views::a_stored_ordinal_keeps_its_type_and_value
pub fn stored_ordinal(stored: Option<&Bson>) -> turn::StoredOrdinal {
    match stored {
        None => turn::StoredOrdinal::Missing,
        Some(Bson::Null) => turn::StoredOrdinal::Null,
        Some(Bson::Int32(value)) => turn::StoredOrdinal::Int32(*value),
        Some(Bson::Int64(value)) => turn::StoredOrdinal::Int64(*value),
        Some(_) => turn::StoredOrdinal::Other,
    }
}

// formal: core — Apply the turn meaning of the stored event. | layer2_core AgentLogKind | The shared translation names the event first. | agent_log_codec::turn::turn_event
fn turn_event(kind: &AgentLogKind) -> turn::TurnEvent {
    turn::turn_event(log_event(kind))
}

/// Name the stored events that start or end a turn. Every other event is `Other`.
// formal: blocked — Name each stored event kind and keep its own turn. | layer2_core AgentLogKind | The proof cannot read the Layer 2 event type. The test gives every kind its expected name and turn. | agent_log_codec_turn::every_stored_event_kind_keeps_its_own_name_and_turn
pub fn log_event(kind: &AgentLogKind) -> turn::LogEvent {
    use turn::LogEvent;

    match kind {
        AgentLogKind::TurnStarted { turn_sequence, .. } => LogEvent::TurnStarted(*turn_sequence),
        AgentLogKind::TurnCompleted { turn_sequence } => LogEvent::TurnCompleted(*turn_sequence),
        AgentLogKind::TurnFailed { turn_sequence, .. } => LogEvent::TurnFailed(*turn_sequence),
        AgentLogKind::TurnInterrupted { turn_sequence } => {
            LogEvent::TurnInterrupted(*turn_sequence)
        }
        AgentLogKind::Stopped { .. } => LogEvent::Stopped,
        AgentLogKind::Deleted => LogEvent::Deleted,
        _ => LogEvent::Other,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredAgentLogEntry {
    agent_id: AgentId,
    seq: u64,
    appended_at: String,
    kind: Document,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum HistoricalEvent {
    WorkStepCompleted {
        #[serde(rename = "step")]
        _step: StoredAction,
    },
    WorkStepFailed {
        step: StoredAction,
        failure: TypedFailure,
    },
}

/// The stored name of one retained work step.
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StoredAction {
    WaitForWorkspace,
    AddWorktree,
    MaterializeHome,
    InstallSkill,
    OpenConversation,
    PublishReady,
    PublishConnection,
    DispatchFirstMessage,
    FenceInteraction,
    CloseProcess,
    PublishStopped,
    EnsureProcessClosed,
    RemoveHome,
    RemoveWorktree,
    PublishDeleted,
    RestartConversation,
    RestartTeardown,
    None,
}

impl StoredAction {
    // formal: core — A stored action belongs to the first preparation when its step does. | agent_log_codec::historical::historical_preparation_step
    fn is_initial_preparation(&self) -> bool {
        historical::historical_preparation_step(self.step())
    }

    // formal: blocked — Name the same step for every stored action. | BSON Serde action enum | The proof cannot read the stored type. The test decodes every stored name and compares its step before the rule sees it. | agent_log_codec_historical::every_stored_action_names_its_own_step
    pub fn step(&self) -> historical::HistoricalStep {
        use historical::HistoricalStep;

        match self {
            Self::WaitForWorkspace => HistoricalStep::WaitForWorkspace,
            Self::AddWorktree => HistoricalStep::AddWorktree,
            Self::MaterializeHome => HistoricalStep::MaterializeHome,
            Self::InstallSkill => HistoricalStep::InstallSkill,
            Self::OpenConversation => HistoricalStep::OpenConversation,
            Self::PublishReady => HistoricalStep::PublishReady,
            Self::PublishConnection => HistoricalStep::PublishConnection,
            Self::DispatchFirstMessage => HistoricalStep::DispatchFirstMessage,
            Self::FenceInteraction => HistoricalStep::FenceInteraction,
            Self::CloseProcess => HistoricalStep::CloseProcess,
            Self::PublishStopped => HistoricalStep::PublishStopped,
            Self::EnsureProcessClosed => HistoricalStep::EnsureProcessClosed,
            Self::RemoveHome => HistoricalStep::RemoveHome,
            Self::RemoveWorktree => HistoricalStep::RemoveWorktree,
            Self::PublishDeleted => HistoricalStep::PublishDeleted,
            Self::RestartConversation => HistoricalStep::RestartConversation,
            Self::RestartTeardown => HistoricalStep::RestartTeardown,
            Self::None => HistoricalStep::None,
        }
    }
}

// formal: core — Route only a readable historical tag to its decoder. | BSON and layer2_core AgentLogEntry | A missing or current tag keeps the ordinary decoder. A malformed tag returns the original codec diagnostic and cannot be accepted. | retained_agent_reads::observed_historical_log_tag
fn read_historical_entry(document: &Document) -> Result<Option<AgentLogEntry>, SandboxStoreError> {
    let record = stored_document(document.get("record"), StoredNull::IsMalformed);
    let kind = match record {
        StoredValue::Present(record) => {
            stored_document(record.get("kind"), StoredNull::IsMalformed)
        }
        StoredValue::Absent => StoredValue::Absent,
        StoredValue::Malformed => StoredValue::Malformed,
    };
    let tag = match kind {
        StoredValue::Present(kind) => text(kind.get("type"), StoredNull::IsMalformed),
        StoredValue::Absent => StoredValue::Absent,
        StoredValue::Malformed => StoredValue::Malformed,
    };
    match observed_historical_log_tag(tag) {
        RetainedRecordRead::Current => return Ok(None),
        RetainedRecordRead::Malformed => {
            let detail = match read_record::<AgentLogEntry>(document, DOCUMENT_SCHEMA_VERSION) {
                Err(original) => original,
                Ok(_) => "invalid stored Agent log event tag".into(),
            };
            return Err(SandboxStoreError::Corrupt(detail));
        }
        RetainedRecordRead::Historical => {}
    }
    let stored: StoredAgentLogEntry =
        read_record(document, DOCUMENT_SCHEMA_VERSION).map_err(SandboxStoreError::Corrupt)?;
    let kind = bson::deserialize_from_document(stored.kind.clone())
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let preparation_failure = retained_preparation_failure(kind, &stored.kind)?;
    let payload = bson::deserialize_from_document(stored.kind)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    Ok(Some(AgentLogEntry {
        agent_id: stored.agent_id,
        seq: stored.seq,
        appended_at: stored.appended_at,
        kind: AgentLogKind::Historical {
            payload,
            preparation_failure,
        },
    }))
}

// formal: core — Keep the stage and failure of a failed initial preparation step. | BSON and Serde | The stage is decoded from the stored spelling of the same step. | agent_log_codec::historical::historical_preparation_step
fn retained_preparation_failure(
    event: HistoricalEvent,
    stored: &Document,
) -> Result<Option<(AgentPreparationStage, TypedFailure)>, SandboxStoreError> {
    Ok(match event {
        HistoricalEvent::WorkStepFailed { step, failure } if step.is_initial_preparation() => {
            // The canonical stage keeps the persisted spelling of these six actions.
            let stored_stage = stored.get("step").cloned().ok_or_else(|| {
                SandboxStoreError::Corrupt("retained preparation failure has no action".into())
            })?;
            let stage = bson::deserialize_from_bson(stored_stage)
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            Some((stage, failure))
        }
        _ => None,
    })
}

#[cfg(test)]
mod stored_format_pins_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_turn_id_refuses_an_unindexed_row() {
        assert!(matches!(
            require_turn_coordinates(&doc! { "turn_id": 7_i64 }, 7, &AgentLogKind::Deleted),
            Err(SandboxStoreError::SequenceConflict)
        ));
        assert!(require_turn_coordinates(&doc! {}, 7, &AgentLogKind::Deleted).is_ok());
        assert!(require_turn_coordinates(
            &doc! { "seq_no": Bson::Null, "turn_id": "7" },
            7,
            &AgentLogKind::Deleted,
        )
        .is_ok());
    }

    #[test]
    fn malformed_historical_tag_refuses_before_the_ordinary_codec() {
        let malformed_tag = historical_row(doc! { "type": 7_i64 });
        let mut malformed_kind = malformed_tag.clone();
        malformed_kind
            .get_document_mut("record")
            .unwrap()
            .insert("kind", "not a document");
        let mut malformed_record = malformed_tag.clone();
        malformed_record.insert("record", Bson::Null);
        let mut wrong_version = malformed_record.clone();
        wrong_version.insert("document_schema_version", 0_i64);

        for row in [malformed_tag, malformed_kind, malformed_record, wrong_version] {
            let old_error = read_record::<AgentLogEntry>(&row, DOCUMENT_SCHEMA_VERSION).unwrap_err();
            assert_eq!(
                read_historical_entry(&row),
                Err(SandboxStoreError::Corrupt(old_error))
            );
        }
        assert!(read_historical_entry(&historical_row(doc! {}))
            .unwrap()
            .is_none());
        assert!(
            read_historical_entry(&historical_row(doc! { "type": "deleted" }))
                .unwrap()
                .is_none()
        );
    }

    fn historical_row(kind: Document) -> Document {
        let agent_id = AgentId("agt_archived_history".into());
        doc! {
            "_id": log_id(&agent_id, 7),
            "document_schema_version": DOCUMENT_SCHEMA_VERSION,
            "agent_id": agent_id.as_str(),
            "seq": 7_i64,
            "record": {
                "agent_id": agent_id.as_str(),
                "seq": 7_i64,
                "appended_at": "2026-01-01T00:00:00Z",
                "kind": kind,
            },
        }
    }

    #[test]
    fn retained_agent_step_failure_preserves_wire_payload_and_preparation_stage() {
        for (step, is_preparation) in [
            ("wait_for_workspace", true),
            ("add_worktree", true),
            ("materialize_home", true),
            ("install_skill", true),
            ("open_conversation", true),
            ("publish_ready", true),
            ("remove_home", false),
        ] {
            let kind = doc! {
                "type": "work_step_failed",
                "step": step,
                "failure": { "class": "fixture", "detail": "retained failure" },
            };
            let entry = read_entry(&historical_row(kind.clone())).unwrap();
            assert_eq!(entry.seq, 7);
            assert_eq!(
                entry
                    .kind
                    .initial_preparation_failure()
                    .map(|(actual, failure)| {
                        assert_eq!(failure.class, "fixture");
                        assert_eq!(failure.detail, "retained failure");
                        bson::serialize_to_bson(&actual).unwrap()
                    }),
                is_preparation.then(|| Bson::String(step.into())),
            );
            assert_eq!(bson::serialize_to_document(&entry.kind).unwrap(), kind);
        }
    }

    #[test]
    fn retained_agent_step_completion_and_corruption_keep_their_semantics() {
        let kind = doc! { "type": "work_step_completed", "step": "publish_ready" };
        let entry = read_entry(&historical_row(kind.clone())).unwrap();
        assert_eq!(entry.seq, 7);
        assert_eq!(entry.kind.initial_preparation_failure(), None);
        assert_eq!(bson::serialize_to_document(&entry.kind).unwrap(), kind);
        for malformed in [
            doc! { "type": "work_step_completed", "step": "unknown" },
            doc! { "type": "work_step_failed", "step": "remove_home" },
            doc! { "type": "work_step_completed", "step": "add_worktree", "extra": true },
        ] {
            assert!(matches!(
                read_entry(&historical_row(malformed)),
                Err(SandboxStoreError::Corrupt(_)),
            ));
        }
        let mut conflicting = historical_row(kind);
        conflicting.insert("seq", 8_i64);
        assert!(matches!(
            read_entry(&conflicting),
            Err(SandboxStoreError::Corrupt(_)),
        ));
    }

    #[test]
    fn indexed_terminal_must_name_its_turn_and_legacy_rows_stay_readable() {
        let mut row = historical_row(doc! {"type":"turn_completed", "turn_sequence":4_i64});
        assert_eq!(read_entry(&row).unwrap().seq, 7);
        row.insert("turn_id", "5");
        row.insert("seq_no", 3_i64);
        assert_eq!(read_entry(&row), Err(SandboxStoreError::SequenceConflict));
        row.insert("turn_id", "4");
        row.insert("seq_no", 4_i64);
        assert_eq!(read_entry(&row).unwrap().seq, 7);
        row.insert("turn_id", "7");
        row.insert("seq_no", 1_i64);
        assert_eq!(read_entry(&row), Err(SandboxStoreError::SequenceConflict));
    }
}
