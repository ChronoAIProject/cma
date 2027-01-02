//! A control closes the budget of its turn, then writes its Agent before its log, with real Agents, entries and checkpoints.
use super::{
    history_log::{quarantined, HistoryLog},
    mongo_peer::{found, Peer},
    publication_history::{stopping, stored},
};
use cma_core_store::{
    agent_control_transaction::{
        publication::{record, record_in_scope, rules::*},
        ApplyError,
    },
    agent_log_codec::log_document,
    agent_log_segments::{
        publication::{result_digest, PublicationIdentity},
        transaction_scope::TransactionScope,
        writer_commit::{AggregateUpdate, PublicationInput},
        writer_plan::AppendCapacity,
        TransactionLogError, FORMAT,
    },
    agent_log_storage::{scan_telemetry::ScanCaller, INTEGRITY_FIELD},
    agent_restart_receipt::RecordedRestart,
    agent_worker_capacity::rules::CapacityLog,
    control_publication_error::PublicationError,
    sandbox_storage::agent_records::agent_replacement_fields,
    work_publication::for_collection,
    DOCUMENT_SCHEMA_VERSION,
};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{
    store::{AgentControlStoreError, SandboxStoreError},
    Agent, AgentLogCheckpoint, AgentLogEntry, AgentLogKind, FirstMessageDelivery,
};
use mongodb::{
    bson::{doc, spec::BinarySubtype, Binary, Bson, Document},
    ClientSession,
};

const AT: &str = "2026-12-31T00:01:00Z";
const WRITES: [&str; 3] = ["insert budgets", "update agents", "insert agent_log"];

/// A Stop of an Agent in its turn, with the four entries of its log and the one that ends the turn.
struct Control {
    current: Agent,
    next: Agent,
    history: Vec<AgentLogEntry>,
    end: Vec<AgentLogEntry>,
}

fn entry(agent: &Agent, seq: u64, kind: AgentLogKind) -> AgentLogEntry {
    AgentLogEntry {
        agent_id: agent.id.clone(),
        seq,
        appended_at: AT.into(),
        kind,
    }
}

fn control() -> Control {
    let (mut current, log) = stopping();
    current.conversation.conversation_id = Some("conversation".into());
    current.conversation.runtime_generation = Some(4);
    current.conversation.active_turn = Some(3);
    current.conversation.last_seq = 4;
    let opened = AgentLogKind::ConversationOpened {
        conversation_id: "conversation".into(),
        runtime_generation: 4,
    };
    let started = AgentLogKind::TurnStarted {
        turn_sequence: 3,
        model: None,
        origin_key: None,
    };
    let asked = AgentLogKind::OwnerMessage {
        content: "question".into(),
    };
    let history = vec![
        log[0].clone(),
        entry(&current, 2, opened),
        entry(&current, 3, started),
        entry(&current, 4, asked),
    ];
    let checkpoint = AgentLogCheckpoint::from_entries(&current, &history).unwrap();
    assert!(checkpoint.valid, "the log belongs to its Agent");
    let mut next = current.clone();
    next.conversation.active_turn = None;
    next.conversation.last_seq = 5;
    next.revision = 6;
    next.updated_at = AT.into();
    let end = AgentLogKind::TurnInterrupted { turn_sequence: 3 };
    let end = vec![entry(&current, 5, end)];
    Control {
        current,
        next,
        history,
        end,
    }
}

/// A legacy row without a proof of its log.
fn unproved() -> Document {
    doc! {"document_schema_version": DOCUMENT_SCHEMA_VERSION}
}

