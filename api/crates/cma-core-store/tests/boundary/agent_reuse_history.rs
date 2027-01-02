//! The log of a reused Agent: how it is read, and how the reuse is published on it.
use super::{
    adoption_store::refusal,
    agent_admission::{first_message, request},
    agent_log_legacy_proof::agent_at,
    agent_output_generation::{complete, peer},
    history_log::{damage, quarantined, HistoryLog},
    mongo_peer::{found, Peer},
};
use cma_core_store::{
    agent_admission::{
        binding_id,
        reuse_history::{rules::*, History, ReusedAgent},
    },
    agent_admission_errors::ApplyError,
    agent_log_codec::log_document,
    agent_log_segments::{
        digest,
        publication::{request_digest, result_digest},
        transaction_scope::TransactionScope,
        writer_commit::Recorded,
        HEADS, PROJECTIONS, PUBLICATIONS,
    },
    agent_log_storage::{parse_integrity, scan_telemetry::ScanCaller, INTEGRITY_FIELD},
    sandbox_storage::agent_records::agent_replacement_fields,
};
use cma_kit_mongo::record_bson;
use layer2_core::sandbox::{
    store::{AgentAdmission, SandboxStoreError},
    Agent, AgentLogEntry, AgentLogKind,
};
use mongodb::bson::{doc, Document};

/// The length of the log that the scan of the fixture store reports.
pub(super) const LAST: u64 = 11;

const BEFORE: &str = "2026-08-31T00:00:00Z";

/// A complete log of this Agent, with one owner message at the given position.
pub(super) fn log(agent: &Agent, owner_message: Option<u64>) -> Vec<AgentLogEntry> {
    let kind = |seq| match seq {
        1 => AgentLogKind::Created {
            workspace_id: agent.workspace_id.clone(),
            worktree_id: agent.creation_worktree_id().clone(),
        },
        _ if owner_message == Some(seq) => AgentLogKind::OwnerMessage {
            content: "Owner fixture input.".into(),
        },
        _ => AgentLogKind::AgentMessage {
            content: "answer".into(),
        },
    };
    let entries = (1..=agent.conversation.last_seq).map(|seq| AgentLogEntry {
        agent_id: agent.id.clone(),
        seq,
        appended_at: BEFORE.into(),
        kind: kind(seq),
    });
    entries.collect()
}

/// The rows of this Agent, whose segmented log holds only its creation.
pub(super) fn segmented(agent: &Agent, has_input: bool) -> Vec<(&'static str, Document)> {
    let mut rows = complete();
    let incarnation = digest::incarnation(agent);
    for (collection, row) in &mut rows {
        match *collection {
            "agents" => {
                row.insert("record", record_bson(agent).unwrap());
                row.insert("agent_log_incarnation", &incarnation);
            }
            HEADS => {
                row.insert("incarnation", &incarnation);
            }
            PROJECTIONS => {
                row.insert("incarnation", &incarnation);
                let record = row.get_document_mut("record").unwrap();
                record.insert("has_owner_input", has_input);
            }
            "agent_log" => *row = log_document(&log(agent, None)[0]).unwrap(),
            other => panic!("{other}"),
        }
    }
    rows
}

/// The stored row of an Agent whose log has no segments.
pub(super) fn legacy_row(agent: &Agent) -> Document {
    doc! {
        "_id": agent.id.as_str(),
        "document_schema_version": 1_i64,
        "record": record_bson(agent).unwrap(),
    }
}

/// A peer with one Agent without segments. It answers every write with this document.
async fn legacy_peer(agent: &Agent, written: Document) -> Peer {
    let row = legacy_row(agent);
    let empty = agent.conversation.last_seq == 0;
    Peer::start(move |command| {
        if let Ok(rows) = command.get_str("find") {
            let none = empty && rows == "agent_log";
            return found(command, if none { vec![] } else { vec![row.clone()] });
        }
        // An insert that stores nothing names its error, otherwise the driver sends it again.
        if command.contains_key("insert") && !written.contains_key("writeErrors") {
            return Some(one());
        }
        let writes = command.contains_key("update") || command.contains_key("insert");
        writes.then(|| written.clone())
    })
    .await
}

fn one() -> Document {
    doc! {"ok": 1, "n": 1_i32, "nModified": 1_i32}
}

