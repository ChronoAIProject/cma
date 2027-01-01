use std::sync::{Arc, Mutex};

use cma_core_store::{
    agent_log_codec::log_document,
    agent_log_segments::TransactionLogError,
    suggestions::{
        context::{newer_message_filter, rules::*, ContextError, SuggestionSource},
        document,
        rules::{suggestion_has_result, ParentFenceRefusal},
    },
    CoreStore,
};
use layer2_core::{
    sandbox::{
        store::SandboxStoreError,
        suggestions::{work_from_turn, SuggestionStatus, SuggestionWork},
        Agent, AgentLogEntry, AgentLogKind, AgentReadError, RuntimeBinding, Sandbox, SandboxStatus,
    },
    AgentId,
};
use mongodb::{
    bson::{doc, Document, Timestamp},
    ClientSession,
};

use super::{
    mongo_peer::{batch, Peer},
    retained_decisions::{agent, sandbox},
    suggestion_transactions::result,
};

#[test]
fn a_long_log_range_is_not_read() {
    assert!(suggestion_range_readable(10, 138, 128));
    assert!(!suggestion_range_readable(10, 139, 128));
    assert!(suggestion_range_readable(10, 10, 128));
    assert!(suggestion_range_readable(11, 10, 128));
    assert!(!suggestion_range_readable(0, u64::MAX, 128));
}

#[test]
fn both_parents_need_a_running_generation() {
    assert!(suggestion_lineage_runs(Some(4), Some(2)));
    for (agent, parent) in [
        (None, Some(2)),
        (Some(0), Some(2)),
        (Some(4), None),
        (Some(4), Some(0)),
        (None, None),
    ] {
        assert!(!suggestion_lineage_runs(agent, parent));
    }
}

#[test]
fn only_a_short_finished_turn_earns_a_suggestion() {
    let turn = |after, through| Some(SuggestionTurn { after, through });
    assert_eq!(suggestion_turn(true, Some((4, 7)), 128), turn(3, 7));
    assert_eq!(suggestion_turn(true, Some((4, 131)), 128), turn(3, 131));
    assert_eq!(suggestion_turn(true, Some((4, 132)), 128), None);
    assert_eq!(suggestion_turn(true, Some((0, 7)), 128), None);
    assert_eq!(suggestion_turn(true, None, 128), None);
    assert_eq!(suggestion_turn(false, Some((4, 7)), 128), None);
}

#[test]
fn a_batch_has_no_gap_and_no_foreign_row() {
    assert!(suggestion_batch_step(None, 6, true));
    assert!(suggestion_batch_step(Some(6), 7, true));
    assert!(!suggestion_batch_step(None, 6, false));
    assert!(!suggestion_batch_step(Some(6), 7, false));
    assert!(!suggestion_batch_step(Some(6), 6, true));
    assert!(!suggestion_batch_step(Some(6), 8, true));
    assert!(!suggestion_batch_step(Some(u64::MAX), 0, true));
}

#[test]
fn a_batch_ends_at_the_last_row_of_its_agent() {
    assert!(suggestion_batch_end(Some(7), 7));
    assert!(!suggestion_batch_end(Some(6), 7));
    assert!(!suggestion_batch_end(Some(8), 7));
    assert!(!suggestion_batch_end(None, 0));
}

#[test]
fn an_appended_row_of_the_turn_must_be_stored() {
    let turn = SuggestionTurn {
        after: 3,
        through: 7,
    };
    for sequence in [4, 7] {
        assert!(suggestion_row_accepted(sequence, turn, true));
        assert!(!suggestion_row_accepted(sequence, turn, false));
    }
    for sequence in [3, 8] {
        assert!(suggestion_row_accepted(sequence, turn, false));
    }
}

#[test]
fn each_failure_keeps_its_kind() {
    let unavailable = || AgentReadError::Unavailable("suggestion persistence unavailable".into());
    let driver = || mongodb::error::Error::custom("private detail");

    let ContextError::Domain(error) = TransactionLogError::from(SandboxStoreError::NotFound).into()
    else {
        panic!("a log failure is not a driver error");
    };
    assert_eq!(error, unavailable());
    assert!(matches!(
        ContextError::from(TransactionLogError::Driver(driver())),
        ContextError::Driver(_)
    ));
    let ContextError::Domain(error) = ParentFenceRefusal::MissingGeneration.into() else {
        panic!("a refused fence is not a driver error");
    };
    assert_eq!(error, unavailable());

    assert_eq!(
        ContextError::Domain(AgentReadError::NotFound).into_read_error(),
        AgentReadError::NotFound
    );
    assert_eq!(
        ContextError::Driver(driver()).into_read_error(),
        unavailable()
    );
}

