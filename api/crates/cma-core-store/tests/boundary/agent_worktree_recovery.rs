use super::agent_log_conversation::{checkpoint, holding};
use super::agent_log_legacy_proof::checkpoint as audited;
use super::played_server::{self, aborted, page, refused, sent, take, uncertain, Server};
use super::store_errors::every_store_error;
use super::{retained_decisions, workspace_removal_children::workspace as sample_workspace};
use cma_core_store::agent_log_segments::{TransactionLogError, FORMAT};
use cma_core_store::agent_log_storage::{
    legacy_append::{empty_summary, integrity_document},
    parse_integrity, INTEGRITY_FIELD,
};
use cma_core_store::agent_worktree_recovery::{records::*, rules::*, *};
use cma_core_store::conversation_checkpoint_storage;
use cma_core_store::workspaces::workspace_document;
use cma_core_store::worktrees::worktree_document;
use cma_core_store::CoreStore;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::store::{AgentControlStoreError as Domain, SandboxStoreError};
use layer2_core::sandbox::{
    plan_agent_worktree_recovery, worktree_add_cleanup_debt, Agent, AgentStatus,
    AgentWorktreeRecoveryContext, AgentWorktreeRecoveryMutation, Sandbox, SandboxStatus,
    TypedFailure, Workspace, WorkspaceStatus, Worktree, WorktreeStatus,
};
use layer2_core::{AgentId, Authorization, Caller, Capability, SubjectId, WorktreeId};
use mongodb::bson::{doc, serialize_to_bson, Document, Timestamp};
use mongodb::Client;
use std::sync::Mutex;

const NOW: &str = "2026-09-05T00:40:00Z";
const AT: Timestamp = Timestamp {
    time: 1_794_000_000,
    increment: 1,
};

fn sandbox() -> Sandbox {
    let mut sandbox = retained_decisions::sandbox();
    sandbox.status = SandboxStatus::Active;
    sandbox.retired_at = None;
    sandbox
}

pub(super) fn workspace() -> Workspace {
    let mut workspace = sample_workspace();
    workspace.status = WorkspaceStatus::Ready;
    workspace.ready_at = Some("2026-09-05T00:01:00Z".into());
    workspace.resolved_commit = Some("b".repeat(40));
    workspace
}

pub(super) fn worktree() -> Worktree {
    let agent = retained_decisions::agent();
    Worktree {
        id: agent.worktree_id,
        workspace_id: agent.workspace_id,
        sandbox_id: agent.sandbox_id,
        owner: agent.owner,
        name: "wt-2".into(),
        path: "/home/cma/project/.worktrees/wt-2".into(),
        branch: "cma/wt-2".into(),
        base_commit: "b".repeat(40),
        status: WorktreeStatus::Failed,
        agent_id: Some(agent.id),
        revision: 4,
    }
}

fn failed_agent() -> Agent {
    let mut agent = retained_decisions::agent();
    agent.status = AgentStatus::Failed;
    agent.ready_at = None;
    agent.conversation.runtime_generation = None;
    agent.failure = Some(TypedFailure {
        class: "agent_runtime_rejected".into(),
        detail: "runtime_mutation_outcome_unknown: no answer".into(),
    });
    agent.work.cleanup_debt = vec![worktree_add_cleanup_debt(&workspace(), &worktree())];
    agent
}

fn owner() -> Caller {
    let rights = Authorization::new([Capability::UseOwnSandboxes]);
    Caller::new(SubjectId("owner".into()), rights)
}

/// The plan of the aggregate for this request.
fn mutation() -> AgentWorktreeRecoveryMutation {
    let context = AgentWorktreeRecoveryContext {
        agent: &failed_agent(),
        worktree: &worktree(),
        workspace: &workspace(),
        sandbox: &sandbox(),
        caller: &owner(),
        live_agents: 1,
    };
    let successor = WorktreeId("wkt_new".into());
    let plan = plan_agent_worktree_recovery(context, "recover-1", &successor, NOW.into());
    plan.unwrap().unwrap()
}

fn agent_row(agent: &Agent) -> Document {
    let mut row = doc! {
        "_id": agent.id.as_str(),
        "document_schema_version": 1_i64,
        "record": serialize_to_bson(agent).unwrap(),
    };
    if let Some(lease) = agent.operation_lease() {
        row.insert("op_lease", serialize_to_bson(lease).unwrap());
    }
    row
}

