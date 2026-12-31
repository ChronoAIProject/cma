//! Run the provenance worker under the shared background budget and shutdown.

use cma_sandbox_ops::{
    provenance_backfill::{ProvenanceBackfill, ProvenancePage},
    provenance_backfill_worker,
};
use layer2_core::{
    sandbox::store::{
        AgentProvenanceBackfillStore, PageRequest, ProvenanceBackfillOutcome,
        ProvenanceBackfillProgress, SandboxStoreError,
    },
    AgentId,
};
use std::{sync::Arc, time::Duration};
use tokio::{sync::watch, task::JoinHandle};

#[cfg(test)]
const PAGE_SIZE: u16 = 25;

pub(crate) struct AgentProvenanceBackfill {
    store: Arc<dyn AgentProvenanceBackfillStore>,
    budget: Arc<crate::background::BackgroundBudget>,
}

impl AgentProvenanceBackfill {
    pub(crate) fn new(store: Arc<dyn AgentProvenanceBackfillStore>) -> Self {
        Self {
            store,
            budget: crate::background::shared(),
        }
    }

    pub(crate) fn spawn(self, shutdown: watch::Receiver<bool>) -> JoinHandle<()> {
        provenance_backfill_worker::spawn(shutdown, move |timing| {
            let io_deadline = Duration::from_secs(timing.io_timeout_seconds);
            let scan = crate::background::BackgroundWork::new(
                self.budget.clone(),
                "provenance_scan",
                io_deadline,
                Duration::from_millis(timing.scan_delay_millis),
            );
            let item = crate::background::BackgroundWork::new(
                self.budget,
                "provenance_item",
                io_deadline,
                Duration::from_millis(timing.item_delay_millis),
            );
            let worker = uuid::Uuid::new_v4().to_string();
            (
                BudgetedBackfill {
                    store: self.store,
                    scan,
                    item,
                },
                worker,
            )
        })
    }
}

struct BudgetedBackfill {
    store: Arc<dyn AgentProvenanceBackfillStore>,
    scan: crate::background::BackgroundWork,
    item: crate::background::BackgroundWork,
}

#[async_trait::async_trait]
impl ProvenanceBackfill for BudgetedBackfill {
    async fn durable(
        &self,
        worker: &str,
    ) -> Result<Option<Option<ProvenanceBackfillProgress>>, SandboxStoreError> {
        self.item
            .run(|| self.store.durable_provenance_backfill_step(worker))
            .await
    }

    async fn scan(&self, page: &PageRequest) -> Result<Option<ProvenancePage>, SandboxStoreError> {
        self.scan
            .run(|| async {
                let batch = self.store.scan_agent_provenance_backfill(page).await?;
                let pending = self
                    .store
                    .filter_missing_provenance(batch.items.clone())
                    .await?;
                Ok(ProvenancePage { batch, pending })
            })
            .await
    }

    async fn capture(
        &self,
        id: &AgentId,
    ) -> Result<Option<ProvenanceBackfillOutcome>, SandboxStoreError> {
        self.item
            .run(|| self.store.backfill_agent_provenance(id))
            .await
    }
}

#[cfg(test)]
#[path = "provenance_backfill/tests.rs"]
mod tests;
