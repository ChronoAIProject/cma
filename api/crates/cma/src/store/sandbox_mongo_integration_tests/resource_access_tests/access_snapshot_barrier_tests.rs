//! Every authorization read retries a transient failure of its transaction's
//! opening snapshot barrier within its attempt budget, as it retries a
//! transient read; any other start failure stays final (503
//! `resource_access_unavailable` at the public interface).
use super::*;
use crate::store::sandbox_mongo::TRANSACTION_ATTEMPTS;
use layer2_core::sandbox::binding::{BindingConversationState, BindingState, BindingStore as _};
use layer2_core::sandbox::channel_usage::AgentChannelUsageState;
use layer2_core::sandbox::provider_associations::AgentProviderAssociationStore as _;
use layer2_core::sandbox::provider_associations::{
    association_page, AgentProviderAssociationSnapshot, ProviderAssociationBindingState,
    ProviderAssociationRecord,
};
use layer2_core::sandbox::store::AgentProvenanceOmission;
use layer2_core::sandbox::store::{AgentProvenanceInventoryStore as _, AgentProvenanceStore as _};
use layer2_core::sandbox::{
    AgentTaskStatus, HierarchyReadStore as _, SandboxAgentLineage, SandboxDetailRecord,
    SandboxHierarchyRecord,
};
use mongodb::bson::Timestamp;

const TRANSIENT: &[&str] = &["TransientTransactionError"];
const NO_LABELS: &[&str] = &[];

type Command = (String, Document);

/// The snapshot time and cursor of one successful cursor reply.
#[derive(Debug, Clone, Copy)]
struct Reply {
    at_cluster_time: Option<Timestamp>,
    cursor: Option<i64>,
}

/// The commands a reader started and its successful cursor replies, in order.
#[derive(Default)]
struct Started {
    commands: Mutex<Vec<Command>>,
    replies: Mutex<Vec<Reply>>,
}

impl Started {
    fn take(&self) -> Vec<Command> {
        self.take_with_replies().0
    }

    fn take_with_replies(&self) -> (Vec<Command>, Vec<Reply>) {
        let commands = std::mem::take(&mut *self.commands.lock().unwrap());
        (commands, std::mem::take(&mut *self.replies.lock().unwrap()))
    }
}

/// A reader bound to the application database exactly as production binds it
/// (`store/mongo/options.rs`), so every authorization transaction opens with
/// the collectionless barrier `aggregate: 1` (`transaction_barrier.rs`).
async fn production_reader(name: &str, app: &str, started: &Arc<Started>) -> Client {
    let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    crate::store::transaction_barrier::bind(&mut options, name);
    options.app_name = Some(app.to_owned());
    let started = started.clone();
    options.command_event_handler = Some(EventHandler::callback(move |event| match event {
        CommandEvent::Started(event) => started
            .commands
            .lock()
            .unwrap()
            .push((event.command_name, event.command)),
        CommandEvent::Succeeded(event) => {
            if let Ok(cursor) = event.reply.get_document("cursor") {
                let at_cluster_time = cursor
                    .get_timestamp("atClusterTime")
                    .or_else(|_| event.reply.get_timestamp("atClusterTime"))
                    .ok();
                started.replies.lock().unwrap().push(Reply {
                    at_cluster_time,
                    cursor: cursor.get_i64("id").ok(),
                });
            }
        }
        _ => {}
    }));
    Client::with_options(options).unwrap()
}

fn is_barrier(command: &Document) -> bool {
    matches!(command.get("aggregate"), Some(Bson::Int32(1)))
}

fn barriers(commands: &[Command]) -> usize {
    commands
        .iter()
        .filter(|(_, command)| is_barrier(command))
        .count()
}

fn lineage_reads(commands: &[Command]) -> usize {
    commands
        .iter()
        .filter(|(_, command)| command.get_str("aggregate").is_ok())
        .count()
}

/// The server session and transaction number a command ran under.
fn transaction(command: &Document) -> Option<(Document, i64)> {
    let session = command.get_document("lsid").ok()?.clone();
    Some((session, command.get_i64("txnNumber").ok()?))
}

/// Every attempt is its own transaction opened by the barrier; the read runs
/// only in the transaction of the attempt that started, which ends with an
/// abort; nothing writes or commits.
fn assert_read_only_attempts(commands: &[Command], attempts: usize, recovers: bool, case: &str) {
    let opened: Vec<_> = commands
        .iter()
        .filter(|(_, command)| is_barrier(command))
        .map(|(_, command)| {
            assert!(
                matches!(command.get_bool("startTransaction"), Ok(true)),
                "{case}"
            );
            transaction(command).expect("the barrier runs in a transaction")
        })
        .collect();
    assert_eq!(opened.len(), attempts, "{case}: one barrier per attempt");
    let fresh: std::collections::HashSet<_> = opened
        .iter()
        .map(|(session, txn)| (format!("{session:?}"), *txn))
        .collect();
    assert_eq!(
        fresh.len(),
        attempts,
        "{case}: each attempt is a new transaction"
    );
    for (name, _) in commands {
        assert!(
            !matches!(
                name.as_str(),
                "insert"
                    | "update"
                    | "delete"
                    | "findAndModify"
                    | "bulkWrite"
                    | "commitTransaction"
            ),
            "{case}: an authorization read sent {name}"
        );
    }
    let read: Vec<_> = commands
        .iter()
        .filter(|(name, command)| {
            !is_barrier(command) && !matches!(name.as_str(), "abortTransaction" | "killCursors")
        })
        .collect();
    let Some(started) = opened.last().filter(|_| recovers) else {
        assert!(
            read.is_empty(),
            "{case}: no read after a failed start: {read:?}"
        );
        return;
    };
    assert!(!read.is_empty(), "{case}: the started attempt reads");
    for (name, command) in read {
        assert_eq!(
            transaction(command).as_ref(),
            Some(started),
            "{case}: {name} ran outside the started attempt's transaction"
        );
    }
    assert!(
        commands
            .iter()
            .any(|(name, command)| name == "abortTransaction"
                && transaction(command).as_ref() == Some(started)),
        "{case}: the read-only transaction ends with an abort"
    );
}

/// Fail this reader's next `times` aggregates with `code` and `labels`.
async fn fail_aggregates(admin: &Client, app: &str, times: usize, code: i32, labels: &[&str]) {
    admin
        .database("admin")
        .run_command(doc! {
            "configureFailPoint": "failCommand",
            "mode": {"times": i32::try_from(times).unwrap()},
            "data": {
                "failCommands": ["aggregate"], "appName": app,
                "errorCode": code, "errorLabels": labels,
            },
        })
        .await
        .unwrap();
}

async fn clear_failpoint(admin: &Client) {
    admin
        .database("admin")
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
}

/// One receipt line per arm (shown with `--nocapture`): every command with its
/// target and the ordinal of the transaction it ran in.
fn trace(arm: &str, commands: &[Command]) {
    let mut transactions: Vec<(String, i64)> = Vec::new();
    let line: Vec<String> = commands
        .iter()
        .map(|(name, command)| {
            let target = match command.get(name.as_str()) {
                Some(Bson::String(collection)) => collection.clone(),
                Some(Bson::Int32(1)) => "1".into(),
                _ => String::new(),
            };
            let ordinal = transaction(command).map_or_else(String::new, |(session, number)| {
                let key = (format!("{session:?}"), number);
                let index = match transactions.iter().position(|seen| *seen == key) {
                    Some(index) => index,
                    None => {
                        transactions.push(key);
                        transactions.len() - 1
                    }
                };
                format!("@t{}", index + 1)
            });
            format!("{name}({target}){ordinal}")
        })
        .collect();
    eprintln!("[trace] {arm}: {}", line.join(" "));
}

