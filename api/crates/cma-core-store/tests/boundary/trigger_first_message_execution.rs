//! A bound first message runs only while every row still allows it.
use super::{
    admission_records::Rows,
    agent_first_command::{finds, peer},
    agent_log_legacy_proof::FixtureReads,
    mongo_peer::Peer,
    pending_adoption,
    trigger_first_messages::{changed, kind, person, without, Bound, Store, StoredRows},
};
use cma_core_store::{
    agent_commands::{lane_records, records},
    agent_log_segments::read_observation::ReadPort,
    sandbox_storage::agent_records::agent_document,
    trigger_first_messages::{
        execution::{proof, proof_in_session, ready_for_claim, require_mutation, ExecutionRows},
        COLLECTION,
    },
    workspaces::workspace_document,
    worktrees::worktree_document,
    CoreStore,
};
use layer2_core::{
    ids::{AgentId, SandboxId, SubjectId, WorkspaceId},
    resource_access::{ResourceAccessStoreError, ResourceOwner, ResourcePolicyRecord},
    sandbox::{
        agent_io::{
            AdmittedAgentCommand, CommandClaim, CommandFailureCode, CommandLane, CommandLease,
            TriggerExecutionProof,
        },
        store::{AgentConversationMutation, SandboxStoreError},
        Agent, AgentStatus, AgentStopReason, Sandbox, SandboxStatus, Workspace, WorkspaceStatus,
        Worktree, WorktreeStatus,
    },
};
use mongodb::{
    bson::{deserialize_from_bson, doc, Bson, Document},
    Collection,
};

const NOW: &str = "2026-09-05T00:00:00Z";
const LATE: &str = "9999-01-01T00:00:00Z";
/// The queue deadline of the command.
const ENDED: &str = "9999-12-31T23:59:59Z";
const ORDERS: &str = "agent_command_orders";
const POLICIES: &str = "resource_policies";

fn read_sandbox(row: &Document) -> Result<Sandbox, SandboxStoreError> {
    let mut sandbox = pending_adoption::sandbox();
    let status = row.get("status").unwrap().clone();
    sandbox.status = deserialize_from_bson(status).unwrap();
    Ok(sandbox)
}

fn read_policy(row: &Document) -> Result<ResourcePolicyRecord, ResourceAccessStoreError> {
    let sandbox = pending_adoption::sandbox();
    let owner = row.get_str("owner");
    let mut owner = person(owner.map_err(|_| ResourceAccessStoreError::Corrupt)?);
    if let (ResourceOwner::Person { subject }, true) = (&owner, row.contains_key("organization")) {
        let subject = subject.clone();
        owner = ResourceOwner::Organization { subject };
    }
    Ok(ResourcePolicyRecord {
        sandbox_id: sandbox.id,
        sandbox_created_at: sandbox.created_at,
        owner,
        organization_evidence: None,
        revision: 7,
    })
}

/// The rows of an execution in the database of one peer.
struct Execution {
    core: CoreStore,
    binding: Store,
    agents: Collection<Document>,
    command_orders: Collection<Document>,
    sandboxes: Collection<Document>,
    policies: Collection<Document>,
}

impl Execution {
    fn new(peer: &Peer) -> Self {
        let binding = Store::new(peer);
        let rows = |name: &str| binding.database.collection(name);
        Self {
            core: peer.store(),
            agents: rows("agents"),
            command_orders: rows(ORDERS),
            sandboxes: rows("sandboxes"),
            policies: rows(POLICIES),
            binding,
        }
    }

    fn rows(&self) -> ExecutionRows<'_> {
        ExecutionRows {
            core: &self.core,
            binding: self.binding.rows(),
            agents: &self.agents,
            command_orders: &self.command_orders,
            sandboxes: &self.sandboxes,
            policies: &self.policies,
            read_agent: FixtureReads::read_agent,
            read_sandbox,
            read_policy,
        }
    }
}

fn workspace() -> Workspace {
    let mut workspace = pending_adoption::workspace();
    workspace.status = WorkspaceStatus::Ready;
    workspace
}

fn lane(last_order: u64, next_fence: u64, lease: Option<CommandLease>) -> Document {
    let lane = CommandLane {
        last_order,
        next_fence,
        lease,
    };
    let mut row = lane_records::fields(&lane).unwrap();
    row.insert("_id", "agt_fixture");
    row
}

