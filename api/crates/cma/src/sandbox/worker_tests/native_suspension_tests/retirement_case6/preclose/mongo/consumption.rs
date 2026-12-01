use super::{SandboxStoreError, SealedFixture};
use crate::sandbox::native_retire::{RetireRequest, RetirementOutcome};
use crate::sandbox::worker_tests::native_suspension_tests::retirement_tests::assert_seal_rollback;
use layer2_core::sandbox::store::AgentStore;
use layer2_core::SubjectId;
use mongodb::bson::{doc, Document};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_capture_consumption_requires_current_parent_and_participants() {
    let fixture = SealedFixture::open("qualify").await;
    let request = fixture.request("fixture-retiring-manager");
    let foreign = SubjectId::new("fixture-foreign-owner");
    let original = fixture.snapshot().await;
    assert_eq!(
        fixture
            .store
            .seal_retirement(&RetireRequest {
                owner: &foreign,
                ..request
            })
            .await
            .unwrap_err(),
        SandboxStoreError::NotFound,
    );
    assert_eq!(fixture.snapshot().await, original);

    let agents = fixture.database.collection::<Document>("agents");
    let filter = doc! { "_id": fixture.child.id.as_str() };
    let child = agents.find_one(filter.clone()).await.unwrap().unwrap();
    agents
        .update_one(
            filter.clone(),
            doc! {
                "$set": { "owner": foreign.as_str(), "record.owner": foreign.as_str() }
            },
        )
        .await
        .unwrap();
    let drifted = fixture.snapshot().await;
    assert!(fixture.store.seal_retirement(&request).await.is_err());
    assert_eq!(fixture.snapshot().await, drifted);
    agents.replace_one(filter, child).await.unwrap();
    assert_seal_rollback(&fixture.database, &fixture.store, &fixture.parent, &request).await;
    assert_eq!(fixture.snapshot().await, original);

    let receipt = fixture.seal().await;
    let committed = fixture.snapshot().await;
    assert_eq!(
        committed.hierarchy["agents"][0].get_str("status").unwrap(),
        "deleted"
    );
    let mut late_child = fixture.child.clone();
    late_child.id = layer2_core::AgentId::generate();
    late_child.worktree_id = layer2_core::WorktreeId::generate();
    assert_eq!(
        fixture.store.create_agent(late_child).await.unwrap_err(),
        SandboxStoreError::Conflict
    );
    assert_eq!(
        fixture.store.seal_retirement(&request).await.unwrap(),
        RetirementOutcome::Replayed(receipt)
    );
    assert_eq!(fixture.snapshot().await, committed);
    fixture.database.drop().await.unwrap();
}