/// The body reads of a trace: every command except barriers and cleanup, by
/// name and target collection.
fn body_reads(commands: &[Command]) -> Vec<(String, String)> {
    commands
        .iter()
        .filter(|(name, command)| {
            !is_barrier(command) && !matches!(name.as_str(), "abortTransaction" | "killCursors")
        })
        .map(|(name, command)| {
            let target = command.get_str(name.as_str()).unwrap_or_default();
            (name.clone(), target.to_owned())
        })
        .collect()
}

/// A read that recovered from one transient barrier failure: the first command
/// is the opening barrier, there are two barrier-opened transactions, and
/// every body read runs in the second, which aborts; nothing writes or commits.
fn assert_recovered(arm: &str, commands: &[Command]) {
    trace(arm, commands);
    assert!(
        commands
            .first()
            .is_some_and(|(_, command)| is_barrier(command)
                && matches!(command.get_bool("startTransaction"), Ok(true))),
        "{arm}: the first command is the opening barrier: {commands:?}"
    );
    assert_read_only_attempts(commands, 2, true, arm);
}

/// Why a trace is not one standalone snapshot read, if it is not: a nonempty
/// body; no barrier, transaction field, write, abort or commit; one server
/// session; every data command at snapshot level and each later one at the
/// snapshot time the first reply returned; every getMore on a cursor an earlier
/// reply opened.
fn standalone_violation(commands: &[Command], replies: &[Reply]) -> Option<String> {
    let data: Vec<_> = commands
        .iter()
        .filter(|(name, _)| matches!(name.as_str(), "find" | "aggregate" | "count" | "distinct"))
        .collect();
    if data.is_empty() {
        return Some("no body read".into());
    }
    let session = commands[0].1.get_document("lsid").ok();
    let cursors: Vec<i64> = replies.iter().filter_map(|reply| reply.cursor).collect();
    for (name, command) in commands {
        if is_barrier(command) {
            return Some("a transaction barrier".into());
        }
        if matches!(
            name.as_str(),
            "insert"
                | "update"
                | "delete"
                | "findAndModify"
                | "bulkWrite"
                | "abortTransaction"
                | "commitTransaction"
        ) {
            return Some(format!("sent {name}"));
        }
        if let Some(field) = ["startTransaction", "autocommit", "txnNumber"]
            .into_iter()
            .find(|field| command.contains_key(field))
        {
            return Some(format!("{name} carries {field}"));
        }
        if session.is_none() || command.get_document("lsid").ok() != session {
            return Some(format!("{name} left the snapshot session"));
        }
        if name == "getMore" && !cursors.contains(&command.get_i64("getMore").unwrap_or(0)) {
            return Some("getMore on a cursor no earlier reply opened".into());
        }
    }
    let snapshot_time = replies.first().and_then(|reply| reply.at_cluster_time);
    for (position, (name, command)) in data.into_iter().enumerate() {
        let concern = command.get_document("readConcern").ok();
        if concern.and_then(|concern| concern.get_str("level").ok()) != Some("snapshot") {
            return Some(format!("{name} is not a snapshot read"));
        }
        let at = concern.and_then(|concern| concern.get_timestamp("atClusterTime").ok());
        if (position > 0 || at.is_some()) && (at.is_none() || at != snapshot_time) {
            return Some(format!(
                "{name} reads at {at:?}, not the first reply's snapshot time {snapshot_time:?}"
            ));
        }
    }
    None
}

/// The enabled arm of a standalone mode: one standalone snapshot read.
fn assert_standalone(arm: &str, commands: &[Command], replies: &[Reply]) {
    trace(arm, commands);
    if let Some(violation) = standalone_violation(commands, replies) {
        panic!("{arm}: {violation}: {commands:?}");
    }
}

/// The disabled arm of a standalone mode: one barrier-opened read transaction
/// and its cleanup, which the standalone assertion rejects.
fn assert_transactional(arm: &str, commands: &[Command], replies: &[Reply]) {
    trace(arm, commands);
    assert_read_only_attempts(commands, 1, true, arm);
    assert!(
        standalone_violation(commands, replies).is_some(),
        "{arm}: the standalone assertion must reject a transactional trace"
    );
}

