//! One worker publication writes its final Agent and its log under the work lease that it read.
use super::{
    agent_log_events::every_event,
    agent_worker_capacity::{publish, stopped},
    history_log::HistoryLog,
    mongo_peer::{found, Peer},
    publication_step::{numbered, publication, worktree},
};
use cma_core_store::{
    agent_admission_errors::ApplyError,
    agent_log_codec::log_document,
    agent_log_segments::{
        publication::{result_digest, PublicationIdentity},
        transaction_scope::TransactionScope,
        writer_plan::AppendCapacity,
        NORMAL_AGENT_LOG_BYTES, STOP_RESERVE_BYTES,
    },
    agent_log_storage::INTEGRITY_FIELD,
    agent_worker_capacity::{publication_capacity, rules::CapacityLog},
    agent_worker_transaction::{
        publication_history::{read, AttemptHistory, History, PublishedWork, Selection},
        publication_write::{rules::*, *},
        retry_audit::RetryAudits,
    },
    sandbox_storage::agent_records::{agent_document, agent_replacement_fields},
    DOCUMENT_SCHEMA_VERSION,
};
use layer2_core::sandbox::{
    lifecycle::MajorOpKind,
    store::{AgentWorkMutation, SandboxStoreError, VersionedWorktree},
    Agent, AgentLogEntry, AgentLogKind, AgentStatus, AgentWorkLease, SandboxEventKind,
};
use mongodb::bson::{doc, Binary, Bson, Document};
use std::sync::Arc;

const EXPIRES: &str = "2026-09-05T00:40:00Z";
const STATUSES: [AgentStatus; 11] = [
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
];

/// Give this Agent a work lease and a next fence.
fn lease(agent: &mut Agent) -> AgentWorkLease {
    let lease = AgentWorkLease {
        holder: "worker".into(),
        fence: 1,
        expires_at: EXPIRES.into(),
    };
    agent.work.lease = Some(lease.clone());
    agent.work.next_fence = 9;
    lease
}

fn work_lease_lives() -> Document {
    doc! {"$gt": [
        {"$dateFromString": {
            "dateString": "$work_lease_expires_at", "onError": null, "onNull": null,
        }},
        "$$NOW",
    ]}
}

fn domain<T>(answer: Result<T, ApplyError>) -> SandboxStoreError {
    match answer {
        Err(ApplyError::Domain(error)) => error,
        Err(other) => panic!("{other:?}"),
        Ok(_) => panic!("a refused publication is written"),
    }
}

#[tokio::test]
async fn a_staged_log_is_adopted() {
    for segmented in [true, false] {
        let staged = published_log(Some(3), segmented);
        assert_eq!(staged, PublishedLog::Adopted(3));
    }
    assert_eq!(published_log::<()>(None, true), PublishedLog::Segmented);
    assert_eq!(published_log::<()>(None, false), PublishedLog::Legacy);

    let (mut current, mutation) = stopped();
    lease(&mut current);
    let row = agent_document(&current).unwrap();
    let source = PublishedAgent {
        row: &row,
        current: &current,
        mutation: &mutation,
    };
    let peer = Peer::start(|command| {
        let agents = command.get_str("find").ok() == Some("agents");
        let refusal = doc! {"ok": 0, "code": 13_i32, "codeName": "Fixture", "errmsg": "no Agent"};
        if agents {
            Some(refusal)
        } else {
            command.get_str("find").ok()?;
            found(command, vec![])
        }
    })
    .await;
    let log = HistoryLog::new(&peer, Ok(vec![]));
    let mut session = peer.client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    peer.sent();
    let legacy = publish_log(log.logs(), None, source, false, &mut scope).await;
    assert!(legacy.unwrap().is_none());
    assert!(peer.sent().is_empty());
    let segmented = publish_log(log.logs(), None, source, true, &mut scope).await;
    assert!(
        matches!(segmented, Err(ApplyError::Driver(error)) if error.to_string().contains("no Agent"))
    );
}

#[test]
fn only_the_first_entry_interrupts_a_turn() {
    assert!(interrupted_turn(Some(CapacityLog::TurnInterrupted)));
    assert!(!interrupted_turn(None));
    let current = numbered(AgentStatus::Working, MajorOpKind::Turn);
    let mut first = 0;
    for (name, event) in every_event() {
        let interrupts = matches!(event, AgentLogKind::TurnInterrupted { .. });
        let mutation = publish(&current, current.clone(), vec![event]);
        assert_eq!(interrupts_turn(&mutation), interrupts, "{name}");
        first += usize::from(interrupts);
    }
    assert!(first > 0);
    let entries = vec![
        AgentLogKind::Deleted,
        AgentLogKind::TurnInterrupted { turn_sequence: 1 },
    ];
    let later = publish(&current, current.clone(), entries);
    assert!(!interrupts_turn(&later));
    assert!(!interrupts_turn(&publish(
        &current,
        current.clone(),
        vec![]
    )));
}

