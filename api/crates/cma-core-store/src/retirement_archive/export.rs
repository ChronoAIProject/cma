//! A consistent snapshot of the complete declared service namespace closure.
//! No projections discard record fields. Unknown external storage fails closed.

use std::{future::Future, time::Duration};

use layer2_core::document_artifacts::{DocumentBlobStore, StoredDocument};
use layer3_adapter::permanent_custody::{digest, ObjectReceipt, PermanentCustody};
use mongodb::{
    bson::{doc, Document, RawDocumentBuf},
    options::ReadConcern,
    Client, ClientSession, Collection, Database,
};
use sha2::{Digest, Sha256};

use super::catalog::Catalog;
use super::catalog_rules::{archive_first_name, archive_sandbox_collection};
use super::export_rules::{
    archive_chunk_full, archive_collection_absent, archive_digest_matches,
    archive_document_objects, archive_historical_request, archive_object_matches,
    archive_parent_check, archive_total_allowed, ArchiveParentCheck, DocumentObjects,
};
use super::lineage::ProvenanceReader;
use super::selection::{
    identities, require_settled_debt, selection, ArchivePort, Closure, ShapeChecks,
};
use super::{DatabaseRecord, ExternalRecord, Manifest, Request, Result, REFUSED};

/// Where the application keeps the rows of an archive.
pub struct ArchiveSource<'a, P> {
    pub client: &'a Client,
    pub database: &'a Database,
    pub parents: &'a Collection<Document>,
    pub catalog: Catalog<'a>,
    /// Collections that exist only when their feature was used.
    pub optional: &'a [&'a str],
    /// The collection of operational debts.
    pub debts: &'a str,
    /// The collection of documents with external source bytes.
    pub documents: &'a str,
    pub shapes: &'a ShapeChecks,
    pub port: &'a P,
    pub read_provenance: ProvenanceReader,
}

/// The rows and the external objects of one census.
pub type Census = (Vec<DatabaseRecord>, Vec<ExternalRecord>);

/// Gives the stored object for bytes that a census reads.
pub trait ReceiptSource: Sync {
    fn chunk(
        &self,
        custody: &dyn PermanentCustody,
        record: &DatabaseRecord,
        data: Vec<u8>,
    ) -> impl Future<Output = Result<Option<ObjectReceipt>>> + Send;
    fn external_object(
        &self,
        custody: &dyn PermanentCustody,
        key: &str,
        data: Vec<u8>,
    ) -> impl Future<Output = Result<ObjectReceipt>> + Send;
}

/// The objects of an archive that already exists. It never creates one.
pub struct HistoricalReceipts<'a> {
    manifest: &'a Manifest,
    collections: Vec<&'a str>,
    keys: Vec<&'a str>,
}

impl<'a> HistoricalReceipts<'a> {
    // formal: no decision — Name the collections and the external keys of the manifest.
    pub fn new(manifest: &'a Manifest) -> Self {
        Self {
            manifest,
            collections: manifest
                .database
                .iter()
                .map(|record| record.collection.as_str())
                .collect(),
            keys: manifest
                .external_objects
                .iter()
                .map(|record| record.key.as_str())
                .collect(),
        }
    }
}