#[tokio::test]
async fn an_owner_message_anywhere_in_the_log_is_input() {
    let agent = agent_at(LAST);
    let peer = legacy_peer(&agent, one()).await;
    for (position, expected) in [
        (None, false),
        (Some(2), true),
        (Some(6), true),
        (Some(LAST), true),
    ] {
        let entries = log(&agent, position);
        let store = HistoryLog::new(&peer, Ok(entries.clone()));
        let mut session = peer.client.start_session().await.unwrap();
        let mut scope = TransactionScope::start(&mut session).await.unwrap();
        let read = History::read(store.logs(), &agent, &legacy_row(&agent), &mut scope).await;
        let history = read.ok().unwrap();
        assert_eq!(history.has_input, expected, "{position:?}");
        assert_eq!(history.initial, entries[0]);
        let scan = (
            ScanCaller::CommandAdmission,
            agent.id.to_string(),
            LAST,
            "transaction",
        );
        assert_eq!(store.scans(), [scan]);
    }

    let empty = agent_at(0);
    let peer = legacy_peer(&empty, one()).await;
    let mut session = peer.client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    let store = HistoryLog::new(&peer, Ok(vec![]));
    let read = History::read(store.logs(), &empty, &legacy_row(&empty), &mut scope).await;
    let refused = read.err();
    let missing = matches!(
        refused,
        Some(ApplyError::Domain(SandboxStoreError::NotFound))
    );
    assert!(missing, "{refused:?}");
    assert!(!quarantined(&peer.sent()));
    store.answer(Err(damage()));
    let read = History::read(store.logs(), &empty, &legacy_row(&empty), &mut scope).await;
    assert_eq!(read.err().map(refusal), Some("corrupt"));
    assert!(quarantined(&peer.sent()));

    assert!(!owner_wrote(&[]) && !owner_wrote(&[false, false]));
    assert!(owner_wrote(&[true, false]) && owner_wrote(&[false, true]));
}

#[tokio::test]
async fn a_segmented_log_is_captured_with_its_first_entry() {
    let agent = agent_at(1);
    for has_input in [false, true] {
        let rows = segmented(&agent, has_input);
        let row = rows[0].1.clone();
        let peer = peer(rows).await;
        let store = HistoryLog::new(&peer, Ok(vec![]));
        let mut session = peer.client.start_session().await.unwrap();
        let mut scope = TransactionScope::start(&mut session).await.unwrap();
        let read = History::read(store.logs(), &agent, &row, &mut scope).await;
        let history = read.ok().unwrap();
        assert_eq!(history.has_input, has_input);
        assert_eq!(history.initial, log(&agent, None)[0]);
        assert!(store.scans().is_empty(), "a segmented log is not scanned");

        let read = History::read(store.logs(), &agent_at(2), &row, &mut scope).await;
        assert!(matches!(
            read.err(),
            Some(ApplyError::Domain(SandboxStoreError::SequenceConflict))
        ));
    }
}

/// A reuse of an Agent, with the entry of its first message when it brings one.
struct Change {
    admission: AgentAdmission,
    current: Agent,
    next: Agent,
    logs: Vec<AgentLogEntry>,
}

impl Change {
    fn of(current: Agent, with_message: bool) -> Self {
        let mut admission = request();
        admission.first_message = with_message.then(|| first_message("Reused fixture input."));
        let mut next = current.clone();
        let queued = admission.initialize_reused_agent(&mut next, false).unwrap();
        assert_eq!(queued.is_some(), with_message);
        let logs = queued.into_iter().map(|kind| AgentLogEntry {
            agent_id: next.id.clone(),
            seq: next.conversation.last_seq,
            appended_at: admission.event_at.clone(),
            kind,
        });
        let logs = logs.collect();
        next.conversation.first_message = None;
        Self {
            admission,
            current,
            next,
            logs,
        }
    }

    fn reuse(&self) -> ReusedAgent<'_> {
        ReusedAgent {
            admission: &self.admission,
            current: &self.current,
            next: &self.next,
            logs: &self.logs,
        }
    }

    /// The answer of a legacy publication with this answer to each write, and its commands.
    async fn publish(&self, written: Document) -> (Result<(), ApplyError>, Vec<Document>) {
        let agent = agent_at(LAST);
        let peer = legacy_peer(&agent, written).await;
        let store = HistoryLog::new(&peer, Ok(log(&agent, None)));
        let mut session = peer.client.start_session().await.unwrap();
        let mut scope = TransactionScope::start(&mut session).await.unwrap();
        let read = History::read(store.logs(), &agent, &legacy_row(&agent), &mut scope).await;
        let history = read.ok().unwrap();
        peer.sent();
        let answer = history
            .publish(store.logs(), self.reuse(), &mut scope)
            .await;
        let answer = answer.map(|recorded| assert!(recorded.is_none()));
        (answer, peer.sent())
    }
}

/// The filter of an Agent that is still the read one.
fn unchanged(agent: &Agent) -> Document {
    doc! {
        "_id": "agt_fixture",
        "channel_history_seal": {"$exists": false},
        "channel_reuse_cleanup_admission": {"$exists": false},
        "revision": agent.revision as i64,
        "last_seq": agent.conversation.last_seq as i64,
    }
}

