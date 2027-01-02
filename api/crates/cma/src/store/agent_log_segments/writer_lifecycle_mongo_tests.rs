//! Offline snapshot plans commit without adding public Sandbox events.
use super::*;
use crate::store::sandbox_maintenance::mongo_integration_tests::active_sandbox;
use layer2_core::sandbox::{
    store::{
        SandboxEventStore, SandboxLifecycleAgentScope, SandboxLifecycleExecutionStore,
        SandboxLifecycleMutation, SandboxMutationGuard, SandboxStore, WorkspaceStore,
    },
    Sandbox, SandboxBackgroundCheckpointPlan, SandboxEvent, SandboxEventKind, SandboxStatus,
    SandboxWorkState,
};
use layer3_adapter::{HomeSnapshotConversationIdentity, HomeSnapshotRequest};

const QUIET: &str = "2026-11-11T00:02:00Z";

pub(super) async fn parent(f: &Fixture) -> Sandbox {
    persist_parent(f, parent_fixture(f)).await
}

fn parent_fixture(f: &Fixture) -> Sandbox {
    let mut parent = active_sandbox(f.agent.sandbox_id.as_str());
    parent.owner = f.agent.owner.clone();
    parent.work = SandboxWorkState::settled(NOW.into());
    parent
}

async fn persist_parent(f: &Fixture, parent: Sandbox) -> Sandbox {
    f.store.create_sandbox(parent.clone()).await.unwrap();
    f.store
        .create_workspace(workspace(f, &parent))
        .await
        .unwrap();
    parent
}

pub(super) async fn native_pause_parent(f: &Fixture) -> Sandbox {
    use crate::store::sandbox_mongo_integration_tests::native_home_fixture::native_home;

    let mut parent = parent_fixture(f);
    let home = native_home(&parent.id);
    let runtime = parent.runtime.as_mut().unwrap();
    runtime.boot_id = Some("a".repeat(32));
    runtime.runtime_version = home
        .native_pool
        .as_ref()
        .unwrap()
        .request
        .pool
        .spec
        .image
        .uri
        .clone();
    parent.lifecycle.home = Some(Box::new(home));
    persist_parent(f, parent).await
}

fn workspace(f: &Fixture, parent: &Sandbox) -> layer2_core::sandbox::Workspace {
    use layer2_core::{profiles::*, sandbox::*};
    Workspace {
        id: f.agent.workspace_id.clone(),
        sandbox_id: parent.id.clone(),
        owner: parent.owner.clone(),
        origin: WorkspaceOrigin::Manual,
        profile: WorkspaceProfileSnapshot {
            id: layer2_core::WorkspaceProfileId("wkp_receipt".into()),
            revision: 1,
            digest: "d".repeat(64),
            content: WorkspaceProfileContent {
                location: WorkspaceLocation::Directory {
                    name: "receipt".into(),
                },
                name: "receipt".into(),
                setup_commands: vec![],
                agent_profiles: vec![],
            },
        },
        name: "receipt".into(),
        path: "/home/cma/receipt".into(),
        source: WorkspaceSource::Empty,
        resolved_commit: Some("a".repeat(40)),
        status: WorkspaceStatus::Ready,
        work: WorkspaceWorkState::new(NOW.into()),
        next_worktree_number: 1,
        created_at: NOW.into(),
        ready_at: Some(NOW.into()),
        failed: None,
        removed_at: None,
        revision: 1,
    }
}

fn export_plan(f: &Fixture, parent: &Sandbox) -> SandboxBackgroundCheckpointPlan {
    let epoch = parent.next_checkpoint_epoch().unwrap();
    let runtime = parent.runtime.clone().unwrap();
    SandboxBackgroundCheckpointPlan {
        snapshot: HomeSnapshotRequest {
            capture_id: format!("{}-checkpoint-{epoch}", parent.id),
            epoch,
            home: parent
                .lifecycle
                .home
                .as_ref()
                .unwrap()
                .attachment()
                .unwrap(),
            snapshot_class: "fixture-snapshot".into(),
        },
        image: runtime.runtime_version.clone(),
        runtime,
        conversations: vec![HomeSnapshotConversationIdentity {
            agent_id: f.agent.id.to_string(),
            conversation_id: f.agent.conversation.conversation_id.clone().unwrap(),
        }],
    }
}

