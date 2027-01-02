use super::*;
use crate::{
    config::UsageExportConfig,
    store::sandbox_usage_export::{
        CaptureStore, CompletenessResult, DeliveryAttempt, DeliveryOutcome,
    },
};
use cma_usage::completeness_delivery::{
    delivery_disposition, StatementDelivery, StatementDisposition,
};
use cma_usage::delivery_sweep::{
    delivery_pages, delivery_step, delivery_visit, DeliveryPage, DeliveryStep, VisitAdmission,
    EVENTS_PER_VISIT,
};
use cma_usage::opening_delivery::{
    event_disposition, opening_next_action, EventDisposition, ReceiptAction,
};
use layer2_core::SubjectId;
use std::{collections::VecDeque, sync::Arc, time::Duration};
use tokio::sync::mpsc;
use tokio::time::Instant;

pub(crate) struct UsageExporter {
    store: CaptureStore,
    transport: Arc<dyn UsageTransport>,
    destination: String,
    credit_receipts: Option<(String, mpsc::Sender<SubjectId>)>,
}

#[derive(Default)]
pub(crate) struct SweepCursor {
    events: EventSweepCursor,
    completeness: String,
    source: String,
}

#[derive(Default)]
pub(crate) struct EventSweepCursor {
    pub(crate) waiting: String,
    pub(crate) inventory: String,
    waiting_page: VecDeque<String>,
    inventory_page: VecDeque<String>,
    waiting_tail: Option<String>,
    inventory_due: bool,
}

impl UsageExporter {
    pub(crate) fn from_config(
        store: &crate::store::MongoSandboxStore,
        config: Option<&UsageExportConfig>,
    ) -> Result<Option<Self>, String> {
        config
            .map(|config| {
                let capture = store
                    .usage_capture_store()
                    .ok_or("usage export requires capture")?;
                Self::new(capture, config)
            })
            .transpose()
    }

    #[cfg(test)]
    pub(crate) fn for_test(
        store: CaptureStore,
        destination: String,
        transport: Arc<dyn UsageTransport>,
    ) -> Self {
        Self {
            store,
            destination,
            transport,
            credit_receipts: None,
        }
    }
    pub(crate) fn new(store: CaptureStore, config: &UsageExportConfig) -> Result<Self, String> {
        if store.namespace() != config.namespace {
            return Err("usage export namespace differs from capture".into());
        }
        Ok(Self {
            store,
            transport: Arc::new(nyxid::NyxIdUsageTransport::new(config)?),
            destination: config.destination(),
            credit_receipts: None,
        })
    }

    pub(crate) fn with_credit_receipts(
        mut self,
        issuer: String,
        sender: mpsc::Sender<SubjectId>,
    ) -> Self {
        self.credit_receipts = Some((issuer, sender));
        self
    }