fn sandbox_row(sandbox: &Sandbox) -> Document {
    doc! {"_id": sandbox.id.as_str(), "record": serialize_to_bson(sandbox).unwrap()}
}

fn record<T: serde::de::DeserializeOwned>(row: &Document) -> Result<T, SandboxStoreError> {
    let record = row.get("record").cloned().unwrap_or_default();
    mongodb::bson::deserialize_from_bson(record)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

/// The application side of the recovery beside the played server.
struct Fixture {
    client: Client,
    store: CoreStore,
    server: Server,
    live: u64,
    credit_restricted: bool,
    published: Mutex<Vec<(String, Document, Document)>>,
}

impl Fixture {
    async fn new() -> Self {
        let (client, server) = played_server::start().await;
        Self {
            store: CoreStore::new(client.database(played_server::DATABASE)),
            client,
            server,
            live: 1,
            credit_restricted: false,
            published: Mutex::default(),
        }
    }

    /// Prepare the four records of one attempt.
    fn attempt(&self, agent: Document) {
        let mut server = self.server.lock().unwrap();
        server.find("agents", page(vec![agent]));
        let worktree = worktree_document(&worktree()).unwrap();
        server.find("worktrees", page(vec![worktree]));
        let workspace = workspace_document(&workspace()).unwrap();
        server.find("workspaces", page(vec![workspace]));
        server.find("sandboxes", page(vec![sandbox_row(&sandbox())]));
    }

    /// Prepare the five records that prove a written recovery.
    fn evidence(&self, written: &AgentWorktreeRecoveryMutation, sandbox: &Sandbox) {
        let mut server = self.server.lock().unwrap();
        server.find("agents", page(vec![agent_row(&written.agent)]));
        for worktree in [&written.retained_worktree, &written.successor_worktree] {
            let worktree = worktree_document(worktree).unwrap();
            server.find("worktrees", page(vec![worktree]));
        }
        let workspace = workspace_document(&written.workspace).unwrap();
        server.find("workspaces", page(vec![workspace]));
        server.find("sandboxes", page(vec![sandbox_row(sandbox)]));
    }

    async fn begin(&self, caller: &Caller) -> Result<Agent, Domain> {
        let request = RecoveryRequest {
            agent: &failed_agent().id,
            caller,
            operation_id: "recover-1",
            successor: &WorktreeId("wkt_new".into()),
            now: NOW,
        };
        let settle = |proof: BoxFuture<'static, _>| -> BoxFuture<'static, _> {
            Box::pin(async move { Ok(proof.await) })
        };
        let writer = self.writer();
        begin(&self.client, &self.store, request, READERS, writer, settle).await
    }

    async fn reconcile(&self) -> Result<Agent, Domain> {
        reconcile(&self.client, &self.store, READERS, &mutation(), AT).await
    }

    fn writer(&self) -> RecoveryWriter<'_, Self> {
        RecoveryWriter {
            store: self,
            credit: None,
            check_parent_credit: |fixture, _, parent, _| {
                assert_eq!(parent.id, sandbox().id);
                assert_eq!(parent.owner, sandbox().owner);
                Box::pin(async move {
                    if fixture.credit_restricted {
                        return Err(SandboxStoreError::CreditRestricted.into());
                    }
                    Ok(())
                })
            },
            live_agents: |fixture, _, sandbox, workspace| {
                let expected = failed_agent();
                assert_eq!(*sandbox, expected.sandbox_id);
                assert_eq!(*workspace, expected.workspace_id);
                Box::pin(async move { Ok(fixture.live) })
            },
            failed_agent_filter: |id, fence, mut predicate| {
                assert_eq!((id, fence), ("agt_fixture", None));
                predicate.insert("status", "failed");
                Ok(predicate)
            },
            publish: |fixture, _, publication| {
                assert_eq!(*publication.current, failed_agent());
                assert_eq!(*publication.next, mutation().agent);
                assert_eq!(publication.operation.appended_at, NOW);
                let written = (
                    publication.operation.key,
                    publication.filter,
                    publication.fields,
                );
                fixture.published.lock().unwrap().push(written);
                Box::pin(async { Ok(()) })
            },
        }
    }
}

