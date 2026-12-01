use super::*;
use layer2_core::sandbox::store::{AgentStore, SandboxStore};

pub(super) mod mongo;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn owned_preclose_challenge_refusal_seals_capture_without_dispatching_close() {
    use crate::sandbox::native_retire::RetirementOutcome;

    let fixture = mongo::SealedFixture::open("receiver_unreachable").await;
    let request = fixture.request("fixture-owner-retire");
    let before = fixture.snapshot().await;
    assert!(before.debts.is_empty());
    let seal = fixture
        .store
        .seal_retirement_with_wake(&request, |id, result| {
            assert_eq!(id, &fixture.parent.id);
            assert!(matches!(result, RetirementOutcome::Sealed(_)));
        })
        .await
        .unwrap();
    assert!(matches!(seal, RetirementOutcome::Sealed(_)));
    let committed = fixture.snapshot().await;
    assert_eq!(
        committed.hierarchy["agents"][0].get_str("status").unwrap(),
        "deleted"
    );
    assert!(committed.parent.get_bool("owner_slot_released").unwrap());
    assert_eq!(committed.debts.len(), 1);
    assert_eq!(
        fixture.store.seal_retirement(&request).await.unwrap(),
        RetirementOutcome::Replayed(seal.receipt().clone())
    );
    assert_eq!(fixture.snapshot().await, committed);
    fixture.database.drop().await.unwrap();
}