fn begin(f: &Fixture, parent: &Sandbox, at: &str) -> SandboxLifecycleMutation {
    let mut next = parent.clone();
    next.begin_background_checkpoint(export_plan(f, parent), at.into())
        .unwrap();
    SandboxLifecycleMutation {
        guard: SandboxMutationGuard::capture(parent),
        sandbox: next,
        agents: vec![],
        agent_scope: SandboxLifecycleAgentScope::Touched,
        appended_at: at.into(),
        events: Vec::new(),
    }
}

fn unrelated_event() -> SandboxEventKind {
    SandboxEventKind::StatusChanged {
        from: SandboxStatus::Active,
        to: SandboxStatus::Pausing,
    }
}

async fn fence(f: &Fixture) -> Option<i64> {
    f.store
        .agents
        .find_one(doc! {"_id": f.agent.id.as_str()})
        .await
        .unwrap()
        .unwrap()
        .get_i64("checkpoint_capture_fence")
        .ok()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn offline_export_pins_original_home_boot_and_conversation_without_parking_children() {
    let f = fixture(2).await;
    let parent = native_pause_parent(&f).await;
    let mut changed = parent.clone();
    let plan = export_plan(&f, &parent);
    changed.runtime.as_mut().unwrap().boot_id = Some("b".repeat(32));
    assert!(changed
        .begin_background_checkpoint(plan.clone(), NOW.into())
        .is_err());
    assert_eq!(fence(&f).await, None);
    assert_eq!(
        f.store.get_sandbox(&parent.id).await.unwrap(),
        Some(parent.clone())
    );
    assert!(f
        .store
        .sandbox_events(&parent.id, 0, 10)
        .await
        .unwrap()
        .is_empty());

    let mutation = begin(&f, &parent, QUIET);
    f.store
        .commit_sandbox_lifecycle(mutation.clone())
        .await
        .unwrap();
    assert_eq!(fence(&f).await, None);
    assert_eq!(
        mutation
            .sandbox
            .lifecycle
            .background_checkpoint
            .as_ref()
            .unwrap()
            .plan,
        plan
    );
    assert_eq!(
        f.store.get_sandbox(&parent.id).await.unwrap(),
        Some(mutation.sandbox)
    );
    assert!(f
        .store
        .sandbox_events(&parent.id, 0, 10)
        .await
        .unwrap()
        .is_empty());
    unchanged(&f).await;
    f.destroy().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn offline_export_aborts_parent_plan_with_an_unrelated_lifecycle_event() {
    let f = fixture(2).await;
    let parent = native_pause_parent(&f).await;
    let mut invalid = begin(&f, &parent, QUIET);
    invalid.events.push(unrelated_event());
    assert!(f.store.commit_sandbox_lifecycle(invalid).await.is_err());
    assert_eq!(fence(&f).await, None);
    assert_eq!(
        f.store.get_sandbox(&parent.id).await.unwrap(),
        Some(parent.clone())
    );
    assert!(f
        .store
        .sandbox_events(&parent.id, 0, 10)
        .await
        .unwrap()
        .is_empty());
    unchanged(&f).await;
    // A valid retry still acquires the original export epoch.
    f.store
        .commit_sandbox_lifecycle(begin(&f, &parent, QUIET))
        .await
        .unwrap();
    assert_eq!(fence(&f).await, None);
    unchanged(&f).await;
    f.destroy().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn offline_export_reconciliation_requires_original_parent_plan_and_rejects_foreign_event() {
    use crate::store::lifecycle_transaction::apply_lifecycle;
    let f = fixture(2).await;
    let parent = native_pause_parent(&f).await;
    let request = begin(&f, &parent, QUIET);
    let mut session = transaction(&f).await;
    let scope = TransactionScope::start(&mut session).await.unwrap();
    let aborted = apply_lifecycle(&f.store, &request, scope, None)
        .await
        .unwrap();
    session.abort_transaction().await.unwrap();
    let mut snapshot = f.client.start_session().snapshot(true).await.unwrap();
    assert!(!f
        .store
        .core()
        .lifecycle_receipt_matches(&f.store, &aborted, &mut snapshot)
        .await
        .unwrap());
    assert_eq!(fence(&f).await, None);

    let scope = TransactionScope::start(&mut session).await.unwrap();
    let receipt = apply_lifecycle(&f.store, &request, scope, None)
        .await
        .unwrap();
    assert!(matches!(
        commit_transaction(&mut session).await,
        CommitOutcome::Committed
    ));
    let mut snapshot = f.client.start_session().snapshot(true).await.unwrap();
    assert!(f
        .store
        .core()
        .lifecycle_receipt_matches(&f.store, &receipt, &mut snapshot)
        .await
        .unwrap());
    let mut foreign = receipt.clone();
    foreign
        .sandbox
        .lifecycle
        .background_checkpoint
        .as_mut()
        .unwrap()
        .plan
        .snapshot
        .epoch += 1;
    assert!(!f
        .store
        .core()
        .lifecycle_receipt_matches(&f.store, &foreign, &mut snapshot)
        .await
        .unwrap());
    let mut foreign = receipt.clone();
    foreign.events.push(SandboxEvent {
        sandbox_id: parent.id.clone(),
        seq: 1,
        appended_at: QUIET.into(),
        kind: unrelated_event(),
    });
    assert!(!f
        .store
        .core()
        .lifecycle_receipt_matches(&f.store, &foreign, &mut snapshot)
        .await
        .unwrap());
    let mut advanced = receipt.sandbox.clone();
    advanced
        .claim_background_checkpoint(
            "fixture-exporter".into(),
            QUIET.into(),
            "2026-11-11T00:07:00Z".into(),
        )
        .unwrap();
    f.store
        .commit_sandbox_lifecycle(SandboxLifecycleMutation {
            guard: SandboxMutationGuard::capture(&receipt.sandbox),
            sandbox: advanced,
            agents: vec![],
            agent_scope: SandboxLifecycleAgentScope::Touched,
            appended_at: QUIET.into(),
            events: vec![],
        })
        .await
        .unwrap();
    let mut later = f.client.start_session().snapshot(true).await.unwrap();
    assert!(!f
        .store
        .core()
        .lifecycle_receipt_matches(&f.store, &receipt, &mut later)
        .await
        .unwrap());
    // The original coherent snapshot still proves the original admission.
    assert!(f
        .store
        .core()
        .lifecycle_receipt_matches(&f.store, &receipt, &mut snapshot)
        .await
        .unwrap());
    unchanged(&f).await;
    let other = fixture(2).await;
    let other_parent = native_pause_parent(&other).await;
    other
        .store
        .commit_sandbox_lifecycle(begin(&other, &other_parent, QUIET))
        .await
        .unwrap();
    let mut foreign_database = other.client.start_session().snapshot(true).await.unwrap();
    assert!(!other
        .store
        .core()
        .lifecycle_receipt_matches(&other.store, &receipt, &mut foreign_database)
        .await
        .unwrap());
    other.destroy().await;
    f.destroy().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn offline_export_reconciles_uncertain_commit_without_repeating_the_plan() {
    use mongodb::{options::ClientOptions, Client};
    let mut f = fixture(2).await;
    let parent = native_pause_parent(&f).await;
    let admin = f.client.clone();
    let application = format!("lifecycle-unknown-{}", uuid::Uuid::new_v4().simple());
    let mut options =
        ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap())
            .await
            .unwrap();
    options.app_name = Some(application.clone());
    f.client = Client::with_options(options).unwrap();
    f.store = MongoSandboxStore::open(&f.client, &f.store.agents.namespace().db)
        .await
        .unwrap();
    admin.database("admin").run_command(doc! {
        "configureFailPoint":"failCommand", "mode":{"times":5_i32},
        "data":{"failCommands":["commitTransaction"],"appName":application,
        "writeConcernError":{"code":50_i32,"codeName":"MaxTimeMSExpired","errmsg":"injected uncertainty"}}
    }).await.unwrap();
    let request = begin(&f, &parent, QUIET);
    let result = f.store.commit_sandbox_lifecycle(request.clone()).await;
    admin
        .database("admin")
        .run_command(doc! {"configureFailPoint":"failCommand","mode":"off"})
        .await
        .unwrap();
    result.unwrap();
    assert_eq!(fence(&f).await, None);
    assert_eq!(
        f.store.get_sandbox(&parent.id).await.unwrap(),
        Some(request.sandbox)
    );
    assert!(f
        .store
        .sandbox_events(&parent.id, 0, 10)
        .await
        .unwrap()
        .is_empty());
    unchanged(&f).await;
    f.destroy().await;
}
