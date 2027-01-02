use std::sync::atomic::Ordering;

use cma_ops::{orphans::OrphanSources, ExpiryWorker};
use cma_sandbox_domain::home_backup::{
    HomeBackupDeletionMode, HomeBackupError, HomeBackupLease, HomeBackupState,
};
use uuid::Uuid;

#[path = "../../src/test_worker.rs"]
mod cluster;
use cluster::Fixture;

#[test]
fn backup_claim_refuses_pins_and_fences_before_the_new_lease_timestamp() {
    let cluster = Fixture::new("registration");
    let mut backup = cluster.backup.lock().unwrap().clone();
    let mut lease = HomeBackupLease {
        holder: "worker:00000000-0000-0000-0000-000000000001".into(),
        token: "00000000-0000-0000-0000-000000000002".into(),
        fence: 0,
        expires_at: "invalid timestamp".into(),
    };
    let now = "2026-11-16T02:00:00Z";
    assert_eq!(
        backup.claim_deletion(HomeBackupDeletionMode::Expiry, now, lease.clone()),
        Err(HomeBackupError::Conflict)
    );
    lease.fence = 1;
    assert_eq!(
        backup.claim_deletion(HomeBackupDeletionMode::Expiry, now, lease.clone()),
        Err(HomeBackupError::Invalid("noncanonical timestamp"))
    );
    backup.restore_pins = 1;
    assert_eq!(
        backup.claim_deletion(HomeBackupDeletionMode::Expiry, now, lease),
        Err(HomeBackupError::Conflict)
    );
}

