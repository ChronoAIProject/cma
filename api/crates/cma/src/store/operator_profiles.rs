//! Mongo operator inventory and retirement for all profile kinds.

use layer2_core::profiles::store::{ProfilePage, ProfileStoreError};
use layer2_core::profiles::{
    ProfileAdminQuery, ProfileAdminStore, ProfileAdminSummary, ProfileLocator,
};
use mongodb::bson::Document;
use mongodb::Collection;

use cma_platform::profiles::operator_retirement as retirement;

use super::sandbox_mongo::{require_version, MongoProfileStore, DOCUMENT_SCHEMA_VERSION};
use cma_platform::profiles::operator_inventory as inventory;

fn decode_agent(document: &Document) -> Result<ProfileAdminSummary, ProfileStoreError> {
    super::agent_profiles::read_profile(document).map(|profile| ProfileAdminSummary::from(&profile))
}

fn decode_workspace(document: &Document) -> Result<ProfileAdminSummary, ProfileStoreError> {
    super::workspace_profiles::read_profile(document)
        .map(|profile| ProfileAdminSummary::from(&profile))
}

fn decode_sandbox(document: &Document) -> Result<ProfileAdminSummary, ProfileStoreError> {
    super::sandbox_profiles::read_profile(document)
        .map(|profile| ProfileAdminSummary::from(&profile))
}

#[async_trait::async_trait]
impl ProfileAdminStore for MongoProfileStore {
    async fn list_profiles(
        &self,
        query: &ProfileAdminQuery,
    ) -> Result<ProfilePage<ProfileAdminSummary>, ProfileStoreError> {
        inventory::list_profiles(
            query,
            [
                inventory::InventorySource {
                    collection: &self.agent_profiles,
                    decode: decode_agent,
                },
                inventory::InventorySource {
                    collection: &self.workspace_profiles,
                    decode: decode_workspace,
                },
                inventory::InventorySource {
                    collection: &self.sandbox_profiles,
                    decode: decode_sandbox,
                },
            ],
        )
        .await
    }

    async fn retire_profile(
        &self,
        locator: &ProfileLocator,
        retired_at: String,
    ) -> Result<ProfileAdminSummary, ProfileStoreError> {
        retirement::require_retirable_profile(locator)?;
        let (collection, decode): (
            &Collection<Document>,
            fn(&Document) -> Result<ProfileAdminSummary, ProfileStoreError>,
        ) = match locator {
            ProfileLocator::Agent(_) => (&self.agent_profiles, decode_agent),
            ProfileLocator::Workspace(_) => (&self.workspace_profiles, decode_workspace),
            ProfileLocator::Sandbox(_) => (&self.sandbox_profiles, decode_sandbox),
        };
        let document = retirement::retire_document(
            collection,
            locator.as_str(),
            locator.kind().as_str(),
            &retired_at,
            DOCUMENT_SCHEMA_VERSION,
            require_version,
        )
        .await?;
        retirement::verify_retired(document, decode)
    }
}
