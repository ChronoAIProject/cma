//! A startup writes its Agent and its log only over the row that it claimed.
use super::{
    agent_startup_projection::starting,
    history_log::{damaged_row, quarantined, HistoryLog},
    mongo_peer::{found, Peer},
    startup_ready::{claim, ready, sent_row},
    title_history::title,
};
use cma_core_store::{
    agent_log_codec::{log_document, read_entry},
    agent_log_segments::{
        publication::request_digest, startup_failure::lineage::startup_write_filter,
        transaction_scope::TransactionScope, writer_plan::AppendCapacity, TransactionLogError,
        FORMAT,
    },
    agent_log_storage::{scan_telemetry::ScanCaller, INTEGRITY_FIELD},
    agent_worker_transaction::{
        publication_write::rules::startup_space,
        startup_ready::{ReadyState, READY_RECEIPT},
        startup_write::*,
    },
    guarded::{GuardedWriteError, TransitionOutcome},
};
use layer2_core::sandbox::{
    store::{SandboxStoreError, NORMAL_AGENT_LOG_ENTRIES},
    AgentStatus,
};
use mongodb::bson::{doc, Bson, Document};
use std::sync::atomic::{AtomicUsize, Ordering};

/// A store whose scan finds the first entry of the claimed Agent.
fn scanned(peer: &Peer) -> HistoryLog {
    HistoryLog::new(peer, Ok(vec![starting().2]))
}

/// Answer the write with this number, counted from zero, as a missed one.
async fn missing(missed: Option<usize>) -> Peer {
    let writes = AtomicUsize::new(0);
    Peer::start(move |command| {
        if command.contains_key("update") {
            let own = writes.fetch_add(1, Ordering::Relaxed);
            let matched = i32::from(missed != Some(own));
            return Some(doc! {"ok": 1, "n": matched, "nModified": matched});
        }
        command
            .get_str("find")
            .ok()
            .filter(|rows| *rows != "agents")?;
        found(command, vec![])
    })
    .await
}

fn steps(sent: &[Document]) -> Vec<String> {
    let name = |sent: &Document| {
        let (command, rows) = sent.iter().next().unwrap();
        format!("{command} {}", rows.as_str().unwrap_or_default())
    };
    sent.iter().map(name).collect()
}

type Written = Result<TransitionOutcome, GuardedWriteError>;

/// Write this startup as ready over its claimed row.
async fn publish(peer: &Peer, log: &HistoryLog, row: &Document) -> (Written, Vec<Document>) {
    let claim = claim();
    let ReadyState {
        next,
        logs,
        receipt,
        attachment,
        ..
    } = ready(&claim);
    let write = StartupReadyWrite {
        row,
        current: &claim.agent,
        next: &next,
        logs: &logs,
        receipt,
        attachment,
        claim: &claim,
    };
    let core = peer.store();
    let mut session = peer.client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    peer.sent();
    let written = write_startup_ready((log.logs(), &core), write, &mut scope).await;
    (written, peer.sent())
}

fn update(command: &Document) -> (&Document, &Document) {
    let update = &command.get_array("updates").unwrap()[0];
    let update = update.as_document().unwrap();
    let part = |name| update.get_document(name).unwrap();
    (part("q"), part("u"))
}