/// One arm: arm a one-shot barrier failure if asked, read, clear the
/// failpoint, then return the result with its trace.
async fn arm<T>(
    r: &Readers,
    fault: Option<(i32, &[&str])>,
    read: impl std::future::Future<Output = T>,
) -> (T, Vec<Command>, Vec<Reply>) {
    r.started.take();
    if let Some((code, labels)) = fault {
        fail_aggregates(&r.admin, &r.app, 1, code, labels).await;
    }
    let value = read.await;
    clear_failpoint(&r.admin).await;
    let (commands, replies) = r.started.take_with_replies();
    (value, commands, replies)
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn transient_snapshot_barrier_failures_retry_within_the_read_budget() {
    let (admin, name) = database("access_snapshot_barrier").await;
    let app = format!("access-barrier-{}", uuid::Uuid::new_v4());
    let started = Arc::new(Started::default());
    let client = production_reader(&name, &app, &started).await;
    let (store, target) = fixture(&client, &name).await;
    let expected = store.resource_access_snapshot(&target).await.unwrap();
    let opening = unfailed_transactional_read(&store, &target, &started).await;
    assert_eq!(
        (barriers(&opening), lineage_reads(&opening)),
        (1, 1),
        "the production-bound reader opens each transaction with the barrier"
    );
    // (failures, code, labels, recovers): WriteConflict, SnapshotUnavailable and
    // NoSuchTransaction with the transient label; the whole budget; a
    // non-transient error; and an uncertain earlier transaction.
    let cases: [(usize, i32, &[&str], bool); 7] = [
        (1, 112, TRANSIENT, true),
        (1, 246, TRANSIENT, true),
        (1, 251, TRANSIENT, true),
        (TRANSACTION_ATTEMPTS - 1, 246, TRANSIENT, true),
        (TRANSACTION_ATTEMPTS, 246, TRANSIENT, false),
        (1, 2, NO_LABELS, false),
        (
            1,
            50,
            &[
                "TransientTransactionError",
                "UnknownTransactionCommitResult",
            ],
            false,
        ),
    ];
    for (failures, code, labels, recovers) in cases {
        let case = format!("{failures} x code {code} {labels:?}");
        for snapshot_session in [false, true] {
            let reader = store.clone().with_access_snapshot_session(snapshot_session);
            started.take();
            fail_aggregates(&admin, &app, failures, code, labels).await;
            let result = reader.resource_access_snapshot(&target).await;
            clear_failpoint(&admin).await;
            let commands = started.take();
            // A transient failure is retried on a fresh session up to the budget;
            // any other failure is final after one attempt.
            let attempts = if labels == TRANSIENT {
                failures + usize::from(recovers)
            } else {
                1
            };
            if snapshot_session {
                // No transaction, so no barrier: the read's own policy applies.
                assert_eq!(barriers(&commands), 0, "{case}");
                assert_eq!(lineage_reads(&commands), attempts, "{case}");
            } else {
                assert_eq!(barriers(&commands), attempts, "{case}");
                assert_eq!(lineage_reads(&commands), usize::from(recovers), "{case}");
            }
            if recovers {
                assert_eq!(
                    result.as_ref(),
                    Ok(&expected),
                    "{case}, session {snapshot_session}"
                );
            } else {
                assert_eq!(
                    result,
                    Err(ResourceAccessStoreError::Unavailable),
                    "{case}, session {snapshot_session}"
                );
            }
            // Nothing is left behind: the next read is the same coherent snapshot.
            assert_eq!(
                reader.resource_access_snapshot(&target).await.as_ref(),
                Ok(&expected)
            );
        }
    }
    admin.database(&name).drop().await.unwrap();
    client.shutdown().await;
    admin.shutdown().await;
}

/// The commands one unfailed transactional read sends.
async fn unfailed_transactional_read(
    store: &MongoSandboxStore,
    target: &ResourceTarget,
    started: &Started,
) -> Vec<Command> {
    started.take();
    store
        .clone()
        .with_access_snapshot_session(false)
        .resource_access_snapshot(target)
        .await
        .unwrap();
    started.take()
}

/// One authorization reader's contract at its transaction-opening barrier: it
/// opens with the barrier, a transient barrier failure recovers on a fresh
/// session with the same result, the attempt budget bounds repeated transient
/// failures, and a non-transient failure is final after one attempt.
async fn barrier_contract<F, Fut>(name: &str, admin: &Client, app: &str, started: &Started, read: F)
where
    F: Fn() -> Fut,
    Fut: std::future::Future<Output = String>,
{
    started.take();
    let baseline = read().await;
    assert_read_only_attempts(&started.take(), 1, true, name);
    assert!(!baseline.contains("Unavailable"), "{name}: {baseline}");
    for (failures, code, labels, recovers) in [
        (1, 246, TRANSIENT, true),
        (TRANSACTION_ATTEMPTS - 1, 112, TRANSIENT, true),
        (TRANSACTION_ATTEMPTS, 246, TRANSIENT, false),
        (1, 2, NO_LABELS, false),
    ] {
        fail_aggregates(admin, app, failures, code, labels).await;
        let outcome = read().await;
        clear_failpoint(admin).await;
        let attempts = if labels == TRANSIENT {
            failures + usize::from(recovers)
        } else {
            1
        };
        let case = format!("{name}: {failures} x code {code} {labels:?}");
        let commands = started.take();
        trace(&case, &commands);
        assert_read_only_attempts(&commands, attempts, recovers, &case);
        if recovers {
            assert_eq!(outcome, baseline, "{case}");
        } else {
            assert!(outcome.contains("Unavailable"), "{case}: {outcome}");
        }
    }
    assert_eq!(read().await, baseline, "{name} reads normally afterwards");
}

/// One production-bound store and the identities every reader is asked about.
/// The fixture Sandbox is shared whole with `org`, so the organization and
/// shared readers return a populated, authorized page.
struct Readers {
    admin: Client,
    name: String,
    app: String,
    started: Arc<Started>,
    client: Client,
    store: MongoSandboxStore,
    target: ResourceTarget,
    lineage: ResourceLineage,
    /// The Agent's complete authority after the whole-Sandbox View share.
    authority: ResourceAccessSnapshot,
    /// The share and policy revision the share mutation returned.
    share: ResourceShare,
    policy_revision: u64,
    organizations: [SubjectId; 1],
    recipient: SubjectId,
    page: PageRequest,
    sandboxes: layer2_core::sandbox::OwnerSandboxQuery,
    agents: layer2_core::sandbox::AgentListQuery,
}

impl Readers {
    async fn open() -> Self {
        Self::open_with(false).await
    }

    /// `bindings` prepares the provider binding schema first, as production
    /// startup does, so the store accepts provider bindings.
    async fn open_with(bindings: bool) -> Self {
        let (admin, name) = database("access_reader_barriers").await;
        if bindings {
            crate::store::migrations::prepare_bindings_for_test(&admin.database(&name)).await;
        }
        let app = format!("access-readers-{}", uuid::Uuid::new_v4());
        let started = Arc::new(Started::default());
        let client = production_reader(&name, &app, &started).await;
        let (store, target) = fixture(&client, &name).await;
        let sandbox_id = store
            .resource_access_snapshot(&target)
            .await
            .unwrap()
            .lineage
            .sandbox
            .id;
        let whole = store
            .resource_access_snapshot(&ResourceTarget::Sandbox { sandbox_id })
            .await
            .unwrap();
        let receipt = store
            .mutate_share(mutation(&whole, "barrier-whole", ShareMode::View))
            .await
            .unwrap();
        let authority = store.resource_access_snapshot(&target).await.unwrap();
        let lineage = authority.lineage.clone();
        let page = PageRequest::new(10, None).unwrap();
        Self {
            organizations: [SubjectId::new("org")],
            recipient: SubjectId::new("recipient"),
            sandboxes: layer2_core::sandbox::OwnerSandboxQuery {
                page: page.clone(),
                ..Default::default()
            },
            agents: Default::default(),
            page,
            admin,
            name,
            app,
            started,
            client,
            store,
            target,
            lineage,
            authority,
            share: receipt.share,
            policy_revision: receipt.policy_revision,
        }
    }

    fn subject(&self) -> &SubjectId {
        &self.lineage.sandbox.owner
    }

    fn person(&self) -> ResourceOwner {
        ResourceOwner::Person {
            subject: self.subject().clone(),
        }
    }

    fn organization(&self) -> ResourceOwner {
        ResourceOwner::Organization {
            subject: self.organizations[0].clone(),
        }
    }

    fn sandbox(&self) -> &SandboxId {
        &self.lineage.sandbox.id
    }

    fn workspace(&self) -> &WorkspaceId {
        &self.lineage.workspace.as_ref().unwrap().id
    }

    fn agent(&self) -> &AgentId {
        &self.lineage.agent.as_ref().unwrap().id
    }

    /// An Agent, its Workspace and its Sandbox in one batch.
    fn mixed_targets(&self) -> [ResourceTarget; 3] {
        [
            self.target.clone(),
            ResourceTarget::Workspace {
                workspace_id: self.workspace().clone(),
            },
            ResourceTarget::Sandbox {
                sandbox_id: self.sandbox().clone(),
            },
        ]
    }

    async fn close(self) {
        self.admin.database(&self.name).drop().await.unwrap();
        self.client.shutdown().await;
        self.admin.shutdown().await;
    }
}

fn sandbox_ids(rows: &[ResourceAccessSnapshot]) -> Vec<&SandboxId> {
    rows.iter().map(|row| &row.lineage.sandbox.id).collect()
}

fn agent_ids(rows: &[ResourceAccessSnapshot]) -> Vec<&AgentId> {
    rows.iter()
        .map(|row| &row.lineage.agent.as_ref().unwrap().id)
        .collect()
}

fn usage_agent_ids(
    rows: &[layer2_core::sandbox::store::AgentChannelUsageSnapshot],
) -> Vec<&AgentId> {
    rows.iter()
        .map(|row| &row.provenance.resource.lineage.agent.as_ref().unwrap().id)
        .collect()
}

fn omission_ids(omitted: &[AgentProvenanceOmission]) -> Vec<(&AgentId, &WorkspaceId, &WorktreeId)> {
    omitted
        .iter()
        .map(|omission| {
            (
                &omission.agent.id,
                &omission.workspace.id,
                &omission.worktree.id,
            )
        })
        .collect()
}

/// Which parents of a seeded Agent are written: `Create` writes its Sandbox and
/// Ready Workspace, `Existing` reuses both, and `Absent` writes the Ready
/// Workspace of a Sandbox that is never written.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Parents {
    Create,
    Existing,
    Absent,
}