impl ReceiptSource for HistoricalReceipts<'_> {
    // formal: core — Take the next stored object of this collection and compare its bytes. | retirement_archive::catalog_rules::archive_first_name
    async fn chunk(
        &self,
        custody: &dyn PermanentCustody,
        record: &DatabaseRecord,
        data: Vec<u8>,
    ) -> Result<Option<ObjectReceipt>> {
        let Some(index) = archive_first_name(&self.collections, &record.collection) else {
            // The content digest identifies nonempty post-archive namespaces.
            return Ok(None);
        };
        let old = self.manifest.database.get(index).ok_or(REFUSED)?;
        let receipt = old.objects.get(record.objects.len()).ok_or(REFUSED)?;
        check_object(custody, receipt, &data).await?;
        Ok(Some(receipt.clone()))
    }

    // formal: core — Find the external object by its key and compare its digest and its bytes. | retirement_archive::export_rules::archive_digest_matches
    async fn external_object(
        &self,
        custody: &dyn PermanentCustody,
        key: &str,
        data: Vec<u8>,
    ) -> Result<ObjectReceipt> {
        let index = archive_first_name(&self.keys, key).ok_or(REFUSED)?;
        let previous = self.manifest.external_objects.get(index).ok_or(REFUSED)?;
        if !archive_digest_matches(&previous.sha256, &digest(&data)) {
            return Err(REFUSED);
        }
        check_object(custody, &previous.object, &data).await?;
        Ok(previous.object.clone())
    }
}

/// Compare a stored object with the bytes that a census read.
// formal: core — Compare the receipt with the bytes, then the stored object with the bytes. | retirement_archive::export_rules::archive_object_matches
pub async fn check_object(
    custody: &dyn PermanentCustody,
    receipt: &ObjectReceipt,
    source: &[u8],
) -> Result<()> {
    let length = source.len() as u64;
    if !archive_object_matches(receipt.bytes, length, digest(source) == receipt.sha256) {
        return Err(REFUSED);
    }
    let stored = custody.read(receipt).await?;
    if !archive_object_matches(stored.len() as u64, length, stored == source) {
        return Err(REFUSED);
    }
    Ok(())
}

/// Require the manifest of the same request.
// formal: core — Compare the operation, the request and the source of the manifest with this request. | retirement_archive::export_rules::archive_historical_request
pub fn require_historical_request(
    historical: &Manifest,
    request: &Request,
    bytes: &[u8],
) -> Result<()> {
    if archive_historical_request(
        historical.operation_id == request.operation_id,
        historical.request_sha256 == digest(bytes),
        historical.original_source.sha256 == request.source_sha256,
    ) {
        Ok(())
    } else {
        Err(REFUSED)
    }
}

/// Count the rows and the bytes of a whole archive.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Totals {
    pub documents: u64,
    pub bytes: u64,
}

impl Totals {
    // formal: core — Add one row and refuse an archive over its limits. | retirement_archive::export_rules::archive_total_allowed
    pub fn add(&mut self, bytes: u64) -> Result<()> {
        self.documents += 1;
        self.bytes += bytes;
        if archive_total_allowed(self.documents, self.bytes) {
            Ok(())
        } else {
            Err(REFUSED)
        }
    }
}

