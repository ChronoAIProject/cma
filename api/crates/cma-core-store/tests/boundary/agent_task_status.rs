//! The task status of an Agent, read alone and in a batch against a recording peer.
use super::agent_log_events::every_event;
use super::mongo_peer::{found, Peer};
use cma_core_store::{
    agent_commands::records,
    agent_log_codec::log_document,
    agent_task_status::{
        active_starts,
        batch::{pipeline, read_batch, read_many},
        index, read_with_turn,
        rules::{
            column_read, completed_turn, evidence_needed, row_read, EvidenceSize, GapRange,
            LatestEvent, RowRead,
        },
        Observation,
    },
};
use layer2_core::sandbox::{
    store::SandboxStoreError, Agent, AgentLogEntry, AgentLogKind, AgentStatus, AgentTaskStatus,
};
use layer2_core::AgentId;
use mongodb::bson::{doc, Bson, Document};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

const STARTED: &str = "2026-09-05T00:31:00Z";
const COMPLETED: &str = "2026-09-05T00:32:00Z";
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

fn agent() -> Agent {
    let mut agent = super::retained_decisions::agent();
    agent.conversation.last_seq = 9;
    agent.conversation.active_turn = None;
    agent.conversation.first_message = None;
    agent.conversation.operation = None;
    agent
}

fn entry(agent: &Agent, seq: u64, at: &str, kind: AgentLogKind) -> Document {
    log_document(&AgentLogEntry {
        agent_id: agent.id.clone(),
        seq,
        appended_at: at.into(),
        kind,
    })
    .unwrap()
}

fn started(agent: &Agent, seq: u64, turn_sequence: u64) -> Document {
    let kind = AgentLogKind::TurnStarted {
        turn_sequence,
        model: None,
        origin_key: None,
    };
    entry(agent, seq, STARTED, kind)
}

fn completed(agent: &Agent, seq: u64) -> Document {
    let kind = AgentLogKind::TurnCompleted { turn_sequence: 5 };
    entry(agent, seq, COMPLETED, kind)
}

fn gap(agent: &Agent) -> Document {
    entry(
        agent,
        6,
        STARTED,
        AgentLogKind::ConversationGap { frames: 1 },
    )
}

fn pending_command() -> Document {
    records::document(&super::command_row_authority::command()).unwrap()
}

/// Answer the three single lookups: the last event, a gap and a pending command.
fn single(
    latest: Option<Document>,
    gap: Option<Document>,
    pending: Option<Document>,
) -> impl Fn(&Document) -> Option<Document> + Send + Sync {
    move |command| {
        let filter = command.get_document("filter").ok()?;
        let row = match command.get_str("find").unwrap() {
            "agent_commands" => &pending,
            _ if filter.contains_key("seq") => &gap,
            _ => &latest,
        };
        found(command, row.iter().cloned().collect())
    }
}

fn selected(command: &Document) -> Vec<Bson> {
    let first = command.get_array("pipeline").unwrap()[0]
        .as_document()
        .unwrap();
    let ids = first
        .get_document("$match")
        .unwrap()
        .get_document("_id")
        .unwrap();
    ids.get_array("$in").unwrap().clone()
}

/// Answer a batch with the same columns for each selected Agent.
fn batched(command: &Document, columns: &Document) -> Option<Document> {
    let row = |id| {
        let mut row = columns.clone();
        row.insert("_id", id);
        row
    };
    found(command, selected(command).into_iter().map(row).collect())
}

async fn observe(peer: &Peer, agent: &Agent) -> Result<Observation, SandboxStoreError> {
    let mut session = peer.client.start_session().await.unwrap();
    read_with_turn(&peer.store(), agent, &mut session).await
}

async fn starts(peer: &Peer, agent: &Agent) -> Result<HashMap<AgentId, String>, SandboxStoreError> {
    let mut session = peer.client.start_session().await.unwrap();
    active_starts(&peer.store(), std::slice::from_ref(agent), &mut session).await
}

fn invalid_batch() -> SandboxStoreError {
    SandboxStoreError::Corrupt("task status batch evidence is invalid".into())
}