/// The typed records of one seeded lineage, as written.
struct Seeded {
    workspace: Option<Workspace>,
    worktree: Worktree,
    agent: Agent,
}

/// A Ready Agent with its own assigned Worktree in Workspace `workspace_id` of
/// Sandbox `sandbox_id`, owned by `owner`, with the retained Created and
/// ConversationOpened log the shared fixture gives its Agent.
async fn seed_agent(
    store: &MongoSandboxStore,
    owner: &SubjectId,
    (sandbox_id, workspace_id, agent_id): (&str, &str, &str),
    parents: Parents,
) -> Seeded {
    let mut parent = sandbox(sandbox_id);
    parent.owner = owner.clone();
    parent.name = sandbox_id.into();
    let mut agent = ready_agent(&parent, agent_id);
    agent.workspace_id = WorkspaceId(workspace_id.into());
    agent.created_at = NOW.into();
    agent.updated_at = NOW.into();
    agent.ready_at = Some(NOW.into());
    agent.conversation.last_seq = 2;
    let (mut worktree, _) = worktree_and_agent(&parent.id);
    worktree.id = agent.worktree_id.clone();
    worktree.workspace_id = agent.workspace_id.clone();
    worktree.owner = owner.clone();
    worktree.name = format!("tree-{agent_id}");
    worktree.path = format!("/home/cma/{workspace_id}/.worktrees/tree-{agent_id}");
    worktree.branch = format!("cma/{agent_id}");
    worktree.agent_id = Some(agent.id.clone());
    let workspace = (parents != Parents::Existing)
        .then(|| ready_workspace(&parent, workspace_id, workspace_id));
    if parents == Parents::Create {
        store.create_sandbox(parent).await.unwrap();
    }
    if let Some(workspace) = &workspace {
        store
            .workspaces
            .insert_one(crate::store::workspaces::workspace_document(workspace).unwrap())
            .await
            .unwrap();
    }
    store
        .worktrees
        .insert_one(crate::store::worktrees::worktree_document(&worktree).unwrap())
        .await
        .unwrap();
    store
        .agents
        .insert_one(crate::store::agents::agent_document(&agent).unwrap())
        .await
        .unwrap();
    for (seq, kind) in [
        (
            1,
            AgentLogKind::Created {
                workspace_id: agent.workspace_id.clone(),
                worktree_id: agent.worktree_id.clone(),
            },
        ),
        (
            2,
            AgentLogKind::ConversationOpened {
                conversation_id: agent.conversation.conversation_id.clone().unwrap(),
                runtime_generation: 1,
            },
        ),
    ] {
        store
            .agent_log
            .insert_one(
                log_document(&AgentLogEntry {
                    agent_id: agent.id.clone(),
                    seq,
                    appended_at: NOW.into(),
                    kind,
                })
                .unwrap(),
            )
            .await
            .unwrap();
    }
    Seeded {
        workspace,
        worktree,
        agent,
    }
}

/// `sbx_other`: a second, never shared Sandbox of the fixture owner with its
/// own Ready Workspace, assigned Worktree and an Agent that sorts first.
async fn seed_other_sandbox(r: &Readers) -> Agent {
    let ids = ("sbx_other", "wks_other", "agt_a_private");
    seed_agent(&r.store, r.subject(), ids, Parents::Create)
        .await
        .agent
}

/// The Sandbox detail reader with the Agent lineage projection selected and
/// unbatched child reads, in the given Sandbox snapshot mode.
fn detail_reader(r: &Readers, snapshot: bool) -> MongoSandboxStore {
    r.store
        .clone()
        .with_sandbox_agent_projection(true)
        .with_sandbox_batched_reads(false)
        .with_sandbox_snapshot_reads(snapshot)
}

/// The fixture Sandbox's complete hierarchy, from the typed records captured
/// before any monitored read.
fn complete_hierarchy(r: &Readers) -> SandboxHierarchyRecord {
    let lineage = &r.authority.lineage;
    SandboxHierarchyRecord {
        sandbox: lineage.sandbox.clone(),
        workspaces: vec![lineage.workspace.clone().unwrap()],
        worktrees: vec![lineage.worktree.clone().unwrap()],
        agents: vec![lineage.agent.clone().unwrap()],
    }
}

/// The fixture Sandbox's projected detail: its complete records and one Agent
/// lineage, from the typed records captured before any monitored read.
fn projected_detail(r: &Readers) -> SandboxDetailRecord {
    let complete = complete_hierarchy(r);
    let agent = &complete.agents[0];
    SandboxDetailRecord::Projected(SandboxHierarchyRecord {
        agents: vec![SandboxAgentLineage {
            id: agent.id.clone(),
            sandbox_id: agent.sandbox_id.clone(),
            workspace_id: agent.workspace_id.clone(),
            worktree_id: agent.worktree_id.clone(),
            owner: agent.owner.clone(),
            revision: agent.revision,
        }],
        sandbox: complete.sandbox,
        workspaces: complete.workspaces,
        worktrees: complete.worktrees,
    })
}

/// The fixture Agent's complete inventory row, derived independently: its
/// provenance from the provenance reader, its empty channel usage, and the task
/// status of its latest task entry. Task status reads only Created, turn and
/// gap entries, so the retained log's latest one is Created, not
/// ConversationOpened.
async fn expected_usage(r: &Readers) -> layer2_core::sandbox::store::AgentChannelUsageSnapshot {
    let provenance = r.store.agent_provenance_snapshot(r.agent()).await.unwrap();
    let agent = r.lineage.agent.clone().unwrap();
    let latest = AgentLogEntry {
        agent_id: agent.id.clone(),
        seq: 1,
        appended_at: NOW.into(),
        kind: AgentLogKind::Created {
            workspace_id: agent.workspace_id.clone(),
            worktree_id: agent.worktree_id.clone(),
        },
    };
    let task_status = AgentTaskStatus::from_latest(&agent, Some(&latest), None, false);
    assert_eq!(task_status, AgentTaskStatus::NotStarted);
    layer2_core::sandbox::store::AgentChannelUsageSnapshot {
        task_status,
        state: AgentChannelUsageState::empty(provenance.creation_provenance(&agent.id).unwrap()),
        provenance,
    }
}

async fn associations(
    r: &Readers,
    page: &PageRequest,
) -> Result<AgentProviderAssociationSnapshot, SandboxStoreError> {
    r.store
        .agent_provider_associations(r.subject(), r.agent(), page)
        .await
}

/// One test per authorization reader, each through its public store method
/// with its own terminal mapping. The unfailed result must match the typed
/// expectation; every barrier case must then reproduce it exactly.
macro_rules! reader_barrier_tests {
    ($($test:ident: $reader:literal => |$r:ident| $read:expr, expect |$v:ident| $expect:expr;)*) => {$(
        #[tokio::test]
        #[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
        async fn $test() {
            let readers = Readers::open().await;
            let $r = &readers;
            let clean = $read.await;
            let $v = &clean;
            assert!($expect, "{}: {:?}", $reader, clean);
            barrier_contract($reader, &$r.admin, &$r.app, &$r.started, || async move {
                format!("{:?}", $read.await)
            })
            .await;
            readers.close().await;
        }
    )*};
}