/// Turn 4 is finished at 7, the last sequence of the Agent.
pub(super) fn finished_turn() -> (Agent, Sandbox, Vec<AgentLogEntry>) {
    let mut agent = agent();
    agent.conversation.conversation_id = Some("conversation".into());
    agent.conversation.last_seq = 7;
    let mut sandbox = sandbox();
    sandbox.status = SandboxStatus::Active;
    sandbox.runtime = Some(RuntimeBinding {
        boot_id: None,
        runtime_id: "runtime".into(),
        runtime_version: "image".into(),
        provision_generation: Some(2),
        bound_at: "2026-09-05T00:00:00Z".into(),
    });
    let kinds = [
        AgentLogKind::TurnStarted {
            turn_sequence: 4,
            model: None,
            origin_key: None,
        },
        AgentLogKind::OwnerMessage {
            content: "question".into(),
        },
        AgentLogKind::AgentMessage {
            content: "answer".into(),
        },
        AgentLogKind::TurnCompleted { turn_sequence: 4 },
    ];
    let rows = (4..).zip(kinds).map(|(seq, kind)| AgentLogEntry {
        agent_id: agent.id.clone(),
        seq,
        appended_at: "2026-09-05T00:00:01Z".into(),
        kind,
    });
    let rows = rows.collect();
    (agent, sandbox, rows)
}

type Range = (u64, u64, bool);

/// Both parents and the answer of the segment reader, with every range it was asked for.
pub(super) struct Source {
    agent: Agent,
    sandbox: Sandbox,
    segments: Result<Option<Vec<AgentLogEntry>>, SandboxStoreError>,
    ranges: Arc<Mutex<Vec<Range>>>,
}

impl SuggestionSource for Source {
    fn read_agent(&self, row: &Document) -> Result<Agent, SandboxStoreError> {
        assert_eq!(row, &doc! {"row": "agent"});
        Ok(self.agent.clone())
    }

    fn read_sandbox(&self, row: &Document) -> Result<Sandbox, String> {
        assert_eq!(row, &doc! {"row": "sandbox"});
        Ok(self.sandbox.clone())
    }

    async fn read_segmented(
        &self,
        expected: &Agent,
        after: u64,
        through: u64,
        _: &mut ClientSession,
        snapshot: bool,
    ) -> Result<Option<Vec<AgentLogEntry>>, TransactionLogError> {
        assert_eq!(expected.id, self.agent.id);
        self.ranges.lock().unwrap().push((after, through, snapshot));
        self.segments.clone().map_err(TransactionLogError::Domain)
    }
}

pub(super) fn source(segments: Result<Option<Vec<AgentLogEntry>>, SandboxStoreError>) -> Source {
    let (agent, sandbox, _) = finished_turn();
    Source {
        agent,
        sandbox,
        segments,
        ranges: Arc::default(),
    }
}

fn found(collection: &str, row: &str) -> Document {
    batch(collection, [doc! {"row": row}])
}

/// The collections that the commands read or write, in their order.
fn targets(commands: &[Document]) -> Vec<&str> {
    commands
        .iter()
        .map(|command| command.values().next().unwrap().as_str().unwrap())
        .collect()
}

async fn is_current(
    source: &Source,
    work: &SuggestionWork,
    replies: Vec<Document>,
    snapshot: bool,
) -> (bool, Vec<Document>) {
    let peer = Peer::start(replies).await;
    let store = CoreStore::new(peer.client.database("peer"));
    let mut session = peer.client.start_session().await.unwrap();
    let lineage = store
        .current_suggestion_lineage(source, work, &mut session, snapshot)
        .await
        .unwrap();
    if let Some((agent, sandbox)) = &lineage {
        assert_eq!((agent, sandbox), (&source.agent, &source.sandbox));
    }
    (lineage.is_some(), peer.commands())
}

