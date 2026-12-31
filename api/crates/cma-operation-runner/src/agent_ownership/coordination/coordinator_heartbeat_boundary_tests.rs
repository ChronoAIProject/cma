use super::super::heartbeat::metrics_tests::{assert_heartbeat_observations, assert_observation};
use super::*;
use crate::agent_ownership::coordination::MaintenanceStep;

#[tokio::test(start_paused = true)]
async fn contained_heartbeat_observes_old_deadline_and_typed_results() {
    assert_heartbeat_observations(MaintenancePolicy::ContainFailures).await;
}

#[tokio::test(start_paused = true)]
async fn contained_wake_without_io_does_not_observe_an_attempt() {
    let fixture = Fixture::with_policy(0, MaintenancePolicy::ContainFailures).await;
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let _recorder = metrics::set_default_local_recorder(&recorder);
    tokio::time::advance(Duration::from_secs(3)).await;
    assert!(matches!(
        fixture.manager.maintain_step().await,
        Ok(MaintenanceStep::Confirmed { .. })
    ));
    for _ in 0..3 {
        assert!(matches!(
            fixture.manager.maintain_step().await,
            Ok(MaintenanceStep::RetryAt(_))
        ));
    }
    assert_eq!(fixture.store.heartbeat_starts.lock().unwrap().len(), 1);
    assert_observation(&recorder.handle().render(), "confirmed", 0., 12.);
}

#[tokio::test(start_paused = true)]
async fn a_transient_retry_before_the_final_window_preserves_a_last_attempt() {
    let fixture = Fixture::with_policy(0, MaintenancePolicy::ContainFailures).await;
    let manager = &fixture.manager;
    let until = Instant::now() + Duration::from_millis(2600);
    *manager.member_deadline.lock().unwrap() = until;
    fixture.store.heartbeat_mode.store(11, Ordering::SeqCst);
    let first = manager.maintain_step();
    tokio::pin!(first);
    assert!(futures_util::poll!(&mut first).is_pending());
    tokio::time::advance(Duration::from_millis(1398)).await;
    fixture.store.resume.notify_one();
    let MaintenanceStep::RetryAt(retry) = first.await.unwrap() else {
        panic!("expected a transient error");
    };
    tokio::time::sleep_until(retry).await;
    fixture.store.heartbeat_mode.store(7, Ordering::SeqCst);
    let MaintenanceStep::RetryAt(last) = manager.maintain_step().await.unwrap() else {
        panic!("expected a transient refusal");
    };
    assert_eq!(last - retry, Duration::from_millis(500));
    assert!(last < until, "a short refusal spent the remaining lease");
    assert_eq!(*manager.member_deadline.lock().unwrap(), until);
    fixture.store.heartbeat_mode.store(0, Ordering::SeqCst);
    tokio::time::sleep_until(last).await;
    assert!(matches!(
        manager.maintain_step().await.unwrap(),
        MaintenanceStep::Confirmed { .. }
    ));
    assert_eq!(fixture.store.heartbeat_starts.lock().unwrap().len(), 3);
    assert!(manager.is_ready());
}

#[tokio::test(start_paused = true)]
async fn full_store_attempt_confirms_a_delayed_reply_without_a_second_write() {
    for (lease_ms, elapsed_ms) in [(2_595, 1_610), (2_600, 1_875), (2_500, 1_999)] {
        let fixture = Fixture::with_policy(0, MaintenancePolicy::ContainFailures).await;
        let until = Instant::now() + Duration::from_millis(lease_ms);
        *fixture.manager.member_deadline.lock().unwrap() = until;
        fixture.store.heartbeat_mode.store(12, Ordering::SeqCst);
        let manager = fixture.manager.clone();
        let call = tokio::spawn(async move { manager.maintain_step().await });
        fixture.store.entered.notified().await;
        tokio::time::advance(Duration::from_millis(elapsed_ms)).await;
        tokio::task::yield_now().await;
        fixture.store.resume.notify_one();
        assert!(matches!(
            call.await.unwrap(),
            Ok(MaintenanceStep::Confirmed { .. })
        ));
        assert_eq!(fixture.store.heartbeat_starts.lock().unwrap().len(), 1);
        assert!(fixture.manager.is_ready());
    }
}