reader_barrier_tests! {
    resource_authority_retries_a_transient_barrier: "resource authority" =>
        |r| r.store.resource_access_snapshot(&r.target),
        expect |v| v.as_ref().is_ok_and(|s| agent_ids(std::slice::from_ref(s)) == [r.agent()]);
    organization_sandboxes_retry_a_transient_barrier: "organization Sandboxes" =>
        |r| r.store.organization_sandboxes(&r.organizations[0], &r.sandboxes),
        expect |v| v.as_ref().is_ok_and(|rows| sandbox_ids(rows) == [r.sandbox()]);
    shared_sandboxes_retry_a_transient_barrier: "shared Sandboxes" =>
        |r| r.store.shared_sandboxes(&r.recipient, &r.organizations, &r.sandboxes),
        expect |v| v.as_ref().is_ok_and(|rows| sandbox_ids(rows) == [r.sandbox()]);
    organization_agents_retry_a_transient_barrier: "organization Agents" =>
        |r| r.store.organization_agents(&r.organizations[0], &r.agents, &r.page),
        expect |v| v.as_ref().is_ok_and(|rows| agent_ids(rows) == [r.agent()]);
    multi_target_authority_retries_a_transient_barrier: "multi-target authority" =>
        |r| r.store.resource_access_snapshots(&r.mixed_targets()),
        // One transaction: every row reads the same Sandbox revision.
        expect |v| v.as_ref().is_ok_and(|rows| rows.len() == 3
            && rows.iter().all(|row| row.lineage.sandbox == rows[0].lineage.sandbox)
            && rows[0].lineage.agent.as_ref().map(|a| &a.id) == Some(r.agent())
            && rows[2].lineage.agent.is_none());
    sandbox_hierarchy_retries_a_transient_barrier: "Sandbox hierarchy" =>
        |r| r.store.read_sandbox_hierarchy(r.sandbox()),
        expect |v| matches!(v, Ok(Some(record)) if &record.sandbox.id == r.sandbox()
            && record.agents.iter().map(|agent| &agent.id).eq([r.agent()]));
    workspace_hierarchy_retries_a_transient_barrier: "Workspace hierarchy" =>
        |r| r.store.read_workspace_hierarchy(r.workspace()),
        expect |v| matches!(v, Ok(Some(record)) if &record.workspace.id == r.workspace());
    agent_provenance_retries_a_transient_barrier: "Agent provenance" =>
        |r| r.store.agent_provenance_snapshot(r.agent()),
        expect |v| v.as_ref().is_ok_and(|s| agent_ids(std::slice::from_ref(&s.resource)) == [r.agent()]);
    missing_agent_provenance_retries_a_transient_barrier: "missing Agent provenance" =>
        |r| r.store.agent_provenance_snapshot(&AgentId("agt_missing".into())),
        expect |v| matches!(v, Err(SandboxStoreError::NotFound));
    agent_provenance_inventory_retries_a_transient_barrier: "Agent provenance inventory" =>
        |r| r.store.scan_agent_provenance_inventory(&r.person(), &r.agents, &r.page),
        expect |v| v.as_ref().is_ok_and(|rows| usage_agent_ids(rows) == [r.agent()]);
    organization_agent_provenance_inventory_retries_a_transient_barrier:
        "organization Agent provenance inventory" =>
        |r| r.store.scan_agent_provenance_inventory(&r.organization(), &r.agents, &r.page),
        expect |v| v.as_ref().is_ok_and(|rows| usage_agent_ids(rows) == [r.agent()]);
    shared_agent_provenance_inventory_retries_a_transient_barrier:
        "shared Agent provenance inventory" =>
        |r| r.store.scan_shared_agent_provenance_inventory(
            &r.recipient, &r.organizations, &r.agents, &r.page),
        expect |v| v.as_ref().is_ok_and(|rows| usage_agent_ids(rows) == [r.agent()]);
}

/// The direct Agent projection entry recovers a transient opening-barrier
/// failure with the complete typed authority and keeps a non-transient failure
/// final. On a fresh fixture whose parent Sandbox alone is deleted it reports
/// the typed absent parent, where the ordinary entry reports corruption.
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn agent_projection_snapshot_retries_a_transient_barrier() {
    let readers = Readers::open().await;
    let r = &readers;
    let reader = &r.store.clone().with_access_snapshot_session(false);
    let expected = &r.authority;
    let lineage = &expected.lineage;
    let workspace = lineage.workspace.as_ref().unwrap();
    let worktree = lineage.worktree.as_ref().unwrap();
    let agent = lineage.agent.as_ref().unwrap();
    assert_eq!(
        [
            lineage.sandbox.id.as_str(),
            workspace.id.as_str(),
            worktree.id.as_str(),
            agent.id.as_str(),
        ],
        ["sbx_shares", "wks_sbx_shares", "wkt_agt_share", "agt_share"]
    );
    assert_eq!(worktree.agent_id.as_ref(), Some(&agent.id));
    assert_eq!(
        (
            &workspace.sandbox_id,
            &worktree.workspace_id,
            &agent.workspace_id,
            &agent.worktree_id,
        ),
        (
            &lineage.sandbox.id,
            &workspace.id,
            &workspace.id,
            &worktree.id
        )
    );
    assert_eq!(expected.shares, std::slice::from_ref(&r.share));
    assert_eq!(
        expected.policy.as_ref().map(|policy| policy.revision),
        Some(r.policy_revision)
    );
    assert_eq!(expected.fence().policy_revision, r.policy_revision);
    let read = move || reader.agent_projection_snapshot(&r.target);

    let (clean, commands, _) = arm(r, None, read()).await;
    trace("direct Agent projection: clean", &commands);
    assert_read_only_attempts(&commands, 1, true, "direct Agent projection: clean");
    assert_eq!(clean.as_ref(), Ok(expected));

    let (recovered, commands, _) = arm(r, Some((246, TRANSIENT)), read()).await;
    assert_recovered("direct Agent projection: one transient barrier", &commands);
    assert_eq!(
        lineage_reads(&commands),
        1,
        "the Agent lineage aggregate runs in the started transaction"
    );
    assert_eq!(recovered, clean);
    assert_eq!(recovered.unwrap().fence(), expected.fence());

    let (failed, commands, _) = arm(r, Some((2, NO_LABELS)), read()).await;
    trace("direct Agent projection: one code 2 failure", &commands);
    assert_read_only_attempts(&commands, 1, false, "direct Agent projection: code 2");
    assert_eq!(failed, Err(ResourceAccessStoreError::Unavailable));

    barrier_contract(
        "direct Agent projection",
        &r.admin,
        &r.app,
        &r.started,
        || async move { format!("{:?}", read().await) },
    )
    .await;
    readers.close().await;

    let readers = Readers::open().await;
    let r = &readers;
    let reader = &r.store.clone().with_access_snapshot_session(false);
    let seeded_agent = r.authority.lineage.agent.clone().unwrap();
    r.store
        .sandboxes
        .delete_one(doc! {"_id": r.sandbox().as_str()})
        .await
        .unwrap();
    for (retained, id) in [
        (&r.store.workspaces, r.workspace().as_str()),
        (&r.store.worktrees, seeded_agent.worktree_id.as_str()),
        (&r.store.agents, seeded_agent.id.as_str()),
    ] {
        assert_eq!(retained.count_documents(doc! {"_id": id}).await.unwrap(), 1);
    }
    let (absent, commands, _) = arm(
        r,
        Some((246, TRANSIENT)),
        reader.agent_projection_snapshot(&r.target),
    )
    .await;
    assert_recovered("absent parent: direct Agent projection", &commands);
    assert_eq!(
        absent,
        Err(ResourceAccessStoreError::AgentSandboxAbsent(Box::new(
            seeded_agent
        )))
    );
    let (ordinary, commands, _) = arm(r, None, reader.resource_access_snapshot(&r.target)).await;
    trace(
        "absent parent: ordinary resource authority, clean",
        &commands,
    );
    assert_read_only_attempts(&commands, 1, true, "absent parent: ordinary authority");
    assert_eq!(ordinary, Err(ResourceAccessStoreError::Corrupt));
    readers.close().await;
}