/// Every row of this message on ready parents, with a free lane.
fn ready(bound: &Bound) -> StoredRows {
    let sandbox = pending_adoption::sandbox();
    let worktree = pending_adoption::worktree(&bound.agent);
    let mut rows = bound.rows();
    rows.extend([
        (
            "sandboxes",
            doc! {"_id": sandbox.id.as_str(), "status": "active"},
        ),
        ("workspaces", workspace_document(&workspace()).unwrap()),
        ("worktrees", worktree_document(&worktree).unwrap()),
        (ORDERS, lane(1, 1, None)),
    ]);
    rows
}

type Proof<T> = (Result<T, &'static str>, Vec<Document>);

/// The proof of this command from these rows, and what was sent for it.
async fn prove(rows: StoredRows, command: &AdmittedAgentCommand) -> Proof<TriggerExecutionProof> {
    let peer = peer(rows).await;
    let execution = Execution::new(&peer);
    let proof = proof(&peer.client, execution.rows(), command).await;
    (proof.map_err(kind), peer.sent())
}

async fn claimable(rows: StoredRows, command: &AdmittedAgentCommand) -> Proof<()> {
    let peer = peer(rows).await;
    let execution = Execution::new(&peer);
    let ready = ready_for_claim(&peer.client, execution.rows(), command).await;
    (ready.map_err(kind), peer.sent())
}

/// The refusal of this onboarding from these rows, or nothing.
async fn refused(bound: &Bound, rows: StoredRows) -> Option<&'static str> {
    prove(rows, &bound.command).await.0.err()
}

/// What an execution reads after the Agent, its binding and its command.
const PARENTS: [&str; 5] = [
    "sandboxes",
    "sandboxes",
    "workspaces",
    "worktrees",
    POLICIES,
];

fn writes(commands: &[Document]) -> usize {
    let written = |command: &&Document| {
        let names = ["insert", "update", "delete", "findAndModify"];
        names.iter().any(|name| command.contains_key(name))
    };
    commands.iter().filter(written).count()
}

#[tokio::test]
async fn a_proof_leaves_no_transaction_open() {
    for bound in Bound::every() {
        let rows = ready(&bound);
        let (proof, sent) = prove(rows.clone(), &bound.command).await;
        let proof = proof.unwrap();
        assert_eq!(proof.binding(), bound.binding());
        assert_eq!(proof.agent().id, bound.agent.id);
        assert_eq!(proof.parent().id, bound.agent.sandbox_id);
        let mut read = vec!["agents", COLLECTION, "agent_commands"];
        match bound.launch {
            Some(_) => read.extend(["trigger_launches", "trigger_launch_input_protocols"]),
            None => read.push("agent_creation_provenance"),
        }
        read.extend(PARENTS);
        assert_eq!(finds(&sent), read);
        assert!(sent[0].get_bool("startTransaction").unwrap());
        assert!(sent.last().unwrap().contains_key("abortTransaction"));
        assert_eq!(writes(&sent), 0);

        let missing = without(&rows, "worktrees");
        let (proof, sent) = prove(missing.clone(), &bound.command).await;
        assert_eq!(proof.err(), Some("missing"));
        assert!(sent.last().unwrap().contains_key("abortTransaction"));
        let (proof, sent) = claimable(missing, &bound.command).await;
        assert!(proof.is_err());
        assert!(sent.last().unwrap().contains_key("abortTransaction"));
        assert_eq!(writes(&sent), 0);
    }
}

#[tokio::test]
async fn an_execution_holds_its_workspace() {
    let bound = Bound::onboarding();
    for matched in [1_i32, 0] {
        let rows = Rows(ready(&bound));
        let peer = Peer::start(move |command| {
            if command.contains_key("update") {
                Some(doc! {"ok": 1, "n": matched, "nModified": matched})
            } else {
                rows.answer(command)
            }
        })
        .await;
        let execution = Execution::new(&peer);
        let mut session = peer.client.start_session().await.unwrap();
        let proof = proof_in_session(execution.rows(), &bound.command, &mut session).await;
        let sent = peer.sent();
        assert_eq!(writes(&sent), 1);
        let update = sent
            .iter()
            .position(|command| command.contains_key("update"));
        let update = &sent[update.unwrap()];
        assert_eq!(update.get_str("update").unwrap(), "workspaces");
        let update = update.get_array("updates").unwrap()[0]
            .as_document()
            .unwrap();
        assert_eq!(
            update.get_document("q").unwrap(),
            &doc! {
                "_id": bound.agent.workspace_id.as_str(),
                "channel_reuse_cleanup_execution": {"$exists": false},
                "owned_workspace_cleanup_admission_v1": {"$exists": false},
            }
        );
        assert_eq!(
            update.get_document("u").unwrap(),
            &doc! {"$inc": {"owned_workspace_execution_fence": 1_i64}}
        );
        // The caller owns the transaction, after a refusal too.
        assert!(!sent
            .iter()
            .any(|command| command.contains_key("abortTransaction")));
        if matched == 1 {
            assert!(proof.is_ok());
            assert_eq!(finds(&sent).last(), Some(&POLICIES));
        } else {
            assert_eq!(proof.map_err(kind).err(), Some("conflict"));
            assert_eq!(finds(&sent).last(), Some(&"sandboxes"));
        }
    }
}

