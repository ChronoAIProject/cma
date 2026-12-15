use super::*;

#[tokio::test]
#[ignore = "requires a disposable Mongo replica set"]
async fn crash_replay_before_and_after_pause_admission_keeps_one_operation() {
    let (client, name, store) = database().await;
    store.install_sandbox_admission_routing_fixture().unwrap();
    let (active, _) = active_pause_fixture(&store, "finance_restart").await;
    let restriction = observation(&active, 1, 10_000, true);
    let operation = restriction.delivery_key().unwrap().to_string();
    let held = store
        .apply_financial_hold(restriction.clone(), 1_000)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(held.revision, active.revision + 1);
    assert!(held.in_flight_operation().is_none());
    drop(store);
    let before_admission = MongoSandboxStore::open(&client, &name).await.unwrap();
    before_admission
        .install_sandbox_admission_routing_fixture()
        .unwrap();
    let reopened_hold = before_admission
        .apply_financial_hold(restriction.clone(), 2_000)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reopened_hold, held);
    let peer = MongoSandboxStore::open(&client, &name).await.unwrap();
    peer.install_sandbox_admission_routing_fixture().unwrap();
    // Both replicas carry the same pre-admission revision into the durable
    // transaction, whichever reaches Mongo first.
    let (local, remote) = tokio::join!(
        before_admission.reconcile_financial_lifecycle(&reopened_hold),
        peer.reconcile_financial_lifecycle(&reopened_hold),
    );
    let accepted = HoldResult::Accepted {
        operation_id: operation.clone(),
    };
    assert!(
        (local == accepted && remote == HoldResult::Retryable)
            || (remote == accepted && local == HoldResult::Retryable),
        "unexpected competing outcomes: local={local:?}, remote={remote:?}"
    );
    let admitted = before_admission
        .get_sandbox(&active.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(admitted.revision, held.revision + 1);
    assert_eq!(admitted.in_flight_operation().unwrap().op_id, operation);
    drop(before_admission);
    drop(peer);

    let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
    let replay = reopened
        .apply_financial_hold(restriction, 3_000)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(replay, admitted);
    assert_eq!(
        reopened.reconcile_financial_lifecycle(&replay).await,
        HoldResult::AlreadyApplied
    );
    assert_eq!(
        reopened.get_sandbox(&active.id).await.unwrap().unwrap(),
        admitted
    );
    let events = reopened.sandbox_events(&active.id, 0, 100).await.unwrap();
    assert_eq!(
        events
            .iter()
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