/// Sandbox detail with the Agent lineage projection selected recovers a
/// transient opening-barrier failure with the exact projected record of the
/// requested Sandbox only; a non-transient failure stays final; a missing
/// Sandbox recovers to `None` after reading only the root.
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn sandbox_detail_retries_a_transient_barrier() {
    let readers = Readers::open().await;
    let r = &readers;
    seed_other_sandbox(r).await;
    let reader = &detail_reader(r, false);
    let read = move || reader.read_sandbox_detail(r.sandbox());

    let (clean, commands, _) = arm(r, None, read()).await;
    trace("Sandbox detail: clean", &commands);
    assert_read_only_attempts(&commands, 1, true, "Sandbox detail: clean");
    assert_eq!(clean, Ok(Some(projected_detail(r))));

    let (recovered, commands, _) = arm(r, Some((246, TRANSIENT)), read()).await;
    assert_recovered("Sandbox detail: one transient barrier", &commands);
    let reads = body_reads(&commands);
    for collection in [
        r.store.sandboxes.name(),
        r.store.workspaces.name(),
        r.store.worktrees.name(),
        r.store.agents.name(),
    ] {
        assert!(
            reads
                .iter()
                .any(|(name, target)| name == "find" && target == collection),
            "{collection} is read in the started transaction: {reads:?}"
        );
    }
    assert!(
        commands.iter().any(|(name, command)| name == "find"
            && command.get_str("find").ok() == Some(r.store.agents.name())
            && command.contains_key("projection")),
        "the projected Agent find: {commands:?}"
    );
    assert_eq!(recovered, clean);

    let (failed, commands, _) = arm(r, Some((2, NO_LABELS)), read()).await;
    trace("Sandbox detail: one code 2 failure", &commands);
    assert_read_only_attempts(&commands, 1, false, "Sandbox detail: code 2");
    assert!(
        matches!(failed, Err(SandboxStoreError::Unavailable(_))),
        "{failed:?}"
    );

    let missing = SandboxId("sbx_missing".into());
    let (absent, commands, _) = arm(
        r,
        Some((246, TRANSIENT)),
        reader.read_sandbox_detail(&missing),
    )
    .await;
    assert_recovered("Sandbox detail: missing Sandbox", &commands);
    assert_eq!(
        body_reads(&commands),
        [("find".to_owned(), r.store.sandboxes.name().to_owned())]
    );
    assert_eq!(absent, Ok(None));

    barrier_contract(
        "Sandbox detail",
        &r.admin,
        &r.app,
        &r.started,
        || async move { format!("{:?}", read().await) },
    )
    .await;
    readers.close().await;
}

/// Organization Agents with batch reads keep the standalone snapshot mode and
/// return exactly the organization's authorized Agents with their applicable
/// shares; with batch reads off the same page is one read transaction.
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn organization_agents_batch_keeps_standalone_snapshot_mode() {
    let readers = Readers::open().await;
    let r = &readers;
    let ids = ("sbx_shares", r.workspace().as_str(), "agt_z_shared");
    let shared = seed_agent(&r.store, r.subject(), ids, Parents::Existing)
        .await
        .agent;
    seed_other_sandbox(r).await;
    let current = r.store.resource_access_snapshot(&r.target).await.unwrap();
    let agent_share = r
        .store
        .mutate_share(mutation(&current, "barrier-agent", ShareMode::View))
        .await
        .unwrap()
        .share;
    let page = PageRequest::new(10, None).unwrap();
    let organization = &r.organizations[0];
    let transactional = r.store.clone().with_resource_list_batch_reads(false);
    let batched = r.store.clone().with_resource_list_batch_reads(true);

    let (off, commands, replies) = arm(
        r,
        None,
        transactional.organization_agents(organization, &r.agents, &page),
    )
    .await;
    assert_transactional("organization Agents: batch reads off", &commands, &replies);
    let (on, commands, replies) = arm(
        r,
        None,
        batched.organization_agents(organization, &r.agents, &page),
    )
    .await;
    assert_standalone("organization Agents: batch reads on", &commands, &replies);
    let off = off.unwrap();
    assert_eq!(on.as_ref(), Ok(&off));
    assert_eq!(agent_ids(&off), [r.agent(), &shared.id]);
    for (row, agent_id, agent_grant) in [(&off[0], r.agent(), true), (&off[1], &shared.id, false)] {
        let target = ResourceTarget::Agent {
            agent_id: agent_id.clone(),
        };
        let authority = r.store.resource_access_snapshot(&target).await.unwrap();
        assert_eq!(row.lineage, authority.lineage, "{agent_id:?}");
        assert_eq!(row.policy, authority.policy, "{agent_id:?}");
        let shares: Vec<_> = row.shares.iter().map(|share| &share.id).collect();
        assert!(shares.contains(&&r.share.id), "{agent_id:?}: {shares:?}");
        assert_eq!(
            shares.contains(&&agent_share.id),
            agent_grant,
            "{agent_id:?}: {shares:?}"
        );
    }
    readers.close().await;
}

/// Agent-only multi-target authority with batch reads keeps the standalone
/// snapshot mode and returns every target in request order, repeats included;
/// a Sandbox target makes the batch one read transaction.
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn agent_only_authority_batch_keeps_standalone_snapshot_mode() {
    let readers = Readers::open().await;
    let r = &readers;
    let other = seed_other_sandbox(r).await;
    let a = r.target.clone();
    let b = ResourceTarget::Agent {
        agent_id: other.id.clone(),
    };
    let sandbox_target = ResourceTarget::Sandbox {
        sandbox_id: r.sandbox().clone(),
    };
    let targets = [b.clone(), a.clone(), b.clone()];
    let mut expected = Vec::new();
    for target in targets.iter().chain([&sandbox_target]) {
        expected.push(r.store.resource_access_snapshot(target).await.unwrap());
    }
    let transactional = r.store.clone().with_resource_list_batch_reads(false);
    let batched = r.store.clone().with_resource_list_batch_reads(true);

    let (off, commands, replies) =
        arm(r, None, transactional.resource_access_snapshots(&targets)).await;
    assert_transactional("Agent-only authority: batch reads off", &commands, &replies);
    let (on, commands, replies) = arm(r, None, batched.resource_access_snapshots(&targets)).await;
    assert_standalone("Agent-only authority: batch reads on", &commands, &replies);
    assert_eq!(off.as_ref().map(Vec::as_slice), Ok(&expected[..3]));
    assert_eq!(on, off);
    assert_eq!(agent_ids(&expected[..3]), [&other.id, r.agent(), &other.id]);

    let mixed = [b.clone(), a, b, sandbox_target];
    let (all, commands, replies) = arm(r, None, batched.resource_access_snapshots(&mixed)).await;
    assert_transactional(
        "Agent-only authority: with a Sandbox target, batch reads on",
        &commands,
        &replies,
    );
    assert_eq!(all, Ok(expected));
    readers.close().await;
}

