//! The parents of a publication are held at the revisions that its worker judged.
use super::{
    admission_records::Rows,
    agent_startup_projection::starting,
    mongo_peer::{found, Peer},
    publication_step::{bind, numbered, publication, untouched, worktree},
    startup_parents::{live, read_sandbox, rows},
};
use cma_core_store::{
    agent_admission_errors::ApplyError,
    agent_log_segments::transaction_scope::TransactionScope,
    agent_worker_transaction::publication_parents::{rules::*, *},
    guarded::TransitionOutcome,
    work_schema::envelope::query,
    DOCUMENT_SCHEMA_VERSION,
};
use layer2_core::sandbox::{
    lifecycle::MajorOpKind,
    store::{
        AgentStartupClaim, AgentWorkMutation, AgentWorkPublicationLineage as Lineage,
        AgentWorkPublicationParents, PreparedAgentOpenContext, SandboxStoreError,
    },
    Agent, AgentLogKind, AgentPreparationStage, AgentStatus, TypedFailure, Worktree,
};
use mongodb::bson::{doc, Bson, Document};
use std::sync::Mutex;

const PARENTS: [&str; 3] = ["sandboxes", "workspaces", "worktrees"];

fn failure(class: &str) -> TypedFailure {
    TypedFailure {
        class: class.into(),
        detail: "fixture".into(),
    }
}

/// A startup that ends with the failure of its lineage.
fn refused(class: &str) -> (Agent, AgentWorkMutation) {
    let agent = numbered(AgentStatus::Starting, MajorOpKind::StartAgent);
    let mut mutation = publication(&agent, AgentStatus::Failed);
    mutation.agent.failure = Some(failure(class));
    mutation.agent_logs = vec![AgentLogKind::InitialPreparationFailed {
        stage: AgentPreparationStage::AddWorktree,
        failure: failure(class),
    }];
    (agent, mutation)
}

const LINEAGE_INVALID: Option<NamedFailure<'static>> = Some(NamedFailure {
    class: "agent_lineage_invalid",
    detail: "fixture",
});
const OPEN_FAILED: Option<NamedFailure<'static>> = Some(NamedFailure {
    class: "agent_open_failed",
    detail: "fixture",
});
const REFUSED: RefusedStartup<'static> = RefusedStartup {
    current: AgentStatus::Starting,
    next: AgentStatus::Failed,
    starts: true,
    debts: 0,
    logged: LINEAGE_INVALID,
    kept: LINEAGE_INVALID,
};

#[test]
fn only_a_failed_startup_refuses_its_lineage() {
    assert!(refuses_lineage(&REFUSED));
    for other in [
        RefusedStartup {
            current: AgentStatus::Restarting,
            ..REFUSED
        },
        RefusedStartup {
            next: AgentStatus::Stopped,
            ..REFUSED
        },
        RefusedStartup {
            starts: false,
            ..REFUSED
        },
        RefusedStartup {
            debts: 1,
            ..REFUSED
        },
        RefusedStartup {
            logged: None,
            ..REFUSED
        },
        RefusedStartup {
            logged: OPEN_FAILED,
            kept: OPEN_FAILED,
            ..REFUSED
        },
        RefusedStartup {
            kept: None,
            ..REFUSED
        },
        RefusedStartup {
            kept: OPEN_FAILED,
            ..REFUSED
        },
        RefusedStartup {
            kept: Some(NamedFailure {
                class: "agent_lineage_invalid",
                detail: "other",
            }),
            ..REFUSED
        },
    ] {
        assert!(!refuses_lineage(&other), "{other:?}");
    }
}

#[test]
fn each_lineage_keeps_its_name() {
    assert_eq!(
        JudgedLineage::from(Lineage::Authorized),
        JudgedLineage::Authorized
    );
    for workspace_foreign in [true, false] {
        assert_eq!(
            JudgedLineage::from(Lineage::Rejected { workspace_foreign }),
            JudgedLineage::Rejected { workspace_foreign }
        );
    }
}

