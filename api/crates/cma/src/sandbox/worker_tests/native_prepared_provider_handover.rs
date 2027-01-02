use cma_core_store::create_rollback::terminal_receipt::PREPARED_CLAIM_CLEANUP;
use layer2_core::sandbox::SandboxStoreError;
use layer3_adapter::agent_sandbox::NativePoolMember;
use mongodb::Database;
use mongodb::bson::{Document, doc, serialize_to_document};
use mongodb::options::WriteConcern;

use crate::sandbox::worker::SandboxWorker;
use crate::sandbox::worker::fenced_timeout::{ExecError, OperationContext};
use crate::sandbox::worker_tests::lifecycle_queue_tests::retained_provider_fixture::retained_fixture_scope;
use crate::sandbox::worker_tests::native_pool_tests::Pools;
use crate::sandbox::worker_tests::native_pool_tests::prepared_finality::PreparedFinality;
use crate::sandbox::worker_tests::native_suspension_tests::FencedNativeFixture;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn prepared_provider_handover_keeps_the_original_checkpoint_after_legacy_takeover() {
    Box::pin(super::prepared_phase_r(false, true, true)).await;
}

pub(super) async fn assert_after_takeover(
    fixture: &FencedNativeFixture,
    worker: &SandboxWorker,
    pools: &Pools,
    database: &Database,
    rollback: &OperationContext,
    predecessor: &OperationContext,
    member: &NativePoolMember,
) {
    pools.prepared.set(PreparedFinality::Final);
    assert_eq!(
        fixture
            .store
            .prepared_claim_cleanup(rollback)
            .await
            .unwrap(),
        Some(None),
    );
    let requests_before_checkpoint = pools.prepared.requests().len();
    let pending = Box::pin(retained_fixture_scope(
        &fixture.store,
        rollback,
        "fixture-version",
        worker.fence_prepared_create(&fixture.store, rollback),
    ))
    .await
    .unwrap();
    assert!(
        pending.is_none(),
        "the first provider observation only establishes the checkpoint"
    );
    let checkpoint = fixture
        .store
        .prepared_claim_cleanup(rollback)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(checkpoint.members.as_slice(), std::slice::from_ref(member));
    assert_eq!(
        pools.prepared.requests().len(),
        requests_before_checkpoint + 1
    );

    let (proof, confirmed) = Box::pin(retained_fixture_scope(
        &fixture.store,
        rollback,
        "fixture-version",
        worker.fence_prepared_create(&fixture.store, rollback),
    ))
    .await
    .unwrap()
    .expect("the exact provider fence and checkpoint must be established first");
    assert_eq!(confirmed.members.as_slice(), std::slice::from_ref(member));
    assert_eq!(confirmed, checkpoint);
    assert_eq!(
        pools.prepared.requests().len(),
        requests_before_checkpoint + 2
    );
    let requests = pools.prepared.requests().len();
    let (parent, _) = fixture
        .store
        .read_rollback_create(rollback)
        .await
        .unwrap()
        .unwrap();
    let startup = fixture.store.read_rollback_startup(&parent).await.unwrap();
    let sandboxes = database.collection::<Document>("sandboxes");
    let where_parent = doc! { "_id": parent.id.as_str() };
    let agents = database.collection::<Document>("agents");
    let where_agent = doc! { "_id": startup.agent.id.as_str() };

    let capture = || {
        Box::pin(worker.capture_prepared_rollback(
            &fixture.store,
            rollback,
            proof.clone(),
            confirmed.clone(),
        ))
    };
    assert!(matches!(
        Box::pin(worker.capture_prepared_rollback(
            &fixture.store,
            predecessor,
            proof.clone(),
            confirmed.clone(),
        ))
        .await,
        Err(ExecError::MismatchedProof)
    ));

    // The selected cleanup must qualify before the startup read. Keep the
    // exact provider proof and change only its persisted checkpoint.
    let raw_agent = agents
        .find_one_and_delete(where_agent)
        .write_concern(WriteConcern::majority())
        .await
        .unwrap()
        .unwrap();
    let mut changed = confirmed.clone();
    changed.members[0].pvc_uid = Some("replacement-pvc".to_owned());
    for update in [
        doc! { "$unset": { (PREPARED_CLAIM_CLEANUP): "" } },
        doc! { "$set": { (PREPARED_CLAIM_CLEANUP): serialize_to_document(&changed).unwrap() } },
    ] {
        assert_eq!(
            sandboxes
                .update_one(where_parent.clone(), update)
                .write_concern(WriteConcern::majority())
                .await
                .unwrap()
                .modified_count,
            1,
        );
        assert!(capture().await.unwrap().is_none());
    }
    assert_eq!(
        sandboxes.update_one(where_parent, doc! {
            "$set": { (PREPARED_CLAIM_CLEANUP): serialize_to_document(&confirmed).unwrap() },
        })
            .write_concern(WriteConcern::majority()).await.unwrap().modified_count,
        1,
    );
    assert!(matches!(
        capture().await,
        Err(ExecError::Store(SandboxStoreError::Conflict))
    ));
    agents
        .insert_one(raw_agent)
        .write_concern(WriteConcern::majority())
        .await
        .unwrap();

    let (captured_proof, receipt) = capture().await.unwrap().unwrap();
    assert!(captured_proof.matches(rollback));
    assert_eq!(receipt.parent, parent);
    assert!(receipt.observed_home.is_none());
    assert!(receipt.detached_home.is_none());
    assert_eq!(receipt.claim_cleanup.as_ref(), Some(&confirmed));
    assert_eq!(
        serialize_to_document(&receipt.startup.unwrap()).unwrap(),
        serialize_to_document(&startup).unwrap(),
    );
    assert_eq!(pools.prepared.requests().len(), requests);
}
