//! `PoolOp 4`: operator writes through the three-state idempotency ledger.
use layer1_public::rest::admin::warm_pools::{
    AdminWriteError, AdminWriteStatus, ConfigureWarmPoolBody, ResizeWarmPoolBody,
    WarmPoolAdministration, WarmPoolError,
};
use layer2_core::warm_pool::{PoolOpKind, WarmPoolLane, WarmPoolMode, WarmPoolStatus};

use super::super::admin_service::lifecycle_refusal;
use super::super::ports::PoolStore;
use super::super::reconciler::PoolStep;
use super::fakes::{target, Harness, Wake, MEMBER};
use super::{operator, NOW};

#[tokio::test]
async fn a_keyed_create_is_accepted_replayed_settled_and_refused_when_reused() {
    let harness = Harness::new();
    harness.store.seed_lane_releases(NOW).await.unwrap();
    harness.source.release(WarmPoolLane::Agent, 1, 2);
    let admin = harness.admin();
    let body = ConfigureWarmPoolBody {
        prepared_slots: None,
        runtime: Default::default(),
        cpu_millis: 2_000,
        memory_mib: 4_096,
        target_replicas: 3,
    };

    let fresh = admin
        .configure_outcome(&operator(), "create-1", body.clone())
        .await
        .unwrap();
    assert_eq!(fresh.status, AdminWriteStatus::Accepted202);
    let pool_id = fresh.pool.id.clone();
    assert_eq!(fresh.pool.target_replicas, 3);
    assert_eq!(fresh.pool.status, "pending");
    assert!(!fresh.pool.machine);
    assert_eq!(
        harness.wake.take(),
        [
            Wake::Pool(pool_id.clone()),
            Wake::Lane(WarmPoolLane::Agent),
            Wake::Prepared(WarmPoolLane::Agent)
        ]
    );
    let record = harness.store.target(&pool_id);
    assert_eq!(record.target.mode, WarmPoolMode::LaneDefault);
    // Admin admission does not install a foreign HTTP-pod op_lease; the shard
    // owner acquires the lease immediately without a 5s busy stall.
    assert_eq!(record.target.op_lease, None);
    assert!(record.reconcile_requested);

    let in_flight = admin
        .configure_outcome(&operator(), "create-1", body.clone())
        .await
        .unwrap();
    assert_eq!(in_flight.status, AdminWriteStatus::Accepted202);
    assert_eq!(harness.store.target(&pool_id).target.op_lease, None);

    // A different shard-owning member reconciles immediately at NOW (no Busy wait).
    let record = harness.store.target(&pool_id);
    let step = harness
        .reconciler()
        .reconcile(
            &record,
            &[harness.store.lane(WarmPoolLane::Agent)],
            "other-shard-owner",
            NOW,
        )
        .await
        .unwrap();
    assert_eq!(step, PoolStep::Converged);
    assert!(!harness.store.target(&pool_id).reconcile_requested);
    let settled = admin
        .configure_outcome(&operator(), "create-1", body.clone())
        .await
        .unwrap();
    assert_eq!(settled.status, AdminWriteStatus::Ok200);
    assert_eq!(settled.pool.id, pool_id);

    let explicit_zero = ConfigureWarmPoolBody {
        prepared_slots: Some(0),
        ..body.clone()
    };
    let reused = admin
        .configure_outcome(&operator(), "create-1", explicit_zero)
        .await
        .unwrap_err();
    assert_eq!(
        reused,
        AdminWriteError::IdempotencyKeyReused,
        "an explicit zero must have its own Configure fingerprint"
    );
    let out_of_range = ConfigureWarmPoolBody {
        prepared_slots: Some(3),
        ..body.clone()
    };
    assert_eq!(
        admin
            .configure_outcome(&operator(), "oversize", out_of_range)
            .await
            .unwrap_err(),
        AdminWriteError::Pool(WarmPoolError::Invalid)
    );

    let changed = ConfigureWarmPoolBody {
        target_replicas: 4,
        ..body
    };
    let reused = admin
        .configure_outcome(&operator(), "create-1", changed)
        .await
        .unwrap_err();
    assert_eq!(reused, AdminWriteError::IdempotencyKeyReused);
}