const READERS: RecoveryReaders = RecoveryReaders {
    agent: |row| {
        let mut agent: Agent = record(row)?;
        let lease = row.get("op_lease").cloned();
        agent.hydrate_operation_lease(lease.map(|lease| {
            mongodb::bson::deserialize_from_bson(lease).expect("the lease of the fixture")
        }));
        Ok(agent)
    },
    sandbox: record,
    same_agent: |current, expected| {
        current.id == expected.id && current.created_at == expected.created_at
    },
};

/// The proof of the empty log of this Agent in the old format.
fn stored_proof(agent: &Agent) -> Document {
    assert_eq!(agent.conversation.last_seq, 0);
    let semantic = audited(agent, 0, true);
    integrity_document(agent, &empty_summary(), agent.revision, semantic).unwrap()
}

const READS: [&str; 5] = [
    "aggregate",
    "find agents",
    "find worktrees",
    "find workspaces",
    "find sandboxes",
];
const FENCES: [&str; 2] = ["update sandboxes", "update workspaces"];
const WRITES: [&str; 3] = ["update worktrees", "update workspaces", "insert worktrees"];
const EVIDENCE: [&str; 5] = [
    "find agents",
    "find worktrees",
    "find worktrees",
    "find workspaces",
    "find sandboxes",
];

#[tokio::test]
async fn only_the_owner_or_an_administrator_finds_the_agent() {
    let own = RecoveryCaller {
        controls_any: false,
        uses_own: true,
        subject: "owner",
        owner: "owner",
    };
    let strange = RecoveryCaller {
        subject: "other",
        ..own
    };
    assert!(recovery_is_visible(own));
    assert!(!recovery_is_visible(strange));
    assert!(!recovery_is_visible(RecoveryCaller {
        uses_own: false,
        ..own
    }));
    assert!(recovery_is_visible(RecoveryCaller {
        controls_any: true,
        uses_own: false,
        ..strange
    }));

    let fixture = Fixture::new().await;
    let caller = |subject: &str, rights: &[Capability]| {
        let rights = Authorization::new(rights.iter().copied());
        Caller::new(SubjectId(subject.into()), rights)
    };
    for hidden in [
        caller("other", &[Capability::UseOwnSandboxes]),
        caller("owner", &[]),
    ] {
        fixture.server.lock().unwrap().finds.clear();
        fixture.attempt(agent_row(&failed_agent()));
        assert_eq!(fixture.begin(&hidden).await, Err(Domain::NotFound));
        // The refusal reads nothing beside the Agent.
        let expected = [&READS[..2], &["abortTransaction"]].concat();
        assert_eq!(sent(&fixture.server), expected);
    }
    fixture.server.lock().unwrap().finds.clear();
    fixture.attempt(agent_row(&failed_agent()));
    let administrator = caller("other", &[Capability::ControlAnySandbox]);
    assert!(fixture.begin(&administrator).await.is_ok());
}

