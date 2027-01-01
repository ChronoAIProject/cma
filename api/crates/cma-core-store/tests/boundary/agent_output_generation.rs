use super::adoption_store::PeerLog;
use super::agent_log_legacy_proof::agent_at;
use super::mongo_peer::{found, Peer};
use cma_core_store::{
    agent_log_codec::log_document,
    agent_log_segments::{
        writer_projection::Projection, Head, AUDITS, FORMAT, HEADS, MIGRATION, PROJECTIONS, READER,
    },
    agent_output_generation::{read, read_source, unreadable},
};
use layer2_core::sandbox::{
    store::SandboxStoreError, AgentLogEntry, AgentLogKind, AgentLogProjectionState,
};
use mongodb::bson::{doc, serialize_to_document, Document};
use sha2::{Digest, Sha256};

pub(super) fn legacy(last: i64) -> Document {
    doc! {
        "_id": "agt_fixture", "document_schema_version": 1_i64, "last": last,
        "title": "as stored",
    }
}

fn segmented() -> Document {
    let mut row = legacy(1);
    row.extend(doc! {
        "document_schema_version": 2_i64, "agent_log_format": FORMAT,
        "agent_log_incarnation": "a".repeat(64), "agent_log_head_revision": 4_i64,
    });
    row
}

fn head() -> Head {
    let bytes = creation().to_vec().unwrap().len() as i64;
    Head {
        agent_id: "agt_fixture".into(),
        format_version: 1,
        incarnation: "a".repeat(64),
        revision: 4,
        active_ordinal: 0,
        active_start_seq: 1,
        last_seq: 1,
        active_count: 1,
        active_bytes: bytes,
        previous_seal: None,
        lifetime_count: 1,
        lifetime_bytes: bytes,
        projection_format: 1,
        evidence_generation: "generation".into(),
        projection_through: 1,
        migration_id: MIGRATION.into(),
        required_reader: READER.into(),
    }
}

fn projection() -> Projection {
    let head = head();
    let mut record = AgentLogProjectionState::default();
    record.through_seq = 1;
    record.latest_task_status = Some(1);
    Projection {
        agent_id: head.agent_id,
        format_version: 1,
        incarnation: head.incarnation,
        evidence_generation: head.evidence_generation,
        through_seq: 1,
        head_revision: 4,
        record,
    }
}

fn creation() -> Document {
    let agent = agent_at(1);
    log_document(&AgentLogEntry {
        agent_id: agent.id,
        seq: 1,
        appended_at: "2026-12-31T00:00:00Z".into(),
        kind: AgentLogKind::Created {
            workspace_id: agent.workspace_id,
            worktree_id: agent.worktree_id,
        },
    })
    .unwrap()
}