#[tokio::test]
async fn resizes_conflict_while_draining_and_are_gone_once_removing_or_retired() {
    for (status, expected) in [
        (
            WarmPoolStatus::Draining,
            AdminWriteError::Pool(WarmPoolError::Conflict),
        ),
        (WarmPoolStatus::Removing, AdminWriteError::Gone),
        (WarmPoolStatus::Retired, AdminWriteError::Gone),
    ] {
        let harness = Harness::new();
        let record = target(
            WarmPoolLane::Agent,
            WarmPoolMode::OperatorCustom,
            status,
            1,
            0,
        );
        let pool_id = record.target.pool_id.clone();
        harness.store.insert(record);
        let body = ResizeWarmPoolBody {
            expected_revision: 1,
            target_replicas: 2,
        };
        let refused = harness
            .admin()
            .resize_outcome(&operator(), Some("resize-1"), &pool_id, body)
            .await
            .unwrap_err();
        assert_eq!(refused, expected, "{status}");
        assert_eq!(
            lifecycle_refusal(status, WarmPoolMode::OperatorCustom, 2),
            expected
        );
    }
}

#[tokio::test]
async fn a_stale_resize_revision_conflicts_and_an_unknown_pool_is_not_found() {
    let harness = Harness::new();
    let record = target(
        WarmPoolLane::Agent,
        WarmPoolMode::OperatorCustom,
        WarmPoolStatus::Active,
        1,
        2,
    );
    let pool_id = record.target.pool_id.clone();
    harness.store.insert(record);
    let admin = harness.admin();
    let stale = ResizeWarmPoolBody {
        expected_revision: 9,
        target_replicas: 3,
    };
    let conflict = admin
        .resize_outcome(&operator(), None, &pool_id, stale)
        .await
        .unwrap_err();
    assert_eq!(conflict, AdminWriteError::Pool(WarmPoolError::Conflict));
    let missing = ResizeWarmPoolBody {
        expected_revision: 1,
        target_replicas: 3,
    };
    let absent = admin
        .resize_outcome(&operator(), None, "missing-pool", missing)
        .await
        .unwrap_err();
    assert_eq!(absent, AdminWriteError::Pool(WarmPoolError::NotFound));
}

#[tokio::test]
async fn the_list_projects_every_lifecycle_onto_the_released_admin_vocabulary() {
    let harness = Harness::new();
    harness.store.seed_lane_releases(NOW).await.unwrap();
    harness.source.release(WarmPoolLane::Agent, 1, 2);
    let mut expected = Vec::new();
    for (version, status, replicas, provided, failure, view, retirement) in [
        (
            1,
            WarmPoolStatus::Active,
            2,
            Some((2, 2)),
            None,
            "ready",
            None,
        ),
        (
            2,
            WarmPoolStatus::Active,
            0,
            Some((0, 0)),
            None,
            "disabled",
            None,
        ),
        (3, WarmPoolStatus::Preparing, 2, None, None, "pending", None),
        (
            4,
            WarmPoolStatus::Draining,
            0,
            Some((0, 0)),
            None,
            "disabled",
            Some("drained"),
        ),
        (
            5,
            WarmPoolStatus::Removing,
            0,
            None,
            None,
            "pending",
            Some("pending"),
        ),
        (
            6,
            WarmPoolStatus::Active,
            2,
            Some((2, 1)),
            Some("quota"),
            "unavailable",
            None,
        ),
        // A zero target displays `disabled` before provider capacity drains.
        (
            7,
            WarmPoolStatus::Active,
            0,
            Some((2, 2)),
            None,
            "disabled",
            None,
        ),
        (
            8,
            WarmPoolStatus::Preparing,
            0,
            None,
            None,
            "disabled",
            None,
        ),
        // A recorded failure is never masked by a Disable.
        (
            9,
            WarmPoolStatus::Active,
            0,
            Some((2, 1)),
            Some("quota"),
            "unavailable",
            None,
        ),
    ] {
        let mut record = target(
            WarmPoolLane::Agent,
            if version == 1 {
                WarmPoolMode::LaneDefault
            } else {
                WarmPoolMode::OperatorCustom
            },
            status,
            version,
            replicas,
        );
        if version == 1 {
            let mut lane = harness.store.lane(WarmPoolLane::Agent);
            lane.active_default_pool_id = Some(record.target.pool_id.clone());
            lane.active_image = Some(record.configuration.spec.image.uri.clone());
            harness.store.set_lane(lane);
        }
        record.last_reconciliation_failure = failure.map(str::to_owned);
        if let Some((desired, ready)) = provided {
            harness
                .control
                .provide(&record.target.pool_id, desired, ready);
        }
        expected.push((record.target.pool_id.clone(), view, retirement));
        harness.store.insert(record);
    }
    let list = harness.admin().list(&operator()).await.unwrap();
    assert!(list.available);
    assert_eq!(list.items.len(), expected.len());
    for (pool_id, view, retirement) in expected {
        let item = list.items.iter().find(|item| item.id == pool_id).unwrap();
        assert_eq!(item.status, view, "{pool_id}");
        assert_eq!(item.retirement_status.as_deref(), retirement, "{pool_id}");
    }
    assert_eq!(harness.control.state().reconciles, 0);
}