#[test]
fn the_index_serves_agent_type_and_reverse_sequence() {
    let index = index();
    assert_eq!(
        index.keys,
        doc! {"agent_id": 1, "record.kind.type": 1, "seq": -1}
    );
    let options = index.options.unwrap();
    assert_eq!(options.name.as_deref(), Some("agent_log_task_status"));
    assert_eq!(
        (options.unique, options.partial_filter_expression),
        (None, None)
    );
}

#[test]
fn only_a_ready_agent_needs_the_log() {
    for status in STATUSES {
        assert_eq!(evidence_needed(status, false), status == AgentStatus::Ready);
        assert!(evidence_needed(status, true), "{status:?}");
    }
}

#[test]
fn a_gap_lies_inside_the_completed_turn() {
    let event = |sequence, completed| {
        completed_turn(
            Some(LatestEvent {
                sequence,
                completed,
            }),
            9,
        )
    };
    let range = |before| Some(GapRange { after: 5, before });
    assert_eq!(event(8, Some(5)), range(8));
    assert_eq!(event(9, Some(5)), range(9), "at the head");
    assert_eq!(event(10, Some(5)), None, "after the head");
    assert_eq!(event(8, None), None, "not completed");
    assert_eq!(completed_turn(None, 9), None);
}

#[tokio::test]
async fn a_ready_agent_is_read_with_up_to_three_lookups() {
    let agent = agent();
    let (gap, command) = (Some(gap(&agent)), Some(pending_command()));
    let done = |seq| Some(completed(&agent, seq));
    for (name, latest, gap, pending, lookups, status, turn) in [
        (
            "no event",
            None,
            None,
            None,
            2,
            AgentTaskStatus::Unknown,
            None,
        ),
        (
            "started",
            Some(started(&agent, 8, 5)),
            None,
            None,
            2,
            AgentTaskStatus::Working,
            Some(5),
        ),
        (
            "completed",
            done(8),
            None,
            None,
            3,
            AgentTaskStatus::Completed,
            Some(5),
        ),
        (
            "at the head",
            done(9),
            None,
            None,
            3,
            AgentTaskStatus::Completed,
            Some(5),
        ),
        (
            "with a gap",
            done(8),
            gap.clone(),
            None,
            3,
            AgentTaskStatus::Failed,
            Some(5),
        ),
        (
            "after the head",
            done(10),
            gap,
            None,
            2,
            AgentTaskStatus::Unknown,
            None,
        ),
        (
            "with a command",
            done(8),
            None,
            command,
            3,
            AgentTaskStatus::Working,
            Some(5),
        ),
    ] {
        let before = latest
            .as_ref()
            .map(|row: &Document| row.get_i64("seq").unwrap());
        let peer = Peer::start(single(latest, gap, pending)).await;
        assert_eq!(
            observe(&peer, &agent).await.unwrap(),
            (status, turn),
            "{name}"
        );
        let sent = peer.sent();
        assert_eq!(sent.len(), lookups, "{name}");
        for command in &sent {
            let limit = records::integer(command.get("maxTimeMS").unwrap());
            assert_eq!(limit, Some(10_000), "{name}");
            assert_eq!(command.get("lsid"), sent[0].get("lsid"));
        }
        let (pending, log) = sent.split_last().unwrap();
        assert_eq!(pending.get_str("find").unwrap(), "agent_commands");
        assert_eq!(
            pending.get_document("filter").unwrap(),
            &doc! {"agent_id": "agt_fixture", "status": {"$in": ["queued", "in_progress", "waiting_action"]}}
        );
        let events = doc! {"agent_id": "agt_fixture", "record.kind.type": {"$in": ["created", "turn_started", "turn_completed", "turn_failed", "turn_interrupted", "conversation_gap"]}};
        let inside = doc! {"agent_id": "agt_fixture", "seq": {"$gt": 5_i64, "$lt": before}, "record.kind.type": "conversation_gap"};
        for (command, filter) in log.iter().zip([events, inside]) {
            assert_eq!(command.get_str("find").unwrap(), "agent_log");
            assert_eq!(command.get_document("filter").unwrap(), &filter, "{name}");
            assert_eq!(command.get_document("sort").unwrap(), &doc! {"seq": -1});
        }
    }
    // The status of every other Agent is known from its own row.
    let peer = Peer::start(single(None, None, None)).await;
    for status in STATUSES {
        let mut agent = agent.clone();
        agent.status = status;
        if status != AgentStatus::Ready {
            let expected = AgentTaskStatus::from_latest(&agent, None, None, false);
            assert_eq!(observe(&peer, &agent).await.unwrap(), (expected, None));
        }
    }
    assert!(peer.sent().is_empty());
}

