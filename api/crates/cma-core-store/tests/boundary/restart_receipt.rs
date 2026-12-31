//! The recorded connection and the published log of a finished restart, with real rows and Opens.
use super::{
    history_log::HistoryLog,
    mongo_peer::{found, Peer},
    startup_open_codec,
};
use cma_core_store::{
    agent_log_codec::log_document,
    agent_restart_receipt::{
        decode, load_restart_connection, records, rules::*, RecordedRestart,
        RestartConnectionStore, CONNECTION_FIELD,
    },
    agent_restart_work::{receipt_key, HISTORICAL_RUNTIME},
};
use cma_kit_mongo::record_bson;
use layer2_core::{
    sandbox::{
        store::{AgentControlStoreError, SandboxStoreError},
        Agent, AgentLogEntry, AgentLogKind, AgentStatus, Sandbox,
    },
    OperationClaim, SubjectId,
};
use layer3_adapter::{AgentOpenRequest, AgentProcessAction, AgentSlot, RuntimeOptions};
use mongodb::{
    bson::{deserialize_from_bson, doc, Bson, Document},
    options::WriteConcern,
};
use std::time::{Duration, SystemTime};

const STATUSES: [(AgentStatus, bool); 11] = [
    (AgentStatus::Starting, false),
    (AgentStatus::Ready, true),
    (AgentStatus::Working, true),
    (AgentStatus::WaitingApproval, true),
    (AgentStatus::Paused, true),
    (AgentStatus::Stopping, false),
    (AgentStatus::Stopped, false),
    (AgentStatus::Restarting, false),
    (AgentStatus::Deleting, false),
    (AgentStatus::Failed, false),
    (AgentStatus::Deleted, false),
];

#[test]
fn only_an_unchanged_open_agent_keeps_its_connection() {
    for (status, open) in STATUSES {
        let kept = if open {
            Connection::Stored(7)
        } else {
            Connection::Refused
        };
        assert_eq!(recorded_connection(true, Some(7), status), kept);
        assert_eq!(
            recorded_connection::<u8>(true, None, status),
            Connection::Absent
        );
        for stored in [Some(7), None] {
            assert_eq!(
                recorded_connection(false, stored, status),
                Connection::Refused
            );
        }
    }
}

#[test]
fn a_runtime_is_known_by_all_its_parts() {
    for generation in [None, Some(3)] {
        for boot in [None, Some("boot")] {
            for home in [None, Some("home")] {
                let expected = match (generation, boot, home) {
                    (Some(3), Some("boot"), Some("home")) => Some((3, "boot", "home")),
                    _ => None,
                };
                assert_eq!(retained_runtime(generation, boot, home), expected);
            }
        }
    }
}

#[test]
fn a_connection_resumes_the_present_conversation() {
    for (open, agent, resumes) in [
        (Some("first"), Some("first"), true),
        (Some("first"), Some("second"), false),
        (Some("first"), None, false),
        (None, Some("first"), false),
        (None, None, false),
    ] {
        assert_eq!(resumes_conversation(open, agent), resumes);
    }
}

fn ready() -> Agent {
    let mut agent = super::retained_decisions::agent();
    agent.conversation.conversation_id = Some("kept-conversation".into());
    agent
}

fn open(agent: &Agent, conversation: Option<&str>) -> AgentOpenRequest {
    AgentOpenRequest::new(
        AgentProcessAction::Open.operation_id(agent.id.as_str(), 2),
        RuntimeOptions {
            slot: AgentSlot::new(agent.id.as_str()),
            working_directory: "/home/cma/project/.worktrees/fixture".into(),
            home_directory: "/home/cma/.cma/agents/fixture/home".into(),
            ..RuntimeOptions::default()
        },
        conversation.map(str::to_owned),
    )
}

/// The Sandbox of the Agent, with a runtime and an attached Home.
fn sandbox() -> Sandbox {
    startup_open_codec::claim().sandbox
}