#[test]
fn a_write_needs_its_live_lease() {
    for status in STATUSES {
        for interrupts in [true, false] {
            let restarts = status == AgentStatus::Restarting;
            let expected = match (restarts, interrupts) {
                (true, _) => Some(LiveLease::Restart),
                (false, true) => Some(LiveLease::Work),
                (false, false) => None,
            };
            assert_eq!(live_lease(interrupts, status, false), expected);
            let effect_free = live_lease(interrupts, status, true);
            assert_eq!(effect_free, Some(LiveLease::Work));
        }
    }
    let filter = |status, kind, next, logs| {
        let mut current = numbered(status, kind);
        let lease = lease(&mut current);
        let mut mutation = publication(&current, next);
        mutation.agent_logs = logs;
        let filter = agent_filter((&current, &lease), &mutation).unwrap();
        filter.get_document("$expr").ok().cloned()
    };
    let interrupted = || vec![AgentLogKind::TurnInterrupted { turn_sequence: 1 }];
    let (working, ready) = (AgentStatus::Working, AgentStatus::Ready);
    let turn = MajorOpKind::Turn;
    assert_eq!(filter(working, turn, ready, vec![]), None);
    let lives = Some(work_lease_lives());
    assert_eq!(filter(working, turn, ready, interrupted()), lives);
    let restart = doc! {"$and": [
        {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
        {"$gt": ["$op_lease.deadline_at_ms", {"$toLong": "$$NOW"}]},
    ]};
    for logs in [vec![], interrupted()] {
        let kind = MajorOpKind::RestartAgent;
        let held = filter(AgentStatus::Restarting, kind, ready, logs);
        assert_eq!(held.as_ref(), Some(&restart));
    }
    let (stopping, stopped) = (AgentStatus::Stopping, AgentStatus::Stopped);
    let stop = filter(stopping, MajorOpKind::StopAgent, stopped, vec![]);
    assert_eq!(stop, lives);
}

/// Every value of one identity.
fn parts(identity: &PublicationIdentity) -> (&str, &Binary, &str) {
    (&identity.key, &identity.fingerprint, &identity.appended_at)
}

#[test]
fn an_ordinary_publication_names_its_request() {
    let (current, mutation) = stopped();
    let own = ordinary_identity(&mutation).unwrap();
    assert_eq!(own.key, format!("worker:{}", current.revision));
    assert_eq!(own.appended_at, mutation.appended_at);
    assert_eq!(
        parts(&ordinary_identity(&mutation.clone()).unwrap()),
        parts(&own)
    );
    let changes: [fn(&mut AgentWorkMutation); 8] = [
        |mutation| mutation.agent.title = Some("other".into()),
        |mutation| mutation.agent_logs.clear(),
        |mutation| mutation.sandbox_event = Some(SandboxEventKind::Created),
        |mutation| {
            mutation.worktree = Some(VersionedWorktree {
                expected_revision: 4,
                worktree: worktree(&mutation.agent, "commit"),
            });
        },
        |mutation| mutation.expected_agent_revision += 1,
        |mutation| mutation.holder.push('x'),
        |mutation| mutation.fence += 1,
        |mutation| mutation.appended_at = EXPIRES.into(),
    ];
    for (at, change) in changes.into_iter().enumerate() {
        let mut other = mutation.clone();
        change(&mut other);
        let other = ordinary_identity(&other).unwrap();
        assert_ne!(other.fingerprint, own.fingerprint, "change {at}");
    }
}

#[test]
fn a_publication_keeps_its_work_lease() {
    let (mut current, mutation) = stopped();
    lease(&mut current);
    current.conversation.last_seq = 4;
    let row = agent_document(&current).unwrap();
    let prepare = |current: &Agent, mutation: &AgentWorkMutation, staged| {
        let source = PublishedAgent {
            row: &row,
            current,
            mutation,
        };
        worker_publication(source, staged)
    };
    let (publication, update) = prepare(&current, &mutation, None).unwrap();
    let own = ordinary_identity(&mutation).unwrap();
    assert_eq!(parts(&publication.operation), parts(&own));
    assert_eq!(publication.next, mutation.agent);
    let positions: Vec<_> = publication.logs.iter().map(|entry| entry.seq).collect();
    assert_eq!(positions, [5]);
    let space = publication_capacity(&current, &mutation);
    assert_eq!(publication.capacity, space);
    let result = result_digest(&mutation.agent).unwrap();
    assert_eq!(publication.result_digest, result);
    let fields = agent_replacement_fields(&mutation.agent).unwrap();
    assert_eq!(update.fields, fields);
    assert_eq!(
        update.filter,
        doc! {
            "_id": current.id.as_str(),
            "revision": i64::try_from(mutation.expected_agent_revision).unwrap(),
            "work_lease_holder": "worker",
            "work_lease_fence": i64::try_from(mutation.fence).unwrap(),
            "work_lease_expires_at": EXPIRES,
            "work_next_fence": 9_i64,
            "$expr": work_lease_lives(),
        }
    );

    // A staged log keeps the operation that staged it.
    let staged = PublicationIdentity {
        key: "staged".into(),
        ..own
    };
    let (publication, _) = prepare(&current, &mutation, Some(staged.clone())).unwrap();
    assert_eq!(parts(&publication.operation), parts(&staged));

    let mut free = current.clone();
    free.work.lease = None;
    let answer = prepare(&free, &mutation, None);
    assert_eq!(domain(answer), SandboxStoreError::Conflict);
    let changes: [fn(&mut Agent, &mut AgentWorkMutation); 3] = [
        |_, mutation| mutation.expected_agent_revision = u64::MAX,
        |_, mutation| mutation.fence = u64::MAX,
        |current, _| current.work.next_fence = u64::MAX,
    ];
    for change in changes {
        let (mut current, mut mutation) = (current.clone(), mutation.clone());
        change(&mut current, &mut mutation);
        let answer = prepare(&current, &mutation, None);
        assert_eq!(domain(answer), SandboxStoreError::Conflict);
    }
}

/// A Stop of an Agent with two entries, and the size of its log.
struct Stop {
    current: Agent,
    mutation: AgentWorkMutation,
    bytes: usize,
    /// The row holds a proof of its log, with this size. Another log is scanned.
    proved: bool,
    /// The answer to the write of the Agent.
    written: Document,
}

fn stop() -> Stop {
    let (mut current, mut mutation) = stopped();
    let held = lease(&mut current);
    current.conversation.last_seq = 2;
    mutation.agent.conversation.last_seq = 3;
    mutation.fence = held.fence;
    Stop {
        current,
        mutation,
        bytes: 100,
        proved: true,
        written: doc! {"ok": 1, "n": 1, "nModified": 1},
    }
}

/// Append the log of this Stop, and name every write that follows the scan.
async fn append(stop: Stop) -> (Result<(), ApplyError>, Vec<Document>) {
    let Stop {
        current,
        mutation,
        bytes,
        proved,
        written,
    } = stop;
    let mut row = agent_document(&current).unwrap();
    let kinds = [
        AgentLogKind::Created {
            workspace_id: current.workspace_id.clone(),
            worktree_id: current.creation_worktree_id().clone(),
        },
        AgentLogKind::ConversationOpened {
            conversation_id: "conversation".into(),
            runtime_generation: 4,
        },
    ];
    let entry = |(seq, kind)| AgentLogEntry {
        agent_id: current.id.clone(),
        seq,
        appended_at: current.created_at.clone(),
        kind,
    };
    let entries: Vec<_> = (1..).zip(kinds).map(entry).collect();
    let mut proof = super::agent_log_legacy_proof::proved(&current, &entries);
    assert!(proof.semantic.valid, "the log belongs to its Agent");
    proof.encoded_bytes = bytes;
    if proved {
        row.insert(INTEGRITY_FIELD, proof.to_document().unwrap());
    }
    let (stored, tail) = (row.clone(), log_document(&entries[1]).unwrap());
    let peer = Peer::start(move |command| {
        if command.contains_key("update") {
            return Some(written.clone());
        }
        let point = command.get_document("filter").ok()?.contains_key("_id");
        let rows = match (command.get_str("find").ok()?, point) {
            ("agent_log", true) => vec![tail.clone()],
            ("agent_log", false) => vec![],
            _ => vec![stored.clone()],
        };
        found(command, rows)
    })
    .await;
    let log = HistoryLog::new(&peer, Ok(entries));
    let mut session = peer.client.start_session().await.unwrap();
    let work = PublishedWork {
        current: &current,
        row: &row,
        mutation: &mutation,
        selection: Selection {
            ordinary: true,
            repeated_marker: None,
            reconciles_connection: false,
        },
        single_marker: false,
        bounded_retries: false,
        audits: &RetryAudits::default(),
    };
    let mut attempt = AttemptHistory::default();
    let mut history: Arc<History> = read(log.logs(), work, &mut attempt, &mut session)
        .await
        .unwrap();
    // A first Stop reads its whole log. Its two rows stand for a log of this size.
    let read = Arc::get_mut(&mut history).expect("nothing else holds this read");
    read.summary.encoded_bytes = bytes;
    peer.sent();
    let source = PublishedAgent {
        row: &row,
        current: &current,
        mutation: &mutation,
    };
    let (next, logs) = final_work(source).unwrap();
    let core = peer.store();
    let written = (&next, logs.as_slice());
    let answer = append_history((log.logs(), &core), source, written, &history, &mut session).await;
    let mut sent = peer.sent();
    sent.retain(|command| !command.contains_key("find"));
    (answer, sent)
}

#[tokio::test]
async fn an_agent_is_written_before_its_log() {
    for proved in [true, false] {
        let (answer, sent) = append(Stop { proved, ..stop() }).await;
        answer.unwrap();
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[0].get_str("update").unwrap(), "agents");
        assert_eq!(sent[1].get_str("insert").unwrap(), "agent_log");
        let update = sent[0].get_array("updates").unwrap()[0].as_document();
        let update = update.unwrap();
        let Stop {
            current, mutation, ..
        } = stop();
        assert_eq!(
            update.get_document("q").unwrap(),
            &doc! {
                "_id": current.id.as_str(),
                "revision": i64::try_from(mutation.expected_agent_revision).unwrap(),
                "work_lease_holder": "worker", "work_lease_fence": 1_i64,
                "work_lease_expires_at": EXPIRES, "work_next_fence": 9_i64,
                "$expr": work_lease_lives(),
                "document_schema_version": DOCUMENT_SCHEMA_VERSION, "last_seq": 2_i64,
                "channel_reuse_cleanup_execution": {"$exists": false},
                "channel_history_seal": {"$exists": false},
            }
        );
        let change = update.get_document("u").unwrap();
        let mut fields = change.get_document("$set").unwrap().clone();
        let proof = fields.remove(INTEGRITY_FIELD).unwrap();
        let proof = proof.as_document().unwrap();
        assert_eq!(proof.get_i64("head_seq").unwrap(), 3);
        assert_eq!(fields.remove("last_seq"), Some(Bson::Int64(3)));
        let next = agent_replacement_fields(&mutation.agent).unwrap();
        assert_eq!(fields, next);
        let entry = AgentLogEntry {
            agent_id: current.id.clone(),
            seq: 3,
            appended_at: mutation.appended_at.clone(),
            kind: mutation.agent_logs[0].clone(),
        };
        let entry = Bson::Document(log_document(&entry).unwrap());
        assert_eq!(sent[1].get_array("documents").unwrap(), &vec![entry]);
    }
}