#[tokio::test]
async fn a_ready_agent_is_written_over_its_claimed_row() {
    let claim = claim();
    let row = sent_row(&claim);
    let peer = missing(None).await;
    let log = scanned(&peer);
    let (written, sent) = publish(&peer, &log, &row).await;
    assert_eq!(written.unwrap(), TransitionOutcome::Applied);
    let order = [
        "update agents",
        "update agents",
        "insert agent_log",
        "insert agent_log",
    ];
    assert_eq!(steps(&sent), order);
    let scan = (
        ScanCaller::UnknownCommitProof,
        "agt_fixture".into(),
        1,
        "transaction",
    );
    assert_eq!(log.scans(), [scan]);

    let filter = startup_write_filter(&row, &claim).unwrap();
    let pin = doc! {"$inc": {"agent_startup_claim_revision": 1_i64}};
    assert_eq!(update(&sent[0]), (&filter, &pin));
    let (written, change) = update(&sent[1]);
    assert_eq!(written, &filter);
    let fields = change.get_document("$set").unwrap();
    let ready = ready(&claim);
    assert_eq!(fields.get_document(READY_RECEIPT).unwrap(), &ready.receipt);
    assert_eq!(
        fields.get_document("runtime_attachment").unwrap(),
        &ready.attachment
    );
    assert_eq!(fields.get_str("status").unwrap(), "ready");
    assert_eq!(fields.get_i64("last_seq").unwrap(), 3);
    let proof = fields.get_document(INTEGRITY_FIELD).unwrap();
    assert_eq!(proof.get_i64("head_seq").unwrap(), 3);
    for (command, entry) in sent[2..].iter().zip(&ready.logs) {
        let entry = Bson::Document(log_document(entry).unwrap());
        assert_eq!(command.get_array("documents").unwrap(), &vec![entry]);
    }
}

#[tokio::test]
async fn a_lost_row_supersedes_a_startup() {
    let claim = claim();
    let row = sent_row(&claim);
    for missed in [0, 1] {
        let peer = missing(Some(missed)).await;
        let log = scanned(&peer);
        let (written, sent) = publish(&peer, &log, &row).await;
        assert_eq!(written.unwrap(), TransitionOutcome::Superseded);
        assert_eq!(sent.len(), missed + 1);
        assert_eq!(log.scans().len(), missed);
    }
}

#[tokio::test]
async fn damage_in_the_log_ends_a_startup_and_is_only_reported() {
    let claim = claim();
    let peer = missing(None).await;
    let log = HistoryLog::damaged(&peer, &claim.agent);
    let (written, sent) = publish(&peer, &log, &sent_row(&claim)).await;
    let refusal = read_entry(&damaged_row()).unwrap_err().to_string();
    assert!(matches!(written, Err(GuardedWriteError::Invalid(text)) if text == refusal));
    assert_eq!((log.scans().len(), steps(&sent).len()), (1, 1));
    assert!(!quarantined(&sent));
}

#[tokio::test]
async fn a_startup_with_segments_is_not_scanned() {
    let claim = claim();
    let mut row = sent_row(&claim);
    row.extend(doc! {
        "document_schema_version": 2_i64, "agent_log_format": FORMAT,
        "agent_log_incarnation": "a".repeat(64), "agent_log_head_revision": 4_i64,
    });
    let peer = Peer::start(|command| {
        let rows = command.get_str("find").ok()?;
        if rows == "agents" {
            return Some(
                doc! {"ok": 0, "code": 13_i32, "codeName": "Fixture", "errmsg": "no Agent"},
            );
        }
        found(command, vec![])
    })
    .await;
    let log = scanned(&peer);
    let (written, sent) = publish(&peer, &log, &row).await;
    assert!(
        matches!(written, Err(GuardedWriteError::Mongo(error)) if error.to_string().contains("no Agent"))
    );
    assert_eq!(steps(&sent)[..2], ["update agents", "find agents"]);
    assert!(log.scans().is_empty());
}

