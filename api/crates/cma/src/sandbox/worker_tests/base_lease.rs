use super::harness::fenced_mongo::{Fixture, LeaseTiming::ActiveBudget};
use crate::sandbox::worker::fenced_timeout::Confirmed;
use crate::store::transaction_terminal::GuardedTerminal as _;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use mongodb::bson::{self, doc};

pub(super) async fn assert_stale_mint_worker_is_fenced_after_lease_takeover() {
    use crate::store::outbox_debts::{
        DebtResource, DebtWriter, DispatchReservation, Origin, PreparedMintIdentity,
    };
    use layer2_core::SubjectId;

    let fixture = Fixture::open("CHRONO_TEST_MONGODB_URI", ActiveBudget).await;
    let mut ctx = fixture.ctx.clone();
    ctx.lease = ActiveOpLease::successor(
        None,
        "fixture-create-mint".into(),
        MajorOpKind::ProvisionSandbox,
        "fixture-owner-a".into(),
        fixture.now_ms,
    )
    .unwrap();
    let owner = SubjectId::new("fixture-owner");
    let filter = doc! { "_id": ctx.resource_id() };
    fixture
        .rows
        .update_one(
            filter.clone(),
            doc! { "$set": {
                "owner": owner.as_str(),
                "status": "provisioning",
                "op_lease": bson::serialize_to_document(&ctx.lease).unwrap(),
            }},
        )
        .await
        .unwrap();
    let origin = Origin {
        resource: DebtResource::Sandbox(ctx.sandbox_id.clone()),
        sandbox_id: ctx.sandbox_id.clone(),
        owner_id: owner.clone(),
        op_id: ctx.lease.op_id.clone(),
        op_fence: ctx.lease.originating_fence(),
        write_fence: ctx.lease.op_fence,
    };
    let mut tx = fixture.client.start_session().await.unwrap();
    tx.start_transaction().await.unwrap();
    let key = ctx.keys().credential_issuance_key();
    let guard = fixture
        .store
        .outbox_debts()
        .put_guard(&mut tx, &origin, &key, fixture.now_ms)
        .await
        .unwrap();
    tx.commit_guarded().await.unwrap();
    let phases = fixture.store.sandbox_phases("provisioning");
    let prepared = PreparedMintIdentity {
        provider_identity: "fixture-issuer".into(),
        request_digest: "a".repeat(64),
    };
    assert_eq!(
        phases
            .reserve_create_mint(&ctx, &owner, &prepared)
            .await
            .unwrap(),
        Confirmed::Applied(DispatchReservation::Reserved),
    );
    assert_eq!(
        phases
            .reserve_create_mint(&ctx, &owner, &prepared)
            .await
            .unwrap(),
        Confirmed::Applied(DispatchReservation::Existing),
    );

    // Expire the first claim while preserving the admitted hard deadline.
    ctx.lease.lease_until_ms = fixture.now_ms;
    fixture
        .rows
        .update_one(
            filter,
            doc! { "$set": { "op_lease.lease_until_ms": fixture.now_ms } },
        )
        .await
        .unwrap();
    let Confirmed::Applied(successor) = phases
        .claim_expired_operation(&ctx, "fixture-owner-b", 2)
        .await
        .unwrap()
    else {
        panic!("expected a successor mint custodian");
    };
    assert_eq!(successor.keys().credential_issuance_key(), key);
    assert_eq!(
        phases
            .reserve_create_mint(&ctx, &owner, &prepared)
            .await
            .unwrap(),
        Confirmed::StaleFence,
    );
    assert_eq!(
        phases
            .reserve_create_mint(&successor, &owner, &prepared)
            .await
            .unwrap(),
        Confirmed::Applied(DispatchReservation::Existing),
    );
    let debts = fixture
        .client
        .database(&fixture.rows.namespace().db)
        .collection::<bson::Document>("outbox_debts");
    let row = debts
        .find_one(doc! { "_id": &guard.debt_key })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        row.get_document("payload")
            .unwrap()
            .get_str("mint_op_id")
            .unwrap(),
        key.as_str()
    );
    assert_eq!(
        debts
            .count_documents(doc! { "sandbox_id": ctx.resource_id() })
            .await
            .unwrap(),
        1
    );
    fixture.drop_database().await;
}
