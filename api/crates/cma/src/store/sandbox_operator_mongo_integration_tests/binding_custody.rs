//! A failed first task may not take a Sandbox that a provider binding still names.

use super::initial_agent::{insert_admitted, task_input, worktree_of};
use super::*;
use crate::store::agent_lifecycle_operations::{LifecycleBehavior, COLLECTION};
use crate::store::agents::insert_startup_lease;
use crate::store::{CreateResult, MongoAgentLifecycleStore};
use layer2_core::profiles::WorkspaceProfileRef;
use layer2_core::sandbox::store::{
    RepositoryPreparationRuntime, SandboxTransaction, SandboxTransactionStore, WorktreeStore,
};
use layer2_core::sandbox::{FirstMessageRecord, WorktreeStatus};
use mongodb::bson::{doc, Document};

const REPOSITORY: &str = "https://github.com/example/project";
const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

/// A row as the production writer stores it. Its owner is not the Sandbox owner.
fn binding_row(id: &str, sandbox: &SandboxId) -> Document {
    let mut binding = crate::store::bindings::binding_fixture();
    binding.binding_id = id.into();
    binding.sandbox_id = sandbox.clone();
    let mut row = cma_gateway::binding_documents::binding_document(&binding, 1).unwrap();
    row.insert("key_history", vec![binding.key_sha256.clone()]);
    assert!(!row.contains_key("sandbox_id"));
    row
}

fn elsewhere() -> SandboxId {
    SandboxId("sbx_elsewhere".into())
}

pub(super) fn unrelated_row() -> Document {
    binding_row("binding-unrelated", &elsewhere())
}