#[tokio::test]
async fn a_current_suggestion_reads_its_whole_lineage() {
    let (agent, sandbox, rows) = finished_turn();
    let work = work_from_turn(&agent, &sandbox, &rows).unwrap();
    let parents = || vec![found("agents", "agent"), found("sandboxes", "sandbox")];
    let with = |more: Vec<Document>| parents().into_iter().chain(more).collect::<Vec<_>>();
    let none = || batch("agent_commands", []);
    let read = ["agents", "sandboxes", "agent_commands"];

    let segmented = source(Ok(Some(vec![])));
    let (current, commands) = is_current(&segmented, &work, with(vec![none()]), false).await;
    assert!(current);
    assert_eq!(targets(&commands), read);
    for command in &commands {
        let concern = command.get_document("readConcern").unwrap();
        assert_eq!(concern.get_str("level").unwrap(), "majority");
    }
    let filter = |index: usize| commands[index].get_document("filter").unwrap();
    assert_eq!(filter(0), &doc! {"_id": "agt_fixture"});
    assert_eq!(filter(1), &doc! {"_id": "sbx_lifecycle"});
    assert_eq!(filter(2), &newer_message_filter(&work));
    assert_eq!(
        filter(2),
        &doc! {
            "agent_id": "agt_fixture",
            "record.receipt.event_cursor": {"$gte": 6_i64},
            "record.receipt.envelope.command.type": "message",
        }
    );
    assert_eq!(*segmented.ranges.lock().unwrap(), [(7, 7, false)]);

    // A log without segments is read directly, from the snapshot of the caller.
    let legacy = source(Ok(None));
    let replies = with(vec![none(), batch("agent_log", [])]);
    let (current, commands) = is_current(&legacy, &work, replies, true).await;
    assert!(current);
    assert_eq!(targets(&commands)[3], "agent_log");
    assert_eq!(
        commands[3].get_document("filter").unwrap(),
        &doc! {"agent_id": "agt_fixture", "seq": {"$gt": 7_i64, "$lte": 7_i64}}
    );
    assert_eq!(commands[3].get_document("sort").unwrap(), &doc! {"seq": 1});
    assert_eq!(commands[3].get_i64("limit").unwrap(), 128);
    let concern = commands[3].get_document("readConcern").unwrap();
    assert_eq!(concern.get_str("level").unwrap(), "snapshot");

    // A newer message or a later turn supersedes the suggestion.
    let newer = with(vec![found("agent_commands", "message")]);
    assert!(!is_current(&segmented, &work, newer, false).await.0);
    let mut later = source(Ok(Some(vec![AgentLogEntry {
        seq: 8,
        ..rows[0].clone()
    }])));
    later.agent.conversation.last_seq = 8;
    let (current, _) = is_current(&later, &work, with(vec![none()]), false).await;
    assert!(!current);
    assert_eq!(*later.ranges.lock().unwrap(), [(7, 8, false)]);
}

#[tokio::test]
async fn a_missing_or_stopped_parent_ends_the_read() {
    let (agent, sandbox, rows) = finished_turn();
    let work = work_from_turn(&agent, &sandbox, &rows).unwrap();
    let mut stopped = source(Ok(Some(vec![])));
    stopped.agent.conversation.runtime_generation = Some(0);
    let running = source(Ok(Some(vec![])));
    for (source, replies, read) in [
        (&running, vec![batch("agents", [])], vec!["agents"]),
        (
            &running,
            vec![found("agents", "agent"), batch("sandboxes", [])],
            vec!["agents", "sandboxes"],
        ),
        (
            &stopped,
            vec![found("agents", "agent"), found("sandboxes", "sandbox")],
            vec!["agents", "sandboxes"],
        ),
    ] {
        let (current, commands) = is_current(source, &work, replies, false).await;
        assert!(!current);
        assert_eq!(targets(&commands), read);
        assert!(source.ranges.lock().unwrap().is_empty());
    }
}

async fn enqueue(
    source: &Source,
    allowed: bool,
    logs: &[AgentLogEntry],
    replies: Vec<Document>,
) -> (Result<(), SandboxStoreError>, Vec<Document>) {
    let peer = Peer::start(replies).await;
    let store = CoreStore::new(peer.client.database("peer"));
    let mut session = peer.client.start_session().await.unwrap();
    let result = store
        .enqueue_suggestion(source, allowed, &source.agent, logs, &mut session)
        .await;
    let result = result.map_err(|error| match error {
        TransactionLogError::Domain(error) => error,
        TransactionLogError::Driver(error) => panic!("unexpected driver error: {error}"),
    });
    (result, peer.commands())
}

