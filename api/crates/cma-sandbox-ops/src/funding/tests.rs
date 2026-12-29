use super::*;
mod evidence;
mod fixture;
mod missing_tests;
mod pilot;
mod runtime_controls;
mod support;
use fixture::sandbox;
use support::*;

#[tokio::test]
async fn reserve_is_durable_idempotent_and_renews_only_at_boundary() {
    let h = Harness::new();
    assert_eq!(h.fund(100).await.unwrap(), Some(400));
    let first = h.saved().await;
    assert_eq!(
        uuid::Uuid::parse_str(&first.operation_id)
            .unwrap()
            .get_version_num(),
        4
    );
    assert_eq!(
        first.quote.as_ref().unwrap().maximum_allocation,
        maximum_allocation(&h.sandbox)
    );
    assert_eq!(h.fund(369).await.unwrap(), Some(400));
    assert_eq!(h.provider.requests.lock().unwrap().len(), 1);
    assert_eq!(h.fund(370).await.unwrap(), Some(700));
    let requests = h.provider.requests.lock().unwrap();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].operation_id, requests[1].operation_id);
    assert_eq!(requests[0].quote_id, requests[1].quote_id);
    assert_eq!(
        requests[1].previous_window_id,
        Some(first.current.unwrap().window_id)
    );
    assert_ne!(requests[0].request_id, requests[1].request_id);
    assert_eq!(*h.control.deadlines.lock().unwrap(), vec![400, 400, 700]);
}
#[tokio::test]
async fn lost_reservation_recovers_after_restart_without_another_charge() {
    let h = Harness::new();
    h.provider.lose_reserve.store(true, Ordering::SeqCst);
    assert!(h.fund(100).await.is_err());
    let pending = h.saved().await.pending.unwrap();
    let restarted =
        ProviderFundingAdapter::new(h.provider.clone(), h.state.clone(), h.control.clone());
    assert_eq!(
        restarted
            .ensure_coverage(&h.sandbox, at(110))
            .await
            .unwrap(),
        Some(400)
    );
    assert!(h.saved().await.pending.is_none());
    assert_eq!(h.provider.requests.lock().unwrap().as_slice(), &[pending]);
    assert_eq!(h.control.pauses.lock().unwrap().len(), 1);
}
#[tokio::test]
async fn absent_receipt_replays_exact_request_and_transport_failure_does_not() {
    let h = Harness::new();
    *h.provider.fail_reserve.lock().unwrap() = Some(transient());
    assert!(h.fund(100).await.is_err());
    let request = h.saved().await.pending.unwrap();
    h.provider.fail_recover.store(true, Ordering::SeqCst);
    assert!(h.fund(110).await.is_err());
    assert_eq!(h.provider.requests.lock().unwrap().len(), 1);
    h.provider.fail_recover.store(false, Ordering::SeqCst);
    *h.provider.fail_reserve.lock().unwrap() = None;
    h.fund(130).await.unwrap();
    assert_eq!(
        h.provider.requests.lock().unwrap().as_slice(),
        &[request.clone(), request]
    );
}
#[tokio::test]
async fn no_receipt_no_deadline_and_retry_after_is_durable() {
    let h = Harness::new();
    *h.provider.fail_reserve.lock().unwrap() = Some(FundingError::RateLimited(90));
    assert!(h.fund(100).await.is_err());
    assert_eq!(h.saved().await.retry_at, 190);
    assert!(h.fund(189).await.is_err());
    assert_eq!(h.provider.requests.lock().unwrap().len(), 1);
    assert!(h.control.deadlines.lock().unwrap().is_empty());
}
#[tokio::test]
async fn expired_recovered_receipt_never_authorizes_runtime() {
    let h = Harness::new();
    h.provider.lose_reserve.store(true, Ordering::SeqCst);
    assert!(h.fund(100).await.is_err());
    assert!(matches!(h.fund(401).await, Err(FundingError::Unfunded(_))));
    assert_eq!(h.saved().await.windows.len(), 1);
    assert!(h.control.deadlines.lock().unwrap().is_empty());
}
#[tokio::test]
async fn failed_durable_intent_makes_no_provider_calls() {
    let h = Harness::new();
    h.state.fail_save.store(true, Ordering::SeqCst);
    assert!(h.fund(100).await.is_err());
    assert_eq!(h.provider.quotes.load(Ordering::SeqCst), 0);
}
#[tokio::test]
async fn deadline_failure_denies_runtime_and_sweep_requests_pause() {
    let h = Harness::new();
    h.control.fail_deadline.store(true, Ordering::SeqCst);
    assert!(h.fund(100).await.is_err());
    assert!(h.saved().await.current.is_some());
    assert_eq!(h.adapter.renew_due(at(101)).await.unwrap(), 0);
    assert_eq!(h.control.pauses.lock().unwrap().len(), 1);
}
#[tokio::test]
async fn stop_cannot_restart_same_generation_or_discard_ambiguous_receipt() {
    let h = Harness::new();
    h.provider.lose_reserve.store(true, Ordering::SeqCst);
    assert!(h.fund(100).await.is_err());
    h.adapter.settle(&h.sandbox, at(101)).await.unwrap();
    assert!(h.fund(110).await.is_err());
    let mut retired = h.sandbox.clone();
    retired.runtime = None;
    retired.status = layer2_core::sandbox::SandboxStatus::Retired;
    retired.lifecycle.home.as_mut().unwrap().released = true;
    *h.state.sandbox.lock().unwrap() = Some(retired);
    assert_eq!(h.adapter.renew_due(at(110)).await.unwrap(), 1);
    let state = h.saved().await;
    assert!(state.pending.is_none());
    assert_eq!(state.windows.len(), 1);
    assert!(h.control.deadlines.lock().unwrap().is_empty());
}
#[tokio::test]
async fn generation_change_waits_for_coverage_and_evidence_then_requotes() {
    let mut h = Harness::new();
    h.fund(100).await.unwrap();
    h.adapter.settle(&h.sandbox, at(110)).await.unwrap();
    h.sandbox.lifecycle.runtime_generation_high_water = 2;
    assert!(matches!(h.fund(120).await, Err(FundingError::Retryable(_))));
    let mut state = h.saved().await;
    assert!(h
        .adapter
        .fund(&h.sandbox, &mut state, maximum_allocation(&h.sandbox), 401)
        .await
        .is_err());
    h.state
        .events
        .lock()
        .unwrap()
        .push(event(&h.sandbox, 1, 100, 400));
    h.adapter.emit_evidence(&mut state, 401).await.unwrap();
    h.provider.now.store(401, Ordering::SeqCst);
    h.adapter
        .fund(&h.sandbox, &mut state, maximum_allocation(&h.sandbox), 401)
        .await
        .unwrap();
    assert_eq!(state.runtime_generation, 2);
    assert!(!state.stopped);
    assert_eq!(h.provider.quotes.load(Ordering::SeqCst), 2);
    h.sandbox.lifecycle.runtime_generation_high_water = 4;
    assert!(matches!(
        h.adapter
            .fund(&h.sandbox, &mut state, maximum_allocation(&h.sandbox), 402)
            .await,
        Err(FundingError::Invalid(_))
    ));
}
#[tokio::test]
async fn stale_replica_cannot_overwrite_newer_funding_state() {
    let h = Harness::new();
    h.fund(100).await.unwrap();
    let mut stale = h.saved().await;
    h.adapter.settle(&h.sandbox, at(110)).await.unwrap();
    stale.last_error = Some("stale".into());
    assert_eq!(h.state.save(&mut stale).await, Err(FundingError::Conflict));
    assert!(h.saved().await.stopped);
}
#[tokio::test]
async fn disabled_adapter_makes_no_external_calls() {
    let h = Harness::new();
    let adapter = NoopFundingAdapter;
    assert_eq!(
        adapter.ensure_coverage(&h.sandbox, at(100)).await.unwrap(),
        None
    );
    adapter.settle(&h.sandbox, at(101)).await.unwrap();
    assert_eq!(adapter.renew_due(at(400)).await.unwrap(), 0);
    assert!(h.state.values.lock().unwrap().is_empty());
    assert!(h.provider.requests.lock().unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn funding_sweep_shutdown_cancels_pending_wait_without_an_extra_tick() {
    let (stop, receiver) = tokio::sync::watch::channel(false);
    let worker = FundingRenewalWorker::new(Arc::new(NoopFundingAdapter)).spawn(receiver);
    tokio::task::yield_now().await;
    stop.send(true).unwrap();
    worker.await.unwrap();
}

#[tokio::test]
async fn disk_only_receipt_cannot_authorize_a_delayed_compute_start() {
    let h = Harness::new();
    h.fund(100).await.unwrap();
    let mut pending = h.sandbox.clone();
    pending.runtime = None;
    *h.state.sandbox.lock().unwrap() = Some(pending);
    h.adapter.renew_due(at(370)).await.unwrap();
    let state = h.saved().await;
    assert!(!state.current.unwrap().allocation.running);
    let deadlines = h.control.deadlines.lock().unwrap().len();
    assert!(matches!(h.fund(380).await, Err(FundingError::Unfunded(_))));
    assert_eq!(h.control.deadlines.lock().unwrap().len(), deadlines);
}

#[tokio::test]
async fn excluded_adapter_uses_ordinary_unbilled_lifecycle() {
    let adapter = excluded_funding();
    let sandbox = sandbox();
    assert_eq!(
        adapter.ensure_coverage(&sandbox, at(100)).await.unwrap(),
        None
    );
    adapter.settle(&sandbox, at(101)).await.unwrap();
    assert_eq!(adapter.renew_due(at(400)).await.unwrap(), 0);
}