#[tokio::test(start_paused = true)]
async fn delayed_first_heartbeat_preserves_a_usable_retry_before_expiry() {
    for (lease_ms, retry_ms, elapsed) in [
        (1_000, 500, 300),
        (1_000, 500, 500),
        (1_000, 500, 501),
        // Settle the previous write, issue a new command, then confirm membership.
        (1_720, 860, 200 + 100 + 250),
        (2_101, 1_000, 999),
        (2_101, 1_000, 1_000),
        (2_101, 1_000, 1_001),
        (2_600, 600, 599),
        (2_600, 600, 600),
        (2_600, 600, 601),
    ] {
        let fixture = Fixture::with_policy(0, MaintenancePolicy::ContainFailures).await;
        let until = Instant::now() + Duration::from_millis(lease_ms);
        *fixture.manager.member_deadline.lock().unwrap() = until;
        fixture.store.heartbeat_mode.store(11, Ordering::SeqCst);
        let Ok(MaintenanceStep::RetryAt(next)) = fixture.manager.maintain_step().await else {
            panic!("the stalled heartbeat should leave one retry");
        };
        fixture.store.entered.notified().await;
        tokio::time::sleep_until(next).await;
        assert_eq!(until - Instant::now(), Duration::from_millis(retry_ms));
        assert_eq!(*fixture.manager.member_deadline.lock().unwrap(), until);
        fixture.store.heartbeat_mode.store(12, Ordering::SeqCst);
        let retry = tokio::spawn({
            let manager = fixture.manager.clone();
            async move { manager.maintain_step().await }
        });
        fixture.store.entered.notified().await;
        tokio::time::advance(Duration::from_millis(elapsed)).await;
        fixture.store.resume.notify_one();
        let result = retry.await.unwrap();
        assert_eq!(fixture.store.heartbeat_starts.lock().unwrap().len(), 2);
        if elapsed < retry_ms {
            assert!(matches!(result, Ok(MaintenanceStep::Confirmed { .. })));
            assert!(fixture.manager.is_ready());
        } else {
            assert!(matches!(result, Err(OwnershipError::Stale)));
            assert!(!fixture.manager.is_ready());
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_slow_first_heartbeat_leaves_the_last_attempt_the_remaining_lease() {
    for elapsed in [600, 727, 728] {
        let fixture = Fixture::with_policy(0, MaintenancePolicy::ContainFailures).await;
        let until = Instant::now() + Duration::from_millis(2600);
        *fixture.manager.member_deadline.lock().unwrap() = until;
        fixture.store.heartbeat_mode.store(11, Ordering::SeqCst);
        let start = || {
            let manager = fixture.manager.clone();
            tokio::spawn(async move { manager.maintain_step().await })
        };
        let first = start();
        fixture.store.entered.notified().await;
        tokio::time::advance(Duration::from_millis(1873)).await;
        fixture.store.resume.notify_one();
        let Ok(MaintenanceStep::RetryAt(next)) = first.await.unwrap() else {
            panic!("a transient loss should preserve the original lease");
        };
        tokio::time::sleep_until(next).await;
        assert_eq!(*fixture.manager.member_deadline.lock().unwrap(), until);
        fixture.store.heartbeat_mode.store(12, Ordering::SeqCst);
        let retry = start();
        fixture.store.entered.notified().await;
        tokio::time::advance(Duration::from_millis(elapsed)).await;
        fixture.store.resume.notify_one();
        let result = retry.await.unwrap();
        assert_eq!(fixture.store.heartbeat_starts.lock().unwrap().len(), 2);
        if elapsed < 727 {
            assert!(matches!(result, Ok(MaintenanceStep::Confirmed { .. })));
            assert!(fixture.manager.is_ready());
        } else {
            assert!(matches!(result, Err(OwnershipError::Stale)));
            assert!(!fixture.manager.is_ready());
        }
    }
}

#[tokio::test(start_paused = true)]
async fn transient_retries_wait_until_the_original_deadline_even_after_committed_lost_replies() {
    for mode in [1, 6, 7] {
        let fixture = Fixture::with_policy(0, MaintenancePolicy::ContainFailures).await;
        fixture.store.heartbeat_mode.store(mode, Ordering::SeqCst);
        let started = Instant::now();
        loop {
            match fixture.manager.maintain_step().await {
                Ok(MaintenanceStep::RetryAt(next)) => {
                    assert!(fixture.manager.is_ready());
                    assert!(next >= Instant::now());
                    tokio::time::sleep_until(next).await;
                }
                Err(OwnershipError::Stale) => break,
                _ => panic!("transient outage must only retry or expire"),
            }
        }
        assert_eq!(started.elapsed(), Duration::from_secs(15));
        let calls = fixture.store.heartbeat_starts.lock().unwrap();
        assert!(calls.len() >= 2);
        assert!(calls.windows(2).all(|pair| pair[1] > pair[0]));
        let cap = 3 + (15_000_u64 - 750).div_ceil(1_000) as usize;
        assert!(calls.len() <= cap);
        assert!(!fixture.manager.is_ready());
        assert!(*fixture.manager.failure_signal().borrow());
    }
}

#[tokio::test(start_paused = true)]
async fn final_short_immediate_failure_cannot_hot_loop_or_fail_early() {
    let fixture = Fixture::with_policy(0, MaintenancePolicy::ContainFailures).await;
    fixture.store.heartbeat_mode.store(7, Ordering::SeqCst);
    let until = Instant::now() + Duration::from_millis(200);
    *fixture.manager.member_deadline.lock().unwrap() = until;
    for _ in 0..50 {
        assert!(
            matches!(fixture.manager.maintain_step().await, Ok(MaintenanceStep::RetryAt(next)) if next == until)
        );
        assert!(fixture.manager.is_ready());
    }
    assert_eq!(fixture.store.heartbeat_starts.lock().unwrap().len(), 1);
    tokio::time::advance(Duration::from_millis(199)).await;
    assert!(
        matches!(fixture.manager.maintain_step().await, Ok(MaintenanceStep::RetryAt(next)) if next == until)
    );
    tokio::time::advance(Duration::from_millis(1)).await;
    assert!(matches!(
        fixture.manager.maintain_step().await,
        Err(OwnershipError::Stale)
    ));
    assert_eq!(fixture.store.heartbeat_starts.lock().unwrap().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn recovered_reply_before_at_or_after_old_deadline_cannot_revive_membership() {
    for elapsed in [499, 500, 501] {
        let fixture = Fixture::with_policy(0, MaintenancePolicy::ContainFailures).await;
        *fixture.manager.member_deadline.lock().unwrap() =
            Instant::now() + Duration::from_millis(500);
        fixture.store.heartbeat_mode.store(12, Ordering::SeqCst);
        let call = tokio::spawn({
            let manager = fixture.manager.clone();
            async move { manager.maintain_step().await }
        });
        fixture.store.entered.notified().await;
        tokio::time::advance(Duration::from_millis(elapsed)).await;
        fixture.store.resume.notify_one();
        if elapsed < 500 {
            assert!(matches!(
                call.await.unwrap(),
                Ok(MaintenanceStep::Confirmed { .. })
            ));
            assert!(fixture.manager.is_ready());
        } else {
            assert!(matches!(call.await.unwrap(), Err(OwnershipError::Stale)));
            assert!(!fixture.manager.is_ready());
        }
    }
}

#[tokio::test(start_paused = true)]
async fn contained_heartbeat_cannot_overwrite_a_replaced_live_deadline() {
    let fixture = Fixture::with_policy(0, MaintenancePolicy::ContainFailures).await;
    let original = Instant::now() + Duration::from_millis(500);
    *fixture.manager.member_deadline.lock().unwrap() = original;
    fixture.store.heartbeat_mode.store(12, Ordering::SeqCst);
    let manager = fixture.manager.clone();
    let attempt = tokio::spawn(async move { manager.maintain_step().await });
    fixture.store.entered.notified().await;

    let replacement = original + Duration::from_millis(1);
    *fixture.manager.member_deadline.lock().unwrap() = replacement;
    fixture.store.resume.notify_one();

    assert!(matches!(attempt.await.unwrap(), Err(OwnershipError::Stale)));
    assert_eq!(*fixture.manager.member_deadline.lock().unwrap(), replacement);
    assert_eq!(fixture.store.heartbeat_starts.lock().unwrap().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn adoption_stays_closed_until_every_owner_is_normalized() {
    let fixture = Fixture::with_policy(2, MaintenancePolicy::ContainFailures).await;
    fixture.store.gate.store(true, Ordering::SeqCst);
    *fixture.store.reply.lock().unwrap() = Reply::Renew;
    let call = tokio::spawn({
        let manager = fixture.manager.clone();
        async move { manager.maintain_step().await }
    });
    fixture.store.entered.notified().await;
    assert!(fixture
        .manager
        .acquire(&cma_types::AgentId("new".into()))
        .await
        .unwrap()
        .is_none());
    assert!(Arc::ptr_eq(
        &fixture
            .manager
            .acquire(&fixture.owners[1].token.agent_id)
            .await
            .unwrap()
            .unwrap(),
        &fixture.owners[1]
    ));
    fixture.store.resume.notify_one();
    assert!(matches!(
        call.await.unwrap(),
        Ok(MaintenanceStep::Confirmed { .. })
    ));
    assert!(fixture
        .manager
        .acquire(&cma_types::AgentId("new".into()))
        .await
        .unwrap()
        .is_some());
}

#[tokio::test(start_paused = true)]
async fn owner_expiring_between_membership_reply_and_dispatch_keeps_exact_provenance() {
    let fixture = Fixture::with_policy(9, MaintenancePolicy::ContainFailures).await;
    fixture.owners[8]
        .renew_until(Instant::now() + Duration::from_millis(1_200))
        .unwrap();
    fixture.store.heartbeat_mode.store(7, Ordering::SeqCst);
    let Ok(MaintenanceStep::RetryAt(next)) = fixture.manager.maintain_step().await else {
        panic!("expected retry")
    };
    tokio::time::sleep_until(next).await;
    fixture.store.heartbeat_mode.store(0, Ordering::SeqCst);
    fixture.store.all.store(true, Ordering::SeqCst);
    *fixture.store.reply.lock().unwrap() = Reply::Renew;
    *fixture.store.delay.lock().unwrap() = Duration::from_millis(900);
    assert!(matches!(
        fixture.manager.maintain_step().await,
        Ok(MaintenanceStep::Confirmed { .. })
    ));
    assert!(fixture.owners[8].retirement_pending());
    assert!(!fixture.owners[8].receiver_cancelled());
    assert!(fixture.owners[..8]
        .iter()
        .all(|authority| authority.is_current()));
    assert_eq!(fixture.store.calls.load(Ordering::SeqCst), 8);
    assert!(fixture.manager.is_ready());
}

#[tokio::test(start_paused = true)]
async fn unmarked_expiry_and_generic_revocation_remain_fatal_during_retry() {
    for generic in [false, true] {
        let fixture = Fixture::with_policy(1, MaintenancePolicy::ContainFailures).await;
        if generic {
            fixture.owners[0].revoke();
        } else {
            fixture.owners[0]
                .renew_until(Instant::now() + Duration::from_millis(1))
                .unwrap();
            tokio::time::advance(Duration::from_millis(1)).await;
        }
        fixture.store.heartbeat_mode.store(7, Ordering::SeqCst);
        let Ok(MaintenanceStep::RetryAt(next)) = fixture.manager.maintain_step().await else {
            panic!("expected retry")
        };
        tokio::time::sleep_until(next).await;
        fixture.store.heartbeat_mode.store(0, Ordering::SeqCst);
        assert!(matches!(
            fixture.manager.maintain_step().await,
            Err(OwnershipError::Stale)
        ));
        assert!(!fixture.owners[0].retirement_pending());
        assert!(!fixture.owners[0].receiver_cancelled());
    }
}

#[tokio::test(start_paused = true)]
async fn drain_interrupts_heartbeat_call_and_backoff_without_publishing_failure() {
    for during_call in [false, true] {
        let fixture = Fixture::with_policy(0, MaintenancePolicy::ContainFailures).await;
        if during_call {
            fixture.store.heartbeat_mode.store(11, Ordering::SeqCst);
            let call = tokio::spawn({
                let manager = fixture.manager.clone();
                async move { manager.maintain_step().await }
            });
            fixture.store.entered.notified().await;
            fixture.manager.stop_admission();
            assert!(matches!(call.await.unwrap(), Ok(MaintenanceStep::Draining)));
        } else {
            fixture.store.heartbeat_mode.store(7, Ordering::SeqCst);
            assert!(matches!(
                fixture.manager.maintain_step().await,
                Ok(MaintenanceStep::RetryAt(_))
            ));
            fixture.manager.stop_admission();
            assert!(matches!(
                fixture.manager.maintain_step().await,
                Ok(MaintenanceStep::Draining)
            ));
        }
        assert!(!*fixture.manager.failure_signal().borrow());
        assert_eq!(fixture.store.heartbeat_starts.lock().unwrap().len(), 1);
    }
}
