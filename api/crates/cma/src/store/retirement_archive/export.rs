//! A consistent snapshot of the complete declared service namespace closure.
//! No projections discard record fields. Unknown external storage fails closed.
use super::*;
use crate::retirement_archive::{DatabaseRecord, ExternalRecord, Manifest};
use layer2_core::document_artifacts::{DocumentBlobStore, StoredDocument};
use layer3_adapter::permanent_custody::PermanentCustody;
use sha2::{Digest, Sha256};
use std::time::Duration;
const MAX_DOCUMENTS: u64 = 2_000_000;
const MAX_BYTES: u64 = 32 * 1024 * 1024 * 1024;
const CHUNK: usize = 4 * 1024 * 1024;

/// Read the Mongo census against the retained receipt without creating new custody.
#[cfg(not(test))]
pub(crate) async fn capture(
    store: &ArchiveStore,
    request: &Request,
    bytes: &[u8],
    custody: &dyn PermanentCustody,
    blobs: Option<&dyn DocumentBlobStore>,
) -> Result<(Vec<DatabaseRecord>, Vec<ExternalRecord>)> {
    let receipt = store.manifest(request, bytes).await?;
    let historical =
        crate::retirement_archive::verify::load(custody, &receipt, request, bytes).await?;
    read_census(store, request, bytes, custody, blobs, &historical).await
}

pub(crate) async fn read_census(
    store: &ArchiveStore,
    request: &Request,
    bytes: &[u8],
    custody: &dyn PermanentCustody,
    blobs: Option<&dyn DocumentBlobStore>,
    historical: &Manifest,
) -> Result<(Vec<DatabaseRecord>, Vec<ExternalRecord>)> {
    if historical.operation_id != request.operation_id
        || historical.request_sha256 != digest(bytes)
        || historical.original_source.sha256 != request.source_sha256
    {
        return Err(REFUSED);
    }
    super::schema::validate_manifest_census(historical)?;
    enumerate(
        store,
        request,
        bytes,
        custody,
        blobs,
        Receipts::Historical(historical),
    )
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
    enumerate(store, request, bytes, custody, blobs, Receipts::Fixture).await
}

#[derive(Clone, Copy)]
enum Receipts<'a> {
    Historical(&'a Manifest),
    #[cfg(test)]
    Fixture,
}

impl Receipts<'_> {
    async fn chunk(
        self,
        custody: &dyn PermanentCustody,
        _operation_id: &str,
        record: &DatabaseRecord,
        data: Vec<u8>,
    ) -> Result<Option<ObjectReceipt>> {
        match self {
            Self::Historical(manifest) => {
                let Some(old) = manifest
                    .database
                    .iter()
                    .find(|row| row.collection == record.collection)
                else {
                    // The content digest identifies nonempty post-archive namespaces.
                    return Ok(None);
                };
                let receipt = old.objects.get(record.objects.len()).ok_or(REFUSED)?;
                check_object(custody, receipt, &data).await?;
                Ok(Some(receipt.clone()))
            }
            #[cfg(test)]
            Self::Fixture => custody.retain(_operation_id, data).await.map(Some),
        }
    }

    async fn external(
        self,
        custody: &dyn PermanentCustody,
        _operation_id: &str,
        key: &str,
        data: Vec<u8>,
    ) -> Result<ObjectReceipt> {
        match self {
            Self::Historical(manifest) => {
                let previous = manifest
                    .external
                    .iter()
                    .find(|record| record.key == key)
                    .ok_or(REFUSED)?;
                if previous.sha256 != digest(&data) {
                    return Err(REFUSED);
                }
                check_object(custody, &previous.object, &data).await?;
                Ok(previous.object.clone())
            }
            #[cfg(test)]
            Self::Fixture => custody.retain(_operation_id, data).await,
        }
    }
}

async fn check_object(
    custody: &dyn PermanentCustody,
    receipt: &ObjectReceipt,
    source: &[u8],
) -> Result<()> {
    if receipt.bytes != source.len() as u64
        || digest(source) != receipt.sha256
        || custody.read(receipt).await? != source
    {
        return Err(REFUSED);
    }
    Ok(())
}

