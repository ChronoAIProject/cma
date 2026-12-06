use super::*;
use std::time::Duration;
use RuntimePermitKind::{Request, Stream};
use RuntimeWorkloadClass::{Continuity, Control, Ordinary};

fn configured() -> Arc<RuntimeCapacityAuthority> {
    RuntimeCapacityAuthority::new(RuntimeCapacityConfig {
        stream_limit: 3,
        stream_reserve: 1,
        request_limit: 3,
        request_reserve: 1,
        request_queue_limit: 2,
        ..Default::default()
    })
    .unwrap()
}

#[test]
fn every_class_respects_physical_limit_and_protects_reserve() {
    for kind in [Stream, Request] {
        for privileged in [Continuity, Control] {
            let authority = configured();
            let ordinary: Vec<_> = (0..2)
                .map(|_| authority.try_acquire(kind, Ordinary).unwrap())
                .collect();
            assert_eq!(
                authority.try_acquire(kind, Ordinary).unwrap_err().reason,
                RuntimeCapacityReason::Exhausted
            );
            let reserved = authority.try_acquire(kind, privileged).unwrap();
            assert!(authority.try_acquire(kind, privileged).is_err());
            drop(reserved);
            let resumed = authority.try_acquire(kind, privileged).unwrap();
            drop((resumed, ordinary));
            assert_eq!(authority.semaphore(kind).available_permits(), 3);
        }
    }
}

#[test]
fn qualification_arithmetic_includes_one_instance_loss_and_reserve() {
    let config = RuntimeCapacityConfig {
        stream_reserve: 16,
        request_reserve: 8,
        ..Default::default()
    };
    assert_eq!(config.required_ready_instances(200, 120).unwrap(), 6);
    assert_eq!(config.required_ready_instances(200, 200).unwrap(), 10);
    assert_eq!((4 - 1) * config.usable_streams(), 144);
    let authorities: Vec<_> = (0..5)
        .map(|_| RuntimeCapacityAuthority::new(config).unwrap())
        .collect();
    let active: Vec<_> = (0..200)
        .map(|index| {
            authorities[index % 5]
                .try_acquire(Stream, Ordinary)
                .unwrap()
        })
        .collect();
    assert_eq!(active.len(), 200);
    assert_eq!(
        authorities
            .iter()
            .map(|a| a.available_streams() - config.stream_reserve)
            .sum::<usize>(),
        40
    );
}

#[tokio::test(start_paused = true)]
async fn queue_is_bounded_fifo_and_control_bypasses_it() {
    let authority = configured();
    let mut held: Vec<_> = (0..2)
        .map(|_| authority.try_acquire(Request, Ordinary).unwrap())
        .collect();
    let first = tokio::spawn({
        let a = authority.clone();
        async move { a.acquire_request(Ordinary).await }
    });
    tokio::task::yield_now().await;
    let second = tokio::spawn({
        let a = authority.clone();
        async move { a.acquire_request(Ordinary).await }
    });
    tokio::task::yield_now().await;
    assert_eq!(
        authority
            .acquire_request(Ordinary)
            .await
            .unwrap_err()
            .reason,
        RuntimeCapacityReason::QueueFull
    );
    let control = authority.acquire_request(Control).await.unwrap();
    assert!(!first.is_finished());
    drop(control);
    drop(held.pop());
    let first = first.await.unwrap().unwrap();
    assert!(!second.is_finished());
    drop(first);
    let second = second.await.unwrap().unwrap();
    drop((held, second));
    assert!(authority
        .state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .queue
        .is_empty());
}

#[tokio::test(start_paused = true)]
async fn queue_timeout_and_cancellation_remove_tickets_and_return_permits() {
    let authority = configured();
    let held: Vec<_> = (0..2)
        .map(|_| authority.try_acquire(Request, Ordinary).unwrap())
        .collect();
    let first = tokio::spawn({
        let a = authority.clone();
        async move { a.acquire_request(Ordinary).await }
    });
    tokio::task::yield_now().await;
    first.abort();
    assert!(first.await.unwrap_err().is_cancelled());
    assert!(authority
        .state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .queue
        .is_empty());
    assert_eq!(
        authority
            .acquire_request(Ordinary)
            .await
            .unwrap_err()
            .reason,
        RuntimeCapacityReason::QueueTimedOut
    );
    assert!(authority
        .state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .queue
        .is_empty());
    drop(held);
    assert!(authority.acquire_request(Ordinary).await.is_ok());
}

#[tokio::test]
async fn disabled_queue_refuses_immediately_and_clones_share_authority() {
    let authority = RuntimeCapacityAuthority::new(RuntimeCapacityConfig {
        request_limit: 1,
        request_reserve: 0,
        ..Default::default()
    })
    .unwrap();
    let clone = authority.clone();
    let permit = authority.acquire_request(Ordinary).await.unwrap();
    assert_eq!(
        clone.acquire_request(Ordinary).await.unwrap_err().reason,
        RuntimeCapacityReason::Exhausted
    );
    assert!(permit.proves_request(&clone));
    assert!(!permit.proves_request(&RuntimeCapacityAuthority::new(Default::default()).unwrap()));
    drop(permit);
    assert_eq!(clone.available_requests(), 1);
}

