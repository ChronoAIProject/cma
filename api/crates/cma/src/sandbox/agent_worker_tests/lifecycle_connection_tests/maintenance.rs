use super::*;
use crate::sandbox::agent_worker_tests::cleanup_scheduling_tests::ScopedDeleteFixture;
use crate::sandbox::agent_worker_tests::connection_recovery_cases::RetainedConnectionFixture;
use crate::store::MongoSandboxStore;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn maintenance_throttling_keeps_connection_loss_recovery_immediate() {
    let scope = ScopedDeleteFixture::new().await;
    let fixture = RetainedConnectionFixture::with_managed_documents(scope, true);
    let harness = &fixture.scope.harness;
    let ready = fixture.ready("maintenance-reconnect").await;
    let fence = fixture.settled_fence(&ready.id).await;
    let target = Harness::<MongoSandboxStore>::target(&ready);
    assert_eq!(fixture.reconcile().await.unwrap(), 1);
    assert_eq!(fixture.reconcile().await.unwrap(), 0);
    assert_eq!(fixture.reconcile().await.unwrap(), 0);
    assert_eq!(harness.stored(&ready.id).await, ready);
    let current = harness.registry.published_attachment(&target).unwrap();
    harness.registry.connection_ended(current.identity()).await;
    assert!(harness.registry.resolve(&target).is_none());
    assert_eq!(fixture.reconcile().await.unwrap(), 1);
    assert!(harness.registry.resolve(&target).is_some());
    assert_eq!(harness.stored(&ready.id).await, ready);
    assert_eq!(fixture.settled_fence(&ready.id).await, fence);
    fixture.scope.database.drop().await.unwrap();
}