#[test]
fn a_rejected_lineage_is_published_as_its_refusal() {
    use WorkspaceOwner::{Foreign, Own};
    for refuses in [true, false] {
        assert_eq!(
            workspace_owner(JudgedLineage::Authorized, refuses),
            Some(Own)
        );
        for (workspace_foreign, owner) in [(true, Foreign), (false, Own)] {
            let rejected = JudgedLineage::Rejected { workspace_foreign };
            let expected = refuses.then_some(owner);
            assert_eq!(workspace_owner(rejected, refuses), expected);
        }
    }
}

#[test]
fn only_a_waiting_startup_or_a_restart_is_rebuilt() {
    let waiting = RebuiltStep {
        lineage: JudgedLineage::Authorized,
        base_commit: "",
        untouched: true,
        binds: true,
        waits: false,
        current: AgentStatus::Starting,
        next: AgentStatus::Starting,
        restarts: false,
    };
    let restart = RebuiltStep {
        base_commit: "commit",
        untouched: false,
        binds: false,
        current: AgentStatus::Restarting,
        next: AgentStatus::Ready,
        restarts: true,
        ..waiting
    };
    let rejected = JudgedLineage::Rejected {
        workspace_foreign: false,
    };
    for (step, rebuilt) in [
        (waiting, true),
        (
            RebuiltStep {
                binds: false,
                waits: true,
                ..waiting
            },
            true,
        ),
        (
            RebuiltStep {
                binds: false,
                ..waiting
            },
            false,
        ),
        (
            RebuiltStep {
                base_commit: "commit",
                ..waiting
            },
            false,
        ),
        (
            RebuiltStep {
                untouched: false,
                ..waiting
            },
            false,
        ),
        (
            RebuiltStep {
                lineage: rejected,
                ..waiting
            },
            false,
        ),
        (restart, true),
        (
            RebuiltStep {
                lineage: rejected,
                ..restart
            },
            false,
        ),
        (
            RebuiltStep {
                restarts: false,
                ..restart
            },
            false,
        ),
        (
            RebuiltStep {
                next: AgentStatus::Failed,
                ..restart
            },
            false,
        ),
        (
            RebuiltStep {
                current: AgentStatus::Stopping,
                ..restart
            },
            false,
        ),
    ] {
        assert_eq!(may_be_rebuilt(&step), rebuilt, "{step:?}");
    }
}

/// A server on which the write to one collection matches nothing.
struct Server {
    misses: Option<&'static str>,
    /// Whether a newer revision of a parent is found.
    newer: bool,
}

const HELD: Server = Server {
    misses: None,
    newer: false,
};

fn domain<T: std::fmt::Debug>(answer: Result<T, ApplyError>) -> SandboxStoreError {
    match answer {
        Err(ApplyError::Domain(error)) => error,
        other => panic!("{other:?}"),
    }
}

/// Hold the parents of the revisions 7, 8 and 4.
async fn fenced(
    server: Server,
    (agent, tree): (&Agent, &Worktree),
    mutation: &AgentWorkMutation,
    lineage: Lineage,
) -> (Result<FencedParents, ApplyError>, Vec<Document>) {
    let Server { misses, newer } = server;
    let peer = Peer::start(move |command| {
        if let Ok(rows) = command.get_str("update") {
            let matched = i32::from(misses != Some(rows));
            return Some(doc! {"ok": 1, "n": matched, "nModified": matched});
        }
        found(
            command,
            newer.then(|| doc! {"_id": "newer"}).into_iter().collect(),
        )
    })
    .await;
    let parents = AgentWorkPublicationParents {
        sandbox_revision: 7,
        workspace_revision: 8,
        worktree_revision: 4,
        lineage,
    };
    let mut session = peer.client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    peer.sent();
    let answer =
        fence_publication_parents(&peer.store(), agent, tree, mutation, &parents, &mut scope).await;
    (answer, peer.sent())
}

/// The filter and the change of one write.
fn write(command: &Document) -> (&str, &Document, &Document) {
    let update = command.get_array("updates").unwrap()[0]
        .as_document()
        .unwrap();
    (
        command.get_str("update").unwrap(),
        update.get_document("q").unwrap(),
        update.get_document("u").unwrap(),
    )
}