#[tokio::test]
async fn every_row_can_refuse_an_execution() {
    let bound = Bound::onboarding();
    let rows = ready(&bound);
    assert_eq!(refused(&bound, rows.clone()).await, None);
    for (collection, expected) in [
        ("agents", "missing"),
        // The Agent names a binding that is not stored.
        (COLLECTION, "corrupt"),
        ("agent_commands", "conflict"),
        ("agent_creation_provenance", "conflict"),
        ("sandboxes", "missing"),
        ("workspaces", "missing"),
        ("worktrees", "missing"),
    ] {
        let refusal = refused(&bound, without(&rows, collection)).await;
        assert_eq!(refusal, Some(expected), "{collection}");
    }
    let mut before = bound.agent.clone();
    let message = before.conversation.first_message.as_mut().unwrap();
    message.common_binding = None;
    let rows = changed(&without(&rows, COLLECTION), "agents", |row| {
        *row = agent_document(&before).unwrap();
    });
    // A message from before the bindings never runs on this path.
    assert_eq!(refused(&bound, rows).await, Some("conflict"));
    let mut other = bound.command.clone();
    other.receipt.agent_order = 2;
    let (proof, sent) = prove(ready(&bound), &other).await;
    assert_eq!(proof.err(), Some("corrupt"));
    assert_eq!(finds(&sent), ["agents", COLLECTION]);
}

#[tokio::test]
async fn a_cleanup_stops_every_execution() {
    let bound = Bound::onboarding();
    let rows = ready(&bound);
    for (collection, mark, read) in [
        ("agents", "channel_reuse_cleanup_admission", 1),
        ("sandboxes", "channel_reuse_cleanup_execution", 6),
        ("workspaces", "channel_reuse_cleanup_execution", 7),
        ("workspaces", "owned_workspace_cleanup_admission_v1", 7),
    ] {
        for value in [Bson::Null, "operation".into()] {
            let rows = changed(&rows, collection, |row| {
                row.insert(mark, value);
            });
            let (proof, sent) = prove(rows, &bound.command).await;
            assert_eq!(proof.err(), Some("conflict"), "{collection} {mark}");
            assert_eq!(finds(&sent).len(), read);
        }
    }
}

#[tokio::test]
async fn only_a_live_agent_executes() {
    let bound = Bound::onboarding();
    let mut stopping = bound.agent.clone();
    stopping.requested_stop_reason = Some(AgentStopReason::Owner);
    let mut stopped = bound.agent.clone();
    stopped.status = AgentStatus::Stopped;
    for agent in [stopping, stopped] {
        let rows = changed(&ready(&bound), "agents", |row| {
            *row = agent_document(&agent).unwrap();
        });
        let (proof, sent) = prove(rows, &bound.command).await;
        assert_eq!(proof.err(), Some("missing"));
        assert_eq!(finds(&sent), ["agents"]);
    }
}

fn claimed(command: &AdmittedAgentCommand, fence: u64, expires: &str) -> AdmittedAgentCommand {
    let mut command = command.clone();
    command.work.lease = Some(lease(&command, fence, expires));
    command
}

fn lease(command: &AdmittedAgentCommand, fence: u64, expires: &str) -> CommandLease {
    let envelope = &command.receipt.envelope;
    CommandLease {
        claim: CommandClaim {
            agent_id: envelope.agent_id.clone(),
            command_id: envelope.command_id.clone(),
            holder: "worker".into(),
            fence,
        },
        expires_at: expires.into(),
    }
}

fn storing(rows: &StoredRows, command: &AdmittedAgentCommand) -> StoredRows {
    changed(rows, "agent_commands", |row| {
        *row = records::document(command).unwrap();
    })
}

