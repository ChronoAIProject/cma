use super::played_server::{self, aborted, page, refused, sent, take, uncertain, Server};
use super::{retained_decisions, workspace_removal_children::workspace as removing_workspace};
use cma_core_store::agent_log_segments::{
    transaction_scope::TransactionScope, TransactionLogError,
};
use cma_core_store::work_claim_authority::workspace_claim;
use cma_core_store::workspace_admission_retry::ApplyError;
use cma_core_store::workspace_numbered_renewal::live_workspace_operation_claim;
use cma_core_store::workspace_prepare_recovery::RecoveryPort;
use cma_core_store::workspace_removal_cascade::{rules::*, *};
use cma_core_store::workspace_removal_children::RemovalChildren;
use cma_core_store::CoreStore;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{
    AgentControlResult, AgentDeleteRequest, AgentStopRequest, SandboxStoreError, MAX_PAGE_SIZE,
};
use layer2_core::sandbox::{
    Agent, AgentStatus, AgentStopReason, Sandbox, SandboxStatus, Workspace, WorkspaceWorkLease,
};
use layer2_core::{AgentId, SandboxId};
use mongodb::bson::{doc, serialize_to_bson, serialize_to_document, Bson, Document};
use mongodb::{Client, ClientSession};
use std::collections::BTreeMap;
use std::sync::Mutex;

const AT: &str = "2026-09-05T00:31:00Z";

fn parent() -> Sandbox {
    Sandbox {
        status: SandboxStatus::Active,
        ..retained_decisions::sandbox()
    }
}

fn workspace() -> Workspace {
    let mut workspace = removing_workspace();
    workspace.work.lease = Some(WorkspaceWorkLease {
        holder: "member".into(),
        fence: 3,
        expires_at: "2026-09-05T00:32:00Z".into(),
    });
    workspace
}

fn lease() -> ActiveOpLease {
    let operation = "workspace:wks_fixture:remove".into();
    let kind = MajorOpKind::RemoveWorkspace;
    ActiveOpLease::successor(None, operation, kind, "member".into(), 1_794_000_000_000).unwrap()
}

fn child(id: &str, status: AgentStatus) -> Agent {
    Agent {
        id: AgentId(id.into()),
        status,
        ..retained_decisions::agent()
    }
}

/// The stored Workspace of the removal, with the Agents that it admitted.
fn admitted(agents: &[&str]) -> Document {
    doc! {
        "_id": "wks_fixture",
        "op_lease": serialize_to_document(&lease()).unwrap(),
        "workspace_removal_victims": {"agents": agents, "worktrees": []},
    }
}

fn row(id: &str, status: AgentStatus) -> Document {
    doc! {"_id": id, "status": serialize_to_bson(&status).unwrap()}
}

/// The application side of the cascade beside the played server.
struct Fixture {
    client: Client,
    store: CoreStore,
    server: Server,
    /// A replayed control reports the work of an earlier step.
    replayed: bool,
    refused: Option<AgentStatus>,
    controls: Mutex<Vec<(&'static str, String, usize)>>,
    woken: Mutex<Vec<SandboxId>>,
}

impl Fixture {
    async fn new() -> Self {
        let (client, server) = played_server::start().await;
        Self {
            store: CoreStore::new(client.database(played_server::DATABASE)),
            client,
            server,
            replayed: false,
            refused: None,
            controls: Mutex::default(),
            woken: Mutex::default(),
        }
    }

    /// Prepare one attempt that finds this Workspace, the parent and these pages of Agents.
    fn attempt(&self, workspace: Document, agents: Vec<Vec<Document>>) {
        let mut server = self.server.lock().unwrap();
        server.find("workspaces", page(vec![workspace]));
        let parent = doc! {"revision": parent().revision as i64};
        server.find("sandboxes", page(vec![parent]));
        for rows in agents {
            server.find("agents", page(rows));
        }
    }

    async fn advance(&self) -> Result<Option<Vec<Agent>>, SandboxStoreError> {
        self.advance_with(&workspace(), &parent(), &lease()).await
    }

    async fn advance_with(
        &self,
        workspace: &Workspace,
        parent: &Sandbox,
        lease: &ActiveOpLease,
    ) -> Result<Option<Vec<Agent>>, SandboxStoreError> {
        advance(
            &self.client,
            &self.store,
            self,
            workspace,
            parent,
            lease,
            AT,
        )
        .await
    }

    fn sent(&self) -> Vec<String> {
        sent(&self.server)
    }

    fn controls(&self) -> Vec<(&'static str, String, usize)> {
        std::mem::take(&mut self.controls.lock().unwrap())
    }

