use super::SealedFixture;
use crate::sandbox::native_retire::{RetireTarget, RetirementOutcome, RetirementPublication};
use layer2_core::sandbox::store::SandboxStore;
use layer2_core::sandbox::SandboxStatus;
use mongodb::bson::DateTime;
use std::time::Duration;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn reachable_receiver_advances_persisted_close_without_releasing_quota() {
    let fixture = SealedFixture::open("immediate_release").await;
    let before = fixture.snapshot().await;
    let receipt = fixture.seal().await;
    let committed = fixture.snapshot().await;
    assert_eq!(
        committed.quota.as_ref().unwrap().get_i64("fence").unwrap(),
        before
            .quota
            .as_ref()
            .map_or(0, |row| row.get_i64("fence").unwrap())
            + 1,
    );
    assert!(committed.parent.get_bool("owner_slot_released").unwrap());
    let child = &committed.hierarchy["agents"][0];
    assert_eq!(child.get_str("status").unwrap(), "deleted");
    assert_eq!(
        child.get_i64("revision").unwrap(),
        i64::try_from(fixture.child.revision + 1).unwrap()
    );
    assert!(!child.get_bool("work_pending").unwrap());
    let retained = fixture
        .store
        .get_sandbox(&fixture.parent.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retained.status, SandboxStatus::Retiring);
    assert_eq!(retained.runtime, fixture.parent.runtime);
    let target = RetireTarget {
        sandbox_id: &receipt.sandbox_id,
        owner: &receipt.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    assert_eq!(
        fixture
            .store
            .publish_retirement(
                &target,
                DateTime::now().timestamp_millis(),
                Duration::from_secs(60)
            )
            .await
            .unwrap(),
        RetirementPublication::Pending
    );
    assert_eq!(
        fixture
            .store
            .seal_retirement(&fixture.request("fixture-peer"))
            .await
            .unwrap(),
        RetirementOutcome::Replayed(receipt)
    );
    assert_eq!(fixture.snapshot().await, committed);
    fixture.database.drop().await.unwrap();
}
