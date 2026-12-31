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
pub(crate) use cma_usage::allocated_outbox::FrozenUsageEvent;
mod payload {
    use super::{
        corrupt,
        records::{Captured, Stream},
        SandboxStoreError,
    };
    use cma_usage::{
        allocated_payload::{self, AllocatedPayloadError},
        sandbox_usage_evidence::MinuteFact,
    };
    use serde_json::Value;

    pub(super) use cma_usage::allocated_payload::{billing_id, Ids};

    // formal: no decision — Retain the existing CMA errors for the two wire-construction failures.
    fn error(failure: AllocatedPayloadError) -> SandboxStoreError {
        match failure {
            AllocatedPayloadError::Corrupt => corrupt(),
            AllocatedPayloadError::BindingMissing => {
                SandboxStoreError::Unavailable("allocated usage binding evidence missing".into())
            }
        }
    }

    // formal: core — Pass the current stream, capture and original clock to the Usage wire builder. | allocated_payload_rules::payload_missing_range
    pub(super) fn opening(
        stream: &Stream,
        capture: &Captured,
        id: &str,
        now: u64,
    ) -> Result<Value, SandboxStoreError> {
        allocated_payload::opening(stream, capture, id, now).map_err(error)
    }

    // formal: core — Pass the original facts, IDs, part and clock to the Usage wire builder. | allocated_payload_rules::payload_fact_order
    pub(super) fn usage(
        stream: &Stream,
        capture: &Captured,
        facts: &[MinuteFact],
        ids: &Ids,
        part: u64,
        now: u64,
    ) -> Result<Value, SandboxStoreError> {
        allocated_payload::usage(stream, capture, facts, ids, part, now).map_err(error)
    }

    #[cfg(test)]
    pub(super) fn fact_value(
        capture: &Captured,
        fact: &MinuteFact,
        id: &str,
    ) -> Result<Value, SandboxStoreError> {
        allocated_payload::fact_value(capture, fact, id).map_err(error)
    }
}
mod project;
mod records {
    use super::{corrupt, Document, SandboxStoreError};
    use cma_usage::allocated_stream_records;
    pub(super) use cma_usage::allocated_stream_records::{hash, Captured, ResourceSnapshot, Stream};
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

    // formal: no decision — Give the Usage stream writer's error its existing CMA representation.
    pub(super) fn stream_document(stream: &Stream) -> Result<Document, SandboxStoreError> {
        stream.document().map_err(|_| corrupt())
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
