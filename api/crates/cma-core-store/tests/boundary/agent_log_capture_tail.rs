use cma_core_store::{
    agent_log_codec::log_document,
    agent_log_segments::{
        capture_tail::{
            collect_active_tail, latest_with_reader, rules::preview_count, CaptureTailRows,
            LatestReads,
        },
        digest, Head, Seal, TransactionLogError, MIGRATION, READER,
    },
};
use layer2_core::{
    ids::WorkspaceId,
    sandbox::{store::SandboxStoreError, Agent, AgentLogEntry, AgentLogKind},
};
use mongodb::bson::{Binary, Document, RawDocumentBuf};
use std::collections::VecDeque;

#[derive(Debug, PartialEq)]
enum Read {
    Next,
    Seal(i64),
    Point(String, i64),
    Fallback(u64, Vec<u8>),
    Complete,
}

struct Reader {
    rows: VecDeque<RawDocumentBuf>,
    calls: Vec<Read>,
    seal: Option<Seal>,
}

impl LatestReads for Reader {
    async fn containing_seal(
        &mut self,
        _: &Head,
        position: i64,
    ) -> Result<Seal, TransactionLogError> {
        self.calls.push(Read::Seal(position));
        self.seal
            .take()
            .ok_or_else(|| SandboxStoreError::Corrupt("missing fixture Seal".into()).into())
    }

    async fn point(
        &mut self,
        agent: &str,
        position: i64,
    ) -> Result<RawDocumentBuf, TransactionLogError> {
        self.calls.push(Read::Point(agent.into(), position));
        Ok(self.rows.pop_front().unwrap())
    }

    fn complete(&mut self) {
        self.calls.push(Read::Complete);
    }
}

impl CaptureTailRows for Reader {
    async fn next(&mut self) -> Result<Option<RawDocumentBuf>, TransactionLogError> {
        self.calls.push(Read::Next);
        Ok(self.rows.pop_front())
    }

    async fn latest(
        &mut self,
        agent: &Agent,
        _: &Head,
        leaves: &Binary,
    ) -> Result<AgentLogEntry, TransactionLogError> {
        self.calls.push(Read::Fallback(
            agent.conversation.last_seq,
            leaves.bytes.clone(),
        ));
        Ok(entry(
            agent,
            agent.conversation.last_seq,
            AgentLogKind::Deleted,
        ))
    }

    fn complete(&mut self) -> Result<(), TransactionLogError> {
        self.calls.push(Read::Complete);
        Ok(())
    }
}

fn entry(agent: &Agent, seq: u64, kind: AgentLogKind) -> AgentLogEntry {
    AgentLogEntry {
        agent_id: agent.id.clone(),
        seq,
        appended_at: "2026-09-05T00:00:00Z".into(),
        kind,
    }
}

fn raw(agent: &Agent, seq: u64, kind: AgentLogKind) -> RawDocumentBuf {
    RawDocumentBuf::try_from(log_document(&entry(agent, seq, kind)).unwrap()).unwrap()
}

fn head(agent: &Agent) -> Head {
    Head {
        agent_id: agent.id.to_string(),
        format_version: 1,
        incarnation: "a".repeat(64),
        revision: 4,
        active_ordinal: 0,
        active_start_seq: 1,
        last_seq: 2,
        active_count: 2,
        active_bytes: 80,
        previous_seal: None,
        lifetime_count: 2,
        lifetime_bytes: 80,
        projection_format: 1,
        evidence_generation: "generation".into(),
        projection_through: 2,
        migration_id: MIGRATION.into(),
        required_reader: READER.into(),
    }
}