/// The filter as a scope sends it: with every version of its envelope, and never to a Sandbox under maintenance.
pub(super) fn sent_filter(rows: &str, filter: &Document) -> Document {
    let mut filter = filter.clone();
    if rows != "worktrees" {
        filter = query(filter);
    }
    if rows == "sandboxes" {
        filter.insert("ledger_maintenance", doc! {"$exists": false});
    }
    filter
}

fn parent(id: &str, owner: Bson, revision: i64) -> Document {
    doc! {
        "_id": id, "owner": owner, "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "revision": revision,
        "channel_reuse_cleanup_execution": {"$exists": false},
        "owned_workspace_cleanup_admission_v1": {"$exists": false},
    }
}

#[tokio::test]
async fn a_refused_lineage_is_held_below_its_parents() {
    let (agent, mutation) = refused("agent_lineage_invalid");
    let tree = worktree(&agent, "");
    let own = Bson::from(agent.owner.as_str());
    let foreign = Bson::from(doc! {"$type": "string", "$ne": agent.owner.as_str()});
    for (workspace_foreign, owner) in [(true, foreign), (false, own.clone())] {
        let lineage = Lineage::Rejected { workspace_foreign };
        let (answer, sent) = fenced(HELD, (&agent, &tree), &mutation, lineage).await;
        assert_eq!(answer.unwrap(), FencedParents::Held);
        let filters = [
            parent(agent.sandbox_id.as_str(), own.clone(), 7),
            parent(agent.workspace_id.as_str(), owner, 8),
            parent(agent.worktree_id.as_str(), own.clone(), 4),
        ];
        assert_eq!(sent.len(), 3);
        for ((command, name), filter) in sent.iter().zip(PARENTS).zip(&filters) {
            let count = doc! {"$inc": {"runtime_writer_claim_fence": 1_i64}};
            assert_eq!(write(command), (name, &sent_filter(name, filter), &count));
        }
        // Another failure does not publish a rejected lineage.
        let (agent, mutation) = refused("agent_open_failed");
        let (answer, sent) = fenced(HELD, (&agent, &tree), &mutation, lineage).await;
        assert_eq!(domain(answer), SandboxStoreError::Conflict);
        assert!(sent.is_empty());
    }
    // The Agent must keep the failure of the log, and the log must be the only one.
    let lineage = Lineage::Rejected {
        workspace_foreign: true,
    };
    let mut forgotten = mutation.clone();
    forgotten.agent.failure = Some(failure("agent_open_failed"));
    let mut reworded = mutation.clone();
    reworded.agent.failure.as_mut().unwrap().detail = "other".into();
    let mut repeated = mutation.clone();
    repeated.agent_logs.extend(mutation.agent_logs.clone());
    for mutation in [forgotten, reworded, repeated] {
        let (answer, _) = fenced(HELD, (&agent, &tree), &mutation, lineage).await;
        assert_eq!(domain(answer), SandboxStoreError::Conflict);
    }
}

