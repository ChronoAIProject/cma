use super::*;
use mongodb::bson::Document;

pub(crate) struct RepositoryWait {
    pub(crate) record: LifecycleRecord,
    original: Document,
}

impl LifecycleRecord {
    pub(crate) fn repository_wait_token(&self) -> Option<String> {
        let request = &self.input.request;
        let connection = self.connection.as_ref()?;
        if self.status != "waiting_for_connection"
            || !matches!(
                self.input.behavior,
                LifecycleBehavior::PromptRepository
                    | LifecycleBehavior::ManagedRepository
                    | LifecycleBehavior::RepositoryChoice
            )
            || !connection
                .services
                .iter()
                .any(|service| service == crate::trigger::GITHUB_SERVICE)
            || connection.repository_access
                == Some(layer1_public::rest::RepositoryAccessRefusal::RuntimeUnsupported)
            || request.repository.as_ref()?.connection_id.is_some()
            || request.sandbox_id.is_some()
            || request.workspace_id.is_some()
            || self.sandbox_id.is_some()
            || self.agent_id.is_some()
            || self.repository_access_pin.is_some()
            || self.public_repository.is_some()
            || self.lease_token.is_some()
            || self.lease_expires_at.is_some()
            || self.canary_admission.is_some()
            || super::canary_key::is_reserved(&self.key)
        {
            return None;
        }
        // The durable claim count distinguishes a new wait even if every
        // visible connection field and the timestamp are identical.
        layer2_core::profiles::content_digest(self).ok()
    }
}

impl MongoAgentLifecycleStore {
    pub(crate) async fn repository_wait(
        &self,
        owner: &SubjectId,
        id: &str,
    ) -> Result<Option<RepositoryWait>, StoreError> {
        let original = self
            .operations
            .clone_with_type::<Document>()
            .find_one(doc! {"_id": id, "owner": owner.as_str()})
            .await
            .map_err(driver)?;
        original
            .map(|original| {
                let record: LifecycleRecord =
                    mongodb::bson::deserialize_from_document(original.clone())
                        .map_err(|error| StoreError::Malformed(error.to_string()))?;
                schema::require_current(record.document_schema_version)?;
                Ok(RepositoryWait { record, original })
            })
            .transpose()
    }

    pub(crate) async fn resume_verified_repository(
        &self,
        wait: &RepositoryWait,
        pin: &RepositoryAccessPin,
    ) -> Result<Option<LifecycleRecord>, StoreError> {
        let mut filter = doc! {
            "_id": &wait.record.id,
            "owner": &wait.record.owner,
            "document_schema_version": DOCUMENT_SCHEMA_VERSION,
            "status": "waiting_for_connection",
        };
        // Match the exact stored BSON for optional fields on older records.
        for field in [
            "attempts",
            "updated_at",
            "phase",
            "key",
            "fingerprint",
            "input",
            "connection",
            "creation_wire",
            "creation_fence",
            "released_lane",
            "canary_admission",
            "lease_token",
            "lease_expires_at",
            "retry_at",
            "sandbox_id",
            "agent_id",
            "repository_commit",
            "public_repository",
            "repository_access_pin",
        ] {
            filter.insert(
                field,
                doc! {"$eq": wait.original.get(field).cloned().unwrap_or(Bson::Null)},
            );
        }
        let pin_value = mongodb::bson::serialize_to_bson(pin)
            .map_err(|error| StoreError::Malformed(error.to_string()))?;
        self.operations
            .find_one_and_update(
                filter,
                doc! {"$set": {
                    "repository_access_pin": pin_value,
                    "repository_commit": &pin.commit,
                    "status": "queued",
                    "connection": Bson::Null,
                    "retry_at": Bson::Null,
                    "lease_expires_at": Bson::Null,
                    "lease_token": Bson::Null,
                    "updated_at": DateTime::now(),
                }},
            )
            .return_document(ReturnDocument::After)
            .await
            .map_err(driver)
    }
}