/// The Sandbox hierarchy with Sandbox snapshot reads keeps the standalone
/// snapshot mode with the exact complete record; with the same flag the
/// Workspace hierarchy stays transactional and recovers a transient
/// opening-barrier failure.
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn sandbox_hierarchy_keeps_standalone_snapshot_mode() {
    let readers = Readers::open().await;
    let r = &readers;
    seed_other_sandbox(r).await;
    let transactional = r
        .store
        .clone()
        .with_sandbox_batched_reads(false)
        .with_sandbox_snapshot_reads(false);
    let snapshot = r
        .store
        .clone()
        .with_sandbox_batched_reads(false)
        .with_sandbox_snapshot_reads(true);

    let (off, commands, replies) =
        arm(r, None, transactional.read_sandbox_hierarchy(r.sandbox())).await;
    assert_transactional("Sandbox hierarchy: snapshot reads off", &commands, &replies);
    let (on, commands, replies) = arm(r, None, snapshot.read_sandbox_hierarchy(r.sandbox())).await;
    assert_standalone("Sandbox hierarchy: snapshot reads on", &commands, &replies);
    assert_eq!(off, Ok(Some(complete_hierarchy(r))));
    assert_eq!(on, off);

    let (clean, commands, _) = arm(
        r,
        None,
        transactional.read_workspace_hierarchy(r.workspace()),
    )
    .await;
    trace("Workspace hierarchy: clean", &commands);
    assert_read_only_attempts(&commands, 1, true, "Workspace hierarchy: clean");
    let (faulted, commands, _) = arm(
        r,
        Some((246, TRANSIENT)),
        snapshot.read_workspace_hierarchy(r.workspace()),
    )
    .await;
    assert_recovered(
        "Workspace hierarchy with Sandbox snapshot reads on: one transient barrier",
        &commands,
    );
    assert_eq!(faulted, clean);
    let record = clean.unwrap().unwrap();
    let complete = complete_hierarchy(r);
    assert_eq!(record.workspace, complete.workspaces[0]);
    assert_eq!(record.worktrees, complete.worktrees);
    assert_eq!(record.agents, complete.agents);
    for agent in record
        .task_statuses
        .keys()
        .chain(record.task_turns.keys())
        .chain(record.task_started_at.keys())
        .chain(record.task_activity_at.keys())
    {
        assert_eq!(agent, r.agent());
    }
    readers.close().await;
}

/// Sandbox detail with the Agent lineage projection and Sandbox snapshot reads
/// keeps the standalone snapshot mode with the same projected record.
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn sandbox_detail_keeps_standalone_snapshot_mode() {
    let readers = Readers::open().await;
    let r = &readers;
    seed_other_sandbox(r).await;
    let transactional = detail_reader(r, false);
    let snapshot = detail_reader(r, true);
    let (off, commands, replies) =
        arm(r, None, transactional.read_sandbox_detail(r.sandbox())).await;
    assert_transactional("Sandbox detail: snapshot reads off", &commands, &replies);
    let (on, commands, replies) = arm(r, None, snapshot.read_sandbox_detail(r.sandbox())).await;
    assert_standalone("Sandbox detail: snapshot reads on", &commands, &replies);
    assert_eq!(off, Ok(Some(projected_detail(r))));
    assert_eq!(on, off);
    readers.close().await;
}

/// Personal-scope Agent provenance inventory with batch reads keeps the
/// standalone snapshot mode and returns only the owner's complete row.
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn personal_scope_provenance_keeps_standalone_snapshot_mode() {
    let readers = Readers::open().await;
    let r = &readers;
    let ids = ("sbx_a_foreign", "wks_a_foreign", "agt_a_foreign");
    seed_agent(
        &r.store,
        &SubjectId::new("foreign-owner"),
        ids,
        Parents::Create,
    )
    .await;
    let page = PageRequest::new(10, None).unwrap();
    let scope = r.person();
    let transactional = r.store.clone().with_resource_list_batch_reads(false);
    let batched = r.store.clone().with_resource_list_batch_reads(true);
    let (off, commands, replies) = arm(
        r,
        None,
        transactional.scan_agent_provenance_inventory(&scope, &r.agents, &page),
    )
    .await;
    assert_transactional("personal provenance: batch reads off", &commands, &replies);
    let (on, commands, replies) = arm(
        r,
        None,
        batched.scan_agent_provenance_inventory(&scope, &r.agents, &page),
    )
    .await;
    assert_standalone("personal provenance: batch reads on", &commands, &replies);
    assert_eq!(off, Ok(vec![expected_usage(r).await]));
    assert_eq!(on, off);
    readers.close().await;
}

/// The personal provenance scan with batch reads keeps the standalone snapshot
/// mode: the personal selection and the provenance and status reads share one
/// snapshot, with the same complete rows and no omission.
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn personal_provenance_scan_keeps_standalone_snapshot_mode() {
    let readers = Readers::open().await;
    let r = &readers;
    let page = PageRequest::new(10, None).unwrap();
    let transactional = r.store.clone().with_resource_list_batch_reads(false);
    let batched = r.store.clone().with_resource_list_batch_reads(true);
    let (off, commands, replies) = arm(
        r,
        None,
        transactional.scan_personal_agent_provenance_inventory(r.subject(), &r.agents, &page),
    )
    .await;
    assert_transactional("personal scan: batch reads off", &commands, &replies);
    let (on, commands, replies) = arm(
        r,
        None,
        batched.scan_personal_agent_provenance_inventory(r.subject(), &r.agents, &page),
    )
    .await;
    assert_standalone("personal scan: batch reads on", &commands, &replies);
    let reads = body_reads(&commands);
    assert!(
        reads.len() >= 2
            && reads
                .iter()
                .any(|(_, target)| target == r.store.agents.name()),
        "the personal selection and the provenance and status reads: {reads:?}"
    );
    let (off, on) = (off.unwrap(), on.unwrap());
    assert_eq!(off.complete, [expected_usage(r).await]);
    assert_eq!(on.complete, off.complete);
    assert!(off.omitted.is_empty() && on.omitted.is_empty());
    readers.close().await;
}