#[tokio::test]
async fn a_newer_parent_asks_for_a_rebuild() {
    for (rebuilt, found) in [(true, true), (true, false), (false, true), (false, false)] {
        assert_eq!(parent_is_newer(rebuilt, found), rebuilt && found);
    }
    let agent = untouched(AgentStatus::Starting, MajorOpKind::StartAgent);
    let tree = worktree(&agent, "");
    let mut waiting = publication(&agent, AgentStatus::Starting);
    waiting.agent.work.ready_at = waiting.appended_at.clone();
    let mut binding = publication(&agent, AgentStatus::Starting);
    bind(&mut binding, &tree, "commit");
    for mutation in [&waiting, &binding] {
        for (at, missing) in PARENTS.into_iter().enumerate() {
            for newer in [true, false] {
                let server = Server {
                    misses: Some(missing),
                    newer,
                };
                let written = (&agent, &tree);
                let (answer, sent) = fenced(server, written, mutation, Lineage::Authorized).await;
                // A Worktree belongs to its Agent alone. It is never read again.
                let asks = missing != "worktrees";
                if asks && newer {
                    assert_eq!(answer.unwrap(), FencedParents::Newer);
                } else {
                    assert_eq!(domain(answer), SandboxStoreError::Conflict);
                }
                assert_eq!(sent.len(), at + 1 + usize::from(asks));
                if asks {
                    let read = sent.last().unwrap();
                    assert_eq!(read.get_str("find").unwrap(), missing);
                    let mut filter = write(&sent[at]).1.clone();
                    filter.remove("ledger_maintenance");
                    let revision = filter.get_i64("revision").unwrap();
                    filter.insert("revision", doc! {"$gt": revision});
                    assert_eq!(read.get_document("filter").unwrap(), &filter);
                }
            }
        }
    }
    // Any other publication ends with the conflict.
    let ready = numbered(AgentStatus::Starting, MajorOpKind::StartAgent);
    let mutation = publication(&ready, AgentStatus::Ready);
    let server = Server {
        misses: Some("sandboxes"),
        newer: true,
    };
    let (answer, sent) = fenced(server, (&ready, &tree), &mutation, Lineage::Authorized).await;
    assert_eq!(domain(answer), SandboxStoreError::Conflict);
    assert_eq!(sent.len(), 1);
}

#[tokio::test]
async fn a_stop_admits_every_version_of_its_parents() {
    let agent = numbered(AgentStatus::Stopping, MajorOpKind::StopAgent);
    let tree = worktree(&agent, "commit");
    let mutation = publication(&agent, AgentStatus::Stopped);
    let (answer, sent) = fenced(HELD, (&agent, &tree), &mutation, Lineage::Authorized).await;
    assert_eq!(answer.unwrap(), FencedParents::Held);
    let own = Bson::from(agent.owner.as_str());
    let filters = [
        parent(agent.sandbox_id.as_str(), own.clone(), 7),
        parent(agent.workspace_id.as_str(), own.clone(), 8),
        parent(agent.worktree_id.as_str(), own, 4),
    ];
    for ((command, name), filter) in sent.iter().zip(PARENTS).zip(&filters) {
        assert_eq!(write(command).1, &sent_filter(name, filter));
    }
}

fn held(id: &str, revision: u64) -> Document {
    query(doc! {
        "_id": id, "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "revision": i64::try_from(revision).unwrap(),
        "owned_workspace_cleanup_admission_v1": {"$exists": false},
        "channel_reuse_cleanup_execution": {"$exists": false},
    })
}

/// A server with these parents, on which only the first writes match.
async fn stored(parents: Rows, matching: usize) -> Peer {
    let left = Mutex::new(matching);
    Peer::start(move |command| {
        if !command.contains_key("update") {
            return parents.answer(command);
        }
        let mut left = left.lock().unwrap();
        let matched = i32::from(*left > 0);
        *left = left.saturating_sub(1);
        Some(doc! {"ok": 1, "n": matched, "nModified": matched})
    })
    .await
}

fn written(sent: &[Document]) -> Vec<&str> {
    let updates = sent.iter().filter_map(|sent| sent.get_str("update").ok());
    updates.collect()
}

fn claim() -> AgentStartupClaim {
    live(starting().0)
}