async fn enumerate(
    store: &ArchiveStore,
    request: &Request,
    bytes: &[u8],
    custody: &dyn PermanentCustody,
    blobs: Option<&dyn DocumentBlobStore>,
    receipts: Receipts<'_>,
) -> Result<(Vec<DatabaseRecord>, Vec<ExternalRecord>)> {
    let original = store.original(request, bytes).await?;
    let original: Document =
        mongodb::bson::deserialize_from_slice(&original).map_err(|_| REFUSED)?;
    let mut session = store
        .client
        .start_session()
        .snapshot(true)
        .await
        .map_err(|_| REFUSED)?;
    let current = store
        .parents()
        .find_one(doc! {"_id":&request.sandbox_id})
        .read_concern(mongodb::options::ReadConcern::snapshot())
        .session(&mut session)
        .await
        .map_err(|_| REFUSED)?
        .ok_or(REFUSED)?;
    let parent = super::super::sandboxes::read_sandbox(&current).map_err(|_| REFUSED)?;
    if parent.lifecycle.retirement_archive.is_some() {
        accepted(&current, request, bytes)?;
        if !parent.retirement_archive_pending() {
            return Err(REFUSED);
        }
    } else if digest(&mongodb::bson::serialize_to_vec(&current).map_err(|_| REFUSED)?)
        != request.source_sha256
    {
        return Err(REFUSED);
    }
    super::census_catalog::require_settled_debt(&store.database, &request.sandbox_id, &mut session)
        .await?;
    let closure =
        super::census::identities(&store.database, &request.sandbox_id, &mut session).await?;
    super::census::validate_catalog()?;
    let mut records = Vec::new();
    let mut external = Vec::new();
    let mut total = 0;
    let mut document_count = 0;
    let optional: Vec<_> = super::schema::manifest_collections()
        .iter()
        .copied()
        .filter(|name| super::super::isolation::OPTIONAL_COLLECTIONS.contains(name))
        .collect();
    let present_optional = store
        .database
        .list_collection_names()
        .filter(doc! {"name":{"$in":&optional}})
        .await
        .map_err(|_| REFUSED)?;
    for &name in super::schema::manifest_collections() {
        // Disabled features have no collection or grants. An absent optional
        // namespace contributes an explicit empty inventory without reading it.
        if optional.contains(&name)
            && !present_optional
                .iter()
                .any(|present| present.as_str() == name)
        {
            records.push(DatabaseRecord {
                collection: name.into(),
                documents: 0,
                bytes: 0,
                sha256: digest(&[]),
                objects: Vec::new(),
            });
            continue;
        }
        let selected =
            super::census::selection(&store.database, name, &closure, &mut session).await?;
        let mut cursor = store
            .database
            .collection::<mongodb::bson::RawDocumentBuf>(name)
            .find(selected)
            .sort(doc! {"_id":1})
            .batch_size(64)
            .max_time(Duration::from_secs(30))
            .session(&mut session)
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
        while cursor.advance(&mut session).await.map_err(|_| REFUSED)? {
            let raw = cursor.deserialize_current().map_err(|_| REFUSED)?;
            let document = Document::try_from(&raw).map_err(|_| REFUSED)?;
            if name == crate::document_artifacts::COLLECTION {
                external
                    .extend(document_objects(&document, custody, blobs, request, receipts).await?);
            }
            let data = if name == "sandboxes" {
                mongodb::bson::serialize_to_vec(&original).map_err(|_| REFUSED)?
            } else {
                raw.as_bytes().to_vec()
            };
            record.documents += 1;
            document_count += 1;
            record.bytes += data.len() as u64;
            total += data.len() as u64;
            if document_count > MAX_DOCUMENTS || total > MAX_BYTES {
                return Err(REFUSED);
            }
            hasher.update(&data);
            // Whole BSON documents retain their native length framing and bytes.
            if chunk.len() + data.len() > CHUNK && !chunk.is_empty() {
                if let Some(receipt) = receipts
                    .chunk(
                        custody,
                        &request.operation_id,
                        &record,
                        std::mem::take(&mut chunk),
                    )
                    .await?
                {
                    record.objects.push(receipt);
                }
            }
            chunk.extend(data);
        }
        if !chunk.is_empty() {
            if let Some(receipt) = receipts
                .chunk(custody, &request.operation_id, &record, chunk)
                .await?
            {
                record.objects.push(receipt);
            }
        }
        record.sha256 = format!("{:x}", hasher.finalize());
        records.push(record);
    }
    external.sort_by(|a, b| a.key.cmp(&b.key));
    external.dedup();
    Ok((records, external))
}
async fn document_objects(
    document: &Document,
    custody: &dyn PermanentCustody,
    blobs: Option<&dyn DocumentBlobStore>,
    request: &Request,
    receipts: Receipts<'_>,
) -> Result<Vec<ExternalRecord>> {
    // A deleted Document retains immutable revision metadata, but its source
    // bytes have no archive publication right. They may already be reclaimed.
    if crate::document_artifacts::deletion::decode_audit(document)
        .map_err(|_| REFUSED)?
        .is_some()
    {
        return Ok(Vec::new());
    }
    if document.get_i64("document_schema_version").ok() != Some(1) {
        return Err(REFUSED);
    }
    let record: StoredDocument =
        mongodb::bson::deserialize_from_bson(document.get("record").ok_or(REFUSED)?.clone())
            .map_err(|_| REFUSED)?;
    record.validate().map_err(|_| REFUSED)?;
    let blobs = blobs.ok_or(REFUSED)?;
    let mut result = Vec::new();
    for revision in record.revisions {
        let data = blobs.get(&revision.object_key).await.map_err(|_| REFUSED)?;
        if digest(&data) != revision.metadata.sha256
            || data.len() as u64 != revision.metadata.size_bytes
        {
            return Err(REFUSED);
        }
        result.push(ExternalRecord {
            object: receipts
                .external(custody, &request.operation_id, &revision.object_key, data)
                .await?,
            key: revision.object_key,
            sha256: revision.metadata.sha256,
        });
    }
    Ok(result)
}

#[cfg(test)]
#[path = "export_tests.rs"]
mod tests;