#[tokio::test]
async fn latest_point_uses_the_exact_active_or_sealed_anchor() {
    let agent = super::retained_decisions::agent();
    let mut head = head(&agent);
    let raw = raw(&agent, 2, AgentLogKind::Deleted);
    let leaf = digest::leaf(agent.id.as_str(), &head.incarnation, 2, raw.as_bytes());
    let mut active_leaves = digest::binary([0x33; 32]);
    active_leaves.bytes.extend(leaf.bytes.clone());
    let mut reader = Reader {
        rows: [raw.clone()].into(),
        calls: Vec::new(),
        seal: None,
    };
    let latest = latest_with_reader(&mut reader, agent.id.as_str(), 2, &head, &active_leaves)
        .await
        .unwrap();
    assert_eq!(latest.seq, 2);
    let point = Read::Point(agent.id.to_string(), 2);
    assert_eq!(std::mem::take(&mut reader.calls), [point, Read::Complete]);

    head.active_start_seq = 3;
    reader.seal = Some(Seal {
        id: "seal_fixture".into(),
        format_version: 1,
        agent_id: agent.id.to_string(),
        incarnation: head.incarnation.clone(),
        ordinal: 0,
        start_seq: 2,
        end_seq: 2,
        entry_count: 1,
        encoded_bytes: 80,
        previous_seal: None,
        prefix_count: 2,
        prefix_bytes: 120,
        leaf_digests: leaf,
        seal_digest: digest::binary([0x44]),
        digest_version: digest::VERSION.into(),
        sealing_operation: "seal".into(),
        source_format: "source".into(),
        storage_kind: "storage".into(),
    });
    reader.rows = [raw.clone()].into();
    assert_eq!(
        latest_with_reader(&mut reader, agent.id.as_str(), 2, &head, &active_leaves)
            .await
            .unwrap()
            .seq,
        2
    );
    assert_eq!(
        std::mem::take(&mut reader.calls),
        [
            Read::Seal(2),
            Read::Point(agent.id.to_string(), 2),
            Read::Complete
        ]
    );

    head.active_start_seq = 1;
    let mut changed = Document::try_from(&raw).unwrap();
    changed.insert("retained_metadata", "changed");
    reader.rows = [RawDocumentBuf::try_from(changed).unwrap()].into();
    assert!(matches!(
        latest_with_reader(&mut reader, agent.id.as_str(), 2, &head, &active_leaves).await,
        Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(_)))
    ));
    assert_eq!(reader.calls, [Read::Point(agent.id.to_string(), 2)]);
}

#[tokio::test]
async fn active_scan_keeps_the_latest_original_row_and_checks_totals() {
    assert_eq!(preview_count(8), Some(9));
    assert_eq!(preview_count(usize::MAX), None);
    let mut agent = super::retained_decisions::agent();
    agent.conversation.last_seq = 2;
    let mut head = head(&agent);
    let first = raw(
        &agent,
        1,
        AgentLogKind::Created {
            workspace_id: agent.workspace_id.clone(),
            worktree_id: agent.creation_worktree_id().clone(),
        },
    );
    let second = raw(&agent, 2, AgentLogKind::Deleted);
    let bytes = (first.as_bytes().len() + second.as_bytes().len()) as i64;
    head.active_bytes = bytes;
    let mut reader = Reader {
        rows: [first.clone(), second.clone()].into(),
        calls: Vec::new(),
        seal: None,
    };
    let result = collect_active_tail(&mut reader, &agent, &head, bytes)
        .await
        .unwrap();
    let mut expected =
        digest::leaf(agent.id.as_str(), &head.incarnation, 1, first.as_bytes()).bytes;
    expected.extend(digest::leaf(agent.id.as_str(), &head.incarnation, 2, second.as_bytes()).bytes);
    assert_eq!(result.leaves.bytes, expected);
    assert_eq!(result.latest_entry.unwrap().seq, 2);
    assert_eq!(
        std::mem::take(&mut reader.calls),
        [Read::Next, Read::Next, Read::Next, Read::Complete]
    );

    reader.rows = [raw(
        &agent,
        1,
        AgentLogKind::Created {
            workspace_id: WorkspaceId("wks_other".into()),
            worktree_id: agent.creation_worktree_id().clone(),
        },
    )]
    .into();
    assert!(matches!(
        collect_active_tail(&mut reader, &agent, &head, bytes).await,
        Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(_)))
    ));
    assert_eq!(std::mem::take(&mut reader.calls), [Read::Next]);

    head.active_start_seq = 3;
    head.active_count = 0;
    head.active_bytes = 0;
    let result = collect_active_tail(&mut reader, &agent, &head, 0)
        .await
        .unwrap();
    assert!(result.leaves.bytes.is_empty());
    assert_eq!(result.latest_entry.unwrap().seq, 2);
    assert_eq!(
        reader.calls,
        [Read::Next, Read::Fallback(2, vec![]), Read::Complete]
    );
}
