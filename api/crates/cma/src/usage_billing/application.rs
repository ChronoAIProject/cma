//! Retryable export to NyxID's existing billing provider, outside lifecycle writes.
use crate::{
    config::UsageBillingConfig,
    store::{
        sandbox_usage::{
            billing::Delivery,
            checkpoint::{LowCheckpointOwners, LowCheckpointSchedule},
        },
        MongoSandboxStore,
    },
};
#[cfg(test)]
use cma_usage::billing_exporter::now;
use cma_usage::{
    billing_exporter::{BillingExporter, BillingProviderConfig, BillingStore},
    billing_provider_gate::{billing_worker_schedule, UsageWorker},
};
#[cfg(test)]
use serde_json::{json, Value};
use std::sync::Arc;
#[cfg(test)]
use std::time::Duration;

#[cfg(test)]
#[path = "payload_ports.rs"]
mod payload;

pub(crate) struct UsageWorkers {
    store: Arc<MongoSandboxStore>,
    exporter: Option<Exporter>,
    usage_exporter: Option<crate::sandbox_usage_export::UsageExporter>,
    low_checkpoint_owners: Option<Arc<dyn LowCheckpointOwners>>,
}
type Exporter = BillingExporter<MongoSandboxStore>;

// formal: blocked — Supply the existing configured zeroizing provider credentials and Reqwest client. | provider_payload_splits_midnight_and_preserves_exact_integer_quantities
fn new_exporter(
    store: Arc<MongoSandboxStore>,
    config: UsageBillingConfig,
) -> Result<Exporter, String> {
    BillingExporter::new(
        store,
        BillingProviderConfig {
            api_url: config.api_url,
            api_key: config.api_key,
            plan_code: config.plan_code,
        },
    )
}

impl UsageWorkers {
    // formal: blocked — Read the existing configuration and construct the original optional worker handles. | an_owner_retry_does_not_starve_other_streams_and_export_off_performs_no_io
    pub(crate) fn new(
        stores: &crate::store::MongoStores,
        config: &crate::config::Config,
    ) -> Result<Self, String> {
        let store = stores.sandbox_model.clone();
        let exporter = config
            .usage_billing
            .clone()
            .map(|config| new_exporter(store.clone(), config))
            .transpose()?;
        let usage_exporter =
            crate::sandbox_usage_export::configured_exporter(&store, config.usage_export.as_ref())?;
        Ok(Self {
            store,
            exporter,
            usage_exporter,
            low_checkpoint_owners: None,
        })
    }
    // Supply the authorized standing reader for the existing low-credit pacing.
    pub(crate) fn with_low_checkpoint_owners(
        mut self,
        owners: Arc<dyn LowCheckpointOwners>,
    ) -> Self {
        self.low_checkpoint_owners = Some(owners);
        self
    }

    // formal: no decision — Supply the same standing sender to the configured Usage export worker.
    pub(crate) fn with_credit_receipts(
        mut self,
        issuer: String,
        sender: tokio::sync::mpsc::Sender<layer2_core::SubjectId>,
    ) -> Self {
        self.usage_exporter = self.usage_exporter.map(|worker| worker.with_credit_receipts(issuer, sender));
        self
    }

    // formal: blocked — Register the original four shutdown handles using the Usage worker schedule. | an_owner_retry_does_not_starve_other_streams_and_export_off_performs_no_io
    pub(crate) fn spawn(self, shutdown: &mut crate::shutdown::ShutdownCoordinator) {
        let (schedule_writer, schedule) =
            tokio::sync::watch::channel(LowCheckpointSchedule::default());
        if let Some(owners) = self.low_checkpoint_owners {
            shutdown.push(
                "usage_meter_membership",
                self.store.spawn_paced_checkpoint_membership(
                    owners,
                    shutdown.subscribe(),
                    schedule_writer,
                ),
            );
            shutdown.push(
                "usage_meter_paced",
                self.store
                    .spawn_paced_usage_meter(shutdown.subscribe(), schedule.clone()),
            );
        }
        let mut projection = self.store.spawn_usage_projection(shutdown.subscribe());
        let mut raw = self.usage_exporter;
        let mut legacy = self.exporter;
        for worker in billing_worker_schedule(projection.is_some(), raw.is_some(), legacy.is_some())
            .into_iter()
            .flatten()
        {
            match worker {
                UsageWorker::Projection => shutdown.push(
                    "usage_projection",
                    projection.take().expect("projection admitted"),
                ),
                UsageWorker::Meter => shutdown.push(
                    "usage_meter",
                    self.store
                        .clone()
                        .spawn_usage_meter(shutdown.subscribe(), schedule.clone()),
                ),
                UsageWorker::RawExport => shutdown.push(
                    "usage_export",
                    raw.take()
                        .expect("raw export admitted")
                        .spawn(shutdown.subscribe()),
                ),
                UsageWorker::BillingExport => shutdown.push(
                    "usage_billing_export",
                    legacy
                        .take()
                        .expect("billing export admitted")
                        .spawn(shutdown.subscribe()),
                ),
            }
        }
    }
}

#[async_trait::async_trait]
impl BillingStore for MongoSandboxStore {
    type Error = layer2_core::sandbox::store::SandboxStoreError;

    // formal: blocked — Claim the existing MongoDB usage delivery using the caller wall time. | takeover_during_provider_verification_refuses_the_former_workers_post
    async fn claim_usage_delivery(&self, now: i64) -> Result<Option<Delivery>, Self::Error> {
        MongoSandboxStore::claim_usage_delivery(self, now).await
    }

    // formal: blocked — Freeze the immutable provider request on the actual MongoDB claim. | lost_owner_and_lost_renewal_preserve_unknown_and_replay_exact_provider_ids
    async fn freeze_usage_delivery(
        &self,
        delivery: &Delivery,
        payload: &serde_json::Value,
        now: i64,
    ) -> Result<(), Self::Error> {
        MongoSandboxStore::freeze_usage_delivery(self, delivery, payload, now).await
    }

    // formal: blocked — Renew the exact guarded MongoDB claim. | lost_owner_and_lost_renewal_preserve_unknown_and_replay_exact_provider_ids
    async fn renew_usage_delivery(&self, delivery: &Delivery, now: i64) -> Result<(), Self::Error> {
        MongoSandboxStore::renew_usage_delivery(self, delivery, now).await
    }

    // formal: blocked — Fence the actual MongoDB request immediately before POST. | takeover_during_provider_verification_refuses_the_former_workers_post
    async fn begin_usage_delivery(&self, delivery: &Delivery, now: i64) -> Result<(), Self::Error> {
        MongoSandboxStore::begin_usage_delivery(self, delivery, now).await
    }

    // formal: blocked — Acknowledge the original MongoDB claim and preserve the actual provider outcome. | lost_owner_and_lost_renewal_preserve_unknown_and_replay_exact_provider_ids
    async fn finish_usage_delivery(
        &self,
        delivery: &Delivery,
        now: i64,
        error: Option<&'static str>,
    ) -> Result<(), Self::Error> {
        MongoSandboxStore::finish_usage_delivery(self, delivery, now, error).await
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
