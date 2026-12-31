//! BSON envelope helpers shared by the Agent-log readers and writers.

use layer2_core::ids::AgentId;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{AgentLogEntry, AgentLogKind, TypedFailure};
use mongodb::bson::{self, doc, Bson, Document};
use serde::Deserialize;

use cma_kit_mongo::{read_record, record_bson, signed};

use crate::DOCUMENT_SCHEMA_VERSION;

pub mod key;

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

// formal: open — Extend the stored turn coordinates. | The turn projection and successor decisions need rules.
pub fn turn_log_document(
    entry: &AgentLogEntry,
    active_turn: &mut Option<u64>,
) -> Result<Document, SandboxStoreError> {
    let mut row = log_document(entry)?;
    if let AgentLogKind::TurnStarted { turn_sequence, .. } = entry.kind {
        if turn_sequence != entry.seq {
            return Err(SandboxStoreError::SequenceConflict);
        }
        *active_turn = Some(turn_sequence);
    }
    if let Some(turn) = *active_turn {
        let ordinal = entry
            .seq
            .checked_sub(turn)
            .and_then(|offset| offset.checked_add(1))
            .ok_or(SandboxStoreError::SequenceConflict)?;
        row.insert("turn_id", turn.to_string());
        row.insert(
            "seq_no",
            signed(ordinal, "turn log sequence").map_err(SandboxStoreError::Corrupt)?,
        );
    }
    match &entry.kind {
        AgentLogKind::TurnCompleted { .. }
        | AgentLogKind::TurnFailed { .. }
        | AgentLogKind::TurnInterrupted { .. }
        | AgentLogKind::Stopped { .. }
        | AgentLogKind::Deleted => *active_turn = None,
        _ => {}
    }
    Ok(row)
}

// formal: open — Read the original BSON envelope and turn coordinates. | Indexed identity and exact ordinal checks need rules.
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
    let ordinal = match document.get("seq_no") {
        Some(Bson::Int32(value)) => Some(i64::from(*value)),
        Some(Bson::Int64(value)) => Some(*value),
        None | Some(Bson::Null) => None,
        _ => return Err(SandboxStoreError::SequenceConflict),
    };
    if let Some(ordinal) = ordinal {
        let turn = document.get_str("turn_id").ok().and_then(|value| {
            let turn = value.parse::<u64>().ok()?;
            (turn > 0 && turn.to_string() == value).then_some(turn)
        });
        if ordinal < 1
            || turn.and_then(|turn| turn.checked_add(ordinal as u64 - 1)) != Some(entry.seq)
        {
            return Err(SandboxStoreError::SequenceConflict);
        }
        match entry.kind {
            AgentLogKind::TurnStarted { turn_sequence, .. } => {
                if ordinal != 1 || Some(turn_sequence) != turn {
                    return Err(SandboxStoreError::SequenceConflict);
                }
            }
            _ if ordinal == 1 => return Err(SandboxStoreError::SequenceConflict),
            AgentLogKind::TurnCompleted { turn_sequence }
            | AgentLogKind::TurnFailed { turn_sequence, .. }
            | AgentLogKind::TurnInterrupted { turn_sequence }
                if Some(turn_sequence) != turn =>
            {
                return Err(SandboxStoreError::SequenceConflict);
            }
            _ => {}
        }
    }
    Ok(entry)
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

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum StoredAction {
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
    // formal: open — Recognize the initial preparation steps. | The exact historical tags need a rule.
    fn is_initial_preparation(&self) -> bool {
        matches!(
            self,
            Self::WaitForWorkspace
                | Self::AddWorktree
                | Self::MaterializeHome
                | Self::InstallSkill
                | Self::OpenConversation
                | Self::PublishReady
        )
    }
}

// formal: open — Retain the original historical event and stage. | The historical event and failure projections need rules.
fn read_historical_entry(document: &Document) -> Result<Option<AgentLogEntry>, SandboxStoreError> {
    let tag = document
        .get_document("record")
        .and_then(|record| record.get_document("kind"))
        .and_then(|kind| kind.get_str("type"));
    if !matches!(tag, Ok("work_step_completed" | "work_step_failed")) {
        return Ok(None);
    }
    let stored: StoredAgentLogEntry =
        read_record(document, DOCUMENT_SCHEMA_VERSION).map_err(SandboxStoreError::Corrupt)?;
    let kind = bson::deserialize_from_document(stored.kind.clone())
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let preparation_failure = match kind {
        HistoricalEvent::WorkStepFailed { step, failure } if step.is_initial_preparation() => {
            // The canonical stage keeps the persisted spelling of these six actions.
            let stored_stage = stored.kind.get("step").cloned().ok_or_else(|| {
                SandboxStoreError::Corrupt("retained preparation failure has no action".into())
            })?;
            let stage = bson::deserialize_from_bson(stored_stage)
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            Some((stage, failure))
        }
        _ => None,
    };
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

#[cfg(test)]
mod stored_format_pins_tests;

#[cfg(test)]
mod tests {
    use super::*;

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