#[tokio::test]
async fn a_disable_is_reported_disabled_in_its_accepted_response_before_the_provider_converges() {
    let harness = Harness::new();
    harness.store.seed_lane_releases(NOW).await.unwrap();
    let record = target(
        WarmPoolLane::Agent,
        WarmPoolMode::OperatorCustom,
        WarmPoolStatus::Active,
        1,
        2,
    );
    let pool_id = record.target.pool_id.clone();
    harness.control.provide(&pool_id, 2, 2);
    harness.store.insert(record);
    let admin = harness.admin();
    let disable = ResizeWarmPoolBody {
        expected_revision: harness.store.target(&pool_id).revision,
        target_replicas: 0,
    };

    let accepted = admin
        .resize_outcome(&operator(), Some("disable-1"), &pool_id, disable)
        .await
        .unwrap();
    assert_eq!(accepted.status, AdminWriteStatus::Accepted202);
    assert_eq!(accepted.pool.status, "disabled");
    assert_eq!(accepted.pool.target_replicas, 0);
    assert_eq!(accepted.pool.provider_target_replicas, Some(2));
    assert_eq!(accepted.pool.retirement_status, None);

    let list = admin.list(&operator()).await.unwrap();
    let item = list.items.iter().find(|item| item.id == pool_id).unwrap();
    assert_eq!(item.status, "disabled");
    assert_eq!(item.retirement_status, None);
    // The projection needs no provider call; the provider converges afterwards.
    let control = harness.control.state();
    assert_eq!(control.reconciles, 0);
    assert_eq!(control.pools[&pool_id].desired, 2);
}

#[tokio::test]
async fn a_resize_successor_supersedes_its_predecessors_failure_until_its_own_fence_fails() {
    let harness = Harness::new();
    harness.store.seed_lane_releases(NOW).await.unwrap();
    let mut record = target(
        WarmPoolLane::Agent,
        WarmPoolMode::LaneDefault,
        WarmPoolStatus::Active,
        1,
        2,
    );
    record.last_reconciliation_failure = Some("quota".into());
    let pool_id = record.target.pool_id.clone();
    let mut lane = harness.store.lane(WarmPoolLane::Agent);
    lane.active_default_pool_id = Some(pool_id.clone());
    lane.active_image = Some(record.configuration.spec.image.uri.clone());
    harness.store.set_lane(lane);
    harness.control.provide(&pool_id, 2, 2);
    harness.store.insert(record);
    let admin = harness.admin();
    let before = harness.store.target(&pool_id).revision;

    let disable = admin
        .resize_outcome(
            &operator(),
            Some("disable-1"),
            &pool_id,
            ResizeWarmPoolBody {
                expected_revision: before,
                target_replicas: 0,
            },
        )
        .await
        .unwrap();
    assert_eq!(disable.status, AdminWriteStatus::Accepted202);
    assert_eq!(disable.pool.status, "disabled");
    assert_eq!(disable.pool.target_replicas, 0);
    assert_eq!(disable.pool.revision, before + 1);
    assert_eq!(disable.pool.error, None);

    let enable = admin
        .resize_outcome(
            &operator(),
            Some("enable-1"),
            &pool_id,
            ResizeWarmPoolBody {
                expected_revision: disable.pool.revision,
                target_replicas: 4,
            },
        )
        .await
        .unwrap();
    assert_eq!(enable.status, AdminWriteStatus::Accepted202);
    assert_eq!(enable.pool.status, "pending");
    assert_eq!(enable.pool.target_replicas, 4);
    assert_eq!(enable.pool.revision, disable.pool.revision + 1);
    assert_eq!(enable.pool.config_sha256, disable.pool.config_sha256);

    // A failure recorded under the shard owner's successor lease is reported again.
    let lease = harness
        .store
        .take_pool_op(&pool_id, PoolOpKind::ResizePool, MEMBER, NOW)
        .await
        .unwrap()
        .unwrap()
        .target
        .op_lease
        .unwrap();
    assert!(harness
        .store
        .record_reconcile(&pool_id, &lease, None, Some("quota"), NOW)
        .await
        .unwrap());
    let list = admin.list(&operator()).await.unwrap();
    let item = list.items.iter().find(|item| item.id == pool_id).unwrap();
    assert_eq!(item.status, "unavailable");
    assert_eq!(item.error.as_deref(), Some("quota"));
}