#[tokio::test(start_paused = true)]
async fn released_capacity_cannot_admit_a_ticket_after_its_absolute_deadline() {
    let authority = configured();
    let held: Vec<_> = (0..2)
        .map(|_| authority.try_acquire(Request, Ordinary).unwrap())
        .collect();
    let request = authority.acquire_request(Ordinary);
    tokio::pin!(request);
    assert!(futures_util::poll!(request.as_mut()).is_pending());
    tokio::time::advance(authority.config.request_queue_max_wait).await;
    drop(held);
    assert_eq!(
        request.await.unwrap_err().reason,
        RuntimeCapacityReason::QueueTimedOut
    );
    assert!(authority
        .state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .queue
        .is_empty());
    assert!(authority.acquire_request(Ordinary).await.is_ok());
}

#[test]
fn poisoned_state_does_not_break_permit_drop_or_future_admission() {
    let authority = configured();
    let permit = authority.try_acquire(Stream, Ordinary).unwrap();
    let poisoned = authority.clone();
    let join = std::thread::spawn(move || {
        // The mutex guard unwinds first, then the permit drops into poisoned
        // state during that same unwind. A second panic would abort this test.
        let _permit = permit;
        let _guard = poisoned
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        panic!("test-only state poison");
    });
    assert!(join.join().is_err());
    assert!(authority.state.is_poisoned());
    assert_eq!(authority.available_streams(), 3);
    let recovered = authority.try_acquire(Stream, Ordinary).unwrap();
    assert_eq!(authority.available_streams(), 2);
    drop(recovered);
    assert_eq!(authority.available_streams(), 3);
}

#[tokio::test(start_paused = true)]
async fn poisoned_queue_still_cancels_tickets_releases_permits_and_serves_waiters() {
    let authority = configured();
    let mut held: Vec<_> = (0..2)
        .map(|_| authority.try_acquire(Request, Ordinary).unwrap())
        .collect();
    let mut waiting = Box::pin(authority.acquire_request(Ordinary));
    assert!(futures_util::poll!(waiting.as_mut()).is_pending());
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = authority
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        panic!("test-only queue poison");
    }))
    .is_err());
    drop(waiting);
    assert!(authority
        .state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .queue
        .is_empty());
    let mut waiting = Box::pin(authority.acquire_request(Ordinary));
    assert!(futures_util::poll!(waiting.as_mut()).is_pending());
    drop(held.pop());
    let acquired = waiting.await.unwrap();
    drop((acquired, held));
    assert_eq!(authority.available_requests(), 3);
    drop(authority.acquire_request(Ordinary).await.unwrap());
    assert_eq!(authority.available_requests(), 3);
}

#[test]
fn invalid_limits_and_reserves_fail_closed() {
    for config in [
        RuntimeCapacityConfig {
            stream_limit: 0,
            ..Default::default()
        },
        RuntimeCapacityConfig {
            request_limit: 4097,
            ..Default::default()
        },
        RuntimeCapacityConfig {
            stream_reserve: 64,
            ..Default::default()
        },
        RuntimeCapacityConfig {
            request_reserve: 32,
            ..Default::default()
        },
        RuntimeCapacityConfig {
            native_http_session_reserve: RuntimeCapacityConfig::NATIVE_HTTP_SESSION_LIMIT,
            ..Default::default()
        },
        RuntimeCapacityConfig {
            request_queue_limit: 1025,
            ..Default::default()
        },
        RuntimeCapacityConfig {
            request_queue_max_wait: Duration::ZERO,
            ..Default::default()
        },
    ] {
        assert!(RuntimeCapacityAuthority::new(config).is_err());
    }
}

#[test]
fn native_session_reserve_defaults_to_zero_and_accepts_its_full_range() {
    assert_eq!(
        RuntimeCapacityConfig::default().native_http_session_reserve,
        0
    );
    for reserve in 0..RuntimeCapacityConfig::NATIVE_HTTP_SESSION_LIMIT {
        assert!(RuntimeCapacityConfig {
            native_http_session_reserve: reserve,
            ..Default::default()
        }
        .validate()
        .is_ok());
    }
}

#[test]
fn metrics_report_occupancy_release_capacity_and_refusal_without_identity_labels() {
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    metrics::with_local_recorder(&recorder, || {
        let authority = configured();
        let first = authority.try_acquire(Stream, Ordinary).unwrap();
        let second = authority.try_acquire(Stream, Ordinary).unwrap();
        assert!(authority.try_acquire(Stream, Ordinary).is_err());
        assert!(handle
            .render()
            .contains("cma_adapter_runtime_permits_in_use{kind=\"stream\"} 2"));
        drop((first, second));
    });
    let text = handle.render();
    assert!(text.contains("cma_adapter_runtime_permits_in_use{kind=\"stream\"} 0"));
    assert!(text.contains("cma_adapter_runtime_permits_available{kind=\"stream\"} 3"));
    assert!(text.contains("cma_adapter_runtime_refusals_total{kind=\"stream\",class=\"ordinary\",reason=\"exhausted\"} 1"));
    assert!(text.contains("cma_adapter_runtime_capacity{kind=\"request\",scope=\"usable\"} 2"));
    assert!(!text.contains("agent_id"));
}

