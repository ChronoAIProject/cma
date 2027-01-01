use cma_core_store::{
    agent_log_codec::log_document,
    agent_log_segments::{
        capture_legacy::{
            preview_rules::{preview_route, reply_turn, PreviewRoute, ReplyEvidence},
            preview_suffix, preview_with_reader, LegacyPreviewRows, SuffixRows,
        },
        TransactionLogError,
    },
};
use layer2_core::sandbox::{
    store::SandboxStoreError, Agent, AgentLogEntry, AgentLogKind, AgentReplyPreview,
};
use mongodb::bson::{Document, RawDocumentBuf};
use std::collections::VecDeque;

const TIME: &str = "2026-09-05T00:30:01Z";

#[derive(Debug, PartialEq)]
enum Read {
    Creation(String),
    Offset(String, u64),
    Preceding(String, Option<i64>),
    Check,
}

struct Reader {
    rows: VecDeque<RawDocumentBuf>,
    calls: Vec<Read>,
}

impl LegacyPreviewRows for Reader {
    async fn row_at(
        &mut self,
        agent: &str,
        offset: u64,
    ) -> Result<Option<RawDocumentBuf>, TransactionLogError> {
        self.calls.push(Read::Offset(agent.into(), offset));
        Ok(self.rows.pop_front())
    }

    fn check(&mut self) -> Result<(), TransactionLogError> {
        self.calls.push(Read::Check);
        Ok(())
    }
}

impl SuffixRows for Reader {
    async fn creation(&mut self, agent: &Agent) -> Result<Document, TransactionLogError> {
        self.calls.push(Read::Creation(agent.id.to_string()));
        Ok(creation(agent))
    }

    async fn preceding(
        &mut self,
        agent: &str,
        before: Option<i64>,
    ) -> Result<RawDocumentBuf, TransactionLogError> {
        self.calls.push(Read::Preceding(agent.into(), before));
        self.rows
            .pop_front()
            .ok_or_else(|| SandboxStoreError::SequenceConflict.into())
    }

    fn check(&mut self) -> Result<(), TransactionLogError> {
        self.calls.push(Read::Check);
        Ok(())
    }
}

fn document(agent: &Agent, seq: u64, kind: AgentLogKind) -> Document {
    log_document(&AgentLogEntry {
        agent_id: agent.id.clone(),
        seq,
        appended_at: TIME.into(),
        kind,
    })
    .unwrap()
}

fn creation(agent: &Agent) -> Document {
    document(
        agent,
        1,
        AgentLogKind::Created {
            workspace_id: agent.workspace_id.clone(),
            worktree_id: agent.creation_worktree_id().clone(),
        },
    )
}

fn raw(agent: &Agent, seq: u64, kind: AgentLogKind) -> RawDocumentBuf {
    RawDocumentBuf::try_from(document(agent, seq, kind)).unwrap()
}

#[tokio::test]
async fn complete_preview_reads_until_the_exact_absence_witness() {
    assert!(matches!(
        preview_route(128, 128, 3, 5),
        PreviewRoute::Complete
    ));
    assert!(matches!(
        preview_route(129, 128, 3, 5),
        PreviewRoute::Suffix(Some(2))
    ));
    let mut agent = super::retained_decisions::agent();
    agent.conversation.last_seq = 1;
    agent.conversation.runtime_generation = None;
    let creation = RawDocumentBuf::try_from(creation(&agent)).unwrap();
    let mut reader = Reader {
        rows: [creation.clone()].into(),
        calls: Vec::new(),
    };
    let none = preview_with_reader(&mut reader, &agent).await.unwrap();
    assert_eq!(
        none,
        AgentReplyPreview::None {
            source_through_seq: 1
        }
    );
    assert_eq!(
        std::mem::take(&mut reader.calls),
        [
            Read::Offset("agt_fixture".into(), 0),
            Read::Offset("agt_fixture".into(), 1),
            Read::Check,
        ]
    );
    assert!(matches!(
        preview_with_reader(&mut reader, &agent).await,
        Err(TransactionLogError::Domain(
            SandboxStoreError::SequenceConflict
        ))
    ));
    assert_eq!(
        std::mem::take(&mut reader.calls),
        [Read::Offset("agt_fixture".into(), 0)]
    );
    reader.rows = [creation.clone(), creation].into();
    assert!(matches!(
        preview_with_reader(&mut reader, &agent).await,
        Err(TransactionLogError::Domain(
            SandboxStoreError::SequenceConflict
        ))
    ));
    assert_eq!(
        reader.calls,
        [
            Read::Offset("agt_fixture".into(), 0),
            Read::Offset("agt_fixture".into(), 1)
        ]
    );
}