#[test]
fn a_ready_publication_is_named_by_its_effect() {
    let claim = claim();
    let ReadyState { next, logs, .. } = ready(&claim);
    let own = ready_identity(&claim, &next, &logs).unwrap();
    let effect = claim.lease.effect_keys(claim.agent.id.as_str());
    let key = effect.supervisor_operation_key("publish_agent_ready");
    assert_eq!(own.key, key.to_string());
    assert_eq!(own.appended_at, logs[0].appended_at);
    let request = request_digest(&(&next, &logs)).unwrap();
    assert_eq!(own.fingerprint, request);
    let mut other = next.clone();
    other.title = Some("other".into());
    let other = ready_identity(&claim, &other, &logs).unwrap();
    assert_ne!(other.fingerprint, own.fingerprint);
    let mut entries = logs.clone();
    entries[1].seq += 1;
    let other = ready_identity(&claim, &next, &entries).unwrap();
    assert_ne!(other.fingerprint, own.fingerprint);

    let mut first = logs.clone();
    first[0].appended_at = "2026-09-05T00:00:01Z".into();
    let changed = ready_identity(&claim, &next, &first).unwrap();
    assert_ne!(changed.fingerprint, own.fingerprint);
    assert_eq!(changed.appended_at, first[0].appended_at);
    assert_eq!(changed.key, own.key);

    let mut other_agent = claim.clone();
    other_agent.agent.id.0.push_str("_other");
    let mut other_operation = claim.clone();
    other_operation.lease.op_id.push_str("_other");
    let mut other_fence = claim.clone();
    other_fence.lease.op_fence += 1;
    assert_ne!(
        other_fence.lease.originating_fence(),
        claim.lease.originating_fence()
    );
    for other_claim in [other_agent, other_operation, other_fence] {
        let changed = ready_identity(&other_claim, &next, &logs).unwrap();
        assert_ne!(changed.key, own.key);
        assert_eq!(changed.fingerprint, own.fingerprint);
        assert_eq!(changed.appended_at, own.appended_at);
    }
}

#[tokio::test]
async fn a_failed_startup_uses_the_stop_reserve() {
    for status in [
        AgentStatus::Starting,
        AgentStatus::Ready,
        AgentStatus::Working,
        AgentStatus::WaitingApproval,
        AgentStatus::Paused,
        AgentStatus::Stopping,
        AgentStatus::Stopped,
        AgentStatus::Restarting,
        AgentStatus::Deleting,
        AgentStatus::Failed,
        AgentStatus::Deleted,
    ] {
        let expected = match status {
            AgentStatus::Failed => AppendCapacity::StopOrFailure,
            _ => AppendCapacity::Normal,
        };
        assert_eq!(startup_space(status), expected);
    }
    let mut claim = claim();
    let mut ready = ready(&claim);
    // The ordinary space is used up, and only the reserve is left.
    let full = NORMAL_AGENT_LOG_ENTRIES;
    let later = (2..=full).map(|seq| title(seq, "Old", "generated", "2026-12-31T00:00:00Z"));
    let log: Vec<_> = std::iter::once(starting().2).chain(later).collect();
    claim.agent.conversation.last_seq = full;
    for (entry, seq) in ready.logs.iter_mut().zip(full + 1..) {
        entry.seq = seq;
    }
    ready.next.conversation.last_seq = full + 2;
    for (status, fits) in [(AgentStatus::Failed, true), (AgentStatus::Ready, false)] {
        let mut next = ready.next.clone();
        next.status = status;
        let peer = missing(None).await;
        let log = HistoryLog::new(&peer, Ok(log.clone()));
        let core = peer.store();
        let mut session = peer.client.start_session().await.unwrap();
        let append = StartupAppend {
            current: &claim.agent,
            next: &next,
            logs: &ready.logs,
            fields: doc! {"status": status.name()},
            filter: doc! {"_id": "agt_fixture"},
        };
        let written = append_startup((log.logs(), &core), append, &mut session).await;
        let sent = peer.sent();
        if fits {
            assert_eq!(written.unwrap(), TransitionOutcome::Applied);
            assert_eq!(sent.len(), 3);
        } else {
            let full = SandboxStoreError::AgentLogCapacityExceeded.to_string();
            assert!(matches!(written, Err(GuardedWriteError::Invalid(text)) if text == full));
            assert!(sent.is_empty());
        }
    }
}

#[test]
fn a_taken_position_fails_the_append() {
    for refusal in [
        SandboxStoreError::SequenceConflict,
        SandboxStoreError::Conflict,
        SandboxStoreError::Corrupt("entry".into()),
    ] {
        let failed = append_failure(TransactionLogError::Domain(refusal));
        let text = "failed to append Agent startup log";
        assert!(matches!(failed, GuardedWriteError::Invalid(reason) if reason == text));
    }
    let driver = super::store_errors::driver_error("no log");
    let failed = append_failure(TransactionLogError::Driver(driver));
    assert!(
        matches!(failed, GuardedWriteError::Mongo(error) if error.to_string().contains("no log"))
    );
}