#[tokio::test]
async fn every_event_keeps_its_own_turn() {
    let mut agent = agent();
    agent.conversation.last_seq = 40;
    for (name, kind) in every_event() {
        let row = entry(&agent, 30, STARTED, kind);
        // Only a completed turn is followed by the lookup of a gap behind its own start.
        agent.conversation.active_turn = None;
        let peer = Peer::start(single(Some(row.clone()), None, None)).await;
        if name == "Historical" {
            // A retained event without a known form is refused, not judged.
            assert!(observe(&peer, &agent).await.is_err());
            continue;
        }
        observe(&peer, &agent).await.unwrap();
        let ranges: Vec<_> = peer
            .sent()
            .iter()
            .filter_map(|command| {
                let filter = command.get_document("filter").unwrap();
                filter.get_document("seq").ok().cloned()
            })
            .collect();
        let expected = (name == "TurnCompleted").then(|| doc! {"$gt": 13_i64, "$lt": 30_i64});
        assert_eq!(ranges, Vec::from_iter(expected), "{name}");

        // Only the start of the active turn tells when it began.
        let peer = Peer::start(move |command| found(command, vec![row.clone()])).await;
        for turn in 11..=18 {
            agent.conversation.active_turn = Some(turn);
            let began = (name == "TurnStarted" && turn == 11).then(|| STARTED.to_owned());
            let read = starts(&peer, &agent).await.unwrap();
            assert_eq!(read.get(&agent.id), began.as_ref(), "{name} at {turn}");
        }
    }
}

#[tokio::test]
async fn an_unreadable_answer_keeps_its_own_error() {
    let agent = agent();
    for refused in 1..=3 {
        let row = completed(&agent, 8);
        let count = Mutex::new(0);
        let peer = Peer::start(move |command| {
            let mut count = count.lock().unwrap();
            *count += 1;
            if *count == refused {
                return Some(doc! {"ok": 0, "code": 8000, "errmsg": "lookup refused"});
            }
            single(Some(row.clone()), None, None)(command)
        })
        .await;
        match observe(&peer, &agent).await {
            Err(SandboxStoreError::Unavailable(text)) => {
                assert!(text.contains("lookup refused"), "{text}");
            }
            other => panic!("lookup {refused}: {other:?}"),
        }
        assert_eq!(peer.sent().len(), refused);
    }
    let mut damaged = completed(&agent, 8);
    damaged.insert("seq", 7_i64);
    let peer = Peer::start(single(Some(damaged), None, None)).await;
    let answer = observe(&peer, &agent).await;
    assert!(matches!(answer, Err(SandboxStoreError::Corrupt(_))));

    let damaged = Some(doc! {"_id": "command-1"});
    let peer = Peer::start(single(Some(completed(&agent, 8)), None, damaged)).await;
    assert_eq!(
        observe(&peer, &agent).await,
        Err(SandboxStoreError::Corrupt(
            "task command evidence is invalid".into()
        ))
    );
}

