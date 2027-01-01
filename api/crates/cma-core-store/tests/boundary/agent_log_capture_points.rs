use cma_core_store::{
    agent_log_codec::log_document,
    agent_log_segments::{
        capture_points::{collect_points, CapturedPointRows, CapturedPointSource},
        digest, Head, Seal, TransactionLogError, MIGRATION, READER,
    },
};
use layer2_core::{
    ids::AgentId,
    sandbox::{store::SandboxStoreError, AgentLogEntry, AgentLogKind},
};
use mongodb::bson::{Binary, Document, RawDocumentBuf};
use std::collections::VecDeque;

#[derive(Debug, PartialEq)]
enum Read {
    Next,
    Seal(i64),
    Complete,
}

struct Reader {
    rows: VecDeque<RawDocumentBuf>,
    calls: Vec<Read>,
    seal: Option<Seal>,
}

impl CapturedPointRows for Reader {
    async fn next(&mut self) -> Result<Option<RawDocumentBuf>, TransactionLogError> {
        self.calls.push(Read::Next);
        Ok(self.rows.pop_front())
    }

    async fn seal(&mut self, _: &Head, position: i64) -> Result<Seal, TransactionLogError> {
        self.calls.push(Read::Seal(position));
        self.seal
            .take()
            .ok_or_else(|| SandboxStoreError::Corrupt("unexpected seal lookup".into()).into())
    }

    fn complete(&mut self) -> Result<(), TransactionLogError> {
        self.calls.push(Read::Complete);
        Ok(())
    }
}

fn source(agent_id: AgentId, seq: u64) -> RawDocumentBuf {
    RawDocumentBuf::try_from(
        log_document(&AgentLogEntry {
            agent_id,
            seq,
            appended_at: "2026-09-05T00:00:00Z".into(),
            kind: AgentLogKind::Deleted,
        })
        .unwrap(),
    )
    .unwrap()
}

fn fixture() -> (AgentId, Head, RawDocumentBuf, RawDocumentBuf, Binary) {
    let id = AgentId("agt_fixture".into());
    let head = Head {
        agent_id: id.0.clone(),
        format_version: 1,
        incarnation: "a".repeat(64),
        revision: 4,
        active_ordinal: 1,
        active_start_seq: 4,
        last_seq: 5,
        active_count: 2,
        active_bytes: 80,
        previous_seal: None,
        lifetime_count: 5,
        lifetime_bytes: 180,
        projection_format: 1,
        evidence_generation: "generation".into(),
        projection_through: 5,
        migration_id: MIGRATION.into(),
        required_reader: READER.into(),
    };
    let first = source(id.clone(), 4);
    let second = source(id.clone(), 5);
    let mut leaves = digest::leaf(id.as_str(), &head.incarnation, 4, first.as_bytes()).bytes;
    leaves.extend(digest::leaf(id.as_str(), &head.incarnation, 5, second.as_bytes()).bytes);
    (id, head, first, second, digest::binary(leaves))
}

#[tokio::test]
async fn ordered_points_check_original_leaf_and_complete_only_at_the_end() {
    let (id, head, first, second, leaves) = fixture();
    let captured = || CapturedPointSource {
        agent_id: &id,
        incarnation: &head.incarnation,
        head: &head,
        active_leaf_digests: &leaves,
    };
    let mut reader = Reader {
        rows: VecDeque::from([first.clone(), second.clone()]),
        calls: Vec::new(),
        seal: None,
    };
    let points = collect_points(&mut reader, captured(), &[4, 5])
        .await
        .unwrap();
    assert_eq!(
        points.iter().map(|entry| entry.seq).collect::<Vec<_>>(),
        [4, 5]
    );
    assert_eq!(
        std::mem::take(&mut reader.calls),
        [Read::Next, Read::Next, Read::Next, Read::Complete]
    );

    reader.rows = VecDeque::from([first.clone()]);
    assert!(matches!(
        collect_points(&mut reader, captured(), &[4, 5]).await,
        Err(TransactionLogError::Domain(
            SandboxStoreError::SequenceConflict
        ))
    ));
    assert_eq!(std::mem::take(&mut reader.calls), [Read::Next, Read::Next]);

    let wrong = source(AgentId("agt_other".into()), 4);
    reader.rows = VecDeque::from([wrong]);
    assert!(matches!(
        collect_points(&mut reader, captured(), &[4]).await,
        Err(TransactionLogError::Domain(
            SandboxStoreError::SequenceConflict
        ))
    ));
    assert_eq!(std::mem::take(&mut reader.calls), [Read::Next]);

    let mut changed = Document::try_from(&second).unwrap();
    changed.insert("retained_metadata", "changed");
    reader.rows = VecDeque::from([first, RawDocumentBuf::try_from(changed).unwrap()]);
    assert!(matches!(
        collect_points(&mut reader, captured(), &[4, 5]).await,
        Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(_)))
    ));
    assert_eq!(reader.calls, [Read::Next, Read::Next]);
}

#[tokio::test]
async fn adjacent_sealed_points_share_the_same_original_seal() {
    let (id, head, _, _, active) = fixture();
    let first = source(id.clone(), 2);
    let second = source(id.clone(), 3);
    let mut leaves = digest::leaf(id.as_str(), &head.incarnation, 2, first.as_bytes()).bytes;
    leaves.extend(digest::leaf(id.as_str(), &head.incarnation, 3, second.as_bytes()).bytes);
    let mut reader = Reader {
        rows: VecDeque::from([first, second]),
        calls: Vec::new(),
        seal: Some(Seal {
            id: "seal_fixture".into(),
            format_version: 1,
            agent_id: id.0.clone(),
            incarnation: head.incarnation.clone(),
            ordinal: 0,
            start_seq: 2,
            end_seq: 3,
            entry_count: 2,
            encoded_bytes: 80,
            previous_seal: None,
            prefix_count: 3,
            prefix_bytes: 130,
            leaf_digests: digest::binary(leaves),
            seal_digest: digest::binary([0x44]),
            digest_version: digest::VERSION.into(),
            sealing_operation: "seal".into(),
            source_format: "source".into(),
            storage_kind: "storage".into(),
        }),
    };
    let points = collect_points(
        &mut reader,
        CapturedPointSource {
            agent_id: &id,
            incarnation: &head.incarnation,
            head: &head,
            active_leaf_digests: &active,
        },
        &[2, 3],
    )
    .await
    .unwrap();
    assert_eq!(
        points.iter().map(|entry| entry.seq).collect::<Vec<_>>(),
        [2, 3]
    );
    assert_eq!(
        reader.calls,
        [
            Read::Next,
            Read::Seal(2),
            Read::Next,
            Read::Next,
            Read::Complete
        ]
    );
}

#[test]
fn a_budget_selects_the_preview_before_an_open_cursor() {
    use cma_core_store::agent_log_segments::capture_points::rules::{
        capture_source, CaptureSource,
    };
    let selected = |budget: Option<u8>, cursor: Option<u8>| match capture_source(budget, cursor) {
        CaptureSource::Preview(budget) => ("preview", budget),
        CaptureSource::Cursor(cursor) => ("cursor", cursor),
        CaptureSource::Missing => ("missing", 0),
    };
    assert_eq!(selected(Some(7), Some(1)), ("preview", 7));
    assert_eq!(selected(Some(7), None), ("preview", 7));
    assert_eq!(selected(None, Some(1)), ("cursor", 1));
    assert_eq!(selected(None, None), ("missing", 0));
}