impl<P: ArchivePort> ArchiveSource<'_, P> {
    /// Read every row of the Sandbox from one snapshot.
    // formal: core — Check the Sandbox and its debts, then read every covered collection. An absent optional one is empty. | MongoDB driver | Also decided by retirement_archive::catalog_rules::archive_first_name. | retirement_archive::export_rules::archive_collection_absent
    pub async fn read<R: ReceiptSource>(
        &self,
        request: &Request,
        bytes: &[u8],
        original: &[u8],
        custody: &dyn PermanentCustody,
        blobs: Option<&dyn DocumentBlobStore>,
        receipts: &R,
    ) -> Result<Census> {
        let original: Document =
            mongodb::bson::deserialize_from_slice(original).map_err(|_| REFUSED)?;
        let original = mongodb::bson::serialize_to_vec(&original).map_err(|_| REFUSED)?;
        let mut session = self
            .client
            .start_session()
            .snapshot(true)
            .await
            .map_err(|_| REFUSED)?;
        self.require_parent(request, bytes, &mut session).await?;
        require_settled_debt(self.database, self.debts, &request.sandbox_id, &mut session).await?;
        let closure = identities(
            self.database,
            &request.sandbox_id,
            &mut session,
            self.port,
            self.read_provenance,
        )
        .await?;
        self.catalog.validate()?;
        let names = self.catalog.manifest_collections();
        let optional: Vec<_> = names
            .iter()
            .copied()
            .filter(|name| self.optional.contains(name))
            .collect();
        let present = self
            .database
            .list_collection_names()
            .filter(doc! {"name":{"$in":&optional}})
            .await
            .map_err(|_| REFUSED)?;
        let present: Vec<_> = present.iter().map(String::as_str).collect();
        let mut rows = RowReader {
            original: &original,
            custody,
            blobs,
            receipts,
            totals: Totals::default(),
            external_objects: Vec::new(),
        };
        let mut records = Vec::new();
        for name in names {
            // Disabled features have no collection or grants. An absent optional
            // namespace contributes an explicit empty inventory without reading it.
            if archive_collection_absent(
                archive_first_name(&optional, name).is_some(),
                archive_first_name(&present, name).is_some(),
            ) {
                records.push(DatabaseRecord {
                    collection: name.into(),
                    documents: 0,
                    bytes: 0,
                    sha256: digest(&[]),
                    objects: Vec::new(),
                });
                continue;
            }
            records.push(
                self.read_collection(name, &closure, &mut rows, &mut session)
                    .await?,
            );
        }
        let mut objects = rows.external_objects;
        objects.sort_by(|a, b| a.key.cmp(&b.key));
        objects.dedup();
        Ok((records, objects))
    }

    // formal: core — Require a pending accepted archive, or the unchanged source before its admission. | retirement_archive::export_rules::archive_parent_check
    async fn require_parent(
        &self,
        request: &Request,
        bytes: &[u8],
        session: &mut ClientSession,
    ) -> Result<()> {
        let current = self
            .parents
            .find_one(doc! {"_id":&request.sandbox_id})
            .read_concern(ReadConcern::snapshot())
            .session(session)
            .await
            .map_err(|_| REFUSED)?
            .ok_or(REFUSED)?;
        let parent = self.port.read_sandbox(&current)?;
        match archive_parent_check(
            parent.lifecycle.retirement_archive.is_some(),
            parent.retirement_archive_pending(),
        ) {
            ArchiveParentCheck::Accepted => self.port.require_accepted(&current, request, bytes),
            ArchiveParentCheck::Source => {
                let source = mongodb::bson::serialize_to_vec(&current).map_err(|_| REFUSED)?;
                if archive_digest_matches(&request.source_sha256, &digest(&source)) {
                    Ok(())
                } else {
                    Err(REFUSED)
                }
            }
            ArchiveParentCheck::Refuse => Err(REFUSED),
        }
    }

    // formal: core — Read the selected rows in the order of their names and close an object before it is too large. | retirement_archive::export_rules::archive_chunk_full
    async fn read_collection<R: ReceiptSource>(
        &self,
        name: &str,
        closure: &Closure,
        rows: &mut RowReader<'_, R>,
        session: &mut ClientSession,
    ) -> Result<DatabaseRecord> {
        let policy = self.catalog.policy(name)?;
        let selected =
            selection(self.database, name, policy, closure, self.shapes, session).await?;
        let mut cursor = self
            .database
            .collection::<RawDocumentBuf>(name)
            .find(selected)
            .sort(doc! {"_id":1})
            .batch_size(64)
            .max_time(Duration::from_secs(30))
            .session(&mut *session)
            .await
            .map_err(|_| REFUSED)?;
        let mut record = DatabaseRecord {
            collection: name.into(),
            documents: 0,
            bytes: 0,
            sha256: String::new(),
            objects: Vec::new(),
        };
        let mut hasher = Sha256::new();
        let mut chunk = Vec::new();
        while cursor.advance(&mut *session).await.map_err(|_| REFUSED)? {
            let raw = cursor.deserialize_current().map_err(|_| REFUSED)?;
            let document = Document::try_from(&raw).map_err(|_| REFUSED)?;
            if name == self.documents {
                let deleted = (self.shapes.known_deletion)(&document)?;
                rows.read_document(&document, deleted).await?;
            }
            let data = if archive_sandbox_collection(name) {
                rows.original.to_vec()
            } else {
                raw.as_bytes().to_vec()
            };
            record.documents += 1;
            record.bytes += data.len() as u64;
            rows.totals.add(data.len() as u64)?;
            hasher.update(&data);
            // Whole BSON documents retain their native length framing and bytes.
            if archive_chunk_full(chunk.len(), data.len()) {
                rows.close(&mut record, std::mem::take(&mut chunk)).await?;
            }
            chunk.extend(data);
        }
        if !chunk.is_empty() {
            rows.close(&mut record, chunk).await?;
        }
        record.sha256 = format!("{:x}", hasher.finalize());
        Ok(record)
    }
}

