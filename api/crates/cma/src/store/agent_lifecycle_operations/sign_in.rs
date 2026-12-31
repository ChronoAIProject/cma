//! A sign-in can make a wait due. The ordinary claim and fresh credential check still decide it.
use super::*;
use cma_sandbox_ops::sign_in_wake::{CMA_CREDENTIALS, WAITING_FOR_CONNECTION};
use mongodb::{bson::Document, options::Hint};

// Apply retry_after_sign_in atomically on the server clock. The equality on
// owner bounds the index scan. Expression equality rejects array element matches.
fn sign_in_filter(subject: &SubjectId) -> Document {
    doc! {
        "owner": subject.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "$expr": { "$and": [
            { "$eq": ["$owner", { "$literal": subject.as_str() }] },
            { "$eq": ["$status", WAITING_FOR_CONNECTION] },
            { "$eq": [{ "$type": "$connection" }, "object"] },
            { "$eq": ["$connection.services", [CMA_CREDENTIALS]] },
            { "$in": [{ "$type": "$connection.repository_access" }, ["missing", "null"]] },
            { "$in": [{ "$type": "$connection.repository_scope_repair" }, ["missing", "null"]] },
            { "$eq": [{ "$type": "$retry_at" }, "date"] },
            { "$gt": ["$retry_at", "$$NOW"] },
        ] },
    }
}

fn sign_in_update() -> Vec<Document> {
    vec![doc! { "$set": { "retry_at": "$$NOW" } }]
}

impl MongoAgentLifecycleStore {
    pub(crate) async fn wake_after_sign_in(&self, subject: &SubjectId) -> Result<u64, StoreError> {
        self.operations
            .update_many(sign_in_filter(subject), sign_in_update())
            .hint(Hint::Name(OWNER_KEY_INDEX.to_owned()))
            .await
            .map(|result| result.modified_count)
            .map_err(driver)
    }
}

#[cfg(test)]
mod tests;
