use async_trait::async_trait;
use cma_sandbox_ops::funding::*;
use layer2_core::{SandboxId, sandbox::Sandbox, sandbox_usage::UsageEvent};
use std::{
    sync::Arc,
    time::{Duration, SystemTime},
};

use super::funding_fixture as fixture;
#[path = "../../src/funding/tests/support.rs"]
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

#[tokio::test]
async fn evidence_failure_does_not_discard_newly_confirmed_coverage() {
    let h = Harness::new();
    h.fund(100).await.unwrap();
    h.fund(370).await.unwrap();
    h.state
        .events
        .lock()
        .unwrap()
        .push(event(&h.sandbox, 1, 100, 400));
    h.provider.lose_evidence.store(true, Ordering::SeqCst);
    assert_eq!(h.adapter.renew_due(at(401)).await.unwrap(), 1);
    assert_eq!(h.saved().await.current.unwrap().covered_until, 700);
    assert_eq!(h.saved().await.windows.len(), 2);
}

#[tokio::test]
async fn purged_sandbox_recovers_committed_pending_receipt_without_new_admission() {
    let h = pending().await;
    let original = h.saved().await;
    let pending = original.pending.clone().unwrap();
    let receipt = h.provider.receipts.lock().unwrap()[&pending.request_id].clone();
    assert_eq!(h.adapter.renew_due(at(500)).await.unwrap(), 1);
    let recovered = h.saved().await;
    assert!(recovered.pending.is_none());
    assert_eq!(recovered.current.as_ref(), Some(&receipt));
    assert_eq!(recovered.windows.len(), 1);
    assert_eq!(recovered.windows[0].window, receipt);
    assert!(recovered.windows[0].evidence.is_none());
    assert_eq!(recovered.operation_id, original.operation_id);
    assert_eq!(recovered.runtime_generation, original.runtime_generation);
    assert_eq!(h.provider.quotes.load(Ordering::SeqCst), 1);
    assert_eq!(h.provider.requests.lock().unwrap().as_slice(), &[pending]);
    assert!(h.provider.evidence.lock().unwrap().is_empty());
    no_controls(&h);
    assert_eq!(recovered.retry_at, 560);
    h.adapter.renew_due(at(561)).await.unwrap();
    assert_eq!(h.saved().await.windows.len(), 1);
    assert_eq!(h.provider.recoveries.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn missing_recovery_rejects_local_identity_and_predecessor_conflicts_before_lookup() {
    for field in [
        "owner",
        "sandbox",
        "generation",
        "operation",
        "quote",
        "predecessor",
    ] {
        let h = pending().await;
        let mut original = h.saved().await;
        let request = original.pending.as_mut().unwrap();
        match field {
            "owner" => request.owner_id = "foreign".into(),
            "sandbox" => request.sandbox_id = "foreign".into(),
            "generation" => request.runtime_generation += 1,
            "operation" => request.operation_id = "foreign".into(),
            "quote" => request.quote_id = "foreign".into(),
            "predecessor" => request.previous_window_id = Some("foreign".into()),
            _ => unreachable!(),
        }
        h.state.save(&mut original).await.unwrap();
        assert!(
            matches!(
                h.adapter.reconcile(original.clone(), at(500)).await,
                Err(FundingError::Invalid(_))
            ),
            "{field}"
        );
        let saved = h.saved().await;
        assert_eq!(saved.pending, original.pending, "{field}");
        assert_eq!(saved.current, original.current, "{field}");
        assert_eq!(saved.windows, original.windows, "{field}");
        assert_eq!(h.provider.recoveries.lock().unwrap().len(), 1, "{field}");
        assert!(h.provider.evidence.lock().unwrap().is_empty());
        no_controls(&h);
    }
}

#[tokio::test]
async fn failed_or_uncertain_adoption_never_sends_unconfirmed_state_and_restart_is_idempotent() {
    for committed in [false, true] {
        let h = pending().await;
        h.state
            .events
            .lock()
            .unwrap()
            .push(event(&h.sandbox, 1, 100, 400));
        if committed {
            h.state.lose_adoption_ack.store(true, Ordering::SeqCst);
        } else {
            h.state.fail_adoption.store(true, Ordering::SeqCst);
        }
        assert_eq!(h.adapter.renew_due(at(500)).await.unwrap(), 0);
        let saved = h.saved().await;
        assert_eq!(saved.pending.is_none(), committed);
        assert_eq!(saved.windows.len(), usize::from(committed));
        assert!(h.provider.evidence.lock().unwrap().is_empty());
        let restarted =
            ProviderFundingAdapter::new(h.provider.clone(), h.state.clone(), h.control.clone());
        restarted.renew_due(at(561)).await.unwrap();
        restarted.renew_due(at(622)).await.unwrap();
        assert!(h.saved().await.pending.is_none());
        assert!(h.saved().await.windows.is_empty());
        assert_eq!(h.provider.requests.lock().unwrap().len(), 1);
        assert_eq!(h.provider.evidence.lock().unwrap().len(), 1);
        no_controls(&h);
    }
}

#[tokio::test]
async fn non_cohort_generation_remains_unbilled_across_retry_restart_and_sweep() {
    let mut h = Harness::new();
    *h.provider.fail_quote.lock().unwrap() = Some(FundingError::NotEnrolled);
    h.sandbox.runtime = None;
    assert_eq!(h.fund(100).await.unwrap(), None);
    let state = h.saved().await;
    assert_eq!(state.unbilled_generation, Some(1));
    assert!(state.quote.is_none() && state.pending.is_none() && state.current.is_none());
    assert!(state.windows.is_empty() && state.last_error.is_none());
    assert_eq!(state.attempts, 0);

    // A later outage or flag enablement cannot enroll an already free runtime.
    *h.provider.fail_quote.lock().unwrap() = Some(transient());
    h.adapter = ProviderFundingAdapter::new(h.provider.clone(), h.state.clone(), h.control.clone());
    h.sandbox.runtime = sandbox().runtime;
    assert_eq!(h.fund(200).await.unwrap(), None);
    h.adapter.settle(&h.sandbox, at(201)).await.unwrap();
    assert_eq!(h.adapter.renew_due(at(500)).await.unwrap(), 0);
    h.adapter.reconcile(state, at(500)).await.unwrap();
    assert_eq!(h.provider.quotes.load(Ordering::SeqCst), 1);
    assert!(h.provider.requests.lock().unwrap().is_empty());
    assert!(h.provider.receipts.lock().unwrap().is_empty());
    assert!(h.provider.evidence.lock().unwrap().is_empty());
    assert!(h.control.deadlines.lock().unwrap().is_empty());
    assert!(h.control.pauses.lock().unwrap().is_empty());
}

#[tokio::test]
async fn old_reservation_recovery_failure_cannot_pause_a_replacement_runtime() {
    let h = Harness::new();
    h.provider.lose_reserve.store(true, Ordering::SeqCst);
    assert!(h.fund(100).await.is_err());
    let pending = h.saved().await.pending.unwrap();
    *h.state.sandbox.lock().unwrap() = Some(replacement(&h.sandbox));
    h.control.pauses.lock().unwrap().clear();
    h.provider.fail_recover.store(true, Ordering::SeqCst);

    assert_eq!(h.adapter.renew_due(at(110)).await.unwrap(), 0);

    assert!(h.control.pauses.lock().unwrap().is_empty());
    assert!(h.control.deadlines.lock().unwrap().is_empty());
    let failed = h.saved().await;
    assert_eq!(failed.pending.as_ref(), Some(&pending));
    assert!(failed.retry_at > 110 && failed.last_error.is_some());
    h.provider.fail_recover.store(false, Ordering::SeqCst);
    assert_eq!(h.adapter.renew_due(at(failed.retry_at)).await.unwrap(), 1);
    assert!(h.saved().await.pending.is_none());
    assert_eq!(
        h.saved().await.current.unwrap().request_id,
        pending.request_id
    );
    assert_eq!(h.provider.requests.lock().unwrap().len(), 1);
    assert!(h.control.deadlines.lock().unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn funding_sweep_shutdown_cancels_pending_wait_without_an_extra_tick() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Default)]
    struct Sweep {
        calls: AtomicUsize,
        entered: tokio::sync::Notify,
    }

    #[async_trait]
    impl SandboxFundingAdapter for Sweep {
        async fn ensure_coverage(
            &self,
            _: &Sandbox,
            _: SystemTime,
        ) -> Result<Option<u64>, FundingError> {
            unreachable!()
        }

        async fn settle(&self, _: &Sandbox, _: SystemTime) -> Result<(), FundingError> {
            unreachable!()
        }

        async fn renew_due(&self, _: SystemTime) -> Result<usize, FundingError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.entered.notify_one();
            std::future::pending().await
        }
    }

    let sweep = Arc::new(Sweep::default());
    let (stop, receiver) = tokio::sync::watch::channel(false);
    let worker = FundingRenewalWorker::new(sweep.clone()).spawn(receiver);
    sweep.entered.notified().await;
    stop.send(true).unwrap();
    tokio::time::timeout(Duration::from_secs(1), worker)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(sweep.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn evidence_is_frozen_before_send_and_cursor_survives_restart() {
    let h = Harness::new();
    h.fund(100).await.unwrap();
    h.fund(370).await.unwrap();
    *h.state.sandbox.lock().unwrap() = None;
    *h.state.events.lock().unwrap() = vec![
        event(&h.sandbox, 1, 90, 350),
        event(&h.sandbox, 2, 350, 450),
    ];
    assert_eq!(
        h.adapter.reconcile(h.saved().await, at(400)).await,
        Err(FundingError::Invalid(
            "retained usage cannot attest the future".into()
        ))
    );
    assert!(h.provider.evidence.lock().unwrap().is_empty());

    h.provider.lose_evidence.store(true, Ordering::SeqCst);
    assert_eq!(
        h.adapter.reconcile(h.saved().await, at(450)).await,
        Err(transient())
    );
    let saved = h.saved().await;
    assert_eq!(saved.evidence_cursor, 0);
    let frozen = saved.windows[0].evidence.clone().unwrap();
    h.state
        .events
        .lock()
        .unwrap()
        .push(event(&h.sandbox, 3, 450, 700));
    let restarted =
        ProviderFundingAdapter::new(h.provider.clone(), h.state.clone(), h.control.clone());
    restarted.reconcile(h.saved().await, at(700)).await.unwrap();

    assert!(h.saved().await.windows.is_empty());
    assert_eq!(h.saved().await.evidence_cursor, 3);
    let sent = h.provider.evidence.lock().unwrap();
    assert_eq!(sent.len(), 3);
    assert_eq!(sent[0], frozen);
    assert_eq!(sent[0], sent[1]);
    assert_eq!(sent[2].intervals[0], sent[0].intervals[1]);
}

#[tokio::test]
async fn generation_change_waits_for_coverage_and_evidence_then_requotes() {
    let mut h = Harness::new();
    assert_eq!(h.fund(100).await.unwrap(), Some(400));
    let first_operation = h.saved().await.operation_id;
    h.adapter.settle(&h.sandbox, at(110)).await.unwrap();
    h.sandbox = replacement(&h.sandbox);
    let retained = FundingError::Retryable(
        "prior coverage and retained evidence must finish before replacement".into(),
    );
    assert_eq!(h.fund(120).await, Err(retained.clone()));
    assert_eq!(h.fund(401).await, Err(retained));
    assert_eq!(h.provider.quotes.load(Ordering::SeqCst), 1);
    assert_eq!(h.saved().await.runtime_generation, 1);

    h.state
        .events
        .lock()
        .unwrap()
        .push(event(&h.sandbox, 1, 100, 400));
    *h.state.sandbox.lock().unwrap() = None;
    h.adapter.reconcile(h.saved().await, at(410)).await.unwrap();
    assert_eq!(h.saved().await.evidence_cursor, 1);
    assert!(h.saved().await.windows.is_empty());

    h.provider.now.store(410, Ordering::SeqCst);
    assert_eq!(h.fund(410).await.unwrap(), Some(710));
    let saved = h.saved().await;
    assert_eq!(saved.runtime_generation, 2);
    assert!(!saved.stopped);
    assert_eq!(serde_json::to_value(&saved).unwrap()["window_slot"], 1);
    assert_ne!(saved.operation_id, first_operation);
    assert_eq!(h.provider.quotes.load(Ordering::SeqCst), 2);

    h.sandbox.runtime.as_mut().unwrap().provision_generation = Some(4);
    h.sandbox.lifecycle.runtime_generation_high_water = 4;
    assert_eq!(
        h.fund(411).await,
        Err(FundingError::Invalid(
            "NyxID requires the next consecutive funded runtime generation".into()
        ))
    );
    assert_eq!(h.saved().await.runtime_generation, 2);
    assert_eq!(h.provider.quotes.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn stale_stop_callback_cannot_mark_new_generation_funding_stopped() {
    let mut h = Harness::new();
    h.fund(100).await.unwrap();
    let old = h.sandbox.clone();
    h.state
        .events
        .lock()
        .unwrap()
        .push(event(&old, 1, 100, 400));
    *h.state.sandbox.lock().unwrap() = None;
    h.adapter.reconcile(h.saved().await, at(401)).await.unwrap();
    h.sandbox = replacement(&old);
    h.provider.now.store(401, Ordering::SeqCst);
    assert_eq!(h.fund(401).await.unwrap(), Some(701));
    let admitted = h.saved().await;

    h.adapter.settle(&old, at(410)).await.unwrap();

    assert_eq!(h.saved().await, admitted);
    assert_eq!(h.fund(411).await.unwrap(), Some(701));
}

#[tokio::test]
async fn reservation_slot_is_stable_after_reload_and_preserves_legacy_operation() {
    let operation = "2a26450a-2a30-4e86-a063-516d33e95077";
    for source_fence in [None, Some(1)] {
        let mut requests = Vec::new();
        for _ in 0..2 {
            let h = Harness::new();
            let mut stored: SandboxBillingState = serde_json::from_value(serde_json::json!({
                "sandbox_id": h.sandbox.id.as_str(),
                "owner_id": h.sandbox.owner.as_str(),
                "revision": 0,
                "source_operation": "fixture-create",
                "source_fence": source_fence,
                "operation_id": operation,
                "runtime_generation": 1,
                "coverage_start": 0,
                "windows": [],
                "evidence_cursor": 0,
                "stopped": false,
                "retry_at": 0,
                "attempts": 0,
            }))
            .unwrap();
            h.state.save(&mut stored).await.unwrap();
            assert_eq!(h.fund(100).await.unwrap(), Some(400));
            let stored = h.saved().await;
            assert_eq!(stored.operation_id, operation);
            let first = stored.current.as_ref().unwrap().request_id.clone();
            assert_eq!(uuid::Uuid::parse_str(&first).unwrap().get_version_num(), 4);
            let encoded = serde_json::to_value(&stored).unwrap();
            assert_eq!(encoded["window_slot"], 1);
            assert_eq!(encoded["source_fence"], serde_json::json!(source_fence));
            let reloaded = serde_json::from_value(encoded).unwrap();
            h.state
                .values
                .lock()
                .unwrap()
                .insert(h.sandbox.id.to_string(), reloaded);
            let restarted =
                ProviderFundingAdapter::new(h.provider.clone(), h.state.clone(), h.control.clone());
            assert_eq!(
                restarted
                    .ensure_coverage(&h.sandbox, at(370))
                    .await
                    .unwrap(),
                Some(700)
            );
            let next = h.saved().await;
            assert_eq!(next.operation_id, operation);
            let encoded = serde_json::to_value(&next).unwrap();
            assert_eq!(encoded["window_slot"], 2);
            assert_eq!(encoded["source_fence"], serde_json::json!(source_fence));
            let second = next.current.unwrap().request_id;
            assert_ne!(first, second);
            requests.push((first, second));
        }
        assert_eq!(requests[0], requests[1]);
    }
}

#[tokio::test]
async fn malformed_evidence_and_receipts_are_rejected_without_send() {
    for (case, detail) in [
        ("owner", "retained usage revision or owner differs"),
        ("sandbox", "retained usage revision or owner differs"),
        ("revision", "retained usage revision or owner differs"),
        ("quantity", "retained usage arithmetic differs"),
        ("negative", "negative retained interval"),
        ("future", "retained usage cannot attest the future"),
        ("gap", "retained usage leaves a gap or overlap"),
        (
            "allocation",
            "observed allocation exceeds confirmed funding",
        ),
        ("limit", "funded window exceeds evidence interval limit"),
    ] {
        let h = Harness::new();
        assert_eq!(h.fund(100).await.unwrap(), Some(400));
        *h.state.sandbox.lock().unwrap() = None;
        let mut row = event(&h.sandbox, 1, 100, 400);
        let events = match case {
            "owner" => {
                row.owner = layer2_core::SubjectId("foreign".into());
                vec![row]
            }
            "sandbox" => {
                row.sandbox_id = SandboxId("foreign".into());
                vec![row]
            }
            "revision" => {
                row.revision = 2;
                vec![row]
            }
            "quantity" => {
                row.quantity.cpu_millis_seconds += 1;
                vec![row]
            }
            "negative" => {
                row.started_at = 401;
                vec![row]
            }
            "future" => vec![event(&h.sandbox, 1, 100, 402)],
            "gap" => vec![
                event(&h.sandbox, 1, 100, 200),
                event(&h.sandbox, 2, 201, 400),
            ],
            "allocation" => {
                row.allocation.cpu_millis += 1;
                row.quantity = row.allocation.usage(300).unwrap();
                vec![row]
            }
            "limit" => (1..=1025)
                .map(|revision| event(&h.sandbox, revision, 100, 100))
                .collect(),
            _ => unreachable!(),
        };
        *h.state.events.lock().unwrap() = events;
        assert_eq!(
            h.adapter.reconcile(h.saved().await, at(401)).await,
            Err(FundingError::Invalid(detail.into())),
            "{case}"
        );
        let saved = h.saved().await;
        assert_eq!(saved.evidence_cursor, 0, "{case}");
        assert_eq!(saved.windows.len(), 1, "{case}");
        assert!(saved.windows[0].evidence.is_none(), "{case}");
        assert!(h.provider.evidence.lock().unwrap().is_empty(), "{case}");
    }

    for field in [
        "owner",
        "quote",
        "generation",
        "allocation",
        "duration",
        "identity",
    ] {
        let h = pending().await;
        let before = h.saved().await;
        let request_id = &before.pending.as_ref().unwrap().request_id;
        {
            let mut receipts = h.provider.receipts.lock().unwrap();
            let receipt = receipts.get_mut(request_id).unwrap();
            match field {
                "owner" => receipt.owner_id = "foreign".into(),
                "quote" => receipt.quote_id = "foreign".into(),
                "generation" => receipt.runtime_generation += 1,
                "allocation" => receipt.allocation.disk_gib += 1,
                "duration" => receipt.covered_until = receipt.covered_from,
                "identity" => receipt.request_id = "foreign".into(),
                _ => unreachable!(),
            }
        }
        assert_eq!(
            h.adapter.reconcile(before.clone(), at(400)).await,
            Err(FundingError::Invalid(
                "receipt differs from persisted request or coverage".into()
            )),
            "{field}"
        );
        let saved = h.saved().await;
        assert_eq!(saved.pending, before.pending, "{field}");
        assert_eq!(saved.current, before.current, "{field}");
        assert!(saved.windows.is_empty(), "{field}");
        assert!(h.provider.evidence.lock().unwrap().is_empty(), "{field}");
        no_controls(&h);
    }
}

#[tokio::test]
async fn missing_evidence_rate_limit_extends_only_the_current_revision() {
    let h = Harness::new();
    assert_eq!(h.fund(100).await.unwrap(), Some(400));
    *h.state.sandbox.lock().unwrap() = None;
    h.state
        .events
        .lock()
        .unwrap()
        .push(event(&h.sandbox, 1, 100, 400));
    *h.provider.fail_evidence.lock().unwrap() = Some(FundingError::RateLimited(90));

    assert_eq!(
        h.adapter.reconcile(h.saved().await, at(401)).await,
        Err(FundingError::RateLimited(90))
    );
    let saved = h.saved().await;
    assert_eq!(saved.retry_at, 491);
    assert_eq!(saved.evidence_cursor, 0);
    let frozen = saved.windows[0].evidence.clone().unwrap();
    assert_eq!(h.adapter.renew_due(at(490)).await.unwrap(), 0);
    assert_eq!(
        h.provider.evidence.lock().unwrap().as_slice(),
        std::slice::from_ref(&frozen)
    );
    assert_eq!(h.adapter.renew_due(at(491)).await.unwrap(), 1);
    assert_eq!(h.saved().await.evidence_cursor, 1);
    assert!(h.saved().await.windows.is_empty());
    assert_eq!(
        h.provider.evidence.lock().unwrap().as_slice(),
        &[frozen.clone(), frozen]
    );

    let h = Harness::new();
    h.fund(100).await.unwrap();
    *h.state.sandbox.lock().unwrap() = None;
    h.state
        .events
        .lock()
        .unwrap()
        .push(event(&h.sandbox, 1, 100, 400));
    *h.provider.fail_evidence.lock().unwrap() = Some(FundingError::RateLimited(90));
    let original = h.saved().await;
    let gate = Arc::new(tokio::sync::Barrier::new(2));
    *h.state.load_barrier.lock().unwrap() = Some(gate.clone());
    let adapter = h.adapter.clone();
    let stale = tokio::spawn(async move { adapter.reconcile(original, at(401)).await });
    gate.wait().await;
    let mut winner = h.saved().await;
    winner.retry_at = 700;
    h.state.save(&mut winner).await.unwrap();
    gate.wait().await;

    assert_eq!(stale.await.unwrap(), Err(FundingError::Conflict));
    assert_eq!(h.saved().await, winner);
}

#[tokio::test]
async fn invalid_quote_never_reserves_or_installs_a_deadline() {
    for field in [
        "owner", "sandbox", "running", "cpu", "memory", "disk", "cutoff",
    ] {
        let h = Harness::new();
        let initial = SandboxBillingState::new(&h.sandbox, 1);
        let mut quote = FundingQuote {
            quote_id: "observed-quote".into(),
            owner_id: initial.owner_id,
            sandbox_id: initial.sandbox_id,
            maximum_allocation: maximum_allocation(&h.sandbox),
            accept_before: 101,
            receipt: serde_json::Value::Null,
        };
        match field {
            "owner" => quote.owner_id.push_str("-other"),
            "sandbox" => quote.sandbox_id.push_str("-other"),
            "running" => quote.maximum_allocation.running = false,
            "cpu" => quote.maximum_allocation.cpu_millis += 1,
            "memory" => quote.maximum_allocation.memory_mib += 1,
            "disk" => quote.maximum_allocation.disk_gib += 1,
            "cutoff" => quote.accept_before = 100,
            _ => unreachable!(),
        }
        *h.provider.quoted.lock().unwrap() = Some(quote);
        assert!(
            matches!(h.fund(100).await, Err(FundingError::Invalid(_))),
            "{field}"
        );
        assert_eq!(h.provider.quotes.load(Ordering::SeqCst), 1, "{field}");
        assert!(h.provider.requests.lock().unwrap().is_empty(), "{field}");
        let saved = h.saved().await;
        assert!(saved.pending.is_none() && saved.quote.is_none(), "{field}");
        assert!(h.control.deadlines.lock().unwrap().is_empty(), "{field}");
        assert_eq!(h.control.pauses.lock().unwrap().len(), 1, "{field}");
    }
}
