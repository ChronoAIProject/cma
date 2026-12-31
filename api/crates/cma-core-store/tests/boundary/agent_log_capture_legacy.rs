use cma_core_store::{
    agent_log_codec::log_document,
    agent_log_segments::{
        capture_legacy::{
            capture_rows,
            rules::{observe_generation, Generation},
            LegacyRows,
        },
        digest, TransactionLogError, MAX_ENTRIES,
    },
};
use layer2_core::sandbox::{store::SandboxStoreError, AgentLogEntry, AgentLogKind};
use mongodb::bson::RawDocumentBuf;
use std::collections::VecDeque;

#[derive(Debug, PartialEq)]
enum Read {
    Next,
    Complete,
}

struct Reader {
    rows: VecDeque<RawDocumentBuf>,
    calls: Vec<Read>,
}

impl LegacyRows for Reader {
    async fn next(&mut self) -> Result<Option<RawDocumentBuf>, TransactionLogError> {
        self.calls.push(Read::Next);
        Ok(self.rows.pop_front())
    }

    fn complete(&mut self) {
        self.calls.push(Read::Complete);
    }
}

#[tokio::test]
async fn legacy_capture_qualifies_complete_original_rows() {
    let mut agent = super::retained_decisions::agent();
    agent.conversation.last_seq = 1;
    agent.conversation.runtime_generation = None;
    let entry = AgentLogEntry {
        agent_id: agent.id.clone(),
        seq: 1,
        appended_at: agent.created_at.clone(),
        kind: AgentLogKind::Created {
            workspace_id: agent.workspace_id.clone(),
            worktree_id: agent.creation_worktree_id().clone(),
        },
    };
    let raw = RawDocumentBuf::try_from(log_document(&entry).unwrap()).unwrap();
    let mut reader = Reader {
        rows: [raw.clone()].into(),
        calls: Vec::new(),
    };
    let captured = capture_rows(&mut reader, &agent).await.unwrap();
    assert_eq!(captured.latest_entry.unwrap().seq, 1);
    assert_eq!(
        captured.active_head.active_bytes,
        raw.as_bytes().len() as i64
    );
    assert_eq!(
        captured.active_leaf_digests,
        digest::leaf(agent.id.as_str(), &captured.incarnation, 1, raw.as_bytes())
    );
    assert_eq!(
        std::mem::take(&mut reader.calls),
        [Read::Next, Read::Next, Read::Complete]
    );
    assert_eq!(observe_generation(4, 2, Generation::Retired(3)), (4, 3));

    reader.rows = [raw].into();
    agent.conversation.last_seq = MAX_ENTRIES as u64 + 1;
    assert!(matches!(
        capture_rows(&mut reader, &agent).await,
        Err(TransactionLogError::Domain(
            SandboxStoreError::AgentLogCapacityExceeded
        ))
    ));
    assert!(reader.calls.is_empty());

    agent.conversation.last_seq = 2;
    assert!(matches!(
        capture_rows(&mut reader, &agent).await,
        Err(TransactionLogError::Domain(
            SandboxStoreError::SequenceConflict
        ))
    ));
    assert_eq!(std::mem::take(&mut reader.calls), [Read::Next, Read::Next]);

    let wrong = AgentLogEntry { seq: 2, ..entry };
    reader.rows = [RawDocumentBuf::try_from(log_document(&wrong).unwrap()).unwrap()].into();
    assert!(matches!(
        capture_rows(&mut reader, &agent).await,
        Err(TransactionLogError::Domain(
            SandboxStoreError::SequenceConflict
        ))
    ));
    assert_eq!(reader.calls, [Read::Next]);
}

#[test]
fn a_returned_row_reports_its_size_and_the_end_reports_none() {
    use cma_core_store::agent_log_segments::capture_legacy::rules::observed_bytes;
    assert_eq!(observed_bytes(Some(&[5, 0, 0, 0, 0])), Some(5));
    assert_eq!(observed_bytes(Some(&[])), Some(0));
    assert_eq!(observed_bytes(None), None);
}

#[test]
fn the_reverse_walk_sees_every_event_as_its_own_kind() {
    use cma_core_store::agent_log_segments::capture_legacy::{
        suffix_event, suffix_rules::SuffixEvent,
    };
    super::agent_log_events::assert_names(
        |kind| match suffix_event(kind) {
            SuffixEvent::Terminal(turn) => format!("terminal {turn}"),
            SuffixEvent::Message => "message".into(),
            SuffixEvent::Start(turn) => format!("start {turn}"),
            SuffixEvent::Opened {
                conversation,
                generation,
            } => format!("opened {conversation} {generation}"),
            SuffixEvent::Lifecycle => "lifecycle".into(),
            SuffixEvent::Created => "created".into(),
            SuffixEvent::Other => "other".into(),
        },
        &[
            ("TurnCompleted", "terminal 13"),
            ("TurnFailed", "terminal 14"),
            ("TurnInterrupted", "terminal 15"),
            ("AgentMessage", "message"),
            ("TurnStarted", "start 11"),
            ("ConversationOpened", "opened conversation 21"),
            ("RuntimeGenerationRetired", "lifecycle"),
            ("Stopped", "lifecycle"),
            ("Deleted", "lifecycle"),
            ("Created", "created"),
        ],
        "other",
    );
}

#[test]
fn a_capture_sees_only_the_opened_and_the_new_generation() {
    use cma_core_store::agent_log_segments::capture_legacy::{generation_event, rules::Generation};
    super::agent_log_events::assert_names(
        |kind| match generation_event(kind) {
            Generation::Opened(generation) => format!("opened {generation}"),
            Generation::Retired(generation) => format!("retired {generation}"),
            Generation::Other => "other".into(),
        },
        &[
            ("ConversationOpened", "opened 21"),
            ("RuntimeGenerationRetired", "retired 23"),
        ],
        "other",
    );
}

#[test]
fn only_an_agent_message_has_reply_text() {
    use cma_core_store::agent_log_segments::capture_legacy::reply_text;
    super::agent_log_events::assert_names(
        |kind| reply_text(kind).unwrap_or("none").into(),
        &[("AgentMessage", "agent")],
        "none",
    );
}

#[test]
fn only_an_agent_message_is_reply_evidence() {
    use cma_core_store::agent_log_segments::capture_legacy::reply_evidence;
    use layer2_core::sandbox::{AgentLogEvidenceChange as Change, AgentTranscriptRole as Role};
    let message = |role| Change::Message {
        sequence: 9,
        turn_sequence: 4,
        role,
    };
    for change in [
        message(Role::Owner),
        message(Role::Agent),
        Change::Turn(Box::new(super::agent_log_transcript_points::facts())),
        Change::Queued {
            sequence: 9,
            consumed_by: Some(4),
        },
        Change::Approval {
            approval_id: "approval".into(),
            request_sequence: Some(9),
            turn_sequence: Some(4),
            epoch: 1,
        },
        Change::Operation {
            operation_sequence: 4,
            sequence: 9,
        },
    ] {
        // A change without an expectation does not compile.
        let expected = match &change {
            Change::Message { role, .. } => match role {
                Role::Agent => Some((9, 4)),
                Role::Owner => None,
            },
            Change::Turn(_)
            | Change::Queued { .. }
            | Change::Approval { .. }
            | Change::Operation { .. } => None,
        };
        let evidence = reply_evidence(change).map(|reply| (reply.sequence, reply.turn));
        assert_eq!(evidence, expected);
    }
}