#[tokio::test]
async fn nested_continuity_reads_use_reserve_and_failure_is_not_runtime_loss() {
    let authority = configured();
    let held: Vec<_> = (0..2)
        .map(|_| authority.try_acquire(Request, Ordinary).unwrap())
        .collect();
    let permit = Continuity
        .scope(authority.acquire_request(Ordinary))
        .await
        .unwrap();
    let failure = Continuity
        .scope(authority.acquire_request(Ordinary))
        .await
        .unwrap_err();
    assert_eq!(failure.class, Continuity);
    let error = crate::AdapterError::from(failure).context("reopen");
    assert!(!error.is_runtime_loss());
    assert!(matches!(error, crate::AdapterError::RuntimeCapacity(_)));
    drop((permit, held));
}

#[tokio::test(start_paused = true)]
async fn queue_metrics_account_for_timeout_without_retaining_waiters() {
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    let _recorder = metrics::set_default_local_recorder(&recorder);
    let authority = configured();
    let held: Vec<_> = (0..2)
        .map(|_| authority.try_acquire(Request, Ordinary).unwrap())
        .collect();
    assert_eq!(
        authority
            .acquire_request(Ordinary)
            .await
            .unwrap_err()
            .reason,
        RuntimeCapacityReason::QueueTimedOut
    );
    let text = handle.render();
    assert!(text.contains("cma_adapter_runtime_queue_depth{kind=\"request\"} 0"));
    assert!(text.contains("cma_adapter_runtime_queued_total{kind=\"request\"} 1"));
    assert!(text.contains("outcome=\"timed_out\""));
    drop(held);
    assert_eq!(authority.available_requests(), 3);
}

#[tokio::test(start_paused = true)]
async fn continuity_waits_with_priority_ahead_of_ordinary_and_open_burst_preserves_headroom() {
    let authority = RuntimeCapacityAuthority::new(RuntimeCapacityConfig {
        request_limit: 2,
        request_reserve: 0,
        request_queue_limit: 2,
        ..Default::default()
    })
    .unwrap();
    let mut held: Vec<_> = (0..2)
        .map(|_| authority.try_acquire(Request, Ordinary).unwrap())
        .collect();
    let ordinary = tokio::spawn({
        let authority = authority.clone();
        async move { authority.acquire_request(Ordinary).await }
    });
    tokio::task::yield_now().await;
    let continuity = tokio::spawn({
        let authority = authority.clone();
        async move { authority.acquire_request(Continuity).await }
    });
    tokio::task::yield_now().await;
    drop(held.pop());
    let continuity_permit = continuity.await.unwrap().unwrap();
    assert!(!ordinary.is_finished());
    drop(continuity_permit);
    let ordinary_permit = ordinary.await.unwrap().unwrap();
    drop((held, ordinary_permit));
    assert_eq!(authority.available_requests(), 2);

    let burst = RuntimeCapacityAuthority::new(RuntimeCapacityConfig {
        request_limit: 4,
        request_reserve: 0,
        ..Default::default()
    })
    .unwrap();
    let mut open_permits = Vec::new();
    for _ in 0..3 {
        open_permits.push(burst.acquire_open_request(Ordinary).await.unwrap());
    }
    assert_eq!(burst.available_requests(), 1);
    let mut fourth_open = Box::pin(burst.acquire_open_request(Ordinary));
    assert!(futures_util::poll!(fourth_open.as_mut()).is_pending());
    let continuity_permit = burst.acquire_request(Continuity).await.unwrap();
    assert_eq!(burst.available_requests(), 0);
    drop(continuity_permit);
    assert!(futures_util::poll!(fourth_open.as_mut()).is_pending());
    drop(open_permits.pop());
    let fourth = fourth_open.await.unwrap();
    drop((fourth, open_permits));
    assert_eq!(burst.available_requests(), 4);
}

#[tokio::test]
async fn default_request_reserve_scales_for_small_limits_without_blocking_limit_one() {
    for (limit, expected_reserve) in [(1, 0), (2, 1), (4, 1), (8, 2), (32, 8)] {
        let reserve = RuntimeCapacityConfig::default_request_reserve_for(limit);
        assert_eq!(reserve, expected_reserve, "limit={limit}");
        assert!(reserve < limit);
        let config = RuntimeCapacityConfig {
            request_limit: limit,
            request_reserve: reserve,
            ..Default::default()
        };
        assert!(config.validate().is_ok());
        assert!(config.usable_requests() >= 1);
    }
    let single = RuntimeCapacityAuthority::new(RuntimeCapacityConfig {
        request_limit: 1,
        request_reserve: 0,
        ..Default::default()
    })
    .unwrap();
    let permit = single
        .try_acquire_open_request(Ordinary)
        .expect("limit=1 with reserve=0 must admit one ordinary open request");
    assert!(single.try_acquire_open_request(Ordinary).is_none());
    drop(permit);
    assert_eq!(single.available_requests(), 1);
}