#[tokio::test]
async fn current_turn_lookup_cannot_cross_agent_or_confirmed_history_boundaries() {
    let mut agent = agent();
    let peer = Peer::start(|command| found(command, vec![])).await;
    assert!(starts(&peer, &agent).await.unwrap().is_empty());
    assert!(peer.sent().is_empty(), "no active turn");

    (agent.conversation.active_turn, agent.conversation.last_seq) = (Some(7), 23);
    assert!(starts(&peer, &agent).await.unwrap().is_empty());
    let sent = peer.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].get_str("find").unwrap(), "agent_log");
    assert_eq!(sent[0].get_str("hint").unwrap(), "agent_log_task_status");
    assert_eq!(sent[0].get_document("sort").unwrap(), &doc! {"seq": -1});
    assert_eq!(
        sent[0].get_document("filter").unwrap(),
        &doc! {"agent_id": "agt_fixture", "record.kind.type": "turn_started", "record.kind.turn_sequence": 7_i64, "seq": {"$lte": 23_i64}}
    );
    for (turn, head) in [(u64::MAX, 23), (7, u64::MAX)] {
        let mut large = agent.clone();
        (large.conversation.active_turn, large.conversation.last_seq) = (Some(turn), head);
        let answer = starts(&peer, &large).await;
        assert!(matches!(answer, Err(SandboxStoreError::Corrupt(_))));
    }
    assert!(peer.sent().is_empty(), "refused before the read");

    // The peer answers past its filter: only the start of this Agent, turn and history counts.
    let mut foreign = agent.clone();
    foreign.id = AgentId("agt_foreign".into());
    for (name, row, accepted) in [
        ("own", started(&agent, 23, 7), true),
        ("after the head", started(&agent, 24, 7), false),
        ("another turn", started(&agent, 23, 8), false),
        ("another Agent", started(&foreign, 23, 7), false),
    ] {
        let peer = Peer::start(move |command| found(command, vec![row.clone()])).await;
        let read = starts(&peer, &agent).await.unwrap();
        let expected = accepted.then(|| (agent.id.clone(), STARTED.to_owned()));
        assert_eq!(read, HashMap::from_iter(expected), "{name}");
    }
}

#[tokio::test]
async fn a_batch_looks_up_only_what_its_caller_needs() {
    let ready = agent();
    let mut paused = agent();
    (paused.id, paused.status) = (AgentId("agt_paused".into()), AgentStatus::Paused);
    let columns = doc! {
        "last_seq": 9_i64,
        "latest": {"large": false, "document": completed(&ready, 8)},
        "activity": [completed(&ready, 8)],
        "activity_gap": [],
        "activity_start": [started(&ready, 5, 5)],
    };
    let peer = Peer::start(move |command| batched(command, &columns)).await;
    let mut session = peer.client.start_session().await.unwrap();
    for (activity, queried) in [(false, 1), (true, 2)] {
        let read = read_batch(&peer.store(), [&ready, &paused], &mut session, activity)
            .await
            .unwrap();
        let sent = peer.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].get_str("aggregate").unwrap(), "agents");
        let ids = ["agt_fixture", "agt_paused"].map(|id| Bson::String(id.into()));
        assert_eq!(selected(&sent[0]), ids[..queried]);
        assert_eq!(
            read[&ready.id].observation,
            (AgentTaskStatus::Completed, Some(5))
        );
        assert_eq!(
            read[&paused.id].observation,
            (AgentTaskStatus::Paused, None)
        );
        let at = read[&ready.id].activity_at.as_deref();
        assert_eq!(at, activity.then_some(COMPLETED));
        assert_eq!(read[&ready.id].task_started_at, None);
        assert_eq!(read.len(), 2);
    }
    let statuses = read_many(&peer.store(), [&ready, &paused], &mut session)
        .await
        .unwrap();
    assert_eq!(
        statuses,
        HashMap::from([
            (ready.id.clone(), AgentTaskStatus::Completed),
            (paused.id.clone(), AgentTaskStatus::Paused),
        ])
    );

    let lookups = |activity| {
        let stages = pipeline(&[&ready], activity);
        let of = stages[1].get_document("$project").unwrap();
        let of = of.get("status_agent_id").unwrap().clone();
        let lookups: Vec<_> = stages
            .into_iter()
            .filter_map(|stage| stage.get_document("$lookup").ok().cloned())
            .collect();
        (of, lookups)
    };
    let names = |lookups: &[Document]| -> Vec<String> {
        let name = |lookup: &Document| lookup.get_str("as").unwrap().to_owned();
        lookups.iter().map(name).collect()
    };
    let (of, status) = lookups(false);
    assert_eq!(of, Bson::String("$_id".into()));
    assert_eq!(names(&status), ["latest", "gap", "pending"]);
    let large = doc! {"$gt": [{"$bsonSize": "$$ROOT"}, 65_536_i32]};
    let bounded = doc! {"$replaceWith": {"large": large.clone(), "document": {"$cond": [large, Bson::Null, "$$ROOT"]}}};
    for lookup in &status {
        let last = lookup.get_array("pipeline").unwrap().last();
        assert_eq!(last, Some(&Bson::Document(bounded.clone())));
        assert_eq!(lookup.get_str("localField").unwrap(), "status_agent_id");
    }
    let (of, both) = lookups(true);
    assert_eq!(
        of,
        Bson::Document(doc! {"$cond": [{"$eq": ["$status", "ready"]}, "$_id", false]})
    );
    assert_eq!(both[..3], status);
    assert_eq!(
        names(&both[3..]),
        ["activity", "activity_gap", "activity_start"]
    );
}

