use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::doc;

use super::MongoSandboxStore;

impl MongoSandboxStore {
    /// A malformed reservation is held during startup containment, never reclaimed.
    pub(in crate::store) fn hold_corrupt_reservation(
        &self,
        collection: &mongodb::Collection<mongodb::bson::Document>,
        id: &layer2_core::SandboxId,
        error: &SandboxStoreError,
    ) -> bool {
        if !self.startup_document_containment || !matches!(error, SandboxStoreError::Corrupt(_)) {
            return false;
        }
        super::super::schema::log_held_document(
            collection.name(),
            Some(&mongodb::bson::Bson::String(id.to_string())),
        );
        true
    }

    /// The Warm Pool v2 migration converges every non-terminal legacy warm
    /// Sandbox row and refuses one that still owns a runtime or home. Until it
    /// has, such a row keeps holding its id so reconciliation never reclaims it.
    pub(super) async fn legacy_warm_residue(
        &self,
        id: &layer2_core::SandboxId,
    ) -> Result<bool, SandboxStoreError> {
        const LIVE: [&str; 4] = ["preparing", "installing", "ready", "retiring"];
        self.warm_sandboxes
            .find_one(doc! {
                "_id": id.as_str(),
                "$or": [{"state": {"$in": LIVE}}, {"record.state": {"$in": LIVE}}],
            })
            .projection(doc! {"_id": 1})
            .await
            .map(|row| row.is_some())
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))
    }
}
