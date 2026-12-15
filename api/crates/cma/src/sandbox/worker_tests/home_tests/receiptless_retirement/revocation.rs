use super::*;
use crate::agent_manager::shard_router::DispatchRouting;
use crate::outbox::worker::OutboxDependencies;

pub(super) async fn settle_retirement(
    fixture: &ColdHomeFixture,
    store: &MongoSandboxStore,
    target: &RetireTarget<'_>,
) {
    let writer = store.outbox_debts();
    let now = writer.server_time_ms().await.unwrap();
    let due = writer
        .due_in(&[sandbox_shard_id(target.sandbox_id.as_str())], now, 32)
        .await
        .unwrap();
    let mut revocations = due.into_iter().filter(|debt| {
        debt.sandbox_id == target.sandbox_id.as_str()
            && debt.kind == CompensationDebtKind::CredentialRevoke
            && debt.origin_fence == Some(target.write_fence)
    });
    let debt = revocations
        .next()
        .expect("the seal must retain a revocation");
    assert!(revocations.next().is_none());
    assert!(fixture.provider.revoked().is_empty());

    let outbox = OutboxDependencies {
        store: writer.clone(),
        routing: DispatchRouting::fixture(),
        wake: Arc::new(Notify::new()),
        retirement_wake: store.sandbox_admitted.clone(),
        activity: crate::worker_supervision::Workers::new().get("outbox"),
        credentials: Some(fixture.provider.controller.outbox_fixture_effects()),
        channels: None,
        home_release: HomeRelease::new(
            fixture.adapter.clone(),
            Arc::new(StoredHomeAuthority::new(writer)),
        ),
        pool_claim_cleanup: None,
    };
    outbox.attempt_discovered(&debt).await.unwrap();
    let row = fixture
        .database
        .collection::<Document>(cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS)
        .find_one(doc! {"_id": &debt.debt_key})
        .projection(doc! {"status": 1, "last_error": 1})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        row.get_str("status").unwrap(),
        OutboxStatus::Settled.as_str(),
        "revocation outbox status: {:?}",
        row.get_str("last_error").ok(),
    );
    assert_eq!(fixture.provider.revoked().len(), 1);
}