#[tokio::test]
async fn the_first_unfit_column_decides() {
    let agent = agent();
    let documents = [
        ("latest", completed(&agent, 8)),
        ("gap", gap(&agent)),
        ("pending", pending_command()),
    ];
    let columns = Arc::new(Mutex::new(Document::new()));
    let (answer, alone) = (Arc::clone(&columns), started(&agent, 8, 5));
    let peer = Peer::start(move |command| {
        if command.contains_key("aggregate") {
            return batched(command, &answer.lock().unwrap());
        }
        single(Some(alone.clone()), None, None)(command)
    })
    .await;
    let mut session = peer.client.start_session().await.unwrap();
    let sizes = [
        EvidenceSize::Absent,
        EvidenceSize::Fits,
        EvidenceSize::Large,
        EvidenceSize::Unreadable,
    ];
    let reads = [
        RowRead::Decode,
        RowRead::Decode,
        RowRead::Sequential,
        RowRead::Refuse,
    ];
    assert_eq!(sizes.map(column_read), reads);
    for at in 0..sizes.len().pow(3) {
        let picked = [at % 4, at / 4 % 4, at / 16];
        let mut row = Document::new();
        for ((name, document), pick) in documents.iter().zip(picked) {
            let column = match sizes[pick] {
                EvidenceSize::Absent => continue,
                EvidenceSize::Fits => doc! {"large": false, "document": document.clone()},
                EvidenceSize::Large => doc! {"large": true, "document": Bson::Null},
                EvidenceSize::Unreadable => doc! {"large": 0_i32, "document": document.clone()},
            };
            row.insert(*name, column);
        }
        let unfit = picked.into_iter().find(|pick| *pick > 1);
        let expected = unfit.map_or(RowRead::Decode, |pick| reads[pick]);
        let [latest, gap, pending] = picked.map(|pick| sizes[pick]);
        assert_eq!(row_read(latest, gap, pending), expected, "{picked:?}");

        *columns.lock().unwrap() = row;
        let read = read_batch(&peer.store(), [&agent], &mut session, false)
            .await
            .map(|read| read[&agent.id].observation);
        let lookups = peer.sent().len() - 1;
        match expected {
            // The peer has a started turn for the single lookups and a completed one in the batch.
            RowRead::Decode => {
                let status = match picked {
                    [0, _, 0] => (AgentTaskStatus::Unknown, None),
                    [0, _, _] => (AgentTaskStatus::Working, None),
                    [_, _, 1] => (AgentTaskStatus::Working, Some(5)),
                    [_, 1, _] => (AgentTaskStatus::Failed, Some(5)),
                    _ => (AgentTaskStatus::Completed, Some(5)),
                };
                assert_eq!((read, lookups), (Ok(status), 0), "{picked:?}");
            }
            RowRead::Sequential => {
                let status = (AgentTaskStatus::Working, Some(5));
                assert_eq!((read, lookups), (Ok(status), 2), "{picked:?}");
            }
            RowRead::Refuse => {
                assert_eq!((read, lookups), (Err(invalid_batch()), 0), "{picked:?}");
            }
        }
    }
    for (name, _) in &documents {
        for value in [
            Bson::Int32(1),
            Bson::Null,
            Bson::Document(doc! {}),
            Bson::Document(doc! {"large": "false"}),
            Bson::Document(doc! {"large": false}),
            Bson::Document(doc! {"large": false, "document": Bson::Null}),
        ] {
            *columns.lock().unwrap() = doc! {*name: value.clone()};
            let read = read_batch(&peer.store(), [&agent], &mut session, false).await;
            assert_eq!(read.err(), Some(invalid_batch()), "{name}: {value}");
        }
    }
    let damaged = doc! {"large": false, "document": {"_id": "command-1"}};
    *columns.lock().unwrap() = doc! {"pending": damaged};
    let read = read_batch(&peer.store(), [&agent], &mut session, false).await;
    assert_eq!(read.err(), Some(invalid_batch()));
}