#[tokio::test]
async fn a_binding_holds_both_of_its_parents() {
    let claim = claim();
    // Layer 2 leaves an Agent that touched a runtime to the later validation.
    let mut agent = numbered(AgentStatus::Starting, MajorOpKind::StartAgent);
    agent.sandbox_id = claim.sandbox.id.clone();
    agent.workspace_id = claim.workspace.id.clone();
    let mutation = publication(&agent, AgentStatus::Starting);
    for matching in 0..=2 {
        let peer = stored(rows(&claim), matching).await;
        let mut session = peer.client.start_session().await.unwrap();
        let store = peer.store();
        let answer =
            fence_workspace_binding(&store, &agent, &mutation, read_sandbox, &mut session).await;
        let sent = peer.sent();
        assert_eq!(written(&sent), PARENTS[..2.min(matching + 1)]);
        if matching < 2 {
            assert_eq!(domain(answer), SandboxStoreError::Conflict);
            continue;
        }
        answer.unwrap();
        let count = doc! {"$inc": {"agent_bootstrap_binding_fence": 1_i64}};
        let sandbox = held(claim.sandbox.id.as_str(), claim.sandbox.revision);
        let workspace = held(claim.workspace.id.as_str(), claim.workspace.revision);
        assert_eq!(write(&sent[2]), ("sandboxes", &sandbox, &count));
        assert_eq!(write(&sent[3]), ("workspaces", &workspace, &count));
    }

    // An untouched startup binds only below the Sandbox of its own creation.
    let mut agent = untouched(AgentStatus::Starting, MajorOpKind::StartAgent);
    agent.sandbox_id = claim.sandbox.id.clone();
    agent.workspace_id = claim.workspace.id.clone();
    let mut mutation = publication(&agent, AgentStatus::Starting);
    let tree = worktree(&agent, "");
    bind(&mut mutation, &tree, "commit");
    let peer = stored(rows(&claim), 2).await;
    let mut session = peer.client.start_session().await.unwrap();
    let store = peer.store();
    let answer =
        fence_workspace_binding(&store, &agent, &mutation, read_sandbox, &mut session).await;
    assert_eq!(domain(answer), SandboxStoreError::Conflict);
    assert_eq!(peer.sent().len(), 2);

    // A parent without a row is not found.
    for missing in 0..2 {
        let mut parents = rows(&claim);
        parents.0.remove(missing);
        let peer = stored(parents, 2).await;
        let mut session = peer.client.start_session().await.unwrap();
        let store = peer.store();
        let answer =
            fence_workspace_binding(&store, &agent, &mutation, read_sandbox, &mut session).await;
        assert_eq!(domain(answer), SandboxStoreError::NotFound);
        // The Sandbox is read before the Workspace, and the first missing parent ends the reads.
        let sent = peer.sent();
        let reads: Vec<_> = sent.iter().flat_map(|sent| sent.get_str("find")).collect();
        assert_eq!(reads, PARENTS[..=missing]);
        assert!(written(&sent).is_empty());
    }
}

#[tokio::test]
async fn an_open_is_published_over_its_observation() {
    for bits in 0..8_u8 {
        let [sandbox, workspace, worktree] = [1, 2, 4].map(|bit| bits & bit != 0);
        let unchanged = open_parents_unchanged(sandbox, workspace, worktree);
        assert_eq!(unchanged, bits == 7);
    }
    let claim = claim();
    let observed = PreparedAgentOpenContext {
        sandbox: claim.sandbox.clone(),
        workspace: claim.workspace.clone(),
        worktree: claim.worktree.clone(),
    };
    let names = ["sandboxes", "workspaces", "worktrees", "preparations"];
    let fence = |observed: PreparedAgentOpenContext, matching| {
        let claim = claim.clone();
        async move {
            let peer = stored(rows(&claim), matching).await;
            let mut session = peer.client.start_session().await.unwrap();
            let answer = fence_prepared_open(
                &peer.store(),
                (&claim.agent, &claim.worktree),
                &observed,
                ("preparations", 9),
                read_sandbox,
                &mut session,
            )
            .await;
            (answer, peer.sent())
        }
    };
    let (answer, sent) = fence(observed.clone(), 4).await;
    answer.unwrap();
    assert_eq!(written(&sent), names);
    let count = doc! {"$inc": {"agent_prepared_open_ready_fence": 1_i64}};
    let plain = |id: &str, revision: u64| {
        doc! {
            "_id": id, "document_schema_version": DOCUMENT_SCHEMA_VERSION,
            "revision": i64::try_from(revision).unwrap(),
            "owned_workspace_cleanup_admission_v1": {"$exists": false},
            "channel_reuse_cleanup_execution": {"$exists": false},
        }
    };
    let sandbox_id = claim.sandbox.id.as_str();
    let filters = [
        held(sandbox_id, claim.sandbox.revision),
        held(claim.workspace.id.as_str(), claim.workspace.revision),
        plain(claim.worktree.id.as_str(), claim.worktree.revision),
        plain(sandbox_id, 9),
    ];
    for ((command, name), filter) in sent[2..].iter().zip(names).zip(&filters) {
        assert_eq!(write(command), (name, filter, &count));
    }
    for matching in 0..4 {
        let (answer, sent) = fence(observed.clone(), matching).await;
        assert_eq!(domain(answer), SandboxStoreError::Conflict);
        assert_eq!(written(&sent), names[..=matching]);
    }
    let changes: [fn(&mut PreparedAgentOpenContext); 3] = [
        |observed| observed.sandbox.revision += 1,
        |observed| observed.workspace.revision += 1,
        |observed| observed.worktree.revision += 1,
    ];
    for change in changes {
        let mut changed = observed.clone();
        change(&mut changed);
        let (answer, sent) = fence(changed, 4).await;
        assert_eq!(domain(answer), SandboxStoreError::Conflict);
        assert_eq!(sent.len(), 2);
    }
}