/// The filter and the change of the only statement of an update.
pub(super) fn statement(command: &Document) -> (Document, Document) {
    let updates = command.get_array("updates").unwrap();
    assert_eq!(updates.len(), 1);
    let update = updates[0].as_document().unwrap();
    let part = |name| update.get_document(name).unwrap().clone();
    (part("q"), part("u"))
}

#[tokio::test]
async fn a_reuse_is_published_only_on_the_read_agent() {
    // Without a new entry only the proof of the read log is stored.
    let change = Change::of(agent_at(LAST), false);
    let (answer, sent) = change.publish(one()).await;
    assert!(answer.is_ok());
    let [update] = &sent[..] else {
        panic!("{sent:?}")
    };
    assert_eq!(update.get_str("update").unwrap(), "agents");
    let (filter, update) = statement(update);
    assert_eq!(filter, unchanged(&change.current));
    let set = update.get_document("$set").unwrap();
    assert_eq!(set.keys().collect::<Vec<_>>(), [INTEGRITY_FIELD]);
    let proof = parse_integrity(set).unwrap().unwrap();
    assert_eq!((proof.head_seq, proof.bound_agent_revision), (LAST, 5));

    // A new entry is stored before the Agent moves to it.
    let change = Change::of(agent_at(LAST), true);
    let (answer, sent) = change.publish(one()).await;
    assert!(answer.is_ok());
    let [insert, update] = &sent[..] else {
        panic!("{sent:?}")
    };
    assert_eq!(insert.get_str("insert").unwrap(), "agent_log");
    let rows = insert.get_array("documents").unwrap();
    assert_eq!(rows.len(), 1);
    let row = rows[0].as_document().unwrap();
    assert_eq!(row.get_i64("seq").unwrap(), 12);
    let (filter, update) = statement(update);
    assert_eq!(filter, unchanged(&change.current));
    let set = update.get_document("$set").unwrap();
    assert_eq!(set.get_i64("last_seq").unwrap(), 12);
    assert_eq!(set.get_i64("revision").unwrap(), 6);
    let proof = parse_integrity(set).unwrap().unwrap();
    assert_eq!((proof.head_seq, proof.bound_agent_revision), (12, 6));
    let mut expected = agent_replacement_fields(&change.next).unwrap();
    expected.insert(INTEGRITY_FIELD, set.get(INTEGRITY_FIELD).unwrap());
    expected.insert("last_seq", 12_i64);
    assert_eq!(set, &expected);

    // The Agent has changed since it was read.
    for with_message in [false, true] {
        let change = Change::of(agent_at(LAST), with_message);
        let none = doc! {"ok": 1, "n": 0_i32, "nModified": 0_i32};
        let (answer, sent) = change.publish(none).await;
        assert_eq!(answer.map_err(refusal), Err("conflict"));
        assert_eq!(sent.len(), 1 + usize::from(with_message));
    }
    // Somebody else has written the same position.
    let refused = |code: i32| {
        doc! {"ok": 1, "n": 0_i32, "writeErrors": [
            {"index": 0_i32, "code": code, "errmsg": "insert fixture"},
        ]}
    };
    let taken = refused(11_000);
    let (answer, sent) = Change::of(agent_at(LAST), true).publish(taken).await;
    assert!(
        matches!(
            answer,
            Err(ApplyError::Domain(SandboxStoreError::SequenceConflict))
        ),
        "{answer:?}"
    );
    assert_eq!(sent.len(), 1, "the Agent keeps its old head");
    // Every other error of the batch is returned unchanged.
    let denied = refused(13);
    let (answer, sent) = Change::of(agent_at(LAST), true).publish(denied).await;
    assert!(matches!(answer, Err(ApplyError::Driver(_))), "{answer:?}");
    assert_eq!(sent.len(), 1, "the Agent keeps its old head");
    // A number that MongoDB cannot store selects no Agent.
    for field in ["revision", "last_seq"] {
        let mut change = Change::of(agent_at(LAST), false);
        if field == "revision" {
            change.current.revision = u64::MAX;
        } else {
            change.current.conversation.last_seq = u64::MAX;
        }
        let (answer, sent) = change.publish(one()).await;
        assert_eq!(answer.map_err(refusal), Err("corrupt"), "{field}");
        assert!(sent.is_empty());
    }

    assert_eq!(legacy_reuse(0), LegacyReuse::Prove);
    assert_eq!(legacy_reuse(1), LegacyReuse::Append);
    assert_eq!(legacy_reuse(usize::MAX), LegacyReuse::Append);
}

