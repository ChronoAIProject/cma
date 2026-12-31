use cma_core_store::agent_commands::{lane_records, records};
use cma_core_store::sandbox_storage::reopen_snapshot::rules::{
    reopen_command_row, reopen_lane_complete, stored_lane, ReopenCommand, ReopenCommandRow,
};
use cma_core_store::sandbox_transactions::ApplyError;
use cma_core_store::worktrees::worktree_document;
use cma_core_store::CoreStore;
use layer2_core::ids::AgentCommandId;
use layer2_core::sandbox::{
    agent_io::{AdmittedAgentCommand, AgentResponseStatus, CommandLane},
    store::SandboxStoreError,
    Agent, RetainedReopenSnapshot, SandboxUnpublishedRecoverySnapshot, Worktree, WorktreeStatus,
};
use layer2_core::{AgentId, SandboxId, SubjectId, WorkspaceId, WorktreeId};
use mongodb::bson::{doc, Bson, Document};
use sha2::{Digest, Sha256};

use super::command_row_authority::command;
use super::retained_decisions::{agent, sandbox};
use super::scripted_server::{accepted, failure, found, server, Commands};

const SANDBOX: &str = "sbx_lifecycle";

/// The rows that the test server gives for each collection.
#[derive(Clone, Default)]
struct Rows {
    worktrees: Vec<Document>,
    commands: Vec<Document>,
    lanes: Vec<Document>,
}

fn worktree(id: &str) -> Worktree {
    Worktree {
        id: WorktreeId(id.into()),
        workspace_id: WorkspaceId("wks_fixture".into()),
        sandbox_id: SandboxId(SANDBOX.into()),
        owner: SubjectId("owner".into()),
        name: id.into(),
        path: format!("/worktrees/{id}"),
        branch: id.into(),
        base_commit: "a".repeat(40),
        status: WorktreeStatus::Ready,
        agent_id: None,
        revision: 1,
    }
}

fn ended(order: u64) -> AdmittedAgentCommand {
    let mut command = command();
    command.receipt.envelope.command_id = AgentCommandId(format!("command-{order}"));
    command.receipt.agent_order = order;
    command.status = AgentResponseStatus::Completed;
    command
}

fn command_row(command: &AdmittedAgentCommand) -> Document {
    records::document(command).unwrap()
}

fn lane(last_order: u64) -> CommandLane {
    CommandLane {
        last_order,
        ..CommandLane::default()
    }
}

fn lane_row(agent: &str, lane: &CommandLane) -> Document {
    let mut row = lane_records::fields(lane).unwrap();
    row.insert("_id", agent);
    row
}

fn quiet_agent() -> Agent {
    let mut quiet = agent();
    quiet.id = AgentId("agt_quiet".into());
    quiet
}

async fn snapshot(rows: Rows) -> (Result<RetainedReopenSnapshot, ApplyError>, Commands) {
    let (client, commands) = server(move |name, command| match name {
        "find" => match command.get_str("find").unwrap() {
            "worktrees" => found(rows.worktrees.clone()),
            "agent_commands" => found(rows.commands.clone()),
            "agent_command_orders" => {
                let agent = command
                    .get_document("filter")
                    .unwrap()
                    .get_str("_id")
                    .unwrap();
                let own = |row: &&Document| row.get_str("_id").unwrap() == agent;
                found(rows.lanes.iter().find(own).cloned())
            }
            other => panic!("unexpected collection {other}"),
        },
        _ => accepted(),
    })
    .await;
    let mut session = client.start_session().await.unwrap();
    let original = SandboxUnpublishedRecoverySnapshot {
        sandbox: sandbox(),
        agents: vec![agent(), quiet_agent()],
        workspaces: Vec::new(),
    };
    let id = SandboxId(SANDBOX.into());
    let result = CoreStore::new(client.database("fixture"))
        .complete_reopen_snapshot(&id, original, 9, "history".into(), &mut session)
        .await;
    (result, commands)
}

