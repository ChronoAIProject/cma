use cma_core_store::{
    agent_log_codec::log_document,
    agent_log_segments::{
        digest,
        reads::{
            scan::{consume_rows, SegmentRows},
            verify_tail_witness,
        },
        Head, TransactionLogError, MIGRATION, READER,
    },
};
use layer2_core::{
    ids::AgentId,
    sandbox::{store::SandboxStoreError, AgentLogEntry, AgentLogKind},
};
use mongodb::bson::{Binary, Document, RawDocumentBuf};
use std::{collections::VecDeque, sync::Mutex};

#[derive(Debug, PartialEq)]
enum Step {
    Next,
    Visit(u64),
    Complete,
}

struct Rows<'a> {
    pending: VecDeque<RawDocumentBuf>,
    steps: &'a Mutex<Vec<Step>>,
}

impl SegmentRows for Rows<'_> {
    async fn next(&mut self) -> Result<Option<RawDocumentBuf>, TransactionLogError> {
        self.steps.lock().unwrap().push(Step::Next);
        Ok(self.pending.pop_front())
    }

    fn complete(&mut self) {
        self.steps.lock().unwrap().push(Step::Complete);
    }
}

fn head() -> Head {
    Head {
        agent_id: "agt_fixture".into(),
        format_version: 1,
        incarnation: "a".repeat(64),
        revision: 4,
        active_ordinal: 1,
        active_start_seq: 5,
        last_seq: 6,
        active_count: 2,
        active_bytes: 0,
        previous_seal: None,
        lifetime_count: 6,
        lifetime_bytes: 0,
        projection_format: 1,
        evidence_generation: "generation".into(),
        projection_through: 6,
        migration_id: MIGRATION.into(),
        required_reader: READER.into(),
    }
}

fn source(agent: &str, seq: u64, timestamp: &str) -> RawDocumentBuf {
    let document = log_document(&AgentLogEntry {
        agent_id: AgentId(agent.into()),
        seq,
        appended_at: timestamp.into(),
        kind: AgentLogKind::Deleted,
    })
    .unwrap();
    RawDocumentBuf::try_from(document).unwrap()
}

fn leaves(head: &Head, first: &RawDocumentBuf, last: &RawDocumentBuf) -> Binary {
    let mut bytes = digest::leaf("agt_fixture", &head.incarnation, 5, first.as_bytes()).bytes;
    bytes.extend(digest::leaf("agt_fixture", &head.incarnation, 6, last.as_bytes()).bytes);
    digest::binary(bytes)
}

#[tokio::test]
async fn scan_visits_in_order_and_completes_after_the_terminal_read() {
    let head = head();
    let first = source("agt_fixture", 5, "2026-09-05T00:00:05Z");
    let last = source("agt_fixture", 6, "2026-09-05T00:00:06Z");
    let expected_bytes = (first.as_bytes().len() + last.as_bytes().len()) as i64;
    let leaves = leaves(&head, &first, &last);
    let steps = Mutex::new(Vec::new());
    let mut visit = |entry: AgentLogEntry| {
        steps.lock().unwrap().push(Step::Visit(entry.seq));
        Ok(())
    };
    let mut complete = Rows {
        pending: VecDeque::from([first.clone(), last]),
        steps: &steps,
    };
    let bytes = consume_rows(&mut complete, &head, 5..=6, Some((&leaves, 5)), &mut visit)
        .await
        .unwrap();
    assert_eq!(bytes, expected_bytes);
    assert_eq!(
        std::mem::take(&mut *steps.lock().unwrap()),
        [
            Step::Next,
            Step::Visit(5),
            Step::Next,
            Step::Visit(6),
            Step::Next,
            Step::Complete
        ]
    );

    let mut truncated = Rows {
        pending: VecDeque::from([first.clone()]),
        steps: &steps,
    };
    assert!(matches!(
        consume_rows(&mut truncated, &head, 5..=6, None, &mut visit).await,
        Err(TransactionLogError::Domain(
            SandboxStoreError::SequenceConflict
        ))
    ));
    assert_eq!(
        std::mem::take(&mut *steps.lock().unwrap()),
        [Step::Next, Step::Visit(5), Step::Next]
    );

    let mut failing = Rows {
        pending: VecDeque::from([first]),
        steps: &steps,
    };
    let mut refuse = |entry: AgentLogEntry| {
        steps.lock().unwrap().push(Step::Visit(entry.seq));
        Err(SandboxStoreError::Conflict)
    };
    assert!(matches!(
        consume_rows(&mut failing, &head, 5..=5, None, &mut refuse).await,
        Err(TransactionLogError::Domain(SandboxStoreError::Conflict))
    ));
    assert_eq!(
        std::mem::take(&mut *steps.lock().unwrap()),
        [Step::Next, Step::Visit(5)]
    );
}

#[tokio::test]
async fn scan_and_tail_require_the_original_leaf_and_position() {
    let head = head();
    let first = source("agt_fixture", 5, "2026-09-05T00:00:05Z");
    let rewritten = source("agt_fixture", 6, "2026-09-05T00:00:06Z");
    let mut original = Document::try_from(&rewritten).unwrap();
    original.insert("retained_metadata", "original");
    let last = RawDocumentBuf::try_from(original).unwrap();
    let wrong_agent = source("agt_other", 6, "2026-09-05T00:00:06Z");
    let leaves = leaves(&head, &first, &last);
    assert!(verify_tail_witness(&head, &leaves, &last).is_ok());
    assert!(matches!(
        verify_tail_witness(&head, &leaves, &rewritten),
        Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(_)))
    ));
    assert!(matches!(
        verify_tail_witness(&head, &leaves, &wrong_agent),
        Err(TransactionLogError::Domain(
            SandboxStoreError::SequenceConflict
        ))
    ));

    let steps = Mutex::new(Vec::new());
    let mut visit = |entry: AgentLogEntry| {
        steps.lock().unwrap().push(Step::Visit(entry.seq));
        Ok(())
    };
    let mut damaged = Rows {
        pending: VecDeque::from([rewritten]),
        steps: &steps,
    };
    assert!(matches!(
        consume_rows(&mut damaged, &head, 6..=6, Some((&leaves, 5)), &mut visit).await,
        Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(_)))
    ));
    assert_eq!(std::mem::take(&mut *steps.lock().unwrap()), [Step::Next]);

    let mut foreign = Rows {
        pending: VecDeque::from([wrong_agent]),
        steps: &steps,
    };
    assert!(matches!(
        consume_rows(&mut foreign, &head, 6..=6, Some((&leaves, 5)), &mut visit).await,
        Err(TransactionLogError::Domain(
            SandboxStoreError::SequenceConflict
        ))
    ));
    assert_eq!(std::mem::take(&mut *steps.lock().unwrap()), [Step::Next]);
}