    fn woken(&self) -> usize {
        let woken = std::mem::take(&mut *self.woken.lock().unwrap());
        assert!(woken.iter().all(|sandbox| *sandbox == parent().id));
        woken.len()
    }

    /// Record a control with the parent locks that were written before it.
    fn control(
        &self,
        kind: &'static str,
        target: &layer2_core::sandbox::store::AgentControlTarget,
    ) -> Result<AgentControlResult, TransactionLogError> {
        let commands = &self.server.lock().unwrap().commands;
        let locks = commands.iter().filter(|sent| sent.contains_key("update"));
        let id = target.agent_id.as_str();
        let recorded = (kind, id.to_owned(), locks.count());
        self.controls.lock().unwrap().push(recorded);
        if self.refused == Some(target.expected_status) {
            return Err(TransactionLogError::Domain(SandboxStoreError::Conflict));
        }
        let agent = child(id, target.expected_status);
        Ok(if self.replayed {
            AgentControlResult::Existing(agent)
        } else {
            AgentControlResult::Scheduled(agent)
        })
    }
}

impl RecoveryPort for Fixture {
    fn lock_parent<'a>(
        &'a self,
        _: &'a str,
        _: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<(), ApplyError>> {
        unreachable!("the cascade locks its parent itself")
    }

    fn read_sandbox(document: &Document) -> Result<Sandbox, SandboxStoreError> {
        Ok(Sandbox {
            revision: document.get_i64("revision").unwrap() as u64,
            ..parent()
        })
    }

    fn children<'a>(
        &'a self,
        _: &'a Workspace,
        _: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<RemovalChildren, ApplyError>> {
        unreachable!("the cascade reads its children page by page")
    }

    fn reserved_workspaces<'a>(
        &'a self,
        _: &'a SandboxId,
        _: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<u64, ApplyError>> {
        unreachable!("the cascade reserves no slot")
    }

    fn admission_filter(_: &str, _: &str, _: Document) -> Result<Document, ApplyError> {
        unreachable!("the cascade admits no Workspace")
    }
}

impl CascadePort for Fixture {
    fn parse_children(
        _: &Workspace,
        worktrees: Vec<Document>,
        agents: Vec<Document>,
    ) -> Result<RemovalChildren, ApplyError> {
        assert!(worktrees.is_empty());
        let read = |row: &Document| {
            let status = mongodb::bson::deserialize_from_bson(row.get("status").unwrap().clone());
            child(row.get_str("_id").unwrap(), status.unwrap())
        };
        Ok(RemovalChildren {
            agents: agents.iter().map(read).collect(),
            worktrees: BTreeMap::new(),
        })
    }

    fn stage_child_stop<'a>(
        &'a self,
        _: &'a mut TransactionScope<'_>,
        request: AgentStopRequest,
        held: &'a ActiveOpLease,
    ) -> BoxFuture<'a, Result<AgentControlResult, TransactionLogError>> {
        assert_eq!(request.reason, AgentStopReason::Owner);
        assert_eq!((request.requested_at.as_str(), held), (AT, &lease()));
        Box::pin(async move { self.control("stop", &request.target) })
    }

    fn stage_child_delete<'a>(
        &'a self,
        _: &'a mut TransactionScope<'_>,
        request: AgentDeleteRequest,
        held: &'a ActiveOpLease,
    ) -> BoxFuture<'a, Result<AgentControlResult, TransactionLogError>> {
        assert_eq!((request.requested_at.as_str(), held), (AT, &lease()));
        Box::pin(async move { self.control("delete", &request.target) })
    }

    fn child_control_admitted(&self, sandbox: &SandboxId) {
        // The wake follows the commit.
        let commands = &self.server.lock().unwrap().commands;
        assert!(commands.last().unwrap().contains_key("commitTransaction"));
        self.woken.lock().unwrap().push(sandbox.clone());
    }
}

/// The reads of one attempt, in their order.
const READS: [&str; 5] = [
    "aggregate",
    "find workspaces",
    "find sandboxes",
    "find worktrees",
    "find agents",
];
const LOCKS: [&str; 2] = ["update sandboxes", "update workspaces"];