#[tokio::test]
async fn a_finished_turn_is_retained_once() {
    let (agent, sandbox, rows) = finished_turn();
    let stored = source(Ok(Some(rows.clone())));
    let written = doc! {"ok": 1, "n": 1, "nModified": 0};
    let (result, commands) = enqueue(
        &stored,
        true,
        &rows[2..],
        vec![found("sandboxes", "sandbox"), written],
    )
    .await;
    assert_eq!(result, Ok(()));
    assert_eq!(*stored.ranges.lock().unwrap(), [(3, 7, false)]);
    assert_eq!(targets(&commands), ["sandboxes", "agent_suggestions"]);
    let update = commands[1].get_array("updates").unwrap()[0]
        .as_document()
        .unwrap();
    let inserted = update
        .get_document("u")
        .unwrap()
        .get_document("$setOnInsert")
        .unwrap();
    // The creation time is the clock of the worker; every other field is fixed by the turn.
    let mut work = work_from_turn(&agent, &sandbox, &rows).unwrap();
    work.created_at_ms = inserted.get_i64("created_at_ms").unwrap() as u64;
    assert_eq!(inserted, &document(&work).unwrap());
    assert_eq!(update.get_document("q").unwrap(), &doc! {"_id": &work.id});
    assert!(update.get_bool("upsert").unwrap());

    // Without a Sandbox there is nothing to suggest.
    let gone = vec![batch("sandboxes", [])];
    let (result, commands) = enqueue(&stored, true, &rows[2..], gone).await;
    assert_eq!(result, Ok(()));
    assert_eq!(targets(&commands), ["sandboxes"]);
}

#[tokio::test]
async fn a_batch_without_its_stored_rows_is_refused() {
    let (_, _, rows) = finished_turn();
    let conflict = || Err(SandboxStoreError::SequenceConflict);
    let mut foreign = rows[2..].to_vec();
    foreign[0].agent_id = AgentId("foreign".into());
    let mut unpublished = rows[2..].to_vec();
    unpublished[1].seq = 8;
    let gap = vec![rows[1].clone(), rows[3].clone()];

    // The batch itself decides these, so nothing is read.
    let stored = source(Ok(Some(rows.clone())));
    for (allowed, logs, expected) in [
        (false, rows[2..].to_vec(), Ok(())),
        (true, rows[..3].to_vec(), Ok(())),
        (true, vec![], Ok(())),
        (true, foreign, conflict()),
        (true, unpublished, conflict()),
        (true, gap, conflict()),
    ] {
        let (result, commands) = enqueue(&stored, allowed, &logs, vec![]).await;
        assert_eq!(result, expected);
        assert!(commands.is_empty());
    }
    let mut ahead = source(Ok(Some(rows.clone())));
    ahead.agent.conversation.last_seq = 8;
    let (result, commands) = enqueue(&ahead, true, &rows[2..], vec![]).await;
    assert_eq!(result, conflict());
    assert!(commands.is_empty());
    for source in [&stored, &ahead] {
        assert!(source.ranges.lock().unwrap().is_empty());
    }

    let mut altered = rows.clone();
    altered[2].kind = AgentLogKind::AgentMessage {
        content: "another answer".into(),
    };
    let outbox = SandboxStoreError::Unavailable("suggestion outbox unavailable".into());
    for (segments, expected) in [
        (Ok(Some(altered)), conflict()),
        (Ok(Some(rows[..3].to_vec())), conflict()),
        (Err(SandboxStoreError::NotFound), Err(outbox)),
    ] {
        let source = source(segments);
        let (result, commands) = enqueue(&source, true, &rows[2..], vec![]).await;
        assert_eq!(result, expected);
        assert!(commands.is_empty());
        assert_eq!(*source.ranges.lock().unwrap(), [(3, 7, false)]);
    }
}

#[tokio::test]
async fn plain_rows_are_read_only_for_a_log_without_segments() {
    let (agent, _, rows) = finished_turn();
    let stored = rows.iter().map(|row| log_document(row).unwrap());
    let stored = stored.collect::<Vec<_>>();
    for (segments, through, replies, expected) in [
        (
            Ok(None),
            7,
            vec![batch("agent_log", stored)],
            Ok(rows.clone()),
        ),
        (
            Ok(Some(rows[..1].to_vec())),
            7,
            vec![],
            Ok(rows[..1].to_vec()),
        ),
        (
            Err(SandboxStoreError::SequenceConflict),
            7,
            vec![],
            Err(SandboxStoreError::SequenceConflict),
        ),
        // Too long: neither reader is asked.
        (Err(SandboxStoreError::NotFound), 132, vec![], Ok(vec![])),
    ] {
        let source = source(segments);
        let reads = replies.len();
        let peer = Peer::start(replies).await;
        let store = CoreStore::new(peer.client.database("peer"));
        let mut session = peer.client.start_session().await.unwrap();
        let result = store
            .suggestion_log(&source, &agent, 3, through, &mut session, false)
            .await;
        match (result, expected) {
            (Ok(actual), Ok(expected)) => assert_eq!(actual, expected),
            (Err(TransactionLogError::Domain(actual)), Err(expected)) => {
                assert_eq!(actual, expected)
            }
            _ => panic!("unexpected log result"),
        }
        assert_eq!(peer.commands().len(), reads);
        assert_eq!(
            source.ranges.lock().unwrap().len(),
            usize::from(through == 7)
        );
    }
}