#[tokio::test]
async fn a_lost_agent_keeps_its_log() {
    let missed = doc! {"ok": 1, "n": 0, "nModified": 0};
    let duplicate = doc! {"ok": 1, "n": 0, "writeErrors": [
        {"index": 0, "code": 11_000_i32, "errmsg": "E11000 duplicate key"},
    ]};
    for (written, refusal) in [
        (missed, SandboxStoreError::Conflict),
        (duplicate, SandboxStoreError::Duplicate),
    ] {
        let (answer, sent) = append(Stop { written, ..stop() }).await;
        assert_eq!(domain(answer), refusal);
        assert_eq!(sent.len(), 1);
    }
    let written = doc! {"ok": 0, "code": 13_i32, "codeName": "Fixture", "errmsg": "no write"};
    let (answer, _) = append(Stop { written, ..stop() }).await;
    assert!(matches!(answer, Err(ApplyError::Driver(_))));
}

#[tokio::test]
async fn a_full_log_gives_a_stop_the_delete_reserve() {
    for (full, allowed) in [(true, true), (true, false), (false, true), (false, false)] {
        assert_eq!(uses_delete_reserve(full, allowed), full && allowed);
    }
    let own = stop();
    let space = publication_capacity(&own.current, &own.mutation);
    assert_eq!(space, AppendCapacity::StopOrFailure);
    // The log has used the ordinary space and the reserve of a Stop.
    let bytes = NORMAL_AGENT_LOG_BYTES + STOP_RESERVE_BYTES;
    let (answer, sent) = append(Stop { bytes, ..own }).await;
    answer.unwrap();
    assert_eq!(sent.len(), 2);
    let mut unrequested = Stop { bytes, ..stop() };
    unrequested.current.requested_stop_reason = None;
    let all = AppendCapacity::Delete.limits().1;
    let used = Stop {
        bytes: all,
        ..stop()
    };
    for refused in [unrequested, used] {
        let (answer, sent) = append(refused).await;
        assert_eq!(domain(answer), SandboxStoreError::AgentLogCapacityExceeded);
        assert!(sent.is_empty());
    }
}