/// A peer with the last row of this log that answers one command by itself.
async fn peer(control: &Control, own: Option<(&'static str, Document)>) -> Peer {
    let tail = log_document(control.history.last().unwrap()).unwrap();
    Peer::start(move |command| {
        let (name, rows) = command.iter().next()?;
        let step = format!("{name} {}", rows.as_str().unwrap_or_default());
        if let Some((_, answer)) = own.as_ref().filter(|(own, _)| *own == step) {
            return Some(answer.clone());
        }
        if name != "find" || rows.as_str() == Some("agents") {
            return None;
        }
        let filter = command.get_document("filter").unwrap();
        let point = rows.as_str() == Some("agent_log") && filter.get_str("_id").is_ok();
        found(command, point.then(|| tail.clone()).into_iter().collect())
    })
    .await
}

#[tokio::test]
async fn damage_in_an_unproved_log_is_only_reported() {
    let control = control();
    let peer = peer(&control, None).await;
    let log = HistoryLog::damaged(&peer, &control.current);
    let (recorded, sent) = publish(&control, &unproved(), &peer, &log).await;
    assert!(matches!(
        recorded,
        Err(PublicationError::Log(TransactionLogError::Domain(
            SandboxStoreError::Corrupt(_)
        )))
    ));
    assert_eq!(log.scans().len(), 1);
    assert!(!quarantined(&sent));
}

/// The budget of one turn, as a row of the caller's transaction.
fn settle<'a>(
    store: &'a HistoryLog,
    current: &'a Agent,
    at: &'a str,
    session: &'a mut ClientSession,
) -> BoxFuture<'a, Result<(), TransactionLogError>> {
    let rows = store.base.client.database("peer_fixture");
    let budget = doc! {"_id": current.id.as_str(), "at": at};
    Box::pin(async move {
        rows.collection::<Document>("budgets")
            .insert_one(budget)
            .session(session)
            .await
            .map_err(TransactionLogError::Driver)?;
        Ok(())
    })
}

type Recorded = Result<Option<RecordedRestart>, PublicationError>;

/// Record this control, and name every write in its order.
async fn publish(
    control: &Control,
    row: &Document,
    peer: &Peer,
    log: &HistoryLog,
) -> (Recorded, Vec<Document>) {
    let operation = operation();
    let (input, update) = publication(control, &operation);
    let core = peer.store();
    let mut session = peer.client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    peer.sent();
    let recorded =
        record_in_scope((log.logs(), &core), settle, &mut scope, row, input, update).await;
    let mut sent = peer.sent();
    sent.retain(|command| !command.contains_key("find"));
    (recorded, sent)
}

fn operation() -> PublicationIdentity {
    PublicationIdentity {
        key: "control".into(),
        fingerprint: Binary {
            subtype: BinarySubtype::Generic,
            bytes: vec![1; 32],
        },
        appended_at: AT.into(),
    }
}

fn publication<'a>(
    control: &'a Control,
    operation: &'a PublicationIdentity,
) -> (PublicationInput<'a>, AggregateUpdate) {
    let input = PublicationInput {
        operation,
        current: &control.current,
        next: &control.next,
        logs: &control.end,
        capacity: AppendCapacity::StopOrFailure,
        result_digest: result_digest(&control.next).unwrap(),
    };
    let update = AggregateUpdate {
        filter: doc! {"_id": control.current.id.as_str(), "revision": 5_i64},
        fields: agent_replacement_fields(&control.next).unwrap(),
    };
    (input, update)
}

fn steps(sent: &[Document]) -> Vec<String> {
    let name = |sent: &Document| {
        let (command, rows) = sent.iter().next().unwrap();
        format!("{command} {}", rows.as_str().unwrap_or_default())
    };
    sent.iter().map(name).collect()
}

/// The filter and the fields of the one Agent update.
fn update(command: &Document) -> (&Document, &Document) {
    let update = &command.get_array("updates").unwrap()[0];
    let update = update.as_document().unwrap();
    let change = update.get_document("u").unwrap();
    (
        update.get_document("q").unwrap(),
        change.get_document("$set").unwrap(),
    )
}

fn driver(recorded: Recorded, text: &str) {
    match recorded {
        Err(PublicationError::Log(TransactionLogError::Driver(error))) => {
            assert!(error.to_string().contains(text), "{error}");
        }
        _ => panic!("the driver error is not returned"),
    }
}

