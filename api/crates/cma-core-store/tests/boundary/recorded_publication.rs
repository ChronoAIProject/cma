//! A publication on a segmented log, with every stored row that confirms it.
use super::{admission_records::Rows, adoption_store::PeerLog, retained_decisions};
use cma_core_store::{
    agent_log_codec::log_document,
    agent_log_segments::{
        digest,
        publication::{agent_digest, identity, Publication, PublicationIdentity},
        writer_commit::Recorded,
        Head, HEADS, MIGRATION, PUBLICATIONS, READER,
    },
};
use cma_kit_mongo::record_bson;
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogEntry, AgentLogKind};
use mongodb::bson::{doc, serialize_to_document, serialize_to_vec, Document};

const NOW: &str = "2026-09-05T00:00:00Z";
const HEAD_REVISION: i64 = 8;

/// The publication that gave this Agent its revision and wrote these last entries of its log.
pub(super) fn recorded(agent: &Agent, key: &str, logs: &[AgentLogEntry]) -> Recorded {
    let incarnation = digest::incarnation(agent);
    let last = agent.conversation.last_seq as i64;
    let expected = last - logs.len() as i64;
    let operation = PublicationIdentity {
        key: key.into(),
        fingerprint: digest::binary([3; 32]),
        appended_at: NOW.into(),
    };
    let publication = Publication {
        id: identity(agent.id.as_str(), &incarnation, key),
        format_version: 2,
        agent_id: agent.id.to_string(),
        incarnation,
        publication_key: operation.key.clone(),
        fingerprint: operation.fingerprint.clone(),
        appended_at: operation.appended_at.clone(),
        expected_revision: agent.revision as i64,
        expected_seq: expected,
        first_seq: expected + 1,
        last_seq: last,
        result_revision: agent.revision as i64,
        head_revision: HEAD_REVISION,
        active_ordinal: 0,
        previous_seal: None,
        result_digest: digest::binary([5; 32]),
        agent_digest: Some(agent_digest(agent).unwrap()),
    };
    Recorded {
        database: "peer_fixture".into(),
        operation,
        publication,
        next: agent.clone(),
        logs: logs.to_vec(),
        latest_before: None,
    }
}

/// The receipt, the head and all entries of the log that this publication left behind.
pub(super) fn stored(recorded: &Recorded) -> Vec<(&'static str, Document)> {
    let agent = &recorded.next;
    let last = agent.conversation.last_seq;
    let log = (1..=last).map(|seq| {
        let own = recorded.logs.iter().find(|entry| entry.seq == seq);
        let earlier = || AgentLogEntry {
            agent_id: agent.id.clone(),
            seq,
            appended_at: NOW.into(),
            kind: match seq {
                1 => AgentLogKind::Created {
                    workspace_id: agent.workspace_id.clone(),
                    worktree_id: agent.creation_worktree_id().clone(),
                },
                _ => AgentLogKind::AgentMessage {
                    content: format!("row {seq}"),
                },
            },
        };
        log_document(&own.cloned().unwrap_or_else(earlier)).unwrap()
    });
    let log: Vec<Document> = log.collect();
    let sizes = log.iter().map(|row| serialize_to_vec(row).unwrap().len());
    let (last, bytes) = (last as i64, sizes.sum::<usize>() as i64);
    let head = Head {
        agent_id: agent.id.to_string(),
        format_version: 1,
        incarnation: recorded.publication.incarnation.clone(),
        revision: HEAD_REVISION,
        active_ordinal: 0,
        active_start_seq: 1,
        last_seq: last,
        active_count: last,
        active_bytes: bytes,
        previous_seal: None,
        lifetime_count: last,
        lifetime_bytes: bytes,
        projection_format: 1,
        evidence_generation: "initial".into(),
        projection_through: last,
        migration_id: MIGRATION.into(),
        required_reader: READER.into(),
    };
    let receipt = serialize_to_document(&recorded.publication).unwrap();
    let mut rows = vec![
        (PUBLICATIONS, receipt),
        (HEADS, serialize_to_document(&head).unwrap()),
    ];
    rows.extend(log.into_iter().map(|row| ("agent_log", row)));
    rows
}

/// The stored row of an Agent whose log has the head of `stored`.
pub(super) fn agent_row(agent: &Agent) -> Document {
    doc! {
        "_id": agent.id.as_str(),
        "record": record_bson(agent).unwrap(),
        "document_schema_version": 2_i64,
        "agent_log_format": "segmented_v1",
        "agent_log_incarnation": digest::incarnation(agent),
        "agent_log_head_revision": HEAD_REVISION,
    }
}

/// Ask a publication for its own rows, and count the reads.
async fn asked(record: &Recorded, rows: Rows) -> (Result<bool, SandboxStoreError>, usize) {
    let peer = rows.peer().await;
    let start = peer.client.start_session().snapshot(true);
    let mut session = start.await.unwrap();
    let answer = record
        .matches(PeerLog::new(&peer).logs(), &mut session)
        .await;
    (answer, peer.sent().len())
}

#[tokio::test]
async fn a_publication_stands_only_with_all_of_its_rows() {
    let mut agent = retained_decisions::agent();
    agent.conversation.last_seq = 3;
    let own = AgentLogEntry {
        agent_id: agent.id.clone(),
        seq: 3,
        appended_at: NOW.into(),
        kind: AgentLogKind::AgentMessage {
            content: "own".into(),
        },
    };
    let record = recorded(&agent, "operation", std::slice::from_ref(&own));
    let mut rows = Rows(stored(&record));
    rows.0.push(("agents", agent_row(&agent)));
    let (answer, reads) = asked(&record, rows.clone()).await;
    assert_eq!(answer, Ok(true));
    assert!(reads > 2);

    // Without its receipt the publication is unknown, and nothing else is read.
    let unknown = asked(&record, rows.without(PUBLICATIONS)).await;
    assert_eq!(unknown, (Ok(false), 1));
    let mut elsewhere = record.clone();
    elsewhere.database = "another".into();
    assert_eq!(asked(&elsewhere, rows.clone()).await, (Ok(false), 0));

    // A stored receipt whose Agent, head or entry disagrees is damage, not an unknown commit.
    let mut changed = record.clone();
    changed.logs[0].kind = AgentLogKind::AgentMessage {
        content: "other".into(),
    };
    for (record, rows) in [
        (&record, rows.without("agents")),
        (&record, rows.without(HEADS)),
        (&changed, rows),
    ] {
        let (answer, _) = asked(record, rows).await;
        assert!(matches!(answer, Err(SandboxStoreError::Corrupt(_))));
    }
}