async fn segmented_publication(
    change: &Change,
    refused: bool,
) -> (Result<Option<Recorded>, ApplyError>, Vec<Document>) {
    let rows = segmented(&change.current, false);
    let row = rows[0].1.clone();
    let peer = Peer::start(move |command| {
        if refused && command.get_str("update").ok() == Some("agents") {
            return Some(doc! {"ok": 1, "n": 0_i32, "nModified": 0_i32});
        }
        let named = command.get_str("find").or(command.get_str("aggregate"));
        let collection = named.ok()?;
        let probe = collection == "agent_log"
            && !command
                .get_document("filter")
                .is_ok_and(|query| query.contains_key("seq"));
        let matching = rows.iter().filter(|(at, _)| *at == collection && !probe);
        found(command, matching.map(|(_, row)| row.clone()).collect())
    })
    .await;
    let store = HistoryLog::new(&peer, Ok(vec![]));
    let mut session = peer.client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    let read = History::read(store.logs(), &change.current, &row, &mut scope).await;
    let history = read.ok().unwrap();
    peer.sent();
    let published = history
        .publish(store.logs(), change.reuse(), &mut scope)
        .await;
    (published, peer.sent())
}

#[tokio::test]
async fn a_segmented_reuse_names_its_request() {
    let change = Change::of(agent_at(1), true);
    let (published, sent) = segmented_publication(&change, false).await;
    let recorded = published.map_err(refusal).ok().unwrap().unwrap();
    let fingerprint = change.admission.fingerprint().unwrap();
    let publication = &recorded.publication;
    let key = format!("reuse:{}", binding_id(&change.admission).unwrap());
    assert_eq!(publication.publication_key, key);
    assert_eq!(
        publication.fingerprint,
        request_digest(&fingerprint).unwrap()
    );
    assert_eq!(publication.appended_at, change.admission.event_at);
    let result = result_digest(&(&change.next, &change.logs, &fingerprint)).unwrap();
    assert_eq!(publication.result_digest, result);
    assert_eq!((publication.expected_seq, publication.last_seq), (1, 2));
    assert_eq!(recorded.next, change.next);
    assert_eq!(recorded.logs, change.logs);

    let agents = |command: &&Document| command.get_str("update").ok() == Some("agents");
    let (filter, _) = statement(sent.iter().find(agents).unwrap());
    let conditions = filter.get_array("$and").unwrap();
    assert_eq!(
        conditions[0].as_document(),
        Some(&unchanged(&change.current))
    );
}

#[tokio::test]
async fn segmented_reuse_preserves_the_independent_inputs_and_stops_on_refusal() {
    let baseline = Change::of(agent_at(1), true);
    let (original, _) = segmented_publication(&baseline, false).await;
    let original = original.unwrap().unwrap().publication;
    let (refused, commands) = segmented_publication(&baseline, true).await;
    assert_eq!(refused.err().map(refusal), Some("conflict"));
    assert_eq!(commands.len(), 2);
    assert_eq!(commands[0].get_str("find").unwrap(), PUBLICATIONS);
    assert_eq!(commands[1].get_str("update").unwrap(), "agents");

    let mut other = Change::of(agent_at(1), true);
    other.admission.creation_key.push_str("-different");
    let (answer, _) = segmented_publication(&other, false).await;
    let other = answer.unwrap().unwrap().publication;
    assert_ne!(original.publication_key, other.publication_key);
    assert_eq!(original.fingerprint, other.fingerprint);

    let mut other_request = Change::of(agent_at(1), true);
    other_request.admission.title = Some("Different request title".to_owned());
    let (answer, _) = segmented_publication(&other_request, false).await;
    let other = answer.unwrap().unwrap().publication;
    assert_eq!(original.publication_key, other.publication_key);
    assert_ne!(original.fingerprint, other.fingerprint);

    let mut other_result = Change::of(agent_at(1), true);
    other_result.next.title = Some("Changed result title".to_owned());
    let (answer, _) = segmented_publication(&other_result, false).await;
    let other = answer.unwrap().unwrap().publication;
    assert_eq!(original.fingerprint, other.fingerprint);
    assert_ne!(original.result_digest, other.result_digest);

    let mut other_log = Change::of(agent_at(1), true);
    other_log.logs[0].appended_at = "2026-09-05T00:30:01Z".into();
    let (unbound_time, commands) = segmented_publication(&other_log, false).await;
    assert_eq!(unbound_time.err().map(refusal), Some("corrupt"));
    assert!(commands.is_empty());

    // The request fingerprint excludes the event time. A valid append uses the
    // same supplied time on its publication and log row.
    other_log.admission.event_at = other_log.logs[0].appended_at.clone();
    let (answer, _) = segmented_publication(&other_log, false).await;
    let other = answer.unwrap().unwrap().publication;
    assert_eq!(original.publication_key, other.publication_key);
    assert_eq!(original.fingerprint, other.fingerprint);
    assert_eq!(other.appended_at, other_log.admission.event_at);
    assert_ne!(original.result_digest, other.result_digest);
}