#[tokio::test]
async fn only_a_removal_under_its_own_active_sandbox_advances() {
    let own = CascadeParent {
        kind: MajorOpKind::RemoveWorkspace,
        status: SandboxStatus::Active,
        sandbox: "sbx_a",
        claimed_sandbox: "sbx_a",
        owner: "owner",
        claimed_owner: "owner",
    };
    assert!(removal_may_cascade(own));

    let fixture = Fixture::new().await;
    let conflicts = |workspace: Workspace, parent: Sandbox, lease: ActiveOpLease| {
        let fixture = &fixture;
        async move {
            let result = fixture.advance_with(&workspace, &parent, &lease).await;
            assert_eq!(result, Err(SandboxStoreError::Conflict));
            assert_eq!(fixture.sent(), [""; 0]);
        }
    };
    let mut created = lease();
    created.op_kind = MajorOpKind::CreateWorkspace;
    conflicts(workspace(), parent(), created).await;
    let mut paused = parent();
    paused.status = SandboxStatus::Paused;
    conflicts(workspace(), paused, lease()).await;
    let mut moved = workspace();
    moved.sandbox_id = SandboxId("sbx_other".into());
    conflicts(moved, parent(), lease()).await;
    let mut foreign = parent();
    foreign.owner = layer2_core::ids::SubjectId("other".into());
    conflicts(workspace(), foreign, lease()).await;
}

#[test]
fn the_workspace_is_selected_by_its_claimed_removal() {
    let (workspace, mut lease) = (workspace(), lease());
    let deadline_at_ms = lease.deadline_at_ms;
    let exact = |phase: &str| {
        doc! {
            "revision": 2_i64,
            "status": "removing",
            "op_lease.op_kind": "remove_workspace",
            "op_lease.op_id": "workspace:wks_fixture:remove",
            "op_lease.op_fence": 1_i64,
            "op_lease.owner_member": "member",
            "op_lease.phase": phase,
            "op_lease.deadline_at_ms": deadline_at_ms,
            "$expr": live_workspace_operation_claim(),
        }
    };
    let claim = workspace_claim(&workspace).unwrap();
    let deadline = doc! {"$expr": {"$gt": ["$op_lease.deadline_at_ms", {"$toLong": "$$NOW"}]}};
    assert_eq!(
        custody_filter(&workspace, &lease).ok().unwrap(),
        doc! {"$and": [claim.clone(), deadline, exact("executing")]}
    );

    lease.phase = OpExecPhase::FencingRollback;
    let pinned = doc! {"workspace_effect_target": {"$type": "object"}};
    assert_eq!(
        custody_filter(&workspace, &lease).ok().unwrap(),
        doc! {"$and": [claim, pinned, exact("fencing_rollback")]}
    );

    let conflicts = |workspace: &Workspace, lease: &ActiveOpLease| {
        let filter = custody_filter(workspace, lease);
        assert!(matches!(
            filter,
            Err(ApplyError::Domain(SandboxStoreError::Conflict))
        ));
    };
    let mut unclaimed = workspace.clone();
    unclaimed.work.lease = None;
    conflicts(&unclaimed, &lease);
    let mut unstorable = workspace.clone();
    unstorable.revision = u64::MAX;
    conflicts(&unstorable, &lease);
    lease.op_fence = u64::MAX;
    conflicts(&workspace, &lease);
}

#[tokio::test]
async fn the_sandbox_is_locked_as_it_was_read() {
    let mut read = parent();
    assert_eq!(
        parent_filter(&read).ok().unwrap(),
        doc! {
            "_id": "sbx_lifecycle",
            "owner": "owner",
            "status": "active",
            "revision": 7_i64,
            "ledger_maintenance": {"$exists": false},
            "record.lifecycle.checkpoint_capture": Bson::Null,
        }
    );
    read.revision = u64::MAX;
    assert!(matches!(
        parent_filter(&read),
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    ));

    // A Sandbox that differs in any field is not the one that was read.
    let fixture = Fixture::new().await;
    fixture.attempt(admitted(&[]), vec![]);
    let changed = page(vec![doc! {"revision": 8_i64}]);
    fixture
        .server
        .lock()
        .unwrap()
        .finds
        .insert("sandboxes", [changed].into());
    assert_eq!(fixture.advance().await, Err(SandboxStoreError::Conflict));
    let mut stopped = READS[..3].to_vec();
    stopped.push("abortTransaction");
    assert_eq!(fixture.sent(), stopped);

    // Both locks must match, and no control is staged without them.
    for unmatched in ["sandboxes", "workspaces"] {
        fixture.server.lock().unwrap().unmatched = Some(unmatched);
        let agents = vec![vec![row("agt_a", AgentStatus::Ready)]];
        fixture.attempt(admitted(&["agt_a"]), agents);
        assert_eq!(fixture.advance().await, Err(SandboxStoreError::Conflict));
        let expected = [&READS[..], &LOCKS, &["abortTransaction"]].concat();
        assert_eq!(fixture.sent(), expected, "{unmatched}");
        assert!(fixture.controls().is_empty());
    }
}

