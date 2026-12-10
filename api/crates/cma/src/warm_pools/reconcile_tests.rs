use super::resize::{Planner, PoolBackend, Targets};
use super::*;
use layer1_public::rest::admin::warm_pools::{ReconcileWarmPoolBody, WarmPoolFailure};
use layer3_adapter::codex::{CodexAdapter, CodexSandboxSpec};
use mongodb::bson::DateTime;

fn operator() -> Caller {
    Caller::new(
        layer2_core::SubjectId("operator".into()),
        layer2_core::Authorization::new([Capability::ConfigurePlatform]),
    )
}

fn warm_pools_with(rows: Vec<PoolTarget>) -> (Arc<Targets>, Arc<NativeWarmPools>) {
    let store = Arc::new(Targets::default());
    *store.rows.lock().unwrap() = rows;
    let adapter =
        CodexAdapter::with_backend(PoolBackend(Planner::default()), CodexSandboxSpec::default());
    let pools = NativeWarmPools::new(
        store.clone(),
        Arc::new(adapter),
        "registry.example/runtime@sha256:current".into(),
        Some(target().plan.spec.home),
        layer3_adapter::SandboxCapacity {
            cpu_millis: 1000,
            memory_mib: 1024,
        },
        2,
        Some(("registry.example/desktop@sha256:current".into(), 1)),
    );
    (store, pools)
}

#[tokio::test]
async fn reconcile_rejects_unauthorized_invalid_missing_and_held_lanes() {
    let mut standard = target();
    standard.id = "wp_standard".into();
    standard.lease = None;
    standard.lease_until = DateTime::from_millis(0);

    let mut desktop = target();
    desktop.id = "wp_desktop".into();
    desktop.machine = true;
    desktop.document_schema_version = 2;
    desktop.lease = None;
    desktop.lease_until = DateTime::from_millis(0);

    let (_store, pools) = warm_pools_with(vec![standard.clone(), desktop.clone()]);
    let unauthorized = Caller::new(
        layer2_core::SubjectId("viewer".into()),
        layer2_core::Authorization::new([Capability::ReadRuntimeInventory]),
    );
    assert_eq!(
        pools
            .reconcile(
                &unauthorized,
                &standard.id,
                ReconcileWarmPoolBody {
                    expected_revision: 1
                }
            )
            .await
            .unwrap_err(),
        WarmPoolError::Forbidden
    );

    let op = operator();
    for bad in [0, i64::MAX as u64, u64::MAX] {
        assert_eq!(
            pools
                .reconcile(
                    &op,
                    &standard.id,
                    ReconcileWarmPoolBody {
                        expected_revision: bad
                    }
                )
                .await
                .unwrap_err(),
            WarmPoolError::Invalid
        );
    }

    assert_eq!(
        pools
            .reconcile(
                &op,
                "wp_missing",
                ReconcileWarmPoolBody {
                    expected_revision: 1
                }
            )
            .await
            .unwrap_err(),
        WarmPoolError::NotFound
    );

    pools.hold_default_lane("registry.example/runtime@sha256:current", false);
    assert_eq!(
        pools
            .reconcile(
                &op,
                &standard.id,
                ReconcileWarmPoolBody {
                    expected_revision: 1
                }
            )
            .await
            .unwrap_err(),
        WarmPoolError::Conflict
    );
    // An unheld desktop lane still accepts reconcile requests while standard is held.
    let ok = pools
        .reconcile(
            &op,
            &desktop.id,
            ReconcileWarmPoolBody {
                expected_revision: 1,
            },
        )
        .await
        .unwrap();
    assert_eq!(ok.id, desktop.id);
    assert_eq!(ok.revision, 1);

    pools.hold_default_lane("registry.example/desktop@sha256:current", true);
    assert_eq!(
        pools
            .reconcile(
                &op,
                &desktop.id,
                ReconcileWarmPoolBody {
                    expected_revision: 1
                }
            )
            .await
            .unwrap_err(),
        WarmPoolError::Conflict
    );
}

