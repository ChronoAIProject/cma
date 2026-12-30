//! Background online provenance capture, outside startup readiness and user work.
use std::time::Duration;

use layer2_core::{
    sandbox::store::{
        Page, PageRequest, ProvenanceBackfillOutcome, ProvenanceBackfillProgress, SandboxStoreError,
    },
    AgentId,
};
use tokio::sync::watch;

use crate::provenance_backfill_rules::{
    provenance_cursor_advances, provenance_durable, provenance_item, provenance_page,
    BackfillAction, CursorAction, DurableProgress,
};

const PAGE_SIZE: u16 = 25;
const SWEEP_DELAY: Duration = Duration::from_secs(300);

pub struct ProvenancePage {
    pub batch: Page<AgentId>,
    pub pending: Vec<AgentId>,
}

/// Budgeted provenance reads and capture. A deferred call has not entered the store.
#[async_trait::async_trait]
pub trait ProvenanceBackfill: Send + Sync {
    async fn durable(
        &self,
        worker: &str,
    ) -> Result<Option<Option<ProvenanceBackfillProgress>>, SandboxStoreError>;

    async fn scan(&self, page: &PageRequest) -> Result<Option<ProvenancePage>, SandboxStoreError>;

    async fn capture(
        &self,
        id: &AgentId,
    ) -> Result<Option<ProvenanceBackfillOutcome>, SandboxStoreError>;
}

// formal: blocked — Async clock, shutdown and budgeted store ports plus legacy page projection; proved fallback, cursor and item rules drive the existing scan order | provenance_backfill::activation_never_falls_back_to_legacy_scan
pub async fn run(
    backfill: &dyn ProvenanceBackfill,
    worker: &str,
    shutdown: &watch::Receiver<bool>,
) {
    let mut activated = false;
    let mut page = PageRequest::new(PAGE_SIZE, None).expect("fixed bounded page");
    loop {
        if *shutdown.borrow() {
            return;
        }
        let progress = match backfill.durable(worker).await {
            Ok(Some(Some(ProvenanceBackfillProgress::Advanced))) => DurableProgress::Advanced,
            Ok(Some(Some(ProvenanceBackfillProgress::Busy))) => DurableProgress::Busy,
            Ok(Some(Some(ProvenanceBackfillProgress::SweepFinished))) => {
                DurableProgress::SweepFinished
            }
            Ok(Some(None)) => DurableProgress::Inactive,
            Ok(None) => DurableProgress::Deferred,
            Err(_) => DurableProgress::Unavailable,
        };
        match provenance_durable(activated, progress) {
            BackfillAction::LegacyScan => (),
            BackfillAction::Durable { wait_seconds } => {
                activated = true;
                page.cursor = None;
                if wait_seconds != 0 {
                    tokio::time::sleep(Duration::from_secs(wait_seconds)).await;
                }
                continue;
            }
            BackfillAction::LostActivation => {
                tracing::warn!("Activated provenance progress disappeared; maintenance refused");
                tokio::time::sleep(Duration::from_secs(5)).await;
                continue;
            }
            BackfillAction::Deferred => continue,
            BackfillAction::Unavailable => {
                tracing::warn!("Durable provenance progress unavailable; retrying later");
                continue;
            }
        }
        let ProvenancePage { batch, pending } = match backfill.scan(&page).await {
            Ok(Some(batch)) => batch,
            Ok(None) => continue,
            Err(_) => {
                tracing::warn!("Agent provenance backfill scan unavailable; retrying later");
                continue;
            }
        };
        let mut recorded = 0_u16;
        let mut refused = 0_u16;
        for id in &pending {
            loop {
                let result = backfill
                    .capture(id)
                    .await
                    .map(|outcome| {
                        outcome.map(|outcome| outcome == ProvenanceBackfillOutcome::Recorded)
                    })
                    .map_err(|_| ());
                if let Some((writes, refusals)) = provenance_item(result) {
                    recorded += writes;
                    refused += refusals;
                    break;
                }
            }
        }
        if recorded > 0 || refused > 0 {
            tracing::info!(
                recorded,
                refused,
                "Agent provenance backfill page processed"
            );
        }
        // A refused/corrupt row cannot prevent progress through later IDs.
        // Revisit it in the next sweep; restarts safely rescan immutable rows.
        let advances = match (page.cursor.as_deref(), batch.next.as_deref()) {
            (Some(previous), Some(next)) => {
                provenance_cursor_advances(previous.as_bytes(), next.as_bytes())
            }
            _ => true,
        };
        match provenance_page(
            batch.next.as_deref(),
            batch.items.last().map(AgentId::as_str),
            advances,
        ) {
            CursorAction::Advance => page.cursor = batch.next,
            CursorAction::Retry => {
                tracing::warn!("Agent provenance backfill scan did not advance");
                tokio::time::sleep(SWEEP_DELAY).await;
            }
            CursorAction::Restart => {
                page.cursor = None;
                tokio::time::sleep(SWEEP_DELAY).await;
            }
        }
    }
}