#[tokio::test]
async fn registration_requires_the_provider_before_the_worker_identity() {
    let cluster = Fixture::new("registration");
    let missing_provider =
        ExpiryWorker::for_registered_worker(true, cluster.clone(), None, None, "", Uuid::nil());
    assert_eq!(
        missing_provider.err().as_deref(),
        Some("home backup expiry requires the verified deletion provider")
    );

    for (deployment, incarnation) in [("\u{2003}\t", Uuid::from_u128(1)), ("worker", Uuid::nil())] {
        let missing_identity = ExpiryWorker::for_registered_worker(
            true,
            cluster.clone(),
            Some(cluster.clone()),
            None,
            deployment,
            incarnation,
        );
        assert_eq!(
            missing_identity.err().as_deref(),
            Some("home backup expiry requires a registered worker incarnation")
        );
    }

    for deployment in ["worker", "\u{2003}worker\t"] {
        let disabled = ExpiryWorker::for_registered_worker(
            false,
            cluster.clone(),
            None,
            None,
            deployment,
            Uuid::from_u128(1),
        )
        .unwrap();
        assert_eq!(disabled.reconcile_one().await, Ok(false));
    }
    assert!(cluster.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn expiry_holder_is_stable_within_the_worker_incarnation() {
    for (deployment, incarnation, expected) in [
        (
            "deployment-one",
            1,
            "deployment-one:00000000-0000-0000-0000-000000000001",
        ),
        (
            "deployment-one",
            1,
            "deployment-one:00000000-0000-0000-0000-000000000001",
        ),
        (
            "deployment-two",
            1,
            "deployment-two:00000000-0000-0000-0000-000000000001",
        ),
        (
            "deployment-one",
            2,
            "deployment-one:00000000-0000-0000-0000-000000000002",
        ),
        (
            "deployment-one",
            1u128 << 127,
            "deployment-one:80000000-0000-0000-0000-000000000000",
        ),
    ] {
        let cluster = Fixture::new("present");
        let worker = ExpiryWorker::for_registered_worker(
            true,
            cluster.clone(),
            Some(cluster.clone()),
            None,
            deployment,
            Uuid::from_u128(incarnation),
        )
        .unwrap();
        assert_eq!(
            worker.reconcile_one().await,
            Err(HomeBackupError::Unavailable)
        );
        let backup = cluster.backup.lock().unwrap();
        let holder = &backup.lease.as_ref().unwrap().holder;
        assert_eq!(holder, expected);
        assert!(Uuid::parse_str(holder.rsplit_once(':').unwrap().1).is_ok());
    }
}

#[tokio::test]
async fn expiry_worker_checks_authority_before_each_effect() {
    for (enabled, outcome, result, calls) in [
        (false, "incomplete_page", Ok(false), &["resume"][..]),
        (
            true,
            "missing_lease",
            Err(HomeBackupError::Conflict),
            &["claim"][..],
        ),
        (
            true,
            "short_lease",
            Err(HomeBackupError::Conflict),
            &["claim"][..],
        ),
        (
            true,
            "six_second_lease",
            Err(HomeBackupError::Conflict),
            &["claim"][..],
        ),
        (
            true,
            "delete_error",
            Err(HomeBackupError::Unavailable),
            &["claim", "delete"][..],
        ),
        (
            true,
            "present",
            Err(HomeBackupError::Unavailable),
            &["claim", "delete", "observe"][..],
        ),
    ] {
        let cluster = Fixture::new(outcome);
        let worker = ExpiryWorker::for_registered_worker(
            enabled,
            cluster.clone(),
            Some(cluster.clone()),
            Some(OrphanSources {
                inventory: cluster.clone(),
                catalog: cluster.clone(),
            }),
            "expiry-test",
            Uuid::from_u128(1),
        )
        .unwrap();
        if !enabled {
            assert_eq!(worker.reconcile_orphan_page().await, Ok(()));
        }
        assert_eq!(worker.reconcile_one().await, result, "{outcome}");
        assert_eq!(*cluster.calls.lock().unwrap(), calls, "{outcome}");
        assert!(
            cluster.backup.lock().unwrap().erasure.is_none(),
            "{outcome}"
        );
        if outcome == "present" {
            let backup = cluster.backup.lock().unwrap();
            assert_eq!(
                backup.lease.as_ref().unwrap().holder,
                "expiry-test:00000000-0000-0000-0000-000000000001"
            );
        }
    }
}

#[tokio::test]
async fn lost_delete_response_replays_after_the_lease_and_saves_independent_absence() {
    let cluster = Fixture::new("lost_delete_response");
    let worker = ExpiryWorker::for_registered_worker(
        true,
        cluster.clone(),
        Some(cluster.clone()),
        None,
        "expiry-test",
        Uuid::from_u128(1),
    )
    .unwrap();
    assert_eq!(
        worker.reconcile_one().await,
        Err(HomeBackupError::Unavailable)
    );
    assert!(!cluster.copy_present.load(Ordering::SeqCst));
    {
        let value = cluster.backup.lock().unwrap();
        assert_eq!(value.state, HomeBackupState::Expiring);
        assert!(value.erasure.is_none());
    }
    assert_eq!(worker.reconcile_one().await, Err(HomeBackupError::Conflict));
    // Simulate the cluster clock advancing past the first durable lease.
    cluster
        .backup
        .lock()
        .unwrap()
        .lease
        .as_mut()
        .unwrap()
        .expires_at = cma_types::rfc3339_at(std::time::SystemTime::now());
    assert_eq!(worker.reconcile_one().await, Ok(true));
    assert_eq!(
        *cluster.calls.lock().unwrap(),
        ["claim", "delete", "claim", "claim", "delete", "observe", "save"]
    );
    let stored = cluster.backup.lock().unwrap();
    assert_eq!(stored.state, HomeBackupState::Deleted);
    assert_eq!(
        stored.erasure.as_ref().unwrap().receipt,
        "independent-provider-receipt-fixture"
    );
}

#[tokio::test]
async fn incomplete_inventory_page_admits_no_deletion_even_with_a_valid_first_entry() {
    let cluster = Fixture::new("incomplete_page");
    let worker = ExpiryWorker::for_registered_worker(
        true,
        cluster.clone(),
        Some(cluster.clone()),
        Some(OrphanSources {
            inventory: cluster.clone(),
            catalog: cluster.clone(),
        }),
        "expiry-test",
        Uuid::from_u128(1),
    )
    .unwrap();
    assert_eq!(
        worker.reconcile_orphan_page().await,
        Err(HomeBackupError::Invalid("invalid orphan identity"))
    );
    assert_eq!(worker.reconcile_one().await, Ok(false));
    assert!(cluster.copy_present.load(Ordering::SeqCst));
    assert_eq!(*cluster.calls.lock().unwrap(), ["list", "claim"]);
}