#[tokio::test]
async fn reconcile_queues_retry_preserving_revision_fencing_and_rejecting_conflicts() {
    let future = DateTime::from_millis(DateTime::now().timestamp_millis() + 300_000);
    let observed_at = 1_700_000_000_000_i64;
    let resize_fence = OperatorResize {
        revision: 3,
        pool_uid: "pool-uid-1".into(),
        template_uid: "tpl-uid-1".into(),
    };

    let mut active = target();
    active.id = "wp_active".into();
    active.revision = 3;
    active.applied_revision = 2;
    active.target_replicas = 4;
    active.lease = None;
    active.lease_until = DateTime::from_millis(0);
    active.reconcile_after = future;
    active.operator_resize = Some(resize_fence.clone());
    active.error = Some("Provider unavailable".into());
    active.reconciliation_failure = Some(WarmPoolFailure {
        phase: "reconciliation".into(),
        reason: "unavailable".into(),
        subreason: None,
        observed_at_ms: observed_at,
        retry_after_ms: future.timestamp_millis(),
    });

    let mut retiring = target();
    retiring.id = "wp_retiring".into();
    retiring.revision = 5;
    retiring.applied_revision = 5;
    retiring.retiring = true;
    retiring.target_replicas = 0;
    retiring.lease = None;
    retiring.lease_until = DateTime::from_millis(0);
    retiring.reconcile_after = future;

    let mut leased = target();
    leased.id = "wp_leased".into();
    leased.lease = Some("worker-1".into());
    leased.lease_until = future;

    let mut retired = target();
    retired.id = "wp_retired".into();
    retired.retiring = true;
    retired.retired = true;
    retired.target_replicas = 0;
    retired.lease = None;
    retired.lease_until = DateTime::from_millis(0);

    let (store, pools) = warm_pools_with(vec![active, retiring, leased, retired]);
    let op = operator();

    let before_ms = DateTime::now().timestamp_millis();
    let view = pools
        .reconcile(
            &op,
            "wp_active",
            ReconcileWarmPoolBody {
                expected_revision: 3,
            },
        )
        .await
        .unwrap();
    let after_ms = DateTime::now().timestamp_millis();

    assert_eq!(view.id, "wp_active");
    assert_eq!(view.revision, 3);
    assert_eq!(view.target_replicas, 4);
    assert_eq!(view.error.as_deref(), Some("Provider unavailable"));
    let failure = view.reconciliation_failure.expect("failure retained");
    assert_eq!(failure.phase, "reconciliation");
    assert_eq!(failure.reason, "unavailable");
    assert_eq!(failure.observed_at_ms, observed_at);
    assert!((before_ms..=after_ms).contains(&failure.retry_after_ms));

    let stored = store.find("wp_active").await.unwrap().unwrap();
    assert_eq!(stored.revision, 3);
    assert_eq!(stored.applied_revision, 2);
    assert_eq!(stored.operator_resize, Some(resize_fence));
    assert_eq!(stored.reconcile_after, DateTime::from_millis(0));

    let retiring_view = pools
        .reconcile(
            &op,
            "wp_retiring",
            ReconcileWarmPoolBody {
                expected_revision: 5,
            },
        )
        .await
        .unwrap();
    assert_eq!(retiring_view.revision, 5);
    let stored_retiring = store.find("wp_retiring").await.unwrap().unwrap();
    assert!(stored_retiring.retiring);
    assert_eq!(stored_retiring.applied_revision, 5);
    assert_eq!(stored_retiring.reconcile_after, DateTime::from_millis(0));

    for (id, expected_revision) in [("wp_active", 2), ("wp_leased", 1), ("wp_retired", 1)] {
        assert_eq!(
            pools
                .reconcile(&op, id, ReconcileWarmPoolBody { expected_revision })
                .await
                .unwrap_err(),
            WarmPoolError::Conflict,
            "{id} must conflict"
        );
    }
}