/// The Open of an older restart, which also names the runtime of this Sandbox.
fn older(open: &AgentOpenRequest, sandbox: &Sandbox) -> Bson {
    let runtime = sandbox.runtime.as_ref().unwrap();
    let home = sandbox.lifecycle.home.as_ref().unwrap();
    let mut value = record_bson(open).unwrap();
    value.as_document_mut().unwrap().insert(
        HISTORICAL_RUNTIME,
        doc! {
            "runtime": {
                "sandbox_id": sandbox.id.as_str(),
                "generation": i64::try_from(runtime.provision_generation.unwrap()).unwrap(),
                "home_identity": home.attachment().unwrap().identity().unwrap(),
            },
            "boot_id": runtime.boot_id.as_deref().unwrap(),
        },
    );
    value
}

fn read<T: serde::de::DeserializeOwned>(row: &Document) -> Result<T, SandboxStoreError> {
    deserialize_from_bson(row.get("record").cloned().unwrap_or(Bson::Null))
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

/// The rows that the database holds.
struct Rows {
    agent: Option<Document>,
    sandbox: Option<Sandbox>,
    answers: bool,
}

impl Rows {
    fn new(agent: &Agent, connection: Option<Bson>) -> Self {
        let mut row = doc! {"_id": agent.id.as_str(), "record": record_bson(agent).unwrap()};
        if let Some(connection) = connection {
            row.insert(CONNECTION_FIELD, connection);
        }
        Self {
            agent: Some(row),
            sandbox: Some(sandbox()),
            answers: true,
        }
    }

    /// Return the connection for this Agent and the filters of the reads.
    async fn load(
        self,
        agent: &Agent,
    ) -> (
        Result<Option<AgentOpenRequest>, SandboxStoreError>,
        Vec<(String, Document)>,
    ) {
        let sandbox = self
            .sandbox
            .map(|sandbox| doc! {"record": record_bson(&sandbox).unwrap()});
        let (row, answers) = (self.agent, self.answers);
        let peer = Peer::start(move |command| {
            if !answers {
                return Some(doc! {"ok": 0, "code": 8000, "errmsg": "refused"});
            }
            let rows = if command.get_str("find").ok() == Some("agents") {
                row.clone()
            } else {
                sandbox.clone()
            };
            found(command, rows.into_iter().collect())
        })
        .await;
        let database = peer.client.database("peer_fixture");
        let store = RestartConnectionStore {
            client: &peer.client,
            agents: &database.collection("agents"),
            sandboxes: &database.collection("sandboxes"),
            read_agent: read::<Agent>,
            read_sandbox: read::<Sandbox>,
        };
        let result = load_restart_connection(store, agent).await;
        let reads = peer
            .sent()
            .into_iter()
            .map(|command| {
                let level = command.get_document("readConcern").unwrap();
                assert_eq!(level.get_str("level").ok(), Some("snapshot"));
                let collection = command.get_str("find").unwrap().to_owned();
                (collection, command.get_document("filter").unwrap().clone())
            })
            .collect();
        (result, reads)
    }
}

fn answer(result: Result<Option<AgentOpenRequest>, SandboxStoreError>) -> &'static str {
    match result {
        Ok(Some(_)) => "open",
        Ok(None) => "none",
        Err(SandboxStoreError::Conflict) => "conflict",
        Err(SandboxStoreError::NotFound) => "missing",
        Err(SandboxStoreError::Corrupt(_)) => "corrupt",
        Err(SandboxStoreError::Unavailable(text)) => {
            assert!(text.contains("refused"), "{text}");
            "unavailable"
        }
        Err(_) => "other",
    }
}

