//! Mongo operator inventory and retirement for all profile kinds.

use mongodb::bson::Document;

use super::{
    operator_inventory::{self, InventorySource},
    operator_retirement, ProfileAdminQuery, ProfileAdminSummary, ProfileLocator, ProfilePage,
    ProfileStoreError,
};

/// A store's profile collections and typed decoders.
pub struct MongoProfileAdmin<'a> {
    pub agent: InventorySource<'a>,
    pub workspace: InventorySource<'a>,
    pub sandbox: InventorySource<'a>,
}

impl MongoProfileAdmin<'_> {
    // formal: core — Read the three profile kinds in inventory order. | rules::operator_inventory_includes_kind
    pub async fn list_profiles(
        self,
        query: &ProfileAdminQuery,
    ) -> Result<ProfilePage<ProfileAdminSummary>, ProfileStoreError> {
        operator_inventory::list_profiles(query, [self.agent, self.workspace, self.sandbox]).await
    }

    // formal: core — Protect the built-in profile before executing the retirement write and readback. | rules::operator_retirable_profile
    pub async fn retire_profile(
        self,
        locator: &ProfileLocator,
        retired_at: String,
        schema_version: i64,
        require_version: fn(&Document) -> Result<(), String>,
    ) -> Result<ProfileAdminSummary, ProfileStoreError> {
        operator_retirement::require_retirable_profile(locator)?;
        let source = match locator {
            ProfileLocator::Agent(_) => self.agent,
            ProfileLocator::Workspace(_) => self.workspace,
            ProfileLocator::Sandbox(_) => self.sandbox,
        };
        let document = operator_retirement::retire_document(
            source.collection,
            locator.as_str(),
            locator.kind().as_str(),
            &retired_at,
            schema_version,
            require_version,
        )
        .await?;
        operator_retirement::verify_retired(document, source.decode)
    }
}