#[tokio::test]
async fn a_caller_runs_only_under_its_own_claim() {
    let bound = Bound::onboarding();
    let rows = ready(&bound);
    let free = &bound.command;
    let (own, later) = (claimed(free, 3, LATE), claimed(free, 4, LATE));
    let expired = claimed(free, 3, NOW);
    let mut ended = free.clone();
    let code = CommandFailureCode::QueueTimeout;
    let revision = ended.revision;
    ended
        .reject_unclaimed(revision, code, ENDED.into())
        .unwrap();
    for (stored, supplied, expected) in [
        (&own, &own, None),
        (&own, &expired, None),
        (free, free, None),
        (&later, &own, Some("conflict")),
        (&own, free, Some("conflict")),
        (free, &own, Some("conflict")),
        (&expired, &own, Some("conflict")),
        (&ended, free, Some("conflict")),
    ] {
        let (proof, sent) = prove(storing(&rows, stored), supplied).await;
        assert_eq!(proof.err(), expected);
        assert_eq!(finds(&sent).len(), if expected.is_none() { 9 } else { 3 });
    }
}

#[tokio::test]
async fn only_a_waiting_command_with_a_free_lane_is_ready() {
    let bound = Bound::onboarding();
    let rows = ready(&bound);
    let free = &bound.command;
    let (answer, sent) = claimable(rows.clone(), free).await;
    assert_eq!(answer, Ok(()));
    assert_eq!(finds(&sent)[2..4], ["agent_commands", ORDERS]);

    // Without a waiting and unchanged command the lane is not read.
    let mut ended = free.clone();
    let code = CommandFailureCode::QueueTimeout;
    let revision = ended.revision;
    ended
        .reject_unclaimed(revision, code, ENDED.into())
        .unwrap();
    let mut late = free.clone();
    late.revision += 1;
    let own = claimed(free, 3, LATE);
    for (stored, supplied) in [(&own, &own), (&ended, &ended), (&late, free)] {
        let (answer, sent) = claimable(storing(&rows, stored), supplied).await;
        assert_eq!(answer, Err("conflict"));
        assert_eq!(finds(&sent).len(), 3);
    }
    // The message of a Launch waits five minutes in the queue, and this one is older.
    let launched = Bound::launched(false);
    let (answer, sent) = claimable(ready(&launched), &launched.command).await;
    assert_eq!((answer, finds(&sent).len()), (Err("conflict"), 3));

    let expired = claimed(free, 3, NOW);
    let held = |expires: &str| Some(lease(free, 5, expires));
    for (command, lane, expected) in [
        (free, Some(lane(9, 1, None)), Ok(())),
        (&expired, Some(lane(1, 4, None)), Ok(())),
        (free, Some(lane(1, 6, held(NOW))), Ok(())),
        (free, Some(lane(1, 6, held(LATE))), Err("conflict")),
        (&expired, Some(lane(1, 3, None)), Err("conflict")),
        (&expired, Some(lane(1, 2, None)), Err("conflict")),
        (free, None, Err("conflict")),
        (free, Some(doc! {"_id": "agt_fixture"}), Err("corrupt")),
    ] {
        let rows = storing(&rows, command);
        let rows = match lane {
            Some(lane) => changed(&rows, ORDERS, |row| *row = lane),
            None => without(&rows, ORDERS),
        };
        assert_eq!(claimable(rows, command).await.0, expected);
    }
}

#[tokio::test]
async fn a_finished_sandbox_runs_no_command() {
    let bound = Bound::onboarding();
    for (status, expected, reads) in [
        (SandboxStatus::Active, None, 2),
        // The proof of Layer 2 lets only an active Sandbox run a command.
        (SandboxStatus::Provisioning, Some("corrupt"), 2),
        (SandboxStatus::Pausing, Some("corrupt"), 2),
        (SandboxStatus::Paused, Some("corrupt"), 2),
        (SandboxStatus::Reviving, Some("corrupt"), 2),
        (SandboxStatus::Rotating, Some("corrupt"), 2),
        (SandboxStatus::Failed, Some("missing"), 1),
        (SandboxStatus::Retiring, Some("missing"), 1),
        (SandboxStatus::Retired, Some("missing"), 1),
    ] {
        let rows = changed(&ready(&bound), "sandboxes", |row| {
            row.insert("status", status.as_str());
        });
        let (proof, sent) = prove(rows, &bound.command).await;
        assert_eq!(proof.err(), expected);
        let read = finds(&sent);
        let read = read.iter().filter(|name| **name == "sandboxes");
        assert_eq!(read.count(), reads);
    }
}

