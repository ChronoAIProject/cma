//! Read the durable admission timestamp and immutable desktop intent.
use layer2_core::sandbox::store::{AgentCreateAdmission, SandboxStoreError};
use layer2_core::sandbox::{Agent, AgentOrigin};
use mongodb::bson::{doc, Bson, Document};
use std::time::Duration;

use crate::CoreStore;

pub mod rules;
use rules::{select_admission, StoredAdmission, StoredFlag, StoredRequest};

// formal: blocked — Name an absent flag, a boolean, or a value of another type. | BSON value type | A BSON boolean keeps its value; any other type is named as malformed. | creation_admission::typed_flags_reach_only_their_owner
fn flag(request: &Document, key: &str) -> StoredFlag {
    match request.get(key) {
        None => StoredFlag::Missing,
        Some(Bson::Boolean(value)) => StoredFlag::Value(*value),
        Some(_) => StoredFlag::Malformed,
    }
}

// formal: core — Report the stored admission time and flags only for this Agent's owner. | library type | Borrow the stored owner, time and flags without changing them. | agent_worker_store::creation_admission::rules::select_admission
fn admission(record: &Document, owner: &str) -> Option<AgentCreateAdmission> {
    let request = record
        .get_document("input")
        .ok()
        .and_then(|input| input.get_document("request").ok());
    let selected = select_admission(
        owner,
        &StoredAdmission {
            owner: record.get_str("owner").ok(),
            created_at_ms: record
                .get_datetime("created_at")
                .ok()
                .map(|value| value.timestamp_millis()),
            request: request.map(|request| StoredRequest {
                desktop: flag(request, "desktop"),
                machine_included: flag(request, "machine_included"),
            }),
        },
    )?;
    Some(AgentCreateAdmission {
        admitted_at_ms: selected.admitted_at_ms,
        desktop: selected.desktop,
        machine_included: selected.machine_included,
    })
}

impl CoreStore {
    /// The original durable admission of a lifecycle-created Agent, if its record still exists.
    // formal: core — Read one projected row by its operation identity within 200 ms. | MongoDB driver | Only a lifecycle Agent has an operation; the owner check judges the row. | agent_worker_store::creation_admission::rules::select_admission
    pub async fn agent_create_admission(
        &self,
        agent: &Agent,
    ) -> Result<Option<AgentCreateAdmission>, SandboxStoreError> {
        let AgentOrigin::Lifecycle { operation_id } = &agent.origin else {
            return Ok(None);
        };
        let record = self
            .lifecycle_operation_rows()
            .find_one(doc! { "_id": operation_id })
            .projection(
                doc! { "created_at": 1, "owner": 1, "input.request.desktop": 1,
                "input.request.machine_included": 1 },
            )
            .max_time(Duration::from_millis(200))
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        match record {
            Some(record) => Ok(admission(&record, agent.owner.as_str())),
            None => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests;