#[tokio::test]
async fn a_connection_needs_an_unchanged_open_agent() {
    let agent_read = |agent: &Agent| vec![("agents".into(), doc! {"_id": agent.id.as_str()})];
    for (status, usable) in STATUSES {
        let mut agent = ready();
        agent.status = status;
        let kept = open(&agent, Some("kept-conversation"));
        let rows = Rows::new(&agent, Some(record_bson(&kept).unwrap()));
        let (result, reads) = rows.load(&agent).await;
        assert_eq!(reads, agent_read(&agent), "{status:?}");
        if usable {
            assert_eq!(result.unwrap(), Some(kept), "{status:?}");
        } else {
            assert_eq!(answer(result), "conflict", "{status:?}");
        }
        let (result, _) = Rows::new(&agent, None).load(&agent).await;
        assert_eq!(answer(result), "none", "{status:?}");
    }
    let agent = ready();
    let kept = record_bson(&open(&agent, Some("kept-conversation"))).unwrap();
    let mut changed = agent.clone();
    changed.revision += 1;
    let mut unnamed = agent.clone();
    unnamed.conversation.conversation_id = None;
    let with = |connection: Bson| Rows::new(&agent, Some(connection));
    let without_row = Rows {
        agent: None,
        ..with(kept.clone())
    };
    let without_record = Rows {
        agent: Some(doc! {"_id": agent.id.as_str()}),
        ..with(kept.clone())
    };
    let silent = Rows {
        answers: false,
        ..with(kept.clone())
    };
    let other = record_bson(&open(&agent, Some("another"))).unwrap();
    let new = record_bson(&open(&agent, None)).unwrap();
    for (name, rows, agent, expected) in [
        ("changed", with(kept.clone()), &changed, "conflict"),
        (
            "changed without a connection",
            Rows::new(&agent, None),
            &changed,
            "conflict",
        ),
        ("no Agent", without_row, &agent, "missing"),
        ("an unreadable Agent", without_record, &agent, "corrupt"),
        ("no answer", silent, &agent, "unavailable"),
        ("another conversation", with(other), &agent, "conflict"),
        ("no conversation", with(new.clone()), &agent, "conflict"),
        (
            "neither conversation",
            Rows::new(&unnamed, Some(new)),
            &unnamed,
            "conflict",
        ),
        (
            "an unreadable connection",
            with(Bson::Int64(1)),
            &agent,
            "corrupt",
        ),
    ] {
        let (result, reads) = rows.load(agent).await;
        assert_eq!(answer(result), expected, "{name}");
        assert_eq!(reads.len(), 1, "{name}");
    }
}

#[tokio::test]
async fn an_older_connection_needs_its_whole_present_runtime() {
    let agent = ready();
    let kept = open(&agent, Some("kept-conversation"));
    let value = older(&kept, &sandbox());
    let (result, reads) = Rows::new(&agent, Some(value.clone())).load(&agent).await;
    assert_eq!(result.unwrap(), Some(kept));
    let parent = doc! {"_id": agent.sandbox_id.as_str(), "owner": agent.owner.as_str()};
    let expected = [
        ("agents".to_owned(), doc! {"_id": agent.id.as_str()}),
        ("sandboxes".to_owned(), parent),
    ];
    assert_eq!(reads, expected);

    let changes: [(&str, fn(&mut Sandbox), &str); 9] = [
        ("no runtime", |sandbox| sandbox.runtime = None, "conflict"),
        (
            "no generation",
            |sandbox| sandbox.runtime.as_mut().unwrap().provision_generation = None,
            "conflict",
        ),
        (
            "another generation",
            |sandbox| sandbox.runtime.as_mut().unwrap().provision_generation = Some(13),
            "conflict",
        ),
        (
            "no boot",
            |sandbox| sandbox.runtime.as_mut().unwrap().boot_id = None,
            "conflict",
        ),
        (
            "another boot",
            |sandbox| sandbox.runtime.as_mut().unwrap().boot_id = Some("f".repeat(32)),
            "conflict",
        ),
        (
            "no Home",
            |sandbox| sandbox.lifecycle.home = None,
            "conflict",
        ),
        (
            "a detached Home",
            |sandbox| sandbox.lifecycle.home.as_mut().unwrap().receipt = None,
            "conflict",
        ),
        (
            "another Home",
            |sandbox| {
                let home = sandbox.lifecycle.home.as_mut().unwrap();
                home.receipt.as_mut().unwrap().storage_generation = "uid-other".into();
            },
            "conflict",
        ),
        (
            "a Home of another request",
            |sandbox| {
                let home = sandbox.lifecycle.home.as_mut().unwrap();
                home.receipt.as_mut().unwrap().request_sha256 = "0".repeat(64);
            },
            "corrupt",
        ),
    ];
    for (name, change, expected) in changes {
        let mut rows = Rows::new(&agent, Some(value.clone()));
        change(rows.sandbox.as_mut().unwrap());
        let (result, reads) = rows.load(&agent).await;
        assert_eq!(answer(result), expected, "{name}");
        assert_eq!(reads.len(), 2, "{name}");
    }
    let rows = Rows {
        sandbox: None,
        ..Rows::new(&agent, Some(value))
    };
    assert_eq!(answer(rows.load(&agent).await.0), "conflict", "no Sandbox");
}

