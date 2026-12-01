use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use layer2_core::{SandboxId, StoreError};
use mongodb::bson::{self, doc, Document};

use super::super::{credential_id, CredentialMaterial, MongoSandboxCredentialStore};

impl MongoSandboxCredentialStore {
    /// Read encrypted custody from the caller's existing transaction snapshot.
    pub(in crate::store) async fn get_in_scope(
        &self,
        sandbox: &SandboxId,
        generation: u64,
        scope: &mut TransactionScope<'_>,
    ) -> Result<Option<CredentialMaterial>, StoreError> {
        let collection = self.collection.clone_with_type::<Document>();
        let row = scope
            .find_one(
                &collection,
                doc! { "_id": credential_id(sandbox, generation) },
            )
            .await
            .map_err(|_| StoreError::Unavailable("credential custody unavailable".into()))?;
        row.map(|row| {
            let document = bson::deserialize_from_document(row)
                .map_err(|_| StoreError::Malformed("invalid sandbox credential document".into()))?;
            self.material(document)
        })
        .transpose()
    }
}
