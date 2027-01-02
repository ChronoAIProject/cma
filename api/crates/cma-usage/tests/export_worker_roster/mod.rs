use std::sync::{Arc, Mutex};

use cma_usage::{
    allocated_delivery::{DeliveryAttempt, DeliveryOutcome},
    allocated_outbox::FrozenUsageEvent,
    allocated_transport::{Cursor, Receipt, TransportError},
    completeness_delivery_storage::{CompletenessAttempt, CompletenessResult},
    delivery_worker_rules::*,
    export_store::UsageExportStore,
    export_transport::UsageTransport,
    export_worker::{SweepCursor, UsageExporter},
};

#[test]
fn worker_passes_the_exact_namespace_receipt_and_outcomes() {
    assert!(export_namespace_matches("cma-staging", "cma-staging"));
    assert!(!export_namespace_matches("cma-staging", "cma-live"));
    assert!(matches!(event_lookup(true, Ok(Some(73))), EventLookup::AuditReceipt(73)));
    assert!(matches!(event_lookup(false, Ok(Some(74))), EventLookup::UseReceipt(74)));
    assert!(!audit_cursor_covers(16, 17));
    assert!(audit_cursor_covers(17, 17));
    assert!(matches!(
        statement_response::<u64>(&Err(TransportError::Prerequisite)),
        (cma_usage::completeness_delivery::StatementDelivery::Prerequisite, None)
    ));
    assert!(matches!(
        event_delivery::<u64>(Err(TransportError::RateLimited(97))),
        EventDelivery::Retry { delay: Some(97), reason: "rate_limited" }
    ));
    assert!(matches!(
        event_delivery::<u64>(Err(TransportError::Forbidden)),
        EventDelivery::FenceProducerAndStop
    ));
}

struct Fixture(Arc<Mutex<Vec<&'static str>>>);

#[async_trait::async_trait]
impl UsageExportStore for Fixture {
    type Error = &'static str;

    fn namespace(&self) -> &str { "cma-staging" }
    fn completeness_enabled(&self) -> bool { true }
    fn completeness_conflict() -> Self::Error { "conflict" }

    async fn producer_blocked(&self, _: &str) -> Result<bool, Self::Error> { Ok(false) }
    async fn export_streams(&self, _: &str) -> Result<Vec<String>, Self::Error> {
        Ok(vec!["first".into(), "next".into()])
    }

    async fn claim_delivery(&self, stream: &str, destination: &str) -> Result<Option<DeliveryAttempt>, Self::Error> {
        assert_eq!(stream, "first");
        self.0.lock().unwrap().push("claim first");
        Ok(Some(DeliveryAttempt {
            event: FrozenUsageEvent {
                event_id: "event".into(), stream_id: stream.into(), namespace: self.namespace().into(),
                sequence: 1, digest: String::new(), produced_at_ms: 0, payload: vec![], receipt_payer: None,
            },
            destination: destination.into(), attempt_id: "attempt".into(), generation: 1,
            audit: false, retained_receipt: None,
        }))
    }

    async fn finish_delivery(&self, attempt: &DeliveryAttempt, outcome: DeliveryOutcome) -> Result<bool, Self::Error> {
        assert_eq!(attempt.event.stream_id, "first");
        assert!(matches!(outcome, DeliveryOutcome::ProducerForbidden));
        self.0.lock().unwrap().push("fence first");
        Ok(true)
    }

    async fn event_digest(&self, _: &str, _: u64) -> Result<Option<String>, Self::Error> {
        panic!("a forbidden receipt ends the lookup before inspecting a cursor")
    }
    async fn completeness_source_page(&self, _: &str) -> Result<Vec<String>, Self::Error> {
        Ok(vec!["source".into(), "later".into()])
    }
    async fn backfill_completeness(&self, stream: &str) -> Result<bool, Self::Error> {
        assert_eq!(stream, "source");
        self.0.lock().unwrap().push("backfill first");
        Ok(true)
    }
    async fn rebuild_measured_completeness(&self) -> Result<(), Self::Error> {
        self.0.lock().unwrap().push("rebuild");
        Ok(())
    }
    async fn completeness_delivery_page(&self, _: &str) -> Result<Vec<String>, Self::Error> {
        self.0.lock().unwrap().push("statement page");
        Ok(vec![])
    }
    async fn claim_completeness(&self, _: &str, _: &str) -> Result<Option<CompletenessAttempt>, Self::Error> {
        panic!("there is no statement page")
    }
    async fn finish_completeness(&self, _: &CompletenessAttempt, _: CompletenessResult) -> Result<(), Self::Error> {
        panic!("there is no statement attempt")
    }
}

struct ForbiddenReceipt;

#[async_trait::async_trait]
impl UsageTransport for ForbiddenReceipt {
    async fn submit(&self, _: &FrozenUsageEvent) -> Result<Receipt, TransportError> {
        panic!("producer refusal never submits")
    }
    async fn receipt(&self, event: &str) -> Result<Option<Receipt>, TransportError> {
        assert_eq!(event, "event");
        Err(TransportError::Forbidden)
    }
    async fn cursor(&self, _: &str) -> Result<Option<Cursor>, TransportError> {
        panic!("producer refusal never inspects the cursor")
    }
}

#[tokio::test]
async fn worker_records_producer_refusal_before_stopping() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let worker = UsageExporter::new(Fixture(calls.clone()), "cma-staging", || {
        Ok((Arc::new(ForbiddenReceipt), "destination".into()))
    }).unwrap();
    worker.tick(&mut SweepCursor::default()).await.unwrap();
    assert_eq!(
        *calls.lock().unwrap(),
        ["claim first", "fence first", "backfill first", "rebuild", "statement page"]
    );
}

#[test]
fn receipt_wake_requires_a_newly_persisted_matching_payer() {
    use cma_usage::delivery_worker_rules::receipt_wake_payer;

    for (audit, accepted, recorded, issuer, expected) in [
        (false, true, true, "nyxid", Some("account")),
        (true, true, true, "nyxid", None),
        (false, false, true, "nyxid", None),
        (false, true, false, "nyxid", None),
        (false, true, true, "other", None),
    ] {
        assert_eq!(
            receipt_wake_payer(audit, accepted, recorded, issuer, Some(("nyxid", "account"))),
            expected,
        );
    }
}