struct RowReader<'a, R> {
    original: &'a [u8],
    custody: &'a dyn PermanentCustody,
    blobs: Option<&'a dyn DocumentBlobStore>,
    receipts: &'a R,
    totals: Totals,
    external_objects: Vec<ExternalRecord>,
}

impl<R: ReceiptSource> RowReader<'_, R> {
    // formal: blocked — Append the stored object of these bytes to its collection. | Awaited custody reader | Only an early return follows; the receipts check the object by export_rules::archive_object_matches. | store::retirement_archive::tests::full_archive_reconstructs_home_conversations_and_ledgers_before_gate_release
    async fn close(&self, record: &mut DatabaseRecord, data: Vec<u8>) -> Result<()> {
        let receipt = self.receipts.chunk(self.custody, record, data).await?;
        record.objects.extend(receipt);
        Ok(())
    }

    // formal: blocked — Append the external objects of one document row. | Awaited document reader | Only an early return follows; document_objects decides by export_rules::archive_document_objects. | store::retirement_archive::tests::census_tests::documents::document_origin_annotation_cannot_archive_another_accounts_body
    async fn read_document(&mut self, document: &Document, deleted: bool) -> Result<()> {
        let objects =
            document_objects(document, deleted, self.custody, self.blobs, self.receipts).await?;
        self.external_objects.extend(objects);
        Ok(())
    }
}

/// Read the source bytes of every revision of one document.
// formal: core — Skip a deleted document, refuse an unknown version and compare every revision with its stored length and digest. | retirement_archive::export_rules::archive_document_objects
pub async fn document_objects<R: ReceiptSource>(
    document: &Document,
    deleted: bool,
    custody: &dyn PermanentCustody,
    blobs: Option<&dyn DocumentBlobStore>,
    receipts: &R,
) -> Result<Vec<ExternalRecord>> {
    // A deleted Document retains immutable revision metadata, but its source
    // bytes have no archive publication right. They may already be reclaimed.
    match archive_document_objects(deleted, document.get_i64("document_schema_version").ok()) {
        DocumentObjects::None => return Ok(Vec::new()),
        DocumentObjects::Read => {}
        DocumentObjects::Refuse => return Err(REFUSED),
    }
    let record: StoredDocument =
        mongodb::bson::deserialize_from_bson(document.get("record").ok_or(REFUSED)?.clone())
            .map_err(|_| REFUSED)?;
    record.validate().map_err(|_| REFUSED)?;
    let blobs = blobs.ok_or(REFUSED)?;
    let mut result = Vec::new();
    for revision in record.revisions {
        let data = blobs.get(&revision.object_key).await.map_err(|_| REFUSED)?;
        if !archive_object_matches(
            revision.metadata.size_bytes,
            data.len() as u64,
            digest(&data) == revision.metadata.sha256,
        ) {
            return Err(REFUSED);
        }
        result.push(ExternalRecord {
            object: receipts
                .external_object(custody, &revision.object_key, data)
                .await?,
            key: revision.object_key,
            sha256: revision.metadata.sha256,
        });
    }
    Ok(result)
}
