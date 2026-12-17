use super::preclose::mongo::SealedFixture;
use super::support::open_manager;
use crate::sandbox::native_retire::RetirementOutcome;
use crate::sandbox::worker_tests::{base_retirement::retirement_snapshot, lifecycle_queue_tests};
use layer2_core::rfc3339_at;
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::store::{AgentStore, SandboxStore};
use layer2_core::sandbox::AgentStatus;
use std::time::{Duration, SystemTime};

pub(super) async fn reachable_retirement_receiver_brings_only_its_failed_close_due() {
    let fixture = SealedFixture::open("isolated_child").await;
    let unrelated = fixture
        .store
        .seed_native_retirement_fixture("sbx_b5b_isolated_sibling")
        .await;
    let sibling_parent = fixture
        .store
        .get_sandbox(&unrelated.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let mut sibling = lifecycle_queue_tests::ready_agent(&sibling_parent, SystemTime::now());
    sibling.conversation.runtime_generation = unrelated.runtime.provision_generation;
    fixture.store.create_agent(sibling.clone()).await.unwrap();
    let untouched = retirement_snapshot(&fixture.database, &sibling_parent).await;
    let receipt = fixture.seal().await;
    let committed = fixture.snapshot().await;
    let deleted = fixture
        .store
        .get_agent(&fixture.child.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(deleted.status, AgentStatus::Deleted);
    assert_eq!(deleted.revision, fixture.child.revision + 1);
    assert_eq!(deleted.ready_at, fixture.child.ready_at);
    let accepted_at =
        SystemTime::UNIX_EPOCH + Duration::from_millis(receipt.accepted_at_ms.try_into().unwrap());
    assert_eq!(deleted.work.ready_at, rfc3339_at(accepted_at));
    assert!(deleted.work.lease.is_none());
    // The parent seal fences the child with its own retirement operation.
    assert!(deleted.operation_lease().is_none_or(|lease| {
        lease.op_kind == MajorOpKind::RetireSandbox && lease.op_id == receipt.op_id
    }));
    let still_active = fixture.store.get_agent(&sibling.id).await.unwrap().unwrap();
    assert_eq!(still_active.revision, sibling.revision);
    assert_eq!(still_active.ready_at, sibling.ready_at);
    assert_eq!(still_active.work.ready_at, sibling.work.ready_at);
    let neighbor = retirement_snapshot(&fixture.database, &sibling_parent).await;
    assert_eq!(neighbor.quota, committed.quota);
    assert_eq!(neighbor.parent, untouched.parent);
    assert_eq!(neighbor.hierarchy, untouched.hierarchy);
    assert_eq!(neighbor.debts, untouched.debts);
    assert_eq!(
        fixture
            .store
            .seal_retirement(&fixture.request("fixture-retry"))
            .await
            .unwrap(),
        RetirementOutcome::Replayed(receipt)
    );
    assert_eq!(fixture.snapshot().await, committed);
    fixture.database.drop().await.unwrap();
}

pub(super) async fn alternating_ownership_challenges_keep_retirement_on_graceful_close() {
    let fixture = SealedFixture::open("owner_transition").await;
    let relay = "http://127.0.0.1:1";
    let (store, current) =
        open_manager(&fixture.database, "fixture-first-owner", relay.into()).await;
    let (peer, successor) =
        open_manager(&fixture.database, "fixture-second-owner", relay.into()).await;
    let authority = current
        .coordinator
        .acquire(&fixture.child.id)
        .await
        .unwrap()
        .unwrap();
    let RetirementOutcome::Sealed(receipt) = store
        .seal_retirement(&fixture.request("fixture-first-owner"))
        .await
        .unwrap()
    else {
        panic!("first Manager must admit retirement");
    };
    let committed = fixture.snapshot().await;
    authority.revoke();
    current.drain().await.unwrap();
    assert_eq!(
        peer.seal_retirement(&fixture.request("fixture-second-owner"))
            .await
            .unwrap(),
        RetirementOutcome::Replayed(receipt)
    );
    assert_eq!(fixture.snapshot().await, committed);
    successor.drain().await.unwrap();
    fixture.database.drop().await.unwrap();
}
