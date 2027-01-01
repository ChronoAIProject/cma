//! The rows and the custody of this application for one archive census.
use super::*;
use crate::retirement_archive::{DatabaseRecord, ExternalRecord, Manifest};
#[cfg(test)]
use cma_core_store::retirement_archive::export as core;
use cma_core_store::retirement_archive::export::{
    require_historical_request, ArchiveSource, HistoricalReceipts, ReceiptSource,
};
use layer2_core::document_artifacts::DocumentBlobStore;
use layer3_adapter::permanent_custody::PermanentCustody;

/// Read the Mongo census against the retained receipt without creating new custody.
pub(crate) async fn read_census(
    store: &ArchiveStore,
    request: &Request,
    bytes: &[u8],
    custody: &dyn PermanentCustody,
    blobs: Option<&dyn DocumentBlobStore>,
    historical: &Manifest,
) -> Result<(Vec<DatabaseRecord>, Vec<ExternalRecord>)> {
    require_historical_request(historical, request, bytes)?;
    super::schema::validate_manifest_census(historical)?;
    let receipts = HistoricalReceipts::new(historical);
    enumerate(store, request, bytes, custody, blobs, &receipts).await
}

async fn enumerate(
    store: &ArchiveStore,
    request: &Request,
    bytes: &[u8],
    custody: &dyn PermanentCustody,
    blobs: Option<&dyn DocumentBlobStore>,
    receipts: &impl ReceiptSource,
) -> Result<(Vec<DatabaseRecord>, Vec<ExternalRecord>)> {
    let original = store.original(request, bytes).await?;
    ArchiveSource {
        client: &store.client,
        database: &store.database,
        parents: &store.parents(),
        catalog: super::schema::catalog(),
        optional: super::super::isolation::OPTIONAL_COLLECTIONS,
        debts: cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS,
        documents: crate::document_artifacts::COLLECTION,
        shapes: &super::census::shapes(),
        port: &super::census::ArchiveRows,
        read_provenance: crate::store::agent_provenance::read,
    }
    .read(request, bytes, &original, custody, blobs, receipts)
    .await
}

#[cfg(test)]
pub(crate) async fn capture(
    store: &ArchiveStore,
    request: &Request,
    bytes: &[u8],
    custody: &dyn PermanentCustody,
    blobs: Option<&dyn DocumentBlobStore>,
) -> Result<(Vec<DatabaseRecord>, Vec<ExternalRecord>)> {
    let receipts = FixtureReceipts(&request.operation_id);
    enumerate(store, request, bytes, custody, blobs, &receipts).await
}

/// Creates the objects of an archive that a test needs.
#[cfg(test)]
struct FixtureReceipts<'a>(&'a str);

#[cfg(test)]
impl ReceiptSource for FixtureReceipts<'_> {
    async fn chunk(
        &self,
        custody: &dyn PermanentCustody,
        _record: &DatabaseRecord,
        data: Vec<u8>,
    ) -> Result<Option<ObjectReceipt>> {
        custody.retain(self.0, data).await.map(Some)
    }

    async fn external_object(
        &self,
        custody: &dyn PermanentCustody,
        _key: &str,
        data: Vec<u8>,
    ) -> Result<ObjectReceipt> {
        custody.retain(self.0, data).await
    }
}

#[cfg(test)]
enum Receipts<'a> {
    Historical(&'a Manifest),
    Fixture,
}

#[cfg(test)]
async fn document_objects(
    document: &Document,
    custody: &dyn PermanentCustody,
    blobs: Option<&dyn DocumentBlobStore>,
    request: &Request,
    receipts: Receipts<'_>,
) -> Result<Vec<ExternalRecord>> {
    let deleted = (super::census::shapes().known_deletion)(document)?;
    match receipts {
        Receipts::Historical(manifest) => {
            let receipts = HistoricalReceipts::new(manifest);
            core::document_objects(document, deleted, custody, blobs, &receipts).await
        }
        Receipts::Fixture => {
            let receipts = FixtureReceipts(&request.operation_id);
            core::document_objects(document, deleted, custody, blobs, &receipts).await
        }
    }
}

#[cfg(test)]
#[path = "export_tests.rs"]
mod tests;
