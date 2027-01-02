use crate::{
    allocated_delivery::{DeliveryAttempt, DeliveryOutcome},
    allocated_delivery_rules::delivery_retained_receipt,
    allocated_outbox::FrozenUsageEvent,
    allocated_transport::{self as contract, Cursor, Receipt, TransportError},
    completeness_delivery::{delivery_disposition, StatementDisposition},
    completeness_delivery_storage::CompletenessResult,
    delivery_worker_rules::{
        audit_cursor_covers, event_delivery, event_lookup, export_namespace_matches,
        receipt_wake_payer, statement_response, EventDelivery, EventLookup,
    },
    export_store::UsageExportStore,
    export_transport::UsageTransport,
    usage_delivery_reconciliation::{self, CursorInspectionError},
};
use cma_types::SubjectId;
use std::{sync::Arc, time::Duration};
use tokio::sync::mpsc;

pub struct UsageExporter<Store> {
    store: Store,
    transport: Arc<dyn UsageTransport>,
    destination: String,
    credit_receipts: Option<(String, mpsc::Sender<SubjectId>)>,
}

#[derive(Default)]
pub struct SweepCursor {
    events: String,
    completeness: String,
    source: String,
}

impl<Store: UsageExportStore> UsageExporter<Store> {
    // formal: core — Check the capture namespace before preparing the original transport. | delivery_worker_rules::export_namespace_matches
    pub fn new(
        store: Store,
        namespace: &str,
        prepare: impl FnOnce() -> Result<(Arc<dyn UsageTransport>, String), String>,
    ) -> Result<Self, String> {
        if !export_namespace_matches(store.namespace(), namespace) {
            return Err("usage export namespace differs from capture".into());
        }
        let (transport, destination) = prepare()?;
        Ok(Self { store, transport, destination, credit_receipts: None })
    }

    #[cfg(feature = "test-support")]
    // formal: no decision — Store the test-supplied handle, transport and destination.
    pub fn for_test(store: Store, destination: String, transport: Arc<dyn UsageTransport>) -> Self {
        Self { store, transport, destination, credit_receipts: None }
    }

    // formal: no decision — Retain the supplied issuer and standing refresh sender.
    pub fn with_credit_receipts(mut self, issuer: String, sender: mpsc::Sender<SubjectId>) -> Self {
        self.credit_receipts = Some((issuer, sender));
        self
    }