#[tokio::test]
async fn a_replaced_operation_stops_before_the_sandbox_is_read() {
    assert!(origin_is_unchanged(4, 4));
    let fixture = Fixture::new().await;
    let stopped = ["aggregate", "find workspaces", "abortTransaction"];

    // The same names under a later originating fence belong to another operation.
    let mut replaced = admitted(&[]);
    let stored = replaced.get_document_mut("op_lease").unwrap();
    stored.insert("op_fence", 4_i64);
    fixture.attempt(replaced, vec![]);
    assert_eq!(fixture.advance().await, Err(SandboxStoreError::Conflict));
    assert_eq!(fixture.sent(), stopped);

    let fixture = Fixture::new().await;
    fixture.attempt(doc! {"_id": "wks_fixture"}, vec![]);
    assert_eq!(fixture.advance().await, Err(SandboxStoreError::Conflict));
    assert_eq!(fixture.sent(), stopped);

    let fixture = Fixture::new().await;
    let broken = doc! {"_id": "wks_fixture", "op_lease": {"op_id": "workspace:wks_fixture:remove"}};
    fixture.attempt(broken, vec![]);
    let result = fixture.advance().await;
    assert!(matches!(result, Err(SandboxStoreError::Corrupt(_))));
    assert_eq!(fixture.sent(), stopped);
}

#[tokio::test]
async fn every_page_of_children_is_read() {
    let limit = usize::from(MAX_PAGE_SIZE);
    assert!(another_page_follows(limit, MAX_PAGE_SIZE));
    assert!(!another_page_follows(limit - 1, MAX_PAGE_SIZE));

    let ids: Vec<_> = (0..=limit).map(|n| format!("agt_{n:04}")).collect();
    let rows: Vec<_> = ids.iter().map(|id| row(id, AgentStatus::Deleted)).collect();
    let (full, last) = rows.split_at(limit);
    let fixture = Fixture::new().await;
    let named: Vec<_> = ids.iter().map(String::as_str).collect();
    fixture.attempt(admitted(&named), vec![full.to_vec(), last.to_vec()]);
    let children = fixture.advance().await.unwrap().unwrap();
    assert_eq!(children.len(), limit + 1);

    let commands = take(&fixture.server);
    let pages: Vec<_> = commands
        .iter()
        .filter(|sent| sent.get_str("find").ok() == Some("agents"))
        .map(|sent| sent.get_document("filter").unwrap().clone())
        .collect();
    let next = doc! {"$gt": ids[limit - 1].as_str()};
    assert_eq!(
        pages,
        [
            doc! {"workspace_id": "wks_fixture"},
            doc! {"workspace_id": "wks_fixture", "_id": next},
        ]
    );
    // Final children end the step without a lock.
    assert!(!commands.iter().any(|sent| sent.contains_key("update")));
    assert_eq!((fixture.controls(), fixture.woken()), (vec![], 0));

    // A full page without the ID of its last row cannot be continued.
    let fixture = Fixture::new().await;
    fixture.attempt(admitted(&[]), vec![vec![doc! {}; limit]]);
    assert_eq!(
        fixture.advance().await,
        Err(SandboxStoreError::Corrupt(
            "Workspace removal child lineage is inconsistent".into()
        ))
    );
}