#[tokio::test]
async fn a_broken_line_to_the_agent_runs_nothing() {
    let bound = Bound::onboarding();
    let rows = ready(&bound);
    for change in [
        (|workspace| workspace.sandbox_id = SandboxId("other".into())) as fn(&mut Workspace),
        |workspace| workspace.owner = SubjectId::new("other"),
        |workspace| workspace.status = WorkspaceStatus::Removing,
    ] {
        let mut workspace = workspace();
        change(&mut workspace);
        let rows = changed(&rows, "workspaces", |row| {
            *row = workspace_document(&workspace).unwrap();
        });
        assert_eq!(refused(&bound, rows).await, Some("conflict"));
    }
    for change in [
        (|worktree| worktree.agent_id = None) as fn(&mut Worktree),
        |worktree| worktree.agent_id = Some(AgentId("other".into())),
        |worktree| worktree.workspace_id = WorkspaceId("other".into()),
        |worktree| worktree.sandbox_id = SandboxId("other".into()),
        |worktree| worktree.owner = SubjectId::new("other"),
        |worktree| worktree.status = WorktreeStatus::Creating,
    ] {
        let mut worktree = pending_adoption::worktree(&bound.agent);
        change(&mut worktree);
        let rows = changed(&rows, "worktrees", |row| {
            *row = worktree_document(&worktree).unwrap();
        });
        assert_eq!(refused(&bound, rows).await, Some("conflict"));
    }
}

#[tokio::test]
async fn a_sandbox_without_a_policy_belongs_to_its_person() {
    let bound = Bound::onboarding();
    let rows = ready(&bound);
    let id = pending_adoption::sandbox().id;
    let policy = |owner: Bson| {
        let mut rows = rows.clone();
        rows.push((POLICIES, doc! {"_id": id.as_str(), "owner": owner}));
        rows
    };
    for (rows, revision) in [(rows.clone(), 0), (policy("owner".into()), 7)] {
        let proof = prove(rows, &bound.command).await.0.unwrap();
        let shown = format!("{proof:?}");
        assert!(shown.contains(&format!("policy_revision: {revision}")));
    }
    let other = refused(&bound, policy("other".into())).await;
    assert_eq!(other, Some("missing"));
    // An organization is another owner than a person, also with the same subject.
    let organization = changed(&policy("owner".into()), POLICIES, |row| {
        row.insert("organization", true);
    });
    assert_eq!(refused(&bound, organization).await, Some("missing"));
    let damaged = refused(&bound, policy(Bson::Null)).await;
    assert_eq!(damaged, Some("unavailable"));
}

fn mutation(agent: &Agent) -> AgentConversationMutation {
    AgentConversationMutation {
        settings_fence: None,
        command_claim: None,
        execution_fence: None,
        trigger_execution_fence: None,
        admission_guard: None,
        expected_agent_revision: agent.revision,
        expected_last_seq: agent.conversation.last_seq,
        runtime_generation: 4,
        agent: agent.clone(),
        appended_at: NOW.into(),
        agent_logs: vec![],
    }
}

#[tokio::test]
async fn a_new_attempt_needs_an_execution() {
    let bound = Bound::onboarding();
    let change = |change: fn(&mut Agent)| {
        let mut next = bound.agent.clone();
        change(&mut next);
        next
    };
    fn message(agent: &mut Agent) -> &mut layer2_core::sandbox::FirstMessageRecord {
        agent.conversation.first_message.as_mut().unwrap()
    }
    let unbound = change(|agent| message(agent).common_binding = None);
    let started = change(|agent| message(agent).attempt = 1);
    let moved = change(|agent| agent.workspace_id = WorkspaceId("other".into()));
    let before = without(&bound.rows(), COLLECTION);
    for (rows, current, next, expected, read) in [
        (bound.rows(), &bound.agent, &bound.agent, Ok(()), 4),
        // Only a new attempt needs the fence of an execution.
        (bound.rows(), &started, &started, Ok(()), 4),
        (bound.rows(), &bound.agent, &started, Err("conflict"), 4),
        (bound.rows(), &bound.agent, &unbound, Err("conflict"), 1),
        (bound.rows(), &bound.agent, &moved, Err("corrupt"), 1),
        (before.clone(), &unbound, &unbound, Ok(()), 1),
        (before, &unbound, &bound.agent, Err("conflict"), 1),
    ] {
        let peer = peer(rows).await;
        let store = Store::new(&peer);
        let mut session = peer.client.start_session().await.unwrap();
        let next = mutation(next);
        let answer = require_mutation(store.rows(), current, &next, &mut session).await;
        assert_eq!(answer.map_err(kind), expected);
        assert_eq!(finds(&peer.sent()).len(), read);
    }
}
