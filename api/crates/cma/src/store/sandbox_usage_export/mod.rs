//! Retained source custody and bounded projection, independent of transport.
mod capture;
mod completeness;
pub(crate) use completeness::{CompletenessAttempt, CompletenessReceipt, CompletenessResult};
mod delivery;
mod producer;
pub(crate) use delivery::{DeliveryAttempt, DeliveryOutcome};
mod inventory;
mod measured;
pub(crate) use measured::{retain_binding_bridge, run_repair_command};
mod outbox;
pub(crate) use outbox::FrozenUsageEvent;
mod payload;
mod payload_v2;
mod project;
mod projected_sources;
mod records;
mod records_v2;
pub(in crate::store) mod schema;
mod streams;
mod worker;

use super::{durability::majority_collection, sandbox_mongo::MongoSandboxStore};
use crate::config::UsageCaptureConfig;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{
    bson::{doc, Document},
    Client, Collection, Database,
};

pub(crate) const CAPTURES: &str = "sandbox_usage_captures_v1";
pub(crate) const EVIDENCE: &str = "sandbox_usage_evidence_v1";
pub(crate) const OUTBOX: &str = "sandbox_usage_outbox_v1";
pub(crate) const STREAMS: &str = "sandbox_usage_streams_v1";
pub(crate) const INVENTORY: &str = "sandbox_usage_inventory_v1";
pub(crate) const COLLECTIONS: &[&str] = &[CAPTURES, EVIDENCE, OUTBOX, STREAMS, INVENTORY];

#[derive(Clone)]
pub(crate) struct CaptureStore {
    client: Client,
    database: Database,
    config: UsageCaptureConfig,
    measured_member: Option<String>,
    writer: super::billing_authority::usage_writer::Writer,
}

impl CaptureStore {
    pub(crate) async fn open(
        client: &Client,
        database: &str,
        config: UsageCaptureConfig,
    ) -> Result<Self, SandboxStoreError> {
        let database = client.database(database);
        let writer = super::billing_authority::read_compatible(&database)
            .await
            .map_err(unavailable)?;
        if schema::pending_for_reader(
            &database,
            matches!(
                writer,
                super::billing_authority::usage_writer::Writer::V2 { .. }
            ),
        )
        .await
        .map_err(unavailable)?
            != 0
        {
            return Err(unavailable(
                "usage capture schema requires explicit migration",
            ));
        }
        Ok(Self {
            client: client.clone(),
            database,
            config,
            measured_member: None,
            writer,
        })
    }

    pub(crate) fn with_measured_member(mut self, member: Option<&str>) -> Self {
        self.measured_member = member.map(str::to_owned);
        self
    }

    pub(in crate::store) fn live_checkpoint_seconds(&self) -> u64 {
        self.config.live_checkpoint_seconds
    }

    pub(crate) fn allocated_destination(&self) -> Option<&str> {
        match &self.writer {
            super::billing_authority::usage_writer::Writer::V2 { destination } => Some(destination),
            _ => None,
        }
    }

    pub(crate) async fn verify_writer_destination(
        &self,
        destination: &str,
    ) -> Result<(), SandboxStoreError> {
        use super::billing_authority::{read_compatible, usage_writer::Writer};
        match read_compatible(&self.database).await.map_err(unavailable)? {
            Writer::V2 {
                destination: expected,
            } if expected != destination => {
                Err(unavailable("allocated evidence destination changed"))
            }
            _ => Ok(()),
        }
    }

    pub(crate) fn namespace(&self) -> &str {
        &self.config.namespace
    }

    pub(in crate::store) fn with_client(&self, client: &Client) -> Self {
        Self {
            client: client.clone(),
            database: client.database(self.database.name()),
            config: self.config.clone(),
            measured_member: self.measured_member.clone(),
            writer: self.writer.clone(),
        }
    }

    fn collection(&self, name: &str) -> Collection<Document> {
        majority_collection(&self.database, name)
    }
}

impl MongoSandboxStore {
    pub(crate) async fn with_usage_capture(
        mut self,
        config: Option<UsageCaptureConfig>,
    ) -> Result<Self, SandboxStoreError> {
        self.usage_capture = match config {
            None => None,
            Some(config) => Some(
                CaptureStore::open(&self.client, &self.sandboxes.namespace().db, config).await?,
            ),
        };
        Ok(self)
    }
}

fn unavailable(_: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable("allocated usage capture unavailable".into())
}

fn corrupt() -> SandboxStoreError {
    SandboxStoreError::Corrupt("allocated usage evidence integrity conflict".into())
}

async fn retry_delay(attempt: usize) {
    if attempt > 0 {
        tokio::time::sleep(std::time::Duration::from_millis(25 << (attempt - 1))).await;
    }
}

#[cfg(test)]
mod fixture_tests;
#[cfg(test)]
mod golden_v2;
#[cfg(test)]
mod mongo_tests;
#[cfg(test)]
mod shadow_drill;