/// Answer every read of one Agent whose rows are given by collection.
pub(super) async fn peer(rows: Vec<(&'static str, Document)>) -> Peer {
    Peer::start(move |command| {
        let named = command.get_str("find").or(command.get_str("aggregate"));
        let collection = named.ok()?.to_owned();
        let first = |filter: &Document| filter.contains_key("seq");
        // Only the read of the creation row names a position of the source log.
        let probe = collection == "agent_log" && !command.get_document("filter").is_ok_and(first);
        let matching = rows.iter().filter(|(at, _)| *at == collection && !probe);
        found(command, matching.map(|(_, row)| row.clone()).collect())
    })
    .await
}

pub(super) fn complete() -> Vec<(&'static str, Document)> {
    vec![
        ("agents", segmented()),
        (HEADS, serialize_to_document(&head()).unwrap()),
        ("agent_log", creation()),
        (PROJECTIONS, serialize_to_document(&projection()).unwrap()),
    ]
}

fn reads(peer: &Peer) -> Vec<String> {
    let sent = peer.sent();
    let named = sent
        .iter()
        .filter_map(|command| command.get_str("find").ok());
    named.map(str::to_owned).collect()
}

#[tokio::test]
async fn an_unchanged_legacy_agent_is_named_by_its_stored_row() {
    let peer = peer(vec![("agents", legacy(4))]).await;
    let generation = read(PeerLog::new(&peer).logs(), &agent_at(4)).await;
    let expected = Sha256::digest(legacy(4).to_vec().unwrap()).to_vec();
    assert_eq!(generation, Ok(Some(expected)));
    let sent = peer.sent();
    let find = sent
        .iter()
        .find(|command| command.contains_key("find"))
        .unwrap();
    assert_eq!(
        find.get_document("filter").ok(),
        Some(&doc! {"_id": "agt_fixture"})
    );
    let concern = find.get_document("readConcern").unwrap();
    assert_eq!(concern.get_str("level").ok(), Some("snapshot"));
}

#[tokio::test]
async fn the_source_of_an_agent_is_named_by_its_stored_row() {
    let peer = peer(vec![("agents", segmented())]).await;
    let store = PeerLog::new(&peer);
    let generation = read_source(store.logs(), &agent_at(1)).await;
    let expected = Sha256::digest(segmented().to_vec().unwrap()).to_vec();
    assert_eq!(generation, Ok(Some(expected)));
    assert_eq!(reads(&peer), ["agents"], "the log is not read");
    assert_eq!(read_source(store.logs(), &agent_at(2)).await, Ok(None));

    let empty = super::agent_output_generation::peer(vec![]).await;
    let missing = read_source(PeerLog::new(&empty).logs(), &agent_at(1)).await;
    assert_eq!(missing, Err(SandboxStoreError::NotFound));
}

#[tokio::test]
async fn a_changed_agent_has_no_generation() {
    let peer = peer(complete()).await;
    let store = PeerLog::new(&peer);
    assert_eq!(read(store.logs(), &agent_at(2)).await, Ok(None));
    assert_eq!(reads(&peer), ["agents"], "nothing else is read");
}

#[tokio::test]
async fn a_missing_agent_is_not_found() {
    let peer = peer(vec![]).await;
    let missing = read(PeerLog::new(&peer).logs(), &agent_at(4)).await;
    assert_eq!(missing, Err(SandboxStoreError::NotFound));
}

#[tokio::test]
async fn a_segmented_log_adds_its_head_and_projection() {
    let peer = peer(complete()).await;
    let store = PeerLog::new(&peer);
    let mut bytes = segmented().to_vec().unwrap();
    bytes.extend(serde_json::to_vec(&(head(), projection().record)).unwrap());
    let expected = Sha256::digest(bytes).to_vec();
    assert_eq!(read(store.logs(), &agent_at(1)).await, Ok(Some(expected)));
    let reads = reads(&peer);
    assert_eq!(reads.first().unwrap(), "agents");
    assert_eq!(reads.last().unwrap(), PROJECTIONS);
}

#[tokio::test]
async fn an_audited_or_incomplete_segmented_log_has_no_generation() {
    let audited = {
        let mut rows = complete();
        rows.push((AUDITS, doc! {"_id": "audit"}));
        rows
    };
    let without = |absent: &str| {
        let mut rows = complete();
        rows.retain(|(collection, _)| *collection != absent);
        rows
    };
    for (case, rows) in [
        ("audited", audited),
        ("no head", without(HEADS)),
        ("no creation row", without("agent_log")),
        ("no projection", without(PROJECTIONS)),
    ] {
        let peer = peer(rows).await;
        let refused = read(PeerLog::new(&peer).logs(), &agent_at(1)).await;
        assert!(
            matches!(refused, Err(SandboxStoreError::Corrupt(_))),
            "{case}: {refused:?}"
        );
    }
}

#[tokio::test]
async fn a_refused_read_is_unavailable() {
    let refuse = |command: &Document| {
        command
            .contains_key("find")
            .then(|| doc! {"ok": 0, "code": 13, "codeName": "Unauthorized", "errmsg": "refused"})
    };
    let peer = Peer::start(refuse).await;
    let refused = read(PeerLog::new(&peer).logs(), &agent_at(4)).await;
    assert!(
        matches!(refused, Err(SandboxStoreError::Unavailable(text)) if text.contains("refused"))
    );
}

#[test]
fn an_unreadable_value_keeps_its_text() {
    assert_eq!(
        unreadable("the first reason"),
        SandboxStoreError::Corrupt("the first reason".into())
    );
}