    pub(crate) fn spawn(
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

    pub(crate) async fn tick(
        &self,
        cursor: &mut SweepCursor,
    ) -> Result<(), layer2_core::sandbox::store::SandboxStoreError> {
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

    pub(crate) async fn sweep(
        &self,
        cursor: &mut EventSweepCursor,
    ) -> Result<(), layer2_core::sandbox::store::SandboxStoreError> {
        self.sweep_with_limit(cursor, EVENTS_PER_VISIT).await
    }

    /// Fixtures that inspect the state between consecutive events need a single visit step.
    #[cfg(test)]
    pub(crate) async fn sweep_one(
        &self,
        cursor: &mut EventSweepCursor,
    ) -> Result<(), layer2_core::sandbox::store::SandboxStoreError> {
        self.sweep_with_limit(cursor, 1).await
    }

    // formal: blocked — Execute the checked page order, cursor advances, and member or overlap decisions. | Tokio monotonic clock and MongoDB discovery | The driver supplies page keys and decoded membership. | five_busy_streams_drain_among_one_thousand_idle_streams
    async fn sweep_with_limit(
        &self,
        cursor: &mut EventSweepCursor,
        limit: u32,
    ) -> Result<(), layer2_core::sandbox::store::SandboxStoreError> {
        let started = Instant::now();
        if self.store.producer_blocked(&self.destination).await? {
            return Ok(());
        }
        let namespace = self.store.namespace();
        let (first, second) = delivery_pages(std::mem::take(&mut cursor.inventory_due));
        let mut visited = Vec::new();
        for page in [first, second] {
            let (after, keys) = match page {
                DeliveryPage::Waiting => (&mut cursor.waiting, &mut cursor.waiting_page),
                DeliveryPage::Inventory => (&mut cursor.inventory, &mut cursor.inventory_page),
            };
            if keys.is_empty() {
                match page {
                    DeliveryPage::Waiting => match tokio::time::timeout(
                        Duration::from_secs(2),
                        self.store.waiting_streams(after),
                    )
                    .await
                    {
                        Ok(Ok((streams, tail))) => {
                            *keys = streams.into();
                            cursor.waiting_tail = tail;
                        }
                        Ok(Err(_)) | Err(_) => {
                            tracing::warn!("usage waiting stream inventory unavailable");
                            continue;
                        }
                    },
                    DeliveryPage::Inventory => match tokio::time::timeout(
                        Duration::from_secs(2),
                        self.store.export_streams(after),
                    )
                    .await
                    {
                        Ok(Ok(streams)) if streams.is_empty() => after.clear(),
                        Ok(Ok(streams)) => *keys = streams.into(),
                        Ok(Err(_)) | Err(_) => {
                            tracing::warn!("usage stream inventory unavailable");
                            continue;
                        }
                    },
                }
            }
            while let Some(stream) = keys.front().cloned() {
                let overlap = visited.contains(&stream);
                match delivery_visit(
                    started.elapsed().as_millis(),
                    overlap,
                    &stream,
                    namespace,
                    None,
                ) {
                    VisitAdmission::EndTick => {
                        cursor.inventory_due = second == DeliveryPage::Inventory;
                        return Ok(());
                    }
                    VisitAdmission::Skip => {
                        *after = stream;
                        keys.pop_front();
                        continue;
                    }
                    VisitAdmission::ReadMember => {}
                    VisitAdmission::Visit => unreachable!("membership has not been read"),
                }
                let member = match tokio::time::timeout(
                    Duration::from_secs(2),
                    self.store.delivery_member(&stream),
                )
                .await
                {
                    Ok(Ok(member)) => member,
                    Ok(Err(_)) | Err(_) => {
                        tracing::warn!("usage stream membership unavailable");
                        *after = stream;
                        keys.pop_front();
                        continue;
                    }
                };
                match delivery_visit(
                    started.elapsed().as_millis(),
                    overlap,
                    &stream,
                    namespace,
                    Some(&member),
                ) {
                    VisitAdmission::Visit => {}
                    VisitAdmission::Skip => {
                        *after = stream;
                        keys.pop_front();
                        continue;
                    }
                    VisitAdmission::ReadMember => unreachable!("membership was read"),
                    VisitAdmission::EndTick => {
                        cursor.inventory_due = second == DeliveryPage::Inventory;
                        return Ok(());
                    }
                }
                if self
                    .visit_event_stream(started, limit, page, &stream, after, keys)
                    .await?
                    == DeliveryStep::EndTick
                {
                    cursor.inventory_due = second == DeliveryPage::Inventory;
                    return Ok(());
                }
                visited.push(stream);
            }
            match page {
                DeliveryPage::Waiting => *after = cursor.waiting_tail.take().unwrap_or_default(),
                DeliveryPage::Inventory => {}
            }
        }
        cursor.inventory_due = false;
        Ok(())
    }

    // formal: blocked — Claim in ledger order and use the stored finish result for the next step. | Tokio and MongoDB lease writes | Clock sampling and driver effects execute the checked admission and continuation. | a_single_worker_drains_two_thousand_events_with_idle_and_refused_neighbors
    async fn visit_event_stream(
        &self,
        started: Instant,
        limit: u32,
        page: DeliveryPage,
        stream: &str,
        after: &mut String,
        keys: &mut VecDeque<String>,
    ) -> Result<DeliveryStep, layer2_core::sandbox::store::SandboxStoreError> {
        let mut visited = 0;
        loop {
            let no_claim = || {
                delivery_step::<Receipt>(
                    started.elapsed().as_millis(),
                    visited,
                    limit,
                    None,
                    false,
                    false,
                )
            };
            if no_claim() == DeliveryStep::EndTick {
                return Ok(DeliveryStep::EndTick);
            }
            if visited == 0 {
                stream.clone_into(after);
                keys.pop_front();
            }
            let claim = self
                .store
                .claim_stream_event(stream, &self.destination, page, visited)
                .await;
            let attempt = match claim {
                Ok(Some(attempt)) => attempt,
                Ok(None) => return Ok(no_claim()),
                Err(_) => {
                    tracing::warn!("usage stream delivery held");
                    return Ok(no_claim());
                }
            };
            visited += 1;
            let (disposition, recorded) = self.deliver_claimed(&attempt).await?;
            // Resolve the existing claim before yielding.
            match delivery_step(
                started.elapsed().as_millis(),
                visited,
                limit,
                Some(&disposition),
                attempt.audit,
                recorded,
            ) {
                DeliveryStep::NextEvent => continue,
                other => return Ok(other),
            }
        }
    }

    // formal: blocked — Resolve and record a started attempt before leaving the stream. | Tokio transport timeout and MongoDB finish | The receipt and disposition use the existing delivery rules. | refused_opening_stops_after_three_resends_and_an_uncertain_last_post_only_reads
    async fn deliver_claimed(
        &self,
        attempt: &DeliveryAttempt,
    ) -> Result<(EventDisposition<Receipt>, bool), layer2_core::sandbox::store::SandboxStoreError>
    {
        // Budget the start of a claim. A claimed lease gets its full transport window.
        let result = tokio::time::timeout(Duration::from_secs(60), self.deliver(attempt))
            .await
            .unwrap_or(Err(TransportError::Unavailable));
        let result = result.and_then(|receipt| {
            receipt.validate(&attempt.event)?;
            if attempt
                .retained_receipt
                .as_ref()
                .is_some_and(|old| old != &receipt)
            {
                return Err(TransportError::Conflict);
            }
            Ok(receipt)
        });
        let disposition = event_disposition(result);
        let outcome = match &disposition {
            EventDisposition::Accepted(receipt) => DeliveryOutcome::Accepted(receipt.clone()),
            EventDisposition::Hold(reason) => DeliveryOutcome::Hold(*reason),
            EventDisposition::ProducerForbidden => DeliveryOutcome::ProducerForbidden,
            EventDisposition::Retry { delay, reason } => {
                let seconds = reconcile::retry_seconds(
                    attempt.generation,
                    *delay,
                    uuid::Uuid::new_v4().as_bytes()[0],
                );
                DeliveryOutcome::Retry {
                    seconds,
                    reason: *reason,
                }
            }
        };
        let new_receipt = !attempt.audit && matches!(&outcome, DeliveryOutcome::Accepted(_));
        let recorded = self.store.finish_delivery(attempt, outcome).await?;
        if new_receipt && recorded {
            if let (Some((issuer, sender)), Some((payer_issuer, payer))) =
                (&self.credit_receipts, &attempt.event.receipt_payer)
            {
                if issuer == payer_issuer {
                    // Delivery is settled. A full queue leaves the owner to the regular scan.
                    let _ = sender.try_send(payer.clone());
                }
            }
        }
        Ok((disposition, recorded))
    }

    async fn sweep_completeness_source(
        &self,
        after: &mut String,
    ) -> Result<(), layer2_core::sandbox::store::SandboxStoreError> {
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

    pub(crate) async fn sweep_completeness(
        &self,
        after: &mut String,
    ) -> Result<(), layer2_core::sandbox::store::SandboxStoreError> {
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
            let delivery = match &result {
                Ok(_) => StatementDelivery::Accepted,
                Err(TransportError::Conflict) => StatementDelivery::Conflict,
                Err(TransportError::Invalid) => StatementDelivery::Invalid,
                Err(TransportError::Prerequisite) => StatementDelivery::Prerequisite,
                Err(_) => StatementDelivery::Retry,
            };
            let outcome = match delivery_disposition(delivery) {
                StatementDisposition::Accept => {
                    let receipt = result
                        .map_err(|_| layer2_core::sandbox::store::SandboxStoreError::Conflict)?;
                    CompletenessResult::Accepted(receipt)
                }
                StatementDisposition::HoldStatement => CompletenessResult::Hold,
                StatementDisposition::HoldStream => CompletenessResult::HoldStream,
                StatementDisposition::WaitForPredecessor => {
                    CompletenessResult::WaitForPredecessor(reconcile::retry_seconds(
                        attempt.generation,
                        None,
                        uuid::Uuid::new_v4().as_bytes()[0],
                    ))
                }
                StatementDisposition::Retry => CompletenessResult::Retry(reconcile::retry_seconds(
                    attempt.generation,
                    match result {
                        Err(TransportError::RateLimited(seconds)) => Some(seconds),
                        _ => None,
                    },
                    uuid::Uuid::new_v4().as_bytes()[0],
                )),
            };
            self.store.finish_completeness(&attempt, outcome).await?;
            // At most one additional HTTP delivery per sweep.
            break;
        }
        Ok(())
    }

    async fn deliver(&self, attempt: &DeliveryAttempt) -> Result<Receipt, TransportError> {
        let event = &attempt.event;
        let lookup = self.transport.receipt(&event.event_id).await;
        match opening_next_action(attempt.opening, attempt.audit, lookup) {
            ReceiptAction::Use(receipt) => {
                receipt.validate(event)?;
                return Ok(receipt);
            }
            ReceiptAction::Audit(receipt) => {
                receipt.validate(event)?;
                let cursor = self
                    .transport
                    .cursor(&event.stream_id)
                    .await?
                    .ok_or(TransportError::Conflict)?;
                reconcile::inspect_cursor(&self.store, event, &cursor).await?;
                if contract::integer(&cursor.contiguous_sequence)? < event.sequence {
                    return Err(TransportError::Conflict);
                }
                return Ok(receipt);
            }
            ReceiptAction::Refuse(error) => return Err(error),
            ReceiptAction::CheckCursorAndSubmit => {}
        }
        if let Some(cursor) = self.transport.cursor(&event.stream_id).await? {
            reconcile::inspect_cursor(&self.store, event, &cursor).await?;
        }
        // Absence and cursor observations never acknowledge an individual event.
        // A concurrent acceptance is recovered by the same event ID and bytes.
        self.transport.submit(event).await
    }
}