/// The refusal that the caller of the reopening sees.
async fn refusal(rows: Rows) -> &'static str {
    match snapshot(rows).await.0 {
        Err(ApplyError::Domain(SandboxStoreError::InvalidTransaction(text))) => text,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn complete() -> Rows {
    Rows {
        worktrees: ["wkt_a", "wkt_b"]
            .map(|id| worktree_document(&worktree(id)).unwrap())
            .into(),
        commands: [ended(1), ended(2)].iter().map(command_row).collect(),
        lanes: vec![lane_row("agt_fixture", &lane(2))],
    }
}

#[tokio::test]
async fn a_reopening_binds_every_worktree_command_and_lane() {
    let (result, commands) = snapshot(complete()).await;
    let found = result.unwrap();
    assert_eq!(
        (found.event_seq, found.history_state_sha256.as_str()),
        (9, "history")
    );
    assert_eq!(found.retained.sandbox, sandbox());
    assert_eq!(found.retained.agents, [agent(), quiet_agent()]);
    assert_eq!(found.worktrees, [worktree("wkt_a"), worktree("wkt_b")]);
    // An Agent without a lane row has never had a command.
    let lanes = [
        ("agt_fixture", lane(2)),
        ("agt_quiet", CommandLane::default()),
    ];
    let lanes = lanes.map(|(agent, lane)| (AgentId(agent.into()), lane));
    assert_eq!(found.command_lanes, lanes);
    let mut digest = Sha256::new();
    for order in [1, 2] {
        let command = ended(order);
        let bytes = serde_json::to_vec(&(&command, &command.queued_input)).unwrap();
        digest.update((bytes.len() as u64).to_be_bytes());
        digest.update(bytes);
    }
    assert_eq!(
        found.command_state_sha256,
        format!("{:x}", digest.finalize())
    );
    // One row more than the limit is read, in the order of the identity.
    let sent = commands.lock().unwrap();
    let reads: Vec<_> = sent
        .iter()
        .filter(|command| command.contains_key("find"))
        .map(|command| {
            let filter = command.get_document("filter").unwrap().clone();
            let sort = command.get_document("sort").ok().cloned();
            (
                command.get_str("find").unwrap(),
                filter,
                sort,
                command.get_i64("limit").ok(),
            )
        })
        .collect();
    let by_id = || Some(doc! {"_id": 1});
    let agents = doc! {"agent_id": {"$in": ["agt_fixture", "agt_quiet"]}};
    let lane_read = |agent| ("agent_command_orders", doc! {"_id": agent}, None, Some(1));
    assert_eq!(
        reads,
        [
            ("worktrees", doc! {"sandbox_id": SANDBOX}, by_id(), Some(17)),
            ("agent_commands", agents, by_id(), Some(4097)),
            lane_read("agt_fixture"),
            lane_read("agt_quiet"),
        ]
    );
}

#[tokio::test]
async fn a_queued_input_changes_the_digest() {
    let digest = |rows| async { snapshot(rows).await.0.unwrap().command_state_sha256 };
    let mut other = complete();
    let mut changed = ended(2);
    changed.revision += 1;
    other.commands[1] = command_row(&changed);
    assert_ne!(digest(complete()).await, digest(other).await);
}

#[test]
fn only_an_idle_command_is_bound() {
    let row = |counted, ended, leased, new_order| {
        reopen_command_row(ReopenCommand {
            counted,
            ended,
            leased,
            new_order,
        })
    };
    assert_eq!(row(1, true, false, true), ReopenCommandRow::Bound);
    assert_eq!(row(4096, true, false, true), ReopenCommandRow::Bound);
    assert_eq!(row(2, true, false, false), ReopenCommandRow::Duplicate);
    for (counted, ended, leased) in [(4097, true, false), (1, false, false), (1, true, true)] {
        for new_order in [false, true] {
            assert_eq!(
                row(counted, ended, leased, new_order),
                ReopenCommandRow::NotIdle
            );
        }
    }
}

#[tokio::test]
async fn an_inventory_that_is_not_idle_is_refused() {
    let with = |command: &AdmittedAgentCommand| {
        let mut rows = complete();
        rows.commands[1] = command_row(command);
        rows
    };
    let mut queued = ended(2);
    queued.status = AgentResponseStatus::Queued;
    assert_eq!(
        refusal(with(&queued)).await,
        "recovery command inventory is not idle"
    );
    assert_eq!(
        refusal(with(&ended(1))).await,
        "recovery command order is duplicated"
    );
    assert_eq!(
        refusal(with(&ended(3))).await,
        "recovery command inventory is incomplete"
    );
    let mut damaged = complete();
    damaged.commands[0].remove("record");
    assert_eq!(refusal(damaged).await, "recovery command is invalid");
    let mut damaged = complete();
    damaged.lanes[0].insert("last_order", "two");
    assert_eq!(refusal(damaged).await, "recovery command lane is invalid");
}

#[tokio::test]
async fn a_lane_is_empty_only_without_a_row() {
    let empty = CommandLane {
        last_order: 0,
        next_fence: 1,
        lease: None,
    };
    let quiet = |rows| async {
        let lanes = snapshot(rows).await.0.unwrap().command_lanes;
        let (agent, lane) = lanes.into_iter().last().unwrap();
        assert_eq!(agent.as_str(), "agt_quiet");
        lane
    };
    assert_eq!(quiet(complete()).await, empty);
    assert_eq!(stored_lane::<_, ()>(None, empty.clone()), Ok(empty.clone()));
    // A stored lane keeps its own fence.
    let fenced = CommandLane {
        next_fence: 7,
        ..lane(2)
    };
    let mut rows = complete();
    rows.lanes = vec![lane_row("agt_fixture", &fenced)];
    let lanes = snapshot(rows.clone()).await.0.unwrap().command_lanes;
    assert!(lanes.into_iter().any(|(_, lane)| lane == fenced));
    let kept = stored_lane::<_, ()>(Some(Ok(fenced.clone())), empty.clone());
    assert_eq!(kept, Ok(fenced));
    // A row that cannot be read is refused, although its Agent has no command.
    // No lane is stored before its first command, so a stored empty lane is damaged too.
    rows.lanes.push(lane_row("agt_quiet", &lane(1)));
    for (field, value) in [
        ("last_order", Bson::Int64(0)),
        ("last_order", Bson::Null),
        ("next_fence", Bson::Int64(0)),
    ] {
        let mut damaged = rows.clone();
        damaged.lanes[1].insert(field, value);
        let text = refusal(damaged).await;
        assert_eq!(text, "recovery command lane is invalid");
    }
    assert_eq!(stored_lane(Some(Err("damaged")), empty), Err("damaged"));
}

#[test]
fn a_lane_needs_every_order_once() {
    for (last, orders, complete) in [
        (0, &[][..], true),
        (1, &[1], true),
        (3, &[1, 2, 3], true),
        (1, &[], false),
        (0, &[1], false),
        (1, &[2], false),
        (2, &[1, 3], false),
        (2, &[0, 1], false),
        (3, &[1, 3, 3], false),
        (u64::MAX, &[1], false),
    ] {
        assert_eq!(
            reopen_lane_complete(last, orders),
            complete,
            "{last} {orders:?}"
        );
    }
}

#[tokio::test]
async fn a_sandbox_is_read_at_one_snapshot() {
    let read = |answer: fn() -> Document| async move {
        let (client, commands) = server(move |name, _| match name {
            "find" => answer(),
            _ => accepted(),
        })
        .await;
        let id = SandboxId(SANDBOX.into());
        let store = CoreStore::new(client.database("fixture"));
        let row = store.sandbox_at_snapshot(&id).await.map(|(_, row)| row);
        (row, commands)
    };
    let (row, commands) = read(|| found([doc! {"_id": SANDBOX}])).await;
    assert_eq!(row, Ok(doc! {"_id": SANDBOX}));
    let sent = commands.lock().unwrap().clone();
    let find = sent
        .iter()
        .find(|command| command.contains_key("find"))
        .unwrap();
    assert_eq!(find.get_str("find").unwrap(), "sandboxes");
    assert_eq!(find.get_document("filter").unwrap(), &doc! {"_id": SANDBOX});
    let concern = find.get_document("readConcern").unwrap();
    assert_eq!(concern.get_str("level").unwrap(), "snapshot");
    assert_eq!(read(|| found([])).await.0, Err(SandboxStoreError::NotFound));
    let (failed, _) = read(|| failure(2, false)).await;
    assert!(
        matches!(failed, Err(SandboxStoreError::Unavailable(text)) if text.contains("fixture"))
    );
}