#[tokio::test]
async fn only_an_applied_write_settles_a_startup() {
    assert!(lease_settled(TransitionOutcome::Applied));
    assert!(!lease_settled(TransitionOutcome::Superseded));
    assert!(!lease_settled(TransitionOutcome::StaleFence));

    let agent = numbered(AgentStatus::Ready, MajorOpKind::StartAgent);
    for matched in [1, 0] {
        let peer = Peer::start(move |command| {
            if command.contains_key("find") {
                return found(command, vec![]);
            }
            let answer = doc! {"ok": 1, "n": matched, "nModified": matched};
            command.contains_key("update").then_some(answer)
        })
        .await;
        let mut session = peer.client.start_session().await.unwrap();
        let settled = settle_startup_lease(&peer.store(), &agent, &mut session).await;
        if matched == 0 {
            assert_eq!(domain(settled), SandboxStoreError::Conflict);
            continue;
        }
        settled.unwrap();
        let sent = peer.sent();
        let (rows, filter, change) = write(&sent[0]);
        assert_eq!(rows, "agents");
        let filter = format!("{filter:?}");
        for part in ["op_lease.op_id", "operation", "ready", "op_lease.op_fence"] {
            assert!(filter.contains(part), "{part}: {filter}");
        }
        let removed = change.get_document("$unset").unwrap();
        let fields = [
            "op_id",
            "op_kind",
            "admitted_fence",
            "owner_member",
            "phase",
            "lease_until_ms",
            "deadline_at_ms",
        ];
        let fields = fields.map(|field| format!("op_lease.{field}"));
        assert!(removed.keys().eq(&fields));
    }
    let mut free = agent;
    free.hydrate_operation_lease(None);
    let peer = Peer::start(|_| None).await;
    let mut session = peer.client.start_session().await.unwrap();
    let settled = settle_startup_lease(&peer.store(), &free, &mut session).await;
    assert_eq!(domain(settled), SandboxStoreError::Conflict);
    assert!(peer.sent().is_empty());
}

#[tokio::test]
async fn a_failed_settlement_keeps_its_error() {
    let refused = |command: &Document| {
        let failed = doc! {"ok": 0, "code": 13_i32, "codeName": "Fixture", "errmsg": "no write"};
        command.contains_key("update").then_some(failed)
    };
    let mut agent = numbered(AgentStatus::Ready, MajorOpKind::StartAgent);
    let peer = Peer::start(refused).await;
    let mut session = peer.client.start_session().await.unwrap();
    let settled = settle_startup_lease(&peer.store(), &agent, &mut session).await;
    assert!(
        matches!(settled, Err(ApplyError::Driver(error)) if error.to_string().contains("no write"))
    );

    let mut lease = agent.operation_lease().unwrap().clone();
    lease.op_fence = u64::MAX;
    agent.hydrate_operation_lease(Some(lease));
    peer.sent();
    let settled = settle_startup_lease(&peer.store(), &agent, &mut session).await;
    assert!(matches!(domain(settled), SandboxStoreError::Corrupt(_)));
    assert!(peer.sent().is_empty());
}