    // formal: blocked — Tokio supplies the five-second clock, shutdown watch and worker task around the proved delivery plan. | export_worker_roster::worker_records_producer_refusal_before_stopping
    pub fn spawn(
        self,
        mut stop: tokio::sync::watch::Receiver<bool>,
    ) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            let mut ticks = tokio::time::interval(Duration::from_secs(5));
            ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut cursor = SweepCursor::default();
            loop {
                tokio::select! {
                    _ = stop.changed() => break,
                    _ = ticks.tick() => {
                        tokio::select! {
                            _ = stop.changed() => break,
                            result = self.tick(&mut cursor) => {
                                if result.is_err() { tracing::warn!("usage evidence delivery remains pending"); }
                            }
                        }
                    }
                }
            }
        })
    }

    // formal: core — Run the original sweeps and preserve the first event error. | delivery_worker_rules::event_delivery
    pub async fn tick(
        &self,
        cursor: &mut SweepCursor,
    ) -> Result<(), Store::Error> {
        let result = self.sweep(&mut cursor.events).await;
        if self.store.completeness_enabled() {
            if let Err(error) = self.sweep_completeness_source(&mut cursor.source).await {
                tracing::warn!(%error, "usage completeness source remains pending");
            }
            if let Err(error) = self.store.rebuild_measured_completeness().await {
                tracing::warn!(%error, "usage completeness repair remains pending");
            }
            if let Err(error) = self.sweep_completeness(&mut cursor.completeness).await {
                tracing::warn!(%error, "usage completeness delivery remains pending");
            }
        }
        result
    }

    // formal: core — Classify the actual validated receipt and finish custody before stopping on producer refusal. | delivery_worker_rules::event_delivery
    pub async fn sweep(
        &self,
        after: &mut String,
    ) -> Result<(), Store::Error> {
        if self.store.producer_blocked(&self.destination).await? {
            return Ok(());
        }
        let streams = self.store.export_streams(after).await?;
        if streams.is_empty() {
            after.clear();
            return Ok(());
        }
        for stream in streams {
            *after = stream.clone();
            let attempt = match self.store.claim_delivery(&stream, &self.destination).await {
                Ok(Some(attempt)) => attempt,
                Ok(None) => continue,
                Err(_) => {
                    tracing::warn!("usage stream delivery held");
                    continue;
                }
            };
            let result = tokio::time::timeout(Duration::from_secs(60), self.deliver(&attempt))
                .await
                .unwrap_or(Err(TransportError::Unavailable));
            let result = result.and_then(|receipt| {
                receipt.validate(&attempt.event)?;
                let retained = attempt.retained_receipt.as_ref().map(Receipt::fields);
                if !delivery_retained_receipt(retained.as_ref(), receipt.fields()) {
                    return Err(TransportError::Conflict);
                }
                Ok(receipt)
            });
            let outcome = match event_delivery(result) {
                EventDelivery::Accepted(receipt) => DeliveryOutcome::Accepted(receipt),
                EventDelivery::Hold(reason) => DeliveryOutcome::Hold(reason),
                EventDelivery::FenceProducerAndStop => {
                    self.store.finish_delivery(&attempt, DeliveryOutcome::ProducerForbidden).await?;
                    break;
                }
                EventDelivery::Retry { delay, reason } => {
                    let seconds = usage_delivery_reconciliation::retry_seconds(
                        attempt.generation,
                        delay,
                        uuid::Uuid::new_v4().as_bytes()[0],
                    );
                    DeliveryOutcome::Retry { seconds, reason }
                }
            };
            let accepted = matches!(&outcome, DeliveryOutcome::Accepted(_));
            let recorded = self.store.finish_delivery(&attempt, outcome).await?;
            if let Some((issuer, sender)) = &self.credit_receipts {
                let payer = attempt.event.receipt_payer.as_ref().map(|(issuer, payer)| {
                    (issuer.as_str(), payer.as_str())
                });
                if let Some(payer) = receipt_wake_payer(attempt.audit, accepted, recorded, issuer, payer) {
                    let _ = sender.try_send(SubjectId::new(payer));
                }
            }
        }
        Ok(())
    }

    // formal: blocked — The async MongoDB store port obtains the next source page and stops on its first work result. | export_worker_roster::worker_records_producer_refusal_before_stopping
    async fn sweep_completeness_source(
        &self,
        after: &mut String,
    ) -> Result<(), Store::Error> {
        let ids = self.store.completeness_source_page(after).await?;
        if ids.is_empty() {
            after.clear();
            return Ok(());
        }
        for id in ids {
            *after = id.clone();
            if self.store.backfill_completeness(&id).await? {
                break;
            }
        }
        Ok(())
    }

    // formal: core — Pass the actual statement result and provider delay to the proved disposition before finishing. | delivery_worker_rules::statement_response
    pub async fn sweep_completeness(
        &self,
        after: &mut String,
    ) -> Result<(), Store::Error> {
        if self.store.producer_blocked(&self.destination).await? {
            return Ok(());
        }
        let ids = self.store.completeness_delivery_page(after).await?;
        if ids.is_empty() {
            after.clear();
            return Ok(());
        }
        for id in ids {
            *after = id.clone();
            let Some(attempt) = self
                .store
                .claim_completeness(&id, &self.destination)
                .await?
            else {
                continue;
            };
            let result = async {
                let receipt = match self.transport.completeness_receipt(&id).await? {
                    Some(receipt) => receipt,
                    None => self.transport.submit_completeness(&attempt).await?,
                };
                if !receipt.validates(&attempt) {
                    return Err(TransportError::Conflict);
                }
                Ok(receipt)
            }
            .await;
            let (delivery, retry_after) = statement_response(&result);
            let outcome = match delivery_disposition(delivery) {
                StatementDisposition::Accept => {
                    let receipt = result
                        .map_err(|_| Store::completeness_conflict())?;
                    CompletenessResult::Accepted(receipt)
                }
                StatementDisposition::HoldStatement => CompletenessResult::Hold,
                StatementDisposition::HoldStream => CompletenessResult::HoldStream,
                StatementDisposition::WaitForPredecessor => {
                    CompletenessResult::WaitForPredecessor(usage_delivery_reconciliation::retry_seconds(
                        attempt.generation,
                        None,
                        uuid::Uuid::new_v4().as_bytes()[0],
                    ))
                }
                StatementDisposition::Retry => CompletenessResult::Retry(usage_delivery_reconciliation::retry_seconds(
                    attempt.generation,
                    retry_after,
                    uuid::Uuid::new_v4().as_bytes()[0],
                )),
            };
            self.store.finish_completeness(&attempt, outcome).await?;
            // At most one additional HTTP delivery per sweep.
            break;
        }
        Ok(())
    }

    // formal: core — Select direct receipt, audit or submission using the actual lookup and attempt. | delivery_worker_rules::event_lookup
    async fn deliver(&self, attempt: &DeliveryAttempt) -> Result<Receipt, TransportError> {
        let event = &attempt.event;
        match event_lookup(attempt.audit, self.transport.receipt(&event.event_id).await) {
            EventLookup::UseReceipt(receipt) => {
                receipt.validate(event)?;
                return Ok(receipt);
            }
            EventLookup::AuditReceipt(receipt) => {
                receipt.validate(event)?;
                let cursor = self
                    .transport
                    .cursor(&event.stream_id)
                    .await?
                    .ok_or(TransportError::Conflict)?;
                self.inspect_cursor(event, &cursor).await?;
                if !audit_cursor_covers(contract::integer(&cursor.contiguous_sequence)?, event.sequence) {
                    return Err(TransportError::Conflict);
                }
                return Ok(receipt);
            }
            EventLookup::CheckCursorAndSubmit => {}
            EventLookup::Refuse(error) => return Err(error),
        }
        if let Some(cursor) = self.transport.cursor(&event.stream_id).await? {
            self.inspect_cursor(event, &cursor).await?;
        }
        // Absence and cursor observations never acknowledge an individual event.
        // A concurrent acceptance is recovered by the same event ID and bytes.
        self.transport.submit(event).await
    }

    // formal: core — Pass the canonical cursor and the retained digest read to the existing proof. | usage_delivery_reconciliation::check_cursor_digest
    async fn inspect_cursor(
        &self,
        event: &FrozenUsageEvent,
        cursor: &Cursor,
    ) -> Result<(), TransportError> {
        let contiguous = cursor.validate(&event.stream_id)?;
        let validated = contract::integer(&cursor.validated_sequence)?;
        let store = &self.store;
        let stream_id = &event.stream_id;
        usage_delivery_reconciliation::inspect_cursor_digests(
            contiguous,
            validated,
            cursor.head_digest.as_deref(),
            cursor.validated_head_digest.as_deref(),
            |sequence| async move {
                store
                    .event_digest(stream_id, sequence)
                    .await
                    .map_err(|_| CursorInspectionError::Unavailable)
            },
        )
        .await
        .map_err(|error| match error {
            CursorInspectionError::Unavailable => TransportError::Unavailable,
            CursorInspectionError::Conflict => TransportError::Conflict,
        })
    }
}
