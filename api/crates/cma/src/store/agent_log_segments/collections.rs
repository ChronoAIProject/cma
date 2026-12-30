use crate::store::{durability::majority_collection, sandbox_mongo::MongoSandboxStore};
use mongodb::{bson::Document, Collection};

/// Handles use the same client/database as the original Agent collection.
/// Constructing them performs no DDL, preparation or configuration mutation.
pub(super) fn collection(store: &MongoSandboxStore, name: &str) -> Collection<Document> {
    match name {
        super::HEADS => store.segment_logs.heads.clone(),
        super::SEGMENTS => store.segment_logs.seals.clone(),
        super::PUBLICATIONS => store.segment_logs.publications.clone(),
        super::PROJECTIONS => store.segment_logs.projections.clone(),
        super::EVIDENCE => store.segment_logs.evidence.clone(),
        super::AUDITS => store.segment_logs.audits.clone(),
        _ => majority_collection(&store.client.database(&store.agents.namespace().db), name),
    }
}
