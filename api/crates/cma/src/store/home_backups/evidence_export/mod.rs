//! Agent Manager wiring for the explicit read-only Home Backup catalog export.
#[cfg(test)]
pub(super) mod authority {
    use super::{Result, COLLECTIONS};
    use cma_ops::catalog_export_authority;
    use mongodb::bson::Document;

    pub(in crate::store::home_backups) fn role(database: &str) -> Document {
        catalog_export_authority::role(database, &COLLECTIONS)
    }

    pub(in crate::store::home_backups) fn validate(
        status: &Document,
        database: &str,
    ) -> Result<()> {
        catalog_export_authority::validate(status, database, &COLLECTIONS)
    }
}

pub(crate) mod command_backend;
pub(crate) use command_backend as cli;
pub(super) mod projection_backend;
pub(super) use projection_backend as projection;

pub(super) use cma_ops::catalog_export_command::Result;
#[cfg(test)]
use cma_ops::catalog_export_command::CATALOG_COLLECTIONS as COLLECTIONS;
use cma_ops::catalog_snapshot::{self, CatalogSnapshotBackend};
pub(super) use cma_ops::catalog_snapshot::{
    CatalogSnapshotIdentity as Identity, CatalogSnapshotLimits as Limits,
};
use mongodb::{bson::Document, Client, Database};
use serde_json::Value;
use std::marker::PhantomData;

#[cfg(test)]
#[async_trait::async_trait]
pub(super) trait PageHook: Send + Sync {
    // formal: no decision — The test-only default returns success without adding an effect.
    async fn after_page(&self, _collection: &str, _page: usize) -> Result<()> {
        Ok(())
    }
}

#[cfg(test)]
#[async_trait::async_trait]
impl PageHook for () {}

#[cfg(test)]
#[tokio::test]
async fn default_page_observer_completes_without_an_effect() {
    let observer: &dyn PageHook = &();
    assert_eq!(observer.after_page("agent_profiles", 1).await, Ok(()));
    assert_eq!(observer.after_page("sandbox_profiles", 2).await, Ok(()));
}

struct SnapshotBackend<'a> {
    #[cfg(test)]
    hook: &'a dyn PageHook,
    _lifetime: PhantomData<&'a ()>,
}

#[async_trait::async_trait]
impl CatalogSnapshotBackend for SnapshotBackend<'_> {
    // formal: no decision — Forward the MongoDB preparation observation to the Ops schema rule.
    async fn schema_preparation(&self, database: &Database) -> Option<()> {
        super::schema_v1::require_prepared(database).await.ok()
    }

    // formal: no decision — Forward the original index inspection and collection presence to the Ops index rule.
    async fn sandbox_index_presence(&self, database: &Database) -> Option<bool> {
        crate::store::schema::index_contract_v1::inspect_collection(database, "sandboxes")
            .await
            .ok()
            .map(|inventory| inventory.is_some())
    }

    // formal: no decision — Forward the original BSON index parser's optional metadata entries.
    fn collection_entries(&self, reply: &Document) -> Option<Vec<Document>> {
        crate::store::schema::index_contract_v1::entries(reply).ok()
    }

    // formal: no decision — Forward the original collection name and row to the existing strict codecs.
    fn project(&self, collection: &str, row: Document) -> Result<Value> {
        projection::project(collection, row)
    }

    // formal: no decision — Observe the current RFC3339 clock through the existing application helper.
    fn observed_at(&self) -> String {
        layer2_core::now_rfc3339()
    }

    // formal: no decision — Forward the page to the test-only checkpoint and propagate its error.
    async fn page_checkpoint(&self, _collection: &str, _page: usize) -> Result<()> {
        #[cfg(test)]
        self.hook.after_page(_collection, _page).await?;
        Ok(())
    }
}

// formal: no decision — Forward the original client, database, identity and limits to the Ops snapshot reader.
pub(super) async fn observe(
    client: &Client,
    database: &Database,
    identity: Identity,
    limits: Limits,
    #[cfg(test)] hook: &dyn PageHook,
) -> Result<Vec<u8>> {
    let backend = SnapshotBackend {
        #[cfg(test)]
        hook,
        _lifetime: PhantomData,
    };
    catalog_snapshot::observe(&backend, client, database, identity, limits).await
}