#[tokio::test]
async fn every_child_gets_its_next_control() {
    let (active, paused) = (SandboxStatus::Active, SandboxStatus::Paused);
    let (stop, delete) = (MajorOpKind::StopAgent, MajorOpKind::DeleteAgent);
    for (parent, child, selected, control) in [
        (active, AgentStatus::Stopping, None, ChildControl::Stop),
        (active, AgentStatus::Deleting, None, ChildControl::Delete),
        (
            paused,
            AgentStatus::Stopping,
            Some(delete),
            ChildControl::Delete,
        ),
        (active, AgentStatus::Ready, Some(stop), ChildControl::Stop),
        (active, AgentStatus::Deleted, None, ChildControl::Nothing),
        (
            active,
            AgentStatus::Ready,
            Some(MajorOpKind::RemoveWorkspace),
            ChildControl::Refuse,
        ),
    ] {
        assert_eq!(child_control(parent, child, selected), control);
    }

    let ids = ["agt_a", "agt_b", "agt_c", "agt_d", "agt_e"];
    let agents = || {
        let statuses = [
            AgentStatus::Ready,
            AgentStatus::Stopping,
            AgentStatus::Deleted,
            AgentStatus::Failed,
            AgentStatus::Deleting,
        ];
        let rows = ids.into_iter().zip(statuses);
        vec![rows.map(|(id, status)| row(id, status)).collect()]
    };
    // Each control follows the two parent locks.
    let staged = [
        ("stop", "agt_a".to_owned(), 2),
        ("stop", "agt_b".to_owned(), 2),
        ("delete", "agt_d".to_owned(), 2),
        ("delete", "agt_e".to_owned(), 2),
    ];
    let mut fixture = Fixture::new().await;
    for (replayed, woken) in [(false, 1), (true, 0)] {
        fixture.replayed = replayed;
        fixture.attempt(admitted(&ids), agents());
        assert_eq!(fixture.advance().await, Ok(None));
        assert_eq!(fixture.controls(), staged);
        assert_eq!(fixture.woken(), woken, "replayed: {replayed}");
        let expected = [&READS[..], &LOCKS, &["commitTransaction"]].concat();
        assert_eq!(fixture.sent(), expected);
    }

    // A refused control ends the step without a commit.
    fixture.refused = Some(AgentStatus::Stopping);
    fixture.attempt(admitted(&ids), agents());
    assert_eq!(fixture.advance().await, Err(SandboxStoreError::Conflict));
    assert_eq!(fixture.controls(), staged[..2]);
    let expected = [&READS[..], &LOCKS, &["abortTransaction"]].concat();
    assert_eq!((fixture.sent(), fixture.woken()), (owned(&expected), 0));

    // A child that the removal did not admit conflicts before any lock.
    fixture.attempt(admitted(&ids[..4]), agents());
    assert_eq!(fixture.advance().await, Err(SandboxStoreError::Conflict));
    let expected = [&READS[..], &["abortTransaction"]].concat();
    assert_eq!(fixture.sent(), expected);

    // A rollback waits for its children and changes nothing.
    let mut rollback = lease();
    rollback.phase = OpExecPhase::FencingRollback;
    fixture.attempt(admitted(&ids), agents());
    let (workspace, parent) = (workspace(), parent());
    let waits = fixture.advance_with(&workspace, &parent, &rollback);
    assert_eq!(waits.await, Ok(None));
    let expected = [&READS[..], &["commitTransaction"]].concat();
    assert_eq!((fixture.sent(), fixture.woken()), (owned(&expected), 0));
    assert!(fixture.controls().is_empty());
}

fn owned(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

#[tokio::test]
async fn only_a_known_abort_repeats_the_transaction() {
    assert!(!attempt_is_repeated(AttemptFailure::Refused));
    for transient in [false, true] {
        let failure = AttemptFailure::Driver { transient };
        assert_eq!(attempt_is_repeated(failure), transient);
    }
    let begun = |sent: &[String]| sent.iter().filter(|name| *name == "aggregate").count();
    let agents = || vec![vec![row("agt_a", AgentStatus::Deleted)]];

    // An aborted read and an aborted commit start again.
    let fixture = Fixture::new().await;
    {
        let mut server = fixture.server.lock().unwrap();
        server.finds = [("workspaces", [aborted()].into())].into();
        server.commits = [aborted()].into();
    }
    fixture.attempt(admitted(&["agt_a"]), agents());
    fixture.attempt(admitted(&["agt_a"]), agents());
    let children = fixture.advance().await.unwrap().unwrap();
    assert_eq!(children, [child("agt_a", AgentStatus::Deleted)]);
    assert_eq!(begun(&fixture.sent()), 3);

    // The step gives up after its shared number of attempts.
    let fixture = Fixture::new().await;
    let aborts = std::iter::repeat_with(aborted).take(9).collect();
    fixture.server.lock().unwrap().finds = [("workspaces", aborts)].into();
    assert_eq!(fixture.advance().await, Err(SandboxStoreError::Conflict));
    assert_eq!(begun(&fixture.sent()), 5);

    // Any other failure ends the step, and an uncertain commit starts no new transaction.
    let fixture = Fixture::new().await;
    fixture.server.lock().unwrap().finds = [("workspaces", [refused()].into())].into();
    let result = fixture.advance().await;
    assert!(matches!(result, Err(SandboxStoreError::Unavailable(_))));
    assert_eq!(begun(&fixture.sent()), 1);
    for commit in [refused(), uncertain()] {
        let fixture = Fixture::new().await;
        fixture.server.lock().unwrap().commits = std::iter::repeat_n(commit, 30).collect();
        let agents = vec![vec![row("agt_a", AgentStatus::Ready)]];
        fixture.attempt(admitted(&["agt_a"]), agents);
        let result = fixture.advance().await;
        assert!(matches!(result, Err(SandboxStoreError::Unavailable(_))));
        assert_eq!((begun(&fixture.sent()), fixture.woken()), (1, 0));
    }
}
