//! Run the provenance worker under the shared background budget and shutdown.

use cma_sandbox_ops::provenance_backfill::{self, ProvenanceBackfill, ProvenancePage};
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
const ITEM_DELAY: Duration = Duration::from_millis(250);
const IO_DEADLINE: Duration = Duration::from_secs(15);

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

    pub(crate) fn spawn(self, mut shutdown: watch::Receiver<bool>) -> JoinHandle<()> {
        tokio::spawn(async move {
            tokio::select! {
                biased;
                _ = crate::shutdown::signalled(shutdown.clone()) => (),
                _ = self.run(&mut shutdown) => (),
            }
        })
    }

    async fn run(&self, shutdown: &mut watch::Receiver<bool>) {
        // Leave startup and initial user reconnection free of migration traffic.
        tokio::time::sleep(Duration::from_secs(30)).await;
        let scan = crate::background::BackgroundWork::new(
            self.budget.clone(),
            "provenance_scan",
            IO_DEADLINE,
            Duration::ZERO,
        );
        let item = crate::background::BackgroundWork::new(
            self.budget.clone(),
            "provenance_item",
            IO_DEADLINE,
            ITEM_DELAY,
        );
        let worker = uuid::Uuid::new_v4().to_string();
        let backfill = BudgetedBackfill {
            store: self.store.as_ref(),
            scan,
            item,
        };
        provenance_backfill::run(&backfill, &worker, shutdown).await;
    }
}

struct BudgetedBackfill<'a> {
    store: &'a dyn AgentProvenanceBackfillStore,
    scan: crate::background::BackgroundWork,
    item: crate::background::BackgroundWork,
}

#[async_trait::async_trait]
impl ProvenanceBackfill for BudgetedBackfill<'_> {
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
mod tests;
