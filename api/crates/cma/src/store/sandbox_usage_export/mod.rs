//! Retained source custody and bounded projection, independent of transport.
mod ports;
pub(crate) use cma_usage::completeness_delivery_storage::{
    CompletenessAttempt, CompletenessReceipt, CompletenessResult,
};
use cma_usage::completeness_delivery_storage::MinuteOutcome;
#[cfg(test)]
mod delivery {
    use super::*;
    use crate::sandbox_usage_export::Receipt;
    use cma_usage::allocated_delivery::StoredDeliveryState as State;
    use mongodb::bson::{Bson, DateTime};
    use serde::{Deserialize, Serialize};

    pub(super) mod compatibility_tests;
    mod fixtures;
    pub(super) use fixtures::exercise_expired_forbidden;
}
#[cfg(test)]
mod producer_fixtures;
pub(crate) use cma_usage::allocated_delivery::{DeliveryAttempt, DeliveryOutcome};
mod measured;
pub(crate) use cma_usage::allocated_outbox::FrozenUsageEvent;
pub(crate) use measured::{retain_binding_bridge, run_repair_command, FreezeMeasuredInput};
mod payload {
    pub(super) use cma_usage::allocated_payload::billing_id;

    #[cfg(test)]
    pub(super) fn fact_value(
        capture: &super::records::Captured,
        fact: &cma_usage::sandbox_usage_evidence::MinuteFact,
        id: &str,
    ) -> Result<serde_json::Value, super::SandboxStoreError> {
        use cma_usage::allocated_payload::{self, AllocatedPayloadError};
        allocated_payload::fact_value(capture, fact, id).map_err(|error| match error {
            AllocatedPayloadError::Corrupt => super::corrupt(),
            AllocatedPayloadError::BindingMissing => super::SandboxStoreError::Unavailable(
                "allocated usage binding evidence missing".into(),
            ),
        })
    }
}
mod records {
    use super::{corrupt, Document, SandboxStoreError};
    use cma_usage::allocated_stream_records;
    pub(super) use cma_usage::allocated_stream_records::{
        hash, Captured, ResourceSnapshot, Stream,
    };
    use mongodb::bson::Bson;
    use serde::{de::DeserializeOwned, Serialize};

    // formal: no decision — Give the Usage codec's error its existing CMA representation.
    pub(super) fn encode<T: Serialize>(record: &T) -> Result<Bson, SandboxStoreError> {
        allocated_stream_records::encode(record).map_err(|_| corrupt())
    }

    // formal: no decision — Give the Usage codec's error its existing CMA representation.
    pub(super) fn decode<T: DeserializeOwned>(document: &Document) -> Result<T, SandboxStoreError> {
        allocated_stream_records::decode(document).map_err(|_| corrupt())
    }

    // formal: no decision — Give signed BSON coordinate overflow its existing CMA representation.
    pub(super) fn number(value: u64) -> Result<i64, SandboxStoreError> {
        allocated_stream_records::number(value).map_err(|_| corrupt())
    }

    // formal: no decision — Give the Usage stream reader's error its existing CMA representation.
    pub(super) fn read_stream(document: &Document) -> Result<Stream, SandboxStoreError> {
        Stream::read(document).map_err(|_| corrupt())
    }
}
pub(in crate::store) mod schema;

use super::{durability::majority_collection, sandbox_mongo::MongoSandboxStore};
use crate::config::UsageCaptureConfig;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{
    bson::{doc, Document},
    Client, Collection, Database,
};

pub(crate) use cma_usage::allocated_inventory::INVENTORY;
pub(crate) use cma_usage::allocated_project::{CAPTURES, EVIDENCE, OUTBOX, STREAMS};
pub(crate) const COLLECTIONS: &[&str] = &[CAPTURES, EVIDENCE, OUTBOX, STREAMS, INVENTORY];

#[derive(Clone)]
pub(crate) struct CaptureStore {
    client: Client,
    database: Database,
    config: UsageCaptureConfig,
    measured_member: Option<String>,
}

impl CaptureStore {
    pub(crate) async fn open(
        client: &Client,
        database: &str,
        config: UsageCaptureConfig,
    ) -> Result<Self, SandboxStoreError> {
        let database = client.database(database);
        if schema::pending(&database).await.map_err(unavailable)? != 0 {
            return Err(unavailable(
                "usage capture schema requires explicit migration",
            ));
        }
        Ok(Self {
            client: client.clone(),
            database,
            config,
            measured_member: None,
        })
    }

    pub(crate) fn with_measured_member(mut self, member: Option<&str>) -> Self {
        self.measured_member = member.map(str::to_owned);
        self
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

// formal: core — Retain the CMA corruption error for the Usage BSON capture reader. | allocated_project_rules::capture_identity
fn read_capture(document: &Document) -> Result<records::Captured, SandboxStoreError> {
    cma_usage::allocated_project::read_capture(document).map_err(|_| corrupt())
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
mod mongo_tests;
#[cfg(test)]
mod shadow_drill;