#[tokio::test]
async fn a_batch_needs_exactly_one_row_for_each_agent() {
    let agent = agent();
    let own = doc! {"_id": "agt_fixture"};
    let foreign = doc! {"_id": "agt_foreign"};
    for rows in [
        vec![],
        vec![foreign.clone()],
        vec![own.clone(), foreign],
        vec![own.clone(), own],
        vec![doc! {}],
        vec![doc! {"_id": 7_i64}],
    ] {
        let name = format!("{rows:?}");
        let peer = Peer::start(move |command| found(command, rows.clone())).await;
        let mut session = peer.client.start_session().await.unwrap();
        let read = read_batch(&peer.store(), [&agent], &mut session, false).await;
        assert_eq!(read.err(), Some(invalid_batch()), "{name}");
    }

    let agents: Vec<_> = (0..101)
        .map(|index| {
            let mut agent = agent.clone();
            agent.id = AgentId(format!("agt_{index:03}"));
            agent
        })
        .collect();
    let peer = Peer::start(|command| batched(command, &doc! {})).await;
    let mut session = peer.client.start_session().await.unwrap();
    let read = read_batch(&peer.store(), &agents, &mut session, false)
        .await
        .unwrap();
    assert_eq!(read.len(), 101);
    let pages: Vec<_> = peer
        .sent()
        .iter()
        .map(|sent| selected(sent).len())
        .collect();
    assert_eq!(pages, [100, 1]);
}

#[tokio::test]
async fn task_status_uses_only_the_selected_agent_and_gap_interval() {
    let agent = agent();
    let mut foreign = agent.clone();
    foreign.id.0.push_str("_foreign");
    let unrelated = AgentLogKind::AgentMessage {
        content: "unrelated".into(),
    };
    for row in [completed(&foreign, 8), entry(&agent, 8, STARTED, unrelated)] {
        let peer = Peer::start(single(Some(row), None, None)).await;
        assert_eq!(
            observe(&peer, &agent).await.unwrap(),
            (AgentTaskStatus::Unknown, None)
        );
        assert_eq!(peer.sent().len(), 2);
    }
    for (agent, sequence, kind) in [
        (&foreign, 6, AgentLogKind::ConversationGap { frames: 1 }),
        (&agent, 5, AgentLogKind::ConversationGap { frames: 1 }),
        (&agent, 8, AgentLogKind::ConversationGap { frames: 1 }),
        (&agent, 6, AgentLogKind::TurnCompleted { turn_sequence: 5 }),
    ] {
        let gap = entry(agent, sequence, STARTED, kind);
        let own = self::agent();
        let peer = Peer::start(single(Some(completed(&own, 8)), Some(gap), None)).await;
        assert_eq!(
            observe(&peer, &own).await.unwrap(),
            (AgentTaskStatus::Completed, Some(5))
        );
        assert_eq!(peer.sent().len(), 3);
    }
}
