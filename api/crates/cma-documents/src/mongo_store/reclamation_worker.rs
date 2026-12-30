//! Supervised, bounded recovery of durable Document storage effects.
use super::reclamation_store::{
    Candidate, ReclamationStore, ScanLane, DISCOVERY_INTERVAL, DISCOVERY_SLICE,
};
use super::MongoDocumentStore;
use crate::document_artifacts::DocumentError;
use crate::document_storage::maintenance::StorageMaintenance;
use mongodb::bson::DateTime;
use std::{future::Future, sync::Arc, time::Duration};
use tokio::{sync::watch, task::JoinHandle, time::Instant};

const INTERVAL: Duration = Duration::from_secs(60);
const SLICE: Duration = Duration::from_secs(40);

pub struct ReclamationWorker {
    store: ReclamationStore,
    storage: Arc<StorageMaintenance>,
    retry_at: Instant,
}

impl ReclamationWorker {
    // formal: blocked — ReclamationStore::ready supplies the MongoDB outcome to reclamation_worker_ready, and Instant::now initializes the retry time.
    pub async fn prepare(
        documents: MongoDocumentStore,
        storage: Arc<StorageMaintenance>,
    ) -> Result<Self, DocumentError> {
        let store = ReclamationStore::new(documents, storage.namespace_sha256());
        crate::rules::reclamation_worker_ready(store.ready().await)?;
        Ok(Self {
            store,
            storage,
            retry_at: Instant::now(),
        })
    }

    // formal: no decision — Spawn the discovery and effect loops with the supplied shutdown signal.
    pub fn spawn<F, S>(mut self, shutdown: watch::Receiver<bool>, signalled: S) -> JoinHandle<()>
    where
        F: Future<Output = ()> + Send,
        S: Fn(watch::Receiver<bool>) -> F + Copy + Send + 'static,
    {
        let discovery = self.store.clone();
        tokio::spawn(async move {
            tokio::join!(
                discover(discovery, shutdown.clone(), signalled),
                self.effects(shutdown, signalled),
            );
        })
    }

    // formal: blocked — Tokio interval, select and timeout coordinate shutdown and pass deadlines. reclamation_pass classifies the actual timeout outcome.
    async fn effects<F: Future<Output = ()>>(
        &mut self,
        shutdown: watch::Receiver<bool>,
        signalled: impl Fn(watch::Receiver<bool>) -> F,
    ) {
        let mut cadence = tokio::time::interval(INTERVAL);
        cadence.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = signalled(shutdown.clone()) => break,
                _ = cadence.tick() => {}
            }
            tokio::select! {
                _ = signalled(shutdown.clone()) => break,
                result = tokio::time::timeout(SLICE, self.run_effects(DateTime::now())) => match crate::rules::reclamation_pass(result) {
                    crate::rules::ReclamationPass::Completed => {}
                    crate::rules::ReclamationPass::Stopped(error) => tracing::warn!(target: "cma::document_artifacts::reclamation_worker", %error, "document reclamation pass stopped"),
                    crate::rules::ReclamationPass::TimedOut => tracing::warn!(target: "cma::document_artifacts::reclamation_worker", "document reclamation pass reached its time budget"),
                }
            }
        }
    }

    // formal: blocked — MongoDB effects provide candidate, repair and cursor results. Tokio Instant supplies the ordering to before_retry, and reclamation_effect_progress preserves the last processed key.
    pub(super) async fn run_effects(&mut self, now: DateTime) -> Result<(), DocumentError> {
        if crate::rules::mongo_authority::before_retry(Instant::now().cmp(&self.retry_at)) || !self.store.ready().await? {
            return Ok(());
        }
        let lane = ScanLane::Effect;
        let cursor = self.store.cursor(lane).await?;
        let page = self
            .store
            .expired_entries(cursor.after.as_deref(), now, 4)
            .await?;
        let mut next = None;
        let mut resolved = Vec::new();
        for entry in page {
            use crate::rules::ReclamationStep;
            let outcome = match crate::rules::reclamation_entry(entry.error, entry.candidate) {
                Err(error) => Err(error),
                Ok(Some(candidate)) => self.reclaim(&candidate, now).await,
                Ok(None) => Ok(()),
            };
            let recorded = match crate::rules::reclamation_step(&entry.key, outcome) {
                ReclamationStep::Resolve(key) => {
                    resolved.push(key.clone());
                    Ok(())
                }
                ReclamationStep::Repair(key, error) => {
                    self.store.repair(lane, key, error, now).await
                }
            };
            let (processed, continue_scan) = crate::rules::reclamation_effect_progress(
                entry.key,
                recorded,
                crate::rules::mongo_authority::before_retry(Instant::now().cmp(&self.retry_at)),
            )?;
            next = Some(processed);
            if !continue_scan {
                break;
            }
        }
        self.store.resolved(lane, &resolved, now).await?;
        self.store.advance_cursor(lane, cursor, next).await?;
        Ok(())
    }

    // formal: blocked — StorageMaintenance::delete_fenced supplies the HTTP acknowledgement or retry delay, and MongoDB settlement consumes an exact successful acknowledgement. Instant::now sets the delay baseline.
    async fn reclaim(&mut self, candidate: &Candidate, now: DateTime) -> Result<(), DocumentError> {
        let Some(claim) = self.store.claim(candidate, now).await? else {
            return Ok(());
        };
        use crate::rules::ReclamationDelete;
        let response = self
            .storage
            .delete_fenced(&claim.source.object_key(), claim.generation)
            .await;
        match crate::rules::reclamation_delete(
            response.map_err(|failure| (failure.error, failure.retry_after)),
        ) {
            ReclamationDelete::Settle(confirmation) => {
                self.store.settle(&claim, confirmation).await?
            }
            ReclamationDelete::Defer { reason, delay } => {
                let error = crate::document_artifacts::BlobMaintenanceError {
                    error: reason,
                    retry_after: delay,
                };
                tracing::warn!(target: "cma::document_artifacts::reclamation_worker", generation = claim.generation, error = %error,
                    "document storage confirmation is unresolved");
                if let Some(delay) = delay {
                    self.retry_at = Instant::now() + delay;
                }
            }
        }
        Ok(())
    }
}

// formal: blocked — Tokio select, timeout and interval govern shutdown and discovery scheduling. reclamation_pass classifies the actual timeout outcome.
async fn discover<F: Future<Output = ()>>(
    store: ReclamationStore,
    shutdown: watch::Receiver<bool>,
    signalled: impl Fn(watch::Receiver<bool>) -> F,
) {
    let mut cadence = tokio::time::interval(DISCOVERY_INTERVAL);
    cadence.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _ = signalled(shutdown.clone()) => break,
            _ = cadence.tick() => {}
        }
        tokio::select! {
            _ = signalled(shutdown.clone()) => break,
            result = tokio::time::timeout(DISCOVERY_SLICE, store.discover_page(DateTime::now())) => match crate::rules::reclamation_pass(result) {
                crate::rules::ReclamationPass::Completed => {}
                crate::rules::ReclamationPass::Stopped(error) => tracing::warn!(target: "cma::document_artifacts::reclamation_worker", %error, "document reclamation discovery pass stopped"),
                crate::rules::ReclamationPass::TimedOut => tracing::warn!(target: "cma::document_artifacts::reclamation_worker", "document reclamation discovery pass reached its time budget"),
            }
        }
    }
}