#[tokio::test]
async fn an_interrupted_turn_ends_behind_its_proved_log() {
    let control = control();
    let proved = stored(&control.current, &control.history);
    for (row, scans) in [(proved, 0), (unproved(), 1)] {
        let peer = peer(&control, None).await;
        let log = HistoryLog::new(&peer, Ok(control.history.clone()));
        let (recorded, sent) = publish(&control, &row, &peer, &log).await;
        let Ok(Some(RecordedRestart::Legacy(entries))) = recorded else {
            panic!("the end of the turn is not recorded");
        };
        assert_eq!(entries, control.end);
        assert_eq!(steps(&sent), WRITES);
        // Only a log without a valid proof is read again, and damage is only reported.
        let scan = (
            ScanCaller::RecoveryProof,
            "agt_fixture".into(),
            4,
            "transaction",
        );
        assert_eq!(log.scans(), vec![scan; scans]);

        let budget = sent[0].get_array("documents").unwrap();
        let expected = doc! {"_id": "agt_fixture", "at": AT};
        assert_eq!(budget, &vec![Bson::Document(expected)]);
        let (filter, fields) = update(&sent[1]);
        let named = doc! {
            "_id": "agt_fixture", "revision": 5_i64,
            "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        };
        assert_eq!(filter, &for_collection(&log.base.agents, named).unwrap());
        assert_eq!(fields.get_i64("last_seq").unwrap(), 5);
        let proof = fields.get_document(INTEGRITY_FIELD).unwrap();
        assert_eq!(proof.get_i64("head_seq").unwrap(), 5);
        assert_eq!(proof.get_i64("bound_agent_revision").unwrap(), 6);
        let mut rest = fields.clone();
        rest.remove("last_seq");
        rest.remove(INTEGRITY_FIELD);
        assert_eq!(rest, agent_replacement_fields(&control.next).unwrap());
        // Each row names the turn that it ends.
        let mut row = log_document(&control.end[0]).unwrap();
        row.extend(doc! {"turn_id": "3", "seq_no": 3_i64});
        let rows = sent[2].get_array("documents").unwrap();
        assert_eq!(rows, &vec![Bson::Document(row)]);
    }
}

#[tokio::test]
async fn any_entry_of_a_control_interrupts_its_turn() {
    let ended = || AgentLogKind::TurnInterrupted { turn_sequence: 3 };
    let message = || AgentLogKind::FirstMessageChanged {
        state: FirstMessageDelivery::RecoveryRequired,
        recovery_generation: 1,
    };
    let stopped = || AgentLogKind::Stopped {
        reason: "owner".into(),
    };
    for (kinds, interrupts) in [
        (vec![], false),
        (vec![message(), stopped()], false),
        (vec![ended(), message()], true),
        (vec![message(), ended()], true),
        (vec![message(), ended(), stopped()], true),
    ] {
        let logs: Vec<_> = kinds.iter().map(CapacityLog::from).collect();
        assert_eq!(control_interrupts(&logs), interrupts, "{kinds:?}");

        // The budget of the turn is closed for the same entries, and before every other write.
        let mut control = control();
        let entries = (5..).zip(kinds);
        control.end = entries
            .map(|(seq, kind)| entry(&control.current, seq, kind))
            .collect();
        control.next.conversation.last_seq = 4 + control.end.len() as u64;
        let row = stored(&control.current, &control.history);
        let peer = peer(&control, None).await;
        let log = HistoryLog::new(&peer, Ok(control.history.clone()));
        let (_, sent) = publish(&control, &row, &peer, &log).await;
        let steps = steps(&sent);
        let closed = steps.iter().position(|step| step == WRITES[0]);
        assert_eq!(closed, interrupts.then_some(0), "{steps:?}");
    }
}

#[tokio::test]
async fn a_turn_is_not_ended_behind_an_unproved_log() {
    for (valid, proved) in [(None, false), (Some(false), false), (Some(true), true)] {
        assert_eq!(proved_history(valid), proved);
    }
    // The scanned log has another creation, or the entry ends another turn.
    let mut foreign = control();
    foreign.history[0].kind = AgentLogKind::ModeChanged {
        mode: "other".into(),
    };
    let mut other = control();
    other.end[0].kind = AgentLogKind::TurnInterrupted { turn_sequence: 2 };
    for control in [foreign, other] {
        let peer = peer(&control, None).await;
        let log = HistoryLog::new(&peer, Ok(control.history.clone()));
        let (recorded, sent) = publish(&control, &unproved(), &peer, &log).await;
        assert!(matches!(
            recorded,
            Err(PublicationError::LegacyTurnUnsettled)
        ));
        assert_eq!(steps(&sent), WRITES[..1]);
    }
}

#[tokio::test]
async fn a_control_without_an_entry_carries_its_proof() {
    for (entries, step) in [
        (0, LegacyStep::Carry),
        (1, LegacyStep::Append),
        (2, LegacyStep::Append),
    ] {
        assert_eq!(legacy_step(entries), step);
    }
    let mut control = control();
    control.end.clear();
    control.next = control.current.clone();
    control.next.revision = 6;
    let row = stored(&control.current, &control.history);
    let peer = peer(&control, None).await;
    let log = HistoryLog::new(&peer, Ok(control.history.clone()));
    let (recorded, sent) = publish(&control, &row, &peer, &log).await;
    assert!(matches!(recorded, Ok(None)));
    assert_eq!(steps(&sent), WRITES[1..2]);
    assert!(log.scans().is_empty());
    let mut proof = row.get_document(INTEGRITY_FIELD).unwrap().clone();
    proof.insert("bound_agent_revision", 6_i64);
    let (_, fields) = update(&sent[0]);
    assert_eq!(fields.get_document(INTEGRITY_FIELD).unwrap(), &proof);
    assert!(!fields.contains_key("last_seq"));
}

#[tokio::test]
async fn a_lost_agent_keeps_its_log() {
    let control = control();
    let row = stored(&control.current, &control.history);
    let missed = doc! {"ok": 1, "n": 0, "nModified": 0};
    let own = peer(&control, Some((WRITES[1], missed.clone()))).await;
    let log = HistoryLog::new(&own, Ok(vec![]));
    let (recorded, sent) = publish(&control, &row, &own, &log).await;
    assert!(matches!(recorded, Err(PublicationError::LegacyConflict)));
    assert_eq!(steps(&sent), WRITES[..2]);

    // The same refusal reaches a caller that gives up its scope. Otherwise it gets its session back.
    for (answer, conflict) in [(Some((WRITES[1], missed)), true), (None, false)] {
        let own = peer(&control, answer).await;
        let (log, core) = (HistoryLog::new(&own, Ok(vec![])), own.store());
        let operation = operation();
        let (input, update) = publication(&control, &operation);
        let mut session = own.client.start_session().await.unwrap();
        let id = session.id().clone();
        let scope = TransactionScope::start(&mut session).await.unwrap();
        match record((log.logs(), &core), settle, scope, &row, input, update).await {
            Ok((Some(RecordedRestart::Legacy(entries)), session)) => {
                assert!(!conflict);
                assert_eq!(entries, control.end);
                assert_eq!(session.id(), &id);
            }
            Err(ApplyError::Domain(AgentControlStoreError::Conflict)) => assert!(conflict),
            _ => panic!("another answer"),
        }
    }
}

#[tokio::test]
async fn a_failed_write_keeps_its_driver_error() {
    let control = control();
    let row = stored(&control.current, &control.history);
    let refused =
        |text: &str| doc! {"ok": 0, "code": 13_i32, "codeName": "Fixture", "errmsg": text};
    let taken = doc! {"ok": 1, "n": 0, "writeErrors": [
        {"index": 0, "code": 11_000_i32, "errmsg": "E11000 duplicate key"},
    ]};
    for (index, answer, text) in [
        (0, refused("no budget"), "no budget"),
        (1, refused("no Agent"), "no Agent"),
        (2, refused("no entry"), "no entry"),
        (2, taken, "E11000"),
    ] {
        let peer = peer(&control, Some((WRITES[index], answer))).await;
        let log = HistoryLog::new(&peer, Ok(vec![]));
        let (recorded, sent) = publish(&control, &row, &peer, &log).await;
        driver(recorded, text);
        assert_eq!(steps(&sent), WRITES[..=index]);
    }
}

#[tokio::test]
async fn a_control_with_segments_is_not_scanned() {
    let control = control();
    let mut row = stored(&control.current, &control.history);
    row.extend(doc! {
        "document_schema_version": 2_i64, "agent_log_format": FORMAT,
        "agent_log_incarnation": "a".repeat(64), "agent_log_head_revision": 4_i64,
    });
    let answer = doc! {"ok": 0, "code": 13_i32, "codeName": "Fixture", "errmsg": "no Agent"};
    let peer = peer(&control, Some(("find agents", answer))).await;
    let log = HistoryLog::new(&peer, Ok(vec![]));
    let (recorded, sent) = publish(&control, &row, &peer, &log).await;
    driver(recorded, "no Agent");
    assert_eq!(steps(&sent), WRITES[..1]);
    assert!(log.scans().is_empty());
}