#[tokio::test]
async fn suffix_keeps_the_exact_latest_reply_and_reads_the_idle_boundary() {
    let mut agent = super::retained_decisions::agent();
    agent.conversation.last_seq = 132;
    agent.conversation.conversation_id = Some("conversation".into());
    agent.conversation.runtime_generation = Some(4);
    let terminal = raw(
        &agent,
        132,
        AgentLogKind::TurnCompleted { turn_sequence: 128 },
    );
    let message = raw(
        &agent,
        131,
        AgentLogKind::AgentMessage {
            content: " original   reply ".into(),
        },
    );
    let earlier = raw(
        &agent,
        130,
        AgentLogKind::AgentMessage {
            content: "earlier".into(),
        },
    );
    let owner = raw(
        &agent,
        129,
        AgentLogKind::OwnerMessage {
            content: "original input".into(),
        },
    );
    let start = raw(
        &agent,
        128,
        AgentLogKind::TurnStarted {
            turn_sequence: 128,
            origin_key: None,
            model: None,
        },
    );
    let boundary = raw(
        &agent,
        127,
        AgentLogKind::TurnCompleted { turn_sequence: 125 },
    );
    let mut reader = Reader {
        rows: [
            terminal.clone(),
            message.clone(),
            earlier,
            owner,
            start,
            boundary,
        ]
        .into(),
        calls: Vec::new(),
    };
    let result = preview_suffix(&mut reader, &agent, 0).await.unwrap();
    let AgentReplyPreview::Ready {
        source_through_seq,
        reply,
    } = result
    else {
        panic!("the original reply must be ready after the idle boundary");
    };
    assert_eq!(source_through_seq, 132);
    assert_eq!((reply.message_sequence, reply.turn_sequence), (131, 128));
    assert_eq!(reply.text, "original reply");
    assert_eq!(reply.appended_at, TIME);
    assert!(!reply.truncated);
    assert_eq!(
        std::mem::take(&mut reader.calls),
        [
            Read::Creation("agt_fixture".into()),
            Read::Preceding("agt_fixture".into(), None),
            Read::Preceding("agt_fixture".into(), Some(132)),
            Read::Preceding("agt_fixture".into(), Some(131)),
            Read::Preceding("agt_fixture".into(), Some(130)),
            Read::Preceding("agt_fixture".into(), Some(129)),
            Read::Preceding("agt_fixture".into(), Some(128)),
            Read::Check,
        ]
    );
    reader.rows = [terminal.clone()].into();
    assert_eq!(
        preview_suffix(&mut reader, &agent, 126).await.unwrap(),
        AgentReplyPreview::Unavailable
    );
    assert_eq!(
        std::mem::take(&mut reader.calls),
        [
            Read::Creation("agt_fixture".into()),
            Read::Preceding("agt_fixture".into(), None),
        ]
    );
    let mut misindexed = Document::try_from(&message).unwrap();
    misindexed.insert("turn_id", "129");
    misindexed.insert("seq_no", 3_i64);
    reader.rows = [
        terminal.clone(),
        RawDocumentBuf::try_from(misindexed).unwrap(),
    ]
    .into();
    assert!(matches!(
        preview_suffix(&mut reader, &agent, 0).await,
        Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(_)))
    ));
    assert_eq!(
        std::mem::take(&mut reader.calls),
        [
            Read::Creation("agt_fixture".into()),
            Read::Preceding("agt_fixture".into(), None),
            Read::Preceding("agt_fixture".into(), Some(132)),
        ]
    );
    reader.rows = [terminal.clone(), terminal].into();
    assert!(matches!(
        preview_suffix(&mut reader, &agent, 0).await,
        Err(TransactionLogError::Domain(
            SandboxStoreError::SequenceConflict
        ))
    ));
    assert_eq!(
        reader.calls,
        [
            Read::Creation("agt_fixture".into()),
            Read::Preceding("agt_fixture".into(), None),
            Read::Preceding("agt_fixture".into(), Some(132)),
        ]
    );
    assert_eq!(
        reply_turn(
            &[
                ReplyEvidence {
                    sequence: 7,
                    turn: 4
                },
                ReplyEvidence {
                    sequence: 7,
                    turn: 5
                }
            ],
            7
        ),
        Some((0, 4))
    );
}