/// Every row that names this Sandbox, inside the record, beside it, or in one
/// of the two while the other names another Sandbox.
pub(super) fn rows_naming(sandbox: &SandboxId) -> [Document; 4] {
    let mut inside = binding_row("binding-inside", sandbox);
    inside.insert("sandbox_id", elsewhere().as_str());
    let mut beside = binding_row("binding-beside", &elsewhere());
    beside.insert("sandbox_id", sandbox.as_str());
    [
        binding_row("binding-production", sandbox),
        doc! {"_id": "binding-older", "sandbox_id": sandbox.as_str()},
        inside,
        beside,
    ]
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn a_failed_repository_keeps_a_sandbox_that_a_binding_names() {
    for row in rows_naming(&active_retirement_fixture().id) {
        check_repository_failure(Authority::ProviderBindings, row, SandboxStatus::Active).await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn a_failed_repository_ends_its_sandbox_beside_an_unrelated_binding() {
    check_repository_failure(
        Authority::ProviderBindings,
        unrelated_row(),
        SandboxStatus::Retiring,
    )
    .await;
}

use cma_core_store::sandbox_transactions::workspace_repository_failure_rules::OtherAuthorityCollection as Authority;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn each_other_authority_collection_keeps_the_original_sandbox() {
    let sandbox = active_retirement_fixture().id;
    for (collection, row) in authority_rows(&sandbox) {
        check_repository_failure(collection, row, SandboxStatus::Active).await;
    }
}

pub(super) fn authority_rows(sandbox: &SandboxId) -> [(Authority, Document); 7] {
    [
        (
            Authority::Workspaces,
            doc! {"_id": "wks_other_authority", "sandbox_id": sandbox.as_str()},
        ),
        (
            Authority::ProviderBindings,
            binding_row("binding-each-authority", sandbox),
        ),
        (
            Authority::ResourceShares,
            doc! {"_id": "share-authority", "sandbox_id": sandbox.as_str()},
        ),
        (
            Authority::SandboxSessions,
            doc! {"_id": "session-authority", "sandbox_id": sandbox.as_str()},
        ),
        (
            Authority::AgentReuseBindings,
            doc! {"_id": "reuse-authority", "sandbox_id": sandbox.as_str()},
        ),
        (Authority::WarmSandboxes, doc! {"_id": sandbox.as_str()}),
        (Authority::NativePrepared, doc! {"_id": sandbox.as_str()}),
    ]
}

pub(super) fn authority_records(
    store: &MongoSandboxStore,
    db: &mongodb::Database,
    authority: Authority,
) -> mongodb::Collection<Document> {
    match authority {
        Authority::Workspaces => store.workspaces.clone(),
        Authority::ProviderBindings => db.collection::<Document>("provider_bindings"),
        Authority::ResourceShares => store.resource_shares.clone(),
        Authority::SandboxSessions => store.sandbox_sessions.clone(),
        Authority::AgentReuseBindings => store.agent_reuse_bindings.clone(),
        Authority::WarmSandboxes => store.warm_sandboxes.clone(),
        Authority::NativePrepared => store.native_prepared.clone(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RepositoryDrift {
    None,
    ForeignRuntime,
    WrongReference,
    Connected,
    ChangedConnection,
    DifferentFirstMessage,
    RemovedWorktree,
    NotRepositoryFailure,
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn original_repository_failure_gates_keep_changed_allocations_and_tasks() {
    for drift in [
        RepositoryDrift::ForeignRuntime,
        RepositoryDrift::WrongReference,
        RepositoryDrift::DifferentFirstMessage,
        RepositoryDrift::RemovedWorktree,
        RepositoryDrift::NotRepositoryFailure,
    ] {
        check_repository_failure_with_drift(
            Authority::ProviderBindings,
            unrelated_row(),
            SandboxStatus::Active,
            drift,
        )
        .await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn connected_repository_retirement_checks_the_original_connection_name() {
    for (drift, expected) in [
        (RepositoryDrift::Connected, SandboxStatus::Retiring),
        (RepositoryDrift::ChangedConnection, SandboxStatus::Active),
    ] {
        check_repository_failure_with_drift(
            Authority::ProviderBindings,
            unrelated_row(),
            expected,
            drift,
        )
        .await;
    }
}

async fn check_repository_failure(authority: Authority, row: Document, expected: SandboxStatus) {
    check_repository_failure_with_drift(authority, row, expected, RepositoryDrift::None).await;
}

async fn check_repository_failure_with_drift(
    authority: Authority,
    row: Document,
    expected: SandboxStatus,
    drift: RepositoryDrift,
) {
    let (db, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
    let store = store
        .enable_agent_ownership("repository-worker".into())
        .await
        .unwrap();
    let ops = MongoAgentLifecycleStore::open(&db).await.unwrap();
    let mut parent = active_retirement_fixture();
    let mut project = workspace(&parent);
    let connected = matches!(
        drift,
        RepositoryDrift::Connected | RepositoryDrift::ChangedConnection
    );
    project.origin = WorkspaceOrigin::SandboxProfile { index: 0 };
    project.source = WorkspaceSource::RepositorySnapshot {
        url: REPOSITORY.into(),
        reference: Some(
            match drift {
                RepositoryDrift::WrongReference => "other",
                RepositoryDrift::Connected | RepositoryDrift::ChangedConnection => COMMIT,
                _ => "main",
            }
            .into(),
        ),
        source_commit: None,
    };
    project.status = WorkspaceStatus::Preparing;
    project.resolved_commit = None;
    project.ready_at = None;
    parent.profile.content.workspace_profiles = vec![WorkspaceProfileRef::new(
        project.profile.id.clone(),
        project.profile.revision,
    )];
    parent.profile.digest = layer2_core::profiles::content_digest(&parent.profile.content).unwrap();
    let input = task_input(
        serde_json::json!({
            "name": "repository-task", "initial_message": "first message",
            "repository": {"url": REPOSITORY, "ref": "main"},
        }),
        if connected {
            LifecycleBehavior::RepositoryChoice
        } else {
            LifecycleBehavior::PromptRepository
        },
    );
    let CreateResult::Created(id) = ops
        .create(&parent.owner, "repository", input)
        .await
        .unwrap()
    else {
        panic!("expected new lifecycle");
    };
    parent.origin = SandboxOrigin::Lifecycle {
        operation_id: id.clone(),
    };
    let mut child = agent(&parent, "agt_repository", AgentStatus::Starting);
    child.origin = AgentOrigin::Lifecycle {
        operation_id: id.clone(),
    };
    child.conversation.conversation_id = None;
    child.conversation.runtime_generation = None;
    child.conversation.first_message = Some(
        FirstMessageRecord::new(
            &id,
            if drift == RepositoryDrift::DifferentFirstMessage {
                "other message"
            } else {
                "first message"
            },
            NOW,
        )
        .unwrap(),
    );
    insert_admitted(&store, &parent, &id).await;
    store.create_workspace(project.clone()).await.unwrap();
    store
        .create_worktree(worktree_of(
            &child,
            if drift == RepositoryDrift::RemovedWorktree {
                WorktreeStatus::Removed
            } else {
                WorktreeStatus::Creating
            },
        ))
        .await
        .unwrap();
    store.create_agent(child.clone()).await.unwrap();
    // Admission stores the startup lease beside the record. Without it the
    // Sandbox stays for a reason that has nothing to do with its bindings.
    let mut startup = Document::new();
    insert_startup_lease(&child, &mut startup).unwrap();
    store
        .agents
        .update_one(doc! {"_id": child.id.as_str()}, doc! {"$set": startup})
        .await
        .unwrap();
    let lease = ops.claim(&id).await.unwrap().unwrap().lease().unwrap();
    ops.mark_sandbox(&lease, parent.id.as_str()).await.unwrap();
    ops.mark_agent(&lease, child.id.as_str()).await.unwrap();
    if connected {
        let repository_name = if drift == RepositoryDrift::ChangedConnection {
            "example/elsewhere"
        } else {
            "example/project"
        };
        db.collection::<Document>(COLLECTION).update_one(doc! {"_id": &id}, doc! {"$set": {
            "repository_commit": COMMIT,
            "repository_access_pin": {
                "owner": parent.owner.as_str(), "repository": REPOSITORY,
                "commit": COMMIT, "runtime_image": "fixture-image",
                "connection": {"selection": {"service": "github", "connection_id": "fixture-connection"},
                    "requirement": "private_repository_read", "repository": repository_name},
            }
        }}).await.unwrap();
    }
    let records = authority_records(&store, &db, authority);
    records.insert_one(row.clone()).await.unwrap();
    let agent_key = doc! {"_id": child.id.as_str()};
    let tree_key = doc! {"_id": child.worktree_id.as_str()};
    let before = (
        store.agents.find_one(agent_key.clone()).await.unwrap(),
        store.worktrees.find_one(tree_key.clone()).await.unwrap(),
    );

    let failure = TypedFailure {
        class: if drift == RepositoryDrift::NotRepositoryFailure {
            "setup_failed"
        } else {
            "repository_unavailable"
        }
        .into(),
        detail: "The repository is unavailable.".into(),
    };
    let mut failed = project.clone();
    failed
        .transition(WorkspaceStatus::Failed, NOW.into(), Some(failure.clone()))
        .unwrap();
    store
        .commit(SandboxTransaction::SaveWorkspaceAndAppend {
            repository_runtime: Some(Box::new(RepositoryPreparationRuntime {
                binding: parent.runtime.clone().unwrap(),
                generation: parent.lifecycle.runtime_generation_high_water
                    + u64::from(drift == RepositoryDrift::ForeignRuntime),
                key_generation: parent.credential.key_generation,
            })),
            expected_revision: project.revision,
            workspace: Box::new(failed),
            event_at: NOW.into(),
            event: SandboxEventKind::WorkspaceFailed {
                workspace_id: project.id.clone(),
                failure,
            },
        })
        .await
        .unwrap();

    let stored = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    assert_eq!(stored.status, expected, "{drift:?}: {row}");
    let ends = expected == SandboxStatus::Retiring;
    let parent_row = store
        .sandboxes
        .find_one(doc! {"_id": parent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(parent_row.contains_key("retirement_seal"), ends);
    let operation = ops
        .read_for_owner(&parent.owner, &id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(operation.status, if ends { "failed" } else { "running" });
    let after = (
        store.agents.find_one(agent_key).await.unwrap(),
        store.worktrees.find_one(tree_key).await.unwrap(),
    );
    // A kept Sandbox keeps its children without the cleanup fence.
    assert_eq!(after == before, !ends);
    assert_eq!(
        records
            .find_one(doc! {"_id": row.get("_id")})
            .await
            .unwrap(),
        Some(row)
    );
    db.drop().await.unwrap();
}