/// Provider associations with a populated, paged fixture: two bindings of the
/// requested Agent beside a binding of another Agent and one of a foreign
/// owner. Each page recovers a fresh one-shot barrier failure with the exact
/// typed snapshot; a missing selected parent is corruption, never a partial
/// page.
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn agent_provider_associations_retry_a_transient_barrier() {
    let readers = Readers::open_with(true).await;
    let r = &readers;
    let agent = r.lineage.agent.clone().unwrap();
    let mut records = Vec::new();
    for id in ["binding-a", "binding-b"] {
        let conversation =
            crate::store::bindings::attach_association_fixture(&r.store, &agent, id).await;
        let binding = r.store.binding(id).await.unwrap().unwrap();
        let stored = r
            .store
            .binding_conversations(id, conversation.generation, None, 10)
            .await
            .unwrap();
        assert_eq!(stored, std::slice::from_ref(&conversation));
        assert_eq!(binding.state, BindingState::Ready);
        assert_eq!(conversation.state, BindingConversationState::Ready);
        records.push(ProviderAssociationRecord {
            conversation,
            binding,
        });
    }
    let mut other_agent = agent.clone();
    other_agent.id = AgentId("agt_other".into());
    other_agent.worktree_id = WorktreeId("wkt_other".into());
    let mut foreign = agent.clone();
    foreign.owner = SubjectId::new("foreign-owner");
    for (decoy, id) in [
        (&other_agent, "binding-0-other-agent"),
        (&foreign, "binding-0-foreign-owner"),
    ] {
        crate::store::bindings::attach_association_fixture(&r.store, decoy, id).await;
    }
    let provenance = r.store.agent_provenance_snapshot(r.agent()).await.unwrap();
    let first = &PageRequest::new(1, None).unwrap();

    let (clean, commands, _) = arm(r, None, associations(r, first)).await;
    trace("associations page one: clean", &commands);
    assert_read_only_attempts(&commands, 1, true, "associations page one: clean");
    let clean = clean.unwrap();
    assert_eq!(
        clean,
        AgentProviderAssociationSnapshot {
            provenance: provenance.clone(),
            records: records.clone(),
        }
    );
    let (recovered, commands, _) = arm(r, Some((246, TRANSIENT)), associations(r, first)).await;
    assert_recovered("associations page one: one transient barrier", &commands);
    let reads: Vec<_> = body_reads(&commands)
        .into_iter()
        .map(|(_, target)| target)
        .collect();
    for collection in [
        r.store.agents.name(),
        r.store.bindings.conversations.name(),
        r.store.bindings.records.name(),
    ] {
        assert!(
            reads.iter().any(|target| target == collection),
            "{collection}: {reads:?}"
        );
    }
    assert_eq!(recovered.as_ref(), Ok(&clean));
    let projected = association_page(&clean, r.subject(), r.agent(), first).unwrap();
    let items: Vec<_> = projected
        .items
        .iter()
        .map(|item| {
            (
                item.binding_id.as_str(),
                item.conversation_state,
                item.binding_state,
            )
        })
        .collect();
    assert_eq!(
        items,
        [(
            "binding-a",
            BindingConversationState::Ready,
            ProviderAssociationBindingState::Ready
        )]
    );
    assert!(projected.next.is_some());

    let second = PageRequest::new(1, projected.next).unwrap();
    let (clean, commands, _) = arm(r, None, associations(r, &second)).await;
    trace("associations page two: clean", &commands);
    assert_read_only_attempts(&commands, 1, true, "associations page two: clean");
    let clean = clean.unwrap();
    assert_eq!(
        clean,
        AgentProviderAssociationSnapshot {
            provenance,
            records: records[1..].to_vec(),
        }
    );
    let (recovered, commands, _) = arm(r, Some((246, TRANSIENT)), associations(r, &second)).await;
    assert_recovered("associations page two: one transient barrier", &commands);
    assert_eq!(recovered.as_ref(), Ok(&clean));
    let projected = association_page(&clean, r.subject(), r.agent(), &second).unwrap();
    let items: Vec<_> = projected
        .items
        .iter()
        .map(|item| item.binding_id.as_str())
        .collect();
    assert_eq!(items, ["binding-b"]);
    assert_eq!(projected.next, None);

    barrier_contract(
        "Agent provider associations",
        &r.admin,
        &r.app,
        &r.started,
        || async move { format!("{:?}", associations(r, first).await) },
    )
    .await;

    r.store
        .bindings
        .records
        .delete_one(doc! {"_id": "binding-a"})
        .await
        .unwrap();
    let (corrupt, commands, _) = arm(r, Some((246, TRANSIENT)), associations(r, first)).await;
    assert_recovered("associations: missing selected parent", &commands);
    assert!(
        matches!(corrupt, Err(SandboxStoreError::Corrupt(_))),
        "{corrupt:?}"
    );
    readers.close().await;
}

/// The personal provenance scan with an Agent whose exact Sandbox is absent
/// recovers a transient opening-barrier failure with the same complete row and
/// the same typed omission; the standalone batch returns both without a
/// barrier; an orphan with an incomplete retained lineage is corruption.
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn personal_agent_provenance_inventory_retries_a_transient_barrier() {
    let readers = Readers::open().await;
    let r = &readers;
    let ids = ("sbx_omitted", "wks_omitted", "agt_omitted");
    let orphan = seed_agent(&r.store, r.subject(), ids, Parents::Absent).await;
    for agent in [&orphan.agent, r.lineage.agent.as_ref().unwrap()] {
        assert!(matches!(
            agent.status,
            layer2_core::sandbox::AgentStatus::Ready
        ));
    }
    let expected_omitted = vec![AgentProvenanceOmission {
        agent: orphan.agent.clone(),
        workspace: orphan.workspace.clone().unwrap(),
        worktree: orphan.worktree.clone(),
    }];
    let complete = vec![expected_usage(r).await];
    let page = &PageRequest::new(10, None).unwrap();
    let transactional = &r.store.clone().with_resource_list_batch_reads(false);
    let scan = move || {
        transactional.scan_personal_agent_provenance_inventory(r.subject(), &r.agents, page)
    };

    let (clean, commands, _) = arm(r, None, scan()).await;
    trace("personal scan with an omission: clean", &commands);
    assert_read_only_attempts(&commands, 1, true, "personal scan with an omission: clean");
    let clean = clean.unwrap();
    assert_eq!(clean.complete, complete);
    assert!(
        clean.omitted == expected_omitted,
        "{:?}",
        omission_ids(&clean.omitted)
    );
    assert!(!usage_agent_ids(&clean.complete).contains(&&orphan.agent.id));

    let (recovered, commands, _) = arm(r, Some((246, TRANSIENT)), scan()).await;
    assert_recovered(
        "personal scan with an omission: one transient barrier",
        &commands,
    );
    let recovered = recovered.unwrap();
    assert_eq!(recovered.complete, complete);
    assert!(
        recovered.omitted == expected_omitted,
        "{:?}",
        omission_ids(&recovered.omitted)
    );

    barrier_contract(
        "personal Agent provenance inventory",
        &r.admin,
        &r.app,
        &r.started,
        || async move {
            format!(
                "{:?}",
                scan()
                    .await
                    .map(|scan| (scan.complete, format!("{:?}", omission_ids(&scan.omitted))))
            )
        },
    )
    .await;

    let batched = r.store.clone().with_resource_list_batch_reads(true);
    let (standalone, commands, _) = arm(
        r,
        None,
        batched.scan_personal_agent_provenance_inventory(r.subject(), &r.agents, page),
    )
    .await;
    trace("personal scan with an omission: batch reads on", &commands);
    assert_eq!(barriers(&commands), 0, "{commands:?}");
    let standalone = standalone.unwrap();
    assert_eq!(standalone.complete, complete);
    assert!(
        standalone.omitted == expected_omitted,
        "{:?}",
        omission_ids(&standalone.omitted)
    );

    r.store
        .worktrees
        .delete_one(doc! {"_id": orphan.worktree.id.as_str()})
        .await
        .unwrap();
    let (incomplete, commands, _) = arm(r, Some((246, TRANSIENT)), scan()).await;
    assert_recovered("personal scan: orphan without its Worktree", &commands);
    assert!(
        matches!(incomplete, Err(SandboxStoreError::Corrupt(_))),
        "{:?}",
        incomplete.map(|scan| scan.complete)
    );
    readers.close().await;
}