#[test]
fn each_row_is_selected_as_it_was_read() {
    let absent = || doc! {"$exists": false};
    let parent = doc! {
        "_id": "sbx_lifecycle",
        "document_schema_version": 1_i64,
        "revision": 7_i64,
        "channel_reuse_cleanup_execution": absent(),
        "owned_workspace_cleanup_admission_v1": absent(),
    };
    assert_eq!(parent_filter("sbx_lifecycle", 7).unwrap(), parent);

    let (agent, tree, workspace) = (failed_agent(), worktree(), workspace());
    let filter = worktree_filter(&tree, &agent).unwrap();
    let expected = doc! {
        "_id": "wkt_fixture",
        "document_schema_version": 1_i64,
        "revision": 4_i64,
        "channel_reuse_cleanup_execution": absent(),
        "record.agent_id": "agt_fixture",
    };
    assert_eq!(filter, expected);

    let expected = doc! {
        "_id": "wks_fixture",
        "document_schema_version": 1_i64,
        "revision": 2_i64,
        "channel_reuse_cleanup_execution": absent(),
        "owned_workspace_cleanup_admission_v1": absent(),
        "next_worktree_number": 3_i64,
    };
    assert_eq!(workspace_filter(&workspace).unwrap(), expected);

    // The Agent has no version here: the log writer checks it, or the replacement adds it.
    let mut expected = doc! {
        "_id": "agt_fixture",
        "revision": 5_i64,
        "channel_reuse_cleanup_execution": absent(),
        "last_seq": 0_i64,
        "record.conversation.last_seq": 0_i64,
        "channel_history_seal": absent(),
    };
    assert_eq!(agent_filter(&doc! {}, &agent).unwrap(), expected);
    let row = doc! {"op_lease": {"op_fence": 3_i64}};
    expected.insert("op_lease", doc! {"op_fence": 3_i64});
    assert_eq!(agent_filter(&row, &agent).unwrap(), expected);

    // A number that BSON cannot store is a corrupt record.
    let corrupt = |filter: Result<Document, Domain>| {
        assert!(matches!(filter, Err(Domain::Corrupt(_))), "{filter:?}");
    };
    corrupt(parent_filter("sbx_lifecycle", u64::MAX));
    let mut unstorable = workspace.clone();
    unstorable.next_worktree_number = u64::MAX;
    corrupt(workspace_filter(&unstorable));
    let mut unstorable = agent;
    unstorable.conversation.last_seq = u64::MAX;
    corrupt(agent_filter(&doc! {}, &unstorable));

    assert_eq!(predecessor_fence(0), None);
    assert_eq!(predecessor_fence(4), Some(4));
}

