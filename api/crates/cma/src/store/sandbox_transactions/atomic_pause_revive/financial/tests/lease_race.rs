use super::*;

#[tokio::test]
#[ignore = "requires a disposable Mongo replica set"]
async fn renewed_lease_fences_an_older_timer_across_store_reopen() {
    let (client, name, store) = database().await;
    store.install_sandbox_admission_routing_fixture().unwrap();
    let (active, _) = active_pause_fixture(&store, "finance_lease_race").await;
    let first = store
        .apply_financial_hold(observation(&active, 8, 10_000, false), 1_000)
        .await
        .unwrap()
        .unwrap();
    let first_lease = first.lifecycle.financial_hold.as_ref().unwrap();
    let first_timer = first_lease.intent().expired_lease(10_000).unwrap();
    let delayed_expiry = first_lease
        .rebase_expiry(&first, &first_timer, 10_000)
        .unwrap();

    // The timer already read the old lease when a fresh decision won the CAS.
    let renewed = store
        .apply_financial_hold(observation(&first, 8, 20_000, false), 9_999)
        .await
        .unwrap()
        .unwrap();
    let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
    reopened
        .install_sandbox_admission_routing_fixture()
        .unwrap();
    assert_eq!(
        reopened
            .apply_financial_hold(delayed_expiry, 10_000)
            .await
            .unwrap(),
        Err(HoldResult::Superseded)
    );
    let persisted = reopened.get_sandbox(&active.id).await.unwrap().unwrap();
    assert_eq!(persisted, renewed);
    assert_eq!(persisted.status, SandboxStatus::Active);
    assert_eq!(persisted.lifecycle.home, active.lifecycle.home);

    let current_lease = persisted.lifecycle.financial_hold.as_ref().unwrap();
    let current_timer = current_lease.intent().expired_lease(20_000).unwrap();
    let expiry = current_lease
        .rebase_expiry(&persisted, &current_timer, 20_000)
        .unwrap();
    let operation_id = expiry.delivery_key().unwrap().to_string();
    assert_ne!(first_timer.delivery_key(), expiry.delivery_key());
    let restricted = reopened
        .apply_financial_hold(expiry.clone(), 20_000)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        reopened.reconcile_financial_lifecycle(&restricted).await,
        HoldResult::Accepted {
            operation_id: operation_id.clone()
        }
    );

    let replay = store
        .apply_financial_hold(expiry, 20_001)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(replay.status, SandboxStatus::Pausing);
    assert_eq!(replay.in_flight_operation().unwrap().op_id, operation_id);
    assert_eq!(replay.lifecycle.home, active.lifecycle.home);
    assert_eq!(
        store.reconcile_financial_lifecycle(&replay).await,
        HoldResult::AlreadyApplied
    );
    assert_eq!(
        store.get_sandbox(&active.id).await.unwrap().unwrap(),
        replay
    );
    assert_eq!(
        store
            .sandbox_events(&active.id, 0, 100)
            .await
            .unwrap()
            .into_iter()
            .filter(|event| matches!(
                event.kind,
                layer2_core::sandbox::SandboxEventKind::StatusChanged {
                    to: SandboxStatus::Pausing,
                    ..
                }
            ))
            .count(),
        1
    );
    client.database(&name).drop().await.unwrap();
}
