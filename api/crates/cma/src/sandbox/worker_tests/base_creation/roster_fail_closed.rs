//! A Create whose Workspace pins Agents never publishes Active without them:
//! an unresolvable pin or a refused slot fails the Create closed.
use super::super::native_pool_tests::NATIVE_POOL_FIXTURE_IMAGE;
use super::super::native_suspension_tests::FencedNativeFixture;
use super::*;
use layer2_core::sandbox::store::{AgentStore, PageRequest, WorkspaceStore};
use layer2_core::sandbox::WorkspaceStatus;
use layer2_core::DEFAULT_AGENT_PROFILE_ID;
use mongodb::bson::{doc, Document};
use std::time::{Duration, SystemTime};

/// Run the admitted Create until it fails or the bound runs out. No observed
/// state may be Active, and nothing may publish the pinned slot empty.
async fn run_withholding_active(fixture: &FencedNativeFixture, id: &SandboxId) -> Sandbox {
    let worker = fixture.worker(NATIVE_POOL_FIXTURE_IMAGE);
    let deadline = SystemTime::now() + Duration::from_secs(15);
    loop {
        let current = fixture.stored(id).await;
        assert_ne!(
            current.status,
            SandboxStatus::Active,
            "Create published Active without its pinned roster"
        );
        if current.status == SandboxStatus::Failed || SystemTime::now() >= deadline {
            return current;
        }
        // A refused publication is an error the executor retries or rolls
        // back; the bound, not the first error, ends this observation.
        let _ = worker.run_one(id, SystemTime::now()).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn assert_no_published_roster(fixture: &FencedNativeFixture, sandbox: &Sandbox) {
    let agents = fixture
        .store
        .list_agents(&sandbox.owner, &PageRequest::default())
        .await
        .unwrap()
        .items;
    assert!(
        agents.iter().all(|agent| agent.sandbox_id != sandbox.id),
        "{agents:?}"
    );
    let workspaces = fixture
        .store
        .list_workspaces(&sandbox.id, &PageRequest::default())
        .await
        .unwrap()
        .items;
    assert!(
        workspaces
            .iter()
            .all(|workspace| workspace.status != WorkspaceStatus::Ready),
        "{workspaces:?}"
    );
}

async fn break_default_revision(fixture: &FencedNativeFixture, missing: bool) {
    let revisions = fixture
        .database()
        .collection::<Document>("agent_profile_revisions");
    let filter = doc! {"profile_id": DEFAULT_AGENT_PROFILE_ID};
    if missing {
        let deleted = revisions.delete_many(filter).await.unwrap();
        assert!(deleted.deleted_count > 0);
    } else {
        let changed = revisions
            .update_many(filter, doc! {"$set": {"digest": "0".repeat(64)}})
            .await
            .unwrap();
        assert!(changed.modified_count > 0);
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn an_unresolvable_pinned_revision_fails_the_create_closed() {
    for missing in [true, false] {
        let fixture = FencedNativeFixture::new_managed(Vec::new()).await;
        let created = fixture.create_with_default_profile_agent().await;
        break_default_revision(&fixture, missing).await;

        let settled = run_withholding_active(&fixture, &created.id).await;
        // Refused before allocation: no runtime, no Bootstrap, no empty slot.
        assert_eq!(settled.status, SandboxStatus::Failed, "missing={missing}");
        assert!(fixture
            .runtime_observations()
            .bootstrap_requests()
            .is_empty());
        assert_no_published_roster(&fixture, &settled).await;
        fixture.finish().await;
    }
}

/// Hold the slot's creation key under a different admission identity, as a
/// changed pin would, so Phase C's roster admission is refused.
async fn conflict_pinned_slot(fixture: &FencedNativeFixture, created: &Sandbox) {
    let database = fixture.database();
    let row = database
        .collection::<Document>("sandboxes")
        .find_one(doc! {"_id": created.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let workspace = row
        .get_document("op_create_workspace")
        .unwrap()
        .get_str("id")
        .unwrap()
        .to_owned();
    let creation_key = format!("workspace-profile:{workspace}:0");
    let binding =
        layer2_core::profiles::content_digest(&(created.owner.as_str(), creation_key.as_str()))
            .unwrap();
    database
        .collection::<Document>("agent_reuse_bindings")
        .insert_one(doc! {
            "_id": binding,
            "document_schema_version": 1_i64,
            "owner": created.owner.as_str(),
            "creation_key": creation_key,
            "fingerprint": "0".repeat(64),
        })
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn a_refused_roster_aborts_every_publication_attempt() {
    let fixture = FencedNativeFixture::new_managed(Vec::new()).await;
    let created = fixture.create_with_default_profile_agent().await;
    conflict_pinned_slot(&fixture, &created).await;

    // Every Phase C attempt, the last included, is refused and aborted.
    let settled = run_withholding_active(&fixture, &created.id).await;
    assert!(
        !fixture
            .runtime_observations()
            .bootstrap_requests()
            .is_empty(),
        "Phase C was never reached"
    );
    assert_no_published_roster(&fixture, &settled).await;
    fixture.finish().await;
}