const SNAPSHOT_TIME: Timestamp = Timestamp {
    time: 47,
    increment: 2,
};

fn first_snapshot_reply(mut response: Document) -> Document {
    response
        .get_document_mut("cursor")
        .unwrap()
        .insert("atClusterTime", SNAPSHOT_TIME);
    response
}

/// Every command uses the initial session and the snapshot time selected by the server.
fn one_snapshot(commands: &[Document]) {
    let session = commands[0].get_document("lsid").unwrap();
    for (index, command) in commands.iter().enumerate() {
        assert_eq!(command.get_document("lsid").unwrap(), session);
        let concern = command.get_document("readConcern").unwrap();
        assert_eq!(concern.get_str("level").unwrap(), "snapshot");
        if index == 0 {
            assert!(!concern.contains_key("atClusterTime"));
        } else {
            assert_eq!(
                concern.get_timestamp("atClusterTime").unwrap(),
                SNAPSHOT_TIME
            );
        }
    }
}

#[tokio::test]
async fn a_reader_sees_one_snapshot() {
    let (agent, sandbox, rows) = finished_turn();
    let work = work_from_turn(&agent, &sandbox, &rows).unwrap();
    let source = source(Ok(Some(vec![])));
    let stored = || batch("agent_suggestions", [document(&work).unwrap()]);
    let read = async |mut replies: Vec<Document>| {
        replies[0] = first_snapshot_reply(std::mem::take(&mut replies[0]));
        let peer = Peer::start(replies).await;
        let store = CoreStore::new(peer.client.database("peer"));
        let reading = store.read_suggestion(&source, &work.owner, &work.agent_id, &work.scope);
        (reading.await.unwrap(), peer.commands())
    };

    let (missing, commands) = read(vec![batch("agent_suggestions", [])]).await;
    assert_eq!(missing.status, SuggestionStatus::Unavailable);
    assert!(missing.set.is_none() && missing.observation.is_none());
    assert_eq!(targets(&commands), ["agent_suggestions"]);
    one_snapshot(&commands);

    let (current, commands) = read(vec![
        stored(),
        found("agents", "agent"),
        found("sandboxes", "sandbox"),
        batch("agent_commands", []),
    ])
    .await;
    assert_eq!(current, work.reading(true));
    let all = ["agent_suggestions", "agents", "sandboxes", "agent_commands"];
    assert_eq!(targets(&commands), all);
    one_snapshot(&commands);

    let (past, commands) = read(vec![stored(), batch("agents", [])]).await;
    assert_eq!(past, work.reading(false));
    assert_ne!(past, current);
    assert_eq!(targets(&commands), all[..2]);
    one_snapshot(&commands);
}

#[tokio::test]
async fn only_a_ready_result_names_its_sandbox() {
    assert!(suggestion_has_result(true, true));
    assert!(!suggestion_has_result(true, false));
    assert!(!suggestion_has_result(false, true));
    let (agent, sandbox, rows) = finished_turn();
    let claim = work_from_turn(&agent, &sandbox, &rows).unwrap();
    let source = source(Ok(Some(vec![])));
    let peer = Peer::start(vec![
        first_snapshot_reply(found("agents", "agent")),
        found("sandboxes", "sandbox"),
        batch("agent_commands", []),
    ])
    .await;
    let store = CoreStore::new(peer.client.database("peer"));
    let parent = store.suggestion_parent(&source, &claim, &result()).await;
    assert_eq!(parent.unwrap(), Some(sandbox));
    one_snapshot(&peer.commands());

    // Nothing is read for a result without replies or without success.
    let (mut empty, mut failed) = (result(), result());
    empty.set = None;
    failed.status = SuggestionStatus::Unavailable;
    for completion in [empty, failed] {
        let parent = store.suggestion_parent(&source, &claim, &completion).await;
        assert_eq!(parent.unwrap(), None);
        assert!(peer.commands().is_empty());
    }
}