#[tokio::test]
async fn restricted_payer_refuses_recovery_before_either_parent_fence() {
    let mut fixture = Fixture::new().await;
    fixture.credit_restricted = true;
    fixture.attempt(agent_row(&failed_agent()));

    assert_eq!(fixture.begin(&owner()).await, Err(Domain::CreditRestricted));
    let expected = [&READS[..], &["abortTransaction"]].concat();
    assert_eq!(sent(&fixture.server), expected);
    assert!(fixture.published.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_recovery_writes_one_plan_under_its_locks() {
    let expected = mutation();
    let fixture = Fixture::new().await;
    let written = checkpoint(&failed_agent(), "00000000-0000-4000-8000-000000000001");
    let mut proved = holding(agent_row(&failed_agent()), &written);
    proved.insert(INTEGRITY_FIELD, stored_proof(&failed_agent()));
    fixture.attempt(proved);
    let recovered = fixture.begin(&owner()).await.unwrap();
    assert_eq!(recovered, expected.agent);
    let commands = take(&fixture.server);
    let names: Vec<_> = commands
        .iter()
        .map(|sent| {
            let (name, value) = sent.iter().next().unwrap();
            [name, value.as_str().unwrap_or_default()].join(" ")
        })
        .collect();
    let trimmed: Vec<_> = names.iter().map(|name| name.trim_end()).collect();
    let order = [
        &READS[..],
        &FENCES,
        &["update agents"],
        &WRITES,
        &["commitTransaction"],
    ]
    .concat();
    assert_eq!(trimmed, order);

    // The Agent keeps its envelope version, the evidence of its log and its new lease.
    let update = commands[7].get_array("updates").unwrap()[0].as_document();
    let update = update.unwrap();
    let mut filter = agent_filter(&doc! {}, &failed_agent()).unwrap();
    filter.insert("status", "failed");
    filter.insert("document_schema_version", 1_i64);
    assert_eq!(update.get_document("q").unwrap(), &filter);
    let fields = update.get_document("u").unwrap().get_document("$set");
    let fields = fields.unwrap();
    let lease = serialize_to_bson(expected.agent.operation_lease().unwrap()).unwrap();
    assert_eq!(fields.get("op_lease"), Some(&lease));
    let advanced = written.advance(&failed_agent(), &expected.agent);
    assert_eq!(conversation_checkpoint_storage::read(fields), Ok(advanced));
    let carried = parse_integrity(fields).unwrap().unwrap();
    assert_eq!(carried.bound_agent_revision, expected.agent.revision);
    let inserted = commands[10].get_array("documents").unwrap()[0].as_document();
    let successor = worktree_document(&expected.successor_worktree).unwrap();
    assert_eq!(inserted, Some(&successor));

    // A segmented log is written by the Agent log writer, without the parts of the old format.
    assert_eq!(agent_write(Some(())), AgentWrite::Publication);
    assert_eq!(agent_write(None::<()>), AgentWrite::Replacement);
    let mut segmented = agent_row(&failed_agent());
    segmented.extend(doc! {
        "document_schema_version": 2_i64, "agent_log_format": FORMAT,
        "agent_log_incarnation": "a".repeat(64), "agent_log_head_revision": 4_i64,
        INTEGRITY_FIELD: stored_proof(&failed_agent()),
    });
    fixture.attempt(segmented);
    assert_eq!(fixture.begin(&owner()).await, Ok(expected.agent.clone()));
    let order = [&READS[..], &FENCES, &WRITES, &["commitTransaction"]].concat();
    assert_eq!(sent(&fixture.server), order);
    let published = std::mem::take(&mut *fixture.published.lock().unwrap());
    let [(key, filter, fields)] = &published[..] else {
        panic!("one publication, not {}", published.len());
    };
    let lease_keys = expected.agent.operation_lease().unwrap();
    let keys = lease_keys.effect_keys("agt_fixture");
    let expected_key = keys.supervisor_operation_key("admit_agent_worktree_recovery");
    assert_eq!(*key, expected_key.to_string());
    assert!(!filter.contains_key("document_schema_version"));
    assert_eq!(fields.get("op_lease"), Some(&lease));
    assert!(!fields.contains_key(INTEGRITY_FIELD));

    // A row that no longer matches ends the recovery without a commit.
    for unmatched in ["sandboxes", "workspaces", "agents", "worktrees"] {
        let fixture = Fixture::new().await;
        fixture.server.lock().unwrap().unmatched = Some(unmatched);
        fixture.attempt(agent_row(&failed_agent()));
        assert_eq!(fixture.begin(&owner()).await, Err(Domain::Conflict));
        let sent = sent(&fixture.server);
        assert_eq!(sent.last().unwrap(), "abortTransaction", "{unmatched}");
        let last = format!("update {unmatched}");
        assert_eq!(sent[sent.len() - 2], last);
    }
}

#[tokio::test]
async fn a_full_workspace_and_a_replay_change_nothing() {
    assert_eq!(counted_agents(3), 3);
    assert_eq!(counted_agents(255), 255);
    assert_eq!(counted_agents(256), 255);
    assert_eq!(counted_agents(u64::MAX), 255);

    let mut fixture = Fixture::new().await;
    for (live, counted) in [(4, 4), (300, 255)] {
        fixture.live = live;
        fixture.attempt(agent_row(&failed_agent()));
        let limit = Domain::LimitReached {
            limit: 4,
            live: counted,
        };
        assert_eq!(fixture.begin(&owner()).await, Err(limit));
        let expected = [&READS[..], &FENCES, &["abortTransaction"]].concat();
        assert_eq!(sent(&fixture.server), expected);
    }

    // The same request again finds its own recovery, before the count and the fences.
    let recovered = mutation().agent;
    fixture.attempt(agent_row(&recovered));
    assert_eq!(fixture.begin(&owner()).await, Ok(recovered));
    let expected = [&READS[..], &["commitTransaction"]].concat();
    assert_eq!(sent(&fixture.server), expected);
}

#[tokio::test]
async fn an_uncertain_recovery_is_never_allocated_again() {
    assert_eq!(attempt_end(AttemptFailure::Refused), AttemptEnd::Refusal);
    for (transient, duplicate, end) in [
        (true, false, AttemptEnd::Again),
        (true, true, AttemptEnd::Again),
        (false, true, AttemptEnd::Conflict),
        (false, false, AttemptEnd::Unavailable),
    ] {
        let failure = AttemptFailure::Driver {
            transient,
            duplicate,
        };
        assert_eq!(attempt_end(failure), end);
    }
    assert_eq!(
        uncertain_commit(None::<u8>, Some(1)),
        UncertainCommit::Report
    );
    assert_eq!(
        uncertain_commit(Some(2), None::<u8>),
        UncertainCommit::Untimed
    );
    let proof = UncertainCommit::Prove { written: 2, at: 1 };
    assert_eq!(uncertain_commit(Some(2), Some(1)), proof);

    let begun = |sent: &[String]| sent.iter().filter(|name| *name == "aggregate").count();
    let unavailable = |result| matches!(result, Err(Domain::Unavailable(_)));

    // An aborted read and an aborted commit start again.
    let fixture = Fixture::new().await;
    {
        let mut server = fixture.server.lock().unwrap();
        server.find("agents", aborted());
        server.commits.push_back(aborted());
    }
    fixture.attempt(agent_row(&failed_agent()));
    fixture.attempt(agent_row(&failed_agent()));
    assert_eq!(fixture.begin(&owner()).await, Ok(mutation().agent));
    assert_eq!(begun(&sent(&fixture.server)), 3);

    // The recovery gives up after sixteen attempts.
    let fixture = Fixture::new().await;
    for _ in 0..20 {
        let mut server = fixture.server.lock().unwrap();
        server.find("agents", aborted());
    }
    let Err(Domain::Unavailable(detail)) = fixture.begin(&owner()).await else {
        panic!("the server aborts every attempt");
    };
    assert!(detail.starts_with("worktree recovery exhausted its transaction budget: "));
    assert_eq!(begun(&sent(&fixture.server)), 16);

    // Another recovery has taken the ID of the new Worktree.
    let fixture = Fixture::new().await;
    let taken = doc! {"index": 0_i32, "code": 11_000_i32, "errmsg": "E11000 duplicate key"};
    let taken = doc! {"ok": 1, "n": 0_i32, "writeErrors": [taken]};
    fixture.server.lock().unwrap().inserts.push_back(taken);
    fixture.attempt(agent_row(&failed_agent()));
    let result = fixture.begin(&owner()).await;
    assert_eq!(result, Err(Domain::WorktreeRecoveryConflict));
    assert_eq!(begun(&sent(&fixture.server)), 1);

    // Another failure ends the recovery.
    let fixture = Fixture::new().await;
    fixture.server.lock().unwrap().find("agents", refused());
    assert!(unavailable(fixture.begin(&owner()).await));
    assert_eq!(begun(&sent(&fixture.server)), 1);

    // An uncertain commit is proved at the time of the session. Without one it stays unknown.
    for time in [Some(AT), None] {
        let fixture = Fixture::new().await;
        {
            let mut server = fixture.server.lock().unwrap();
            server.time = time;
            server.commits = std::iter::repeat_with(uncertain).take(30).collect();
        }
        fixture.attempt(agent_row(&failed_agent()));
        fixture.evidence(&mutation(), &sandbox());
        let result = fixture.begin(&owner()).await;
        let sent = sent(&fixture.server);
        assert_eq!(begun(&sent), 1);
        if time.is_some() {
            assert_eq!(result, Ok(mutation().agent));
            assert_eq!(sent[sent.len() - 5..], EVIDENCE);
        } else {
            let detail = "worktree recovery commit has no operation time";
            assert_eq!(result, Err(Domain::Unavailable(detail.into())));
            assert_eq!(sent.last().unwrap(), "commitTransaction");
        }
    }

    // An uncertain replay wrote nothing that could be searched.
    let fixture = Fixture::new().await;
    fixture.server.lock().unwrap().commits = std::iter::repeat_with(uncertain).take(30).collect();
    fixture.attempt(agent_row(&mutation().agent));
    assert!(unavailable(fixture.begin(&owner()).await));
    assert_eq!(sent(&fixture.server).last().unwrap(), "commitTransaction");
}

#[tokio::test]
async fn a_commit_stays_unknown_without_its_exact_evidence() {
    let fixture = Fixture::new().await;
    let written = mutation();
    let unknown = || {
        let detail = "agent worktree recovery commit remains unknown";
        Err(Domain::Unavailable(detail.into()))
    };
    fixture.evidence(&written, &sandbox());
    assert_eq!(fixture.reconcile().await, Ok(written.agent.clone()));
    let commands = take(&fixture.server);
    assert_eq!(commands.len(), 5);
    for command in &commands {
        let concern = command.get_document("readConcern").unwrap();
        assert_eq!(concern.get_str("level").unwrap(), "snapshot");
        assert_eq!(concern.get_timestamp("atClusterTime").unwrap(), AT);
    }

    // A later Agent still proves the recovery, whatever its lease is now.
    let mut later = written.clone();
    later.agent.revision += 1;
    later.agent.hydrate_operation_lease(None);
    later.workspace.revision += 2;
    later.workspace.next_worktree_number += 1;
    fixture.evidence(&later, &sandbox());
    assert!(fixture.reconcile().await.is_ok());

    let changes: [fn(&mut AgentWorktreeRecoveryMutation); 9] = [
        |found| found.agent.id = AgentId("agt_other".into()),
        |found| found.agent.revision -= 1,
        |found| found.agent.hydrate_operation_lease(None),
        |found| found.agent.work.worktree_recoveries.clear(),
        |found| found.retained_worktree.revision += 1,
        |found| found.successor_worktree.base_commit = "c".repeat(40),
        |found| found.workspace.owner = SubjectId("other".into()),
        |found| found.workspace.revision -= 1,
        |found| found.workspace.next_worktree_number -= 1,
    ];
    for (case, change) in changes.into_iter().enumerate() {
        let mut found = written.clone();
        change(&mut found);
        fixture.server.lock().unwrap().finds.clear();
        fixture.evidence(&found, &sandbox());
        assert_eq!(fixture.reconcile().await, unknown(), "change {case}");
    }
    let mut foreign = sandbox();
    foreign.owner = SubjectId("other".into());
    fixture.server.lock().unwrap().finds.clear();
    fixture.evidence(&written, &foreign);
    assert_eq!(fixture.reconcile().await, unknown());

    // A missing record proves nothing, and a corrupt one is reported.
    for missing in ["agents", "worktrees", "workspaces", "sandboxes"] {
        fixture.server.lock().unwrap().finds.clear();
        fixture.evidence(&written, &sandbox());
        fixture.server.lock().unwrap().finds.remove(missing);
        assert_eq!(fixture.reconcile().await, unknown(), "{missing}");
    }
    fixture.server.lock().unwrap().finds.clear();
    fixture.server.lock().unwrap().find("agents", refused());
    assert_eq!(fixture.reconcile().await, unknown());
    let broken = page(vec![doc! {"_id": "agt_fixture"}]);
    fixture.server.lock().unwrap().find("agents", broken);
    let result = fixture.reconcile().await;
    assert!(matches!(result, Err(Domain::Corrupt(_))), "{result:?}");

    // Only corrupt evidence keeps its own detail.
    let corrupt = Domain::Corrupt("the stored lease has no holder".into());
    assert_eq!(unproved(ApplyError::Domain(corrupt.clone())), corrupt);
    let status = AgentStatus::Ready;
    for other in [
        ApplyError::Domain(Domain::NotFound),
        ApplyError::Domain(Domain::Conflict),
        ApplyError::Domain(Domain::StatusConflict { status }),
        ApplyError::Domain(Domain::WorktreeRecoveryConflict),
        ApplyError::Domain(Domain::Unavailable("another reason".into())),
        ApplyError::Driver(mongodb::error::Error::custom("driver")),
    ] {
        assert_eq!(Err(unproved(other)), unknown());
    }
}

#[test]
fn each_store_failure_keeps_its_answer() {
    let answer = |error: SandboxStoreError| match ApplyError::from(error) {
        ApplyError::Domain(error) => error,
        ApplyError::Driver(error) => panic!("{error}"),
    };
    for (name, error) in every_store_error() {
        let text = error.to_string();
        let expected = match name {
            "NotFound" => Domain::NotFound,
            "CreditRestricted" => Domain::CreditRestricted,
            "Conflict" => Domain::Conflict,
            "Corrupt" => Domain::Corrupt("detail".into()),
            _ => Domain::Unavailable(text),
        };
        assert_eq!(answer(error), expected, "{name}");
    }
    // One of the texts in full. A client reads it as the reason.
    assert_eq!(
        answer(SandboxStoreError::SessionCapacityUnavailable),
        Domain::Unavailable("active session capacity is unavailable".into())
    );

    let domain = TransactionLogError::Domain(SandboxStoreError::Conflict);
    assert!(matches!(
        ApplyError::from(domain),
        ApplyError::Domain(Domain::Conflict)
    ));
    let driver = TransactionLogError::Driver(mongodb::error::Error::custom("driver"));
    assert!(matches!(ApplyError::from(driver), ApplyError::Driver(_)));
}
