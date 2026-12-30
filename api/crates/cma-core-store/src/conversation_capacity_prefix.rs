//! Retain already acknowledged private text when a compact failure cannot flush it.
use std::future::Future;

use cma_kit_mongo::record_bson;
use layer2_core::sandbox::store::{AgentConversationCapacitySettlement, SandboxStoreError};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession,
};

use crate::CoreStore;

mod rules;

#[cfg(verus_keep_ghost)]
include!("conversation_capacity_prefix/client_exports_spec.rs");

const FIELD: &str = "agent_capacity_prefix_v1";

#[derive(Debug)]
pub enum PrefixPersistenceError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
}

#[derive(Debug, PartialEq, Eq)]
pub struct PrefixWrite {
    pub filter: Document,
    pub update: Document,
}

// formal: core — Keep the original Agent key and retained-prefix field for the checked write decision. | conversation_capacity_prefix::rules::prefix_plan
pub fn plan_write(
    row: &Document,
    agent_id: &str,
    candidate: Option<Bson>,
) -> Result<Option<PrefixWrite>, SandboxStoreError> {
    let stored_matches = candidate
        .as_ref()
        .and_then(|value| row.get(FIELD).map(|actual| actual == value));
    match rules::prefix_plan(candidate, stored_matches) {
        rules::PrefixPlan::Skip => Ok(None),
        rules::PrefixPlan::Conflict => Err(SandboxStoreError::Conflict),
        rules::PrefixPlan::Write(value) => Ok(Some(PrefixWrite {
            filter: doc! {"_id": agent_id},
            update: doc! {"$set": {FIELD: value}},
        })),
    }
}

// formal: core — Project the MongoDB matched-row count into the existing conflict result. | conversation_capacity_prefix::rules::prefix_update_matched
pub fn require_matched_update(matched_count: u64) -> Result<(), SandboxStoreError> {
    if rules::prefix_update_matched(matched_count) {
        Ok(())
    } else {
        Err(SandboxStoreError::Conflict)
    }
}

impl CoreStore {
    // formal: core — Serialize the validated checkpoint, then apply the checked update in the caller's transaction. | conversation_capacity_prefix::rules::prefix_plan
    pub async fn preserve_conversation_capacity_prefix(
        &self,
        row: &Document,
        proof: &AgentConversationCapacitySettlement,
        session: &mut ClientSession,
    ) -> Result<(), PrefixPersistenceError> {
        let candidate = proof
            .retained_prefix()
            .map(|prefix| {
                prefix.validate()?;
                record_bson(prefix).map_err(SandboxStoreError::Corrupt)
            })
            .transpose()
            .map_err(PrefixPersistenceError::Domain)?;
        let write = plan_write(row, proof.current().id.as_str(), candidate)
            .map_err(PrefixPersistenceError::Domain)?;
        // The caller has already written the compact receipt in this same transaction.
        apply_write(write, |plan| async move {
            self.agents()
                .update_one(plan.filter, plan.update)
                .session(session)
                .await
                .map(|saved| saved.matched_count)
        })
        .await
    }
}

// formal: core — Run at most one MongoDB update for a checked plan and inspect its row count afterward. | conversation_capacity_prefix::rules::prefix_update_matched
async fn apply_write<F: Future<Output = Result<u64, mongodb::error::Error>>>(
    plan: Option<PrefixWrite>,
    update: impl FnOnce(PrefixWrite) -> F,
) -> Result<(), PrefixPersistenceError> {
    let Some(plan) = plan else {
        return Ok(());
    };
    let matched = update(plan).await.map_err(PrefixPersistenceError::Driver)?;
    require_matched_update(matched).map_err(PrefixPersistenceError::Domain)
}

// formal: core — Compare the stored BSON value when replay requires retained prefix evidence. | conversation_capacity_prefix::rules::prefix_replay_rule
pub fn snapshot_matches(row: &Document, expected: Option<&Bson>) -> bool {
    rules::prefix_replayed(expected.is_some(), row.get(FIELD) == expected)
}

// formal: core — Serialize the retained checkpoint before applying the snapshot match. | conversation_capacity_prefix::rules::prefix_replay_rule
pub fn matches(
    row: &Document,
    proof: &AgentConversationCapacitySettlement,
) -> Result<bool, SandboxStoreError> {
    let expected = proof
        .retained_prefix()
        .map(record_bson)
        .transpose()
        .map_err(SandboxStoreError::Corrupt)?;
    Ok(snapshot_matches(row, expected.as_ref()))
}

#[cfg(test)]
mod tests;