fn log(agent: &Agent) -> Vec<AgentLogEntry> {
    (4..=6)
        .map(|seq| AgentLogEntry {
            agent_id: agent.id.clone(),
            seq,
            appended_at: "2026-12-31T00:00:00Z".into(),
            kind: AgentLogKind::Stopped {
                reason: "owner".into(),
            },
        })
        .collect()
}

#[tokio::test]
async fn a_published_restart_is_stored_entry_by_entry() {
    let agent = ready();
    let absent = AgentControlStoreError::Unavailable(
        "agent control commit remained unknown: restart publication is absent".into(),
    );
    let changes: [(&str, fn(&mut Vec<Document>), usize); 4] = [
        ("stored", |_| (), 3),
        (
            "another entry",
            |rows| {
                rows[1].insert("seq", 9_i64);
            },
            2,
        ),
        ("a missing entry", |rows| drop(rows.remove(1)), 2),
        ("no entry", Vec::clear, 1),
    ];
    for (name, change, reads) in changes {
        let mut rows: Vec<_> = log(&agent)
            .iter()
            .map(|entry| log_document(entry).unwrap())
            .collect();
        change(&mut rows);
        let peer = Peer::start(move |command| {
            let id = command.get_document("filter").unwrap().get("_id").cloned();
            let row = rows.iter().find(|row| row.get("_id") == id.as_ref());
            found(command, row.cloned().into_iter().collect())
        })
        .await;
        let store = HistoryLog::new(&peer, Ok(vec![]));
        let mut session = peer.client.start_session().snapshot(true).await.unwrap();
        let recorded = RecordedRestart::Legacy(log(&agent));
        let result = recorded.verify(store.logs(), &mut session).await;
        match name {
            "stored" => assert_eq!(result, Ok(())),
            "another entry" => assert!(result.is_err()),
            _ => assert_eq!(result, Err(absent.clone()), "{name}"),
        }
        assert_eq!(peer.sent().len(), reads, "{name}");
        let empty = RecordedRestart::Legacy(vec![]);
        assert_eq!(empty.verify(store.logs(), &mut session).await, Ok(()));
        assert_eq!(peer.sent().len(), 0);
    }
}

#[tokio::test]
async fn an_other_or_unreadable_entry_refuses_the_restart() {
    let agent = ready();
    let mut other = log(&agent).remove(0);
    other.appended_at = "2026-12-31T00:00:01Z".into();
    for (row, expected) in [
        (Some(log_document(&other).unwrap()), "unknown"),
        (Some(doc! {"_id": "unreadable"}), "corrupt"),
        (None, "driver"),
    ] {
        let peer = Peer::start(move |command| match &row {
            Some(row) => found(command, vec![row.clone()]),
            None => Some(doc! {"ok": 0, "code": 8000, "errmsg": "refused"}),
        })
        .await;
        let store = HistoryLog::new(&peer, Ok(vec![]));
        let mut session = peer.client.start_session().snapshot(true).await.unwrap();
        let recorded = RecordedRestart::Legacy(log(&agent));
        let error = recorded
            .verify(store.logs(), &mut session)
            .await
            .unwrap_err();
        let found = match error {
            AgentControlStoreError::Corrupt(_) => "corrupt",
            AgentControlStoreError::Unavailable(text) if text.contains("refused") => "driver",
            AgentControlStoreError::Unavailable(text) if text.ends_with("is absent") => "unknown",
            _ => "other",
        };
        assert_eq!(found, expected);
        assert_eq!(peer.sent().len(), 1);
    }
}

#[tokio::test]
async fn restart_receipts_are_kept_with_the_operations() {
    let peer = Peer::start(|_| None).await;
    let store = HistoryLog::new(&peer, Ok(vec![]));
    let collection = records(store.logs());
    assert_eq!(
        collection.namespace().to_string(),
        "peer_fixture.operation_claims"
    );
    assert_eq!(collection.write_concern(), Some(&WriteConcern::majority()));
    let claim = OperationClaim::new(
        SubjectId::new("owner"),
        "agent:owner-restart:agent",
        "restart-key",
        [1; 32],
        SystemTime::UNIX_EPOCH,
        Duration::ZERO,
    );
    let row = doc! {"_id": receipt_key(&claim)};
    assert!(matches!(
        decode(&claim, &row),
        Err(AgentControlStoreError::Corrupt(_))
    ));
}
