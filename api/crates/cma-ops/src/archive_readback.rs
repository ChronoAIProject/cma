//! Verify retained archive custody and reconstruct the original evidence in a new directory.

use std::{
    collections::BTreeSet,
    fs::{File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

use mongodb::bson::{self, doc, Document};
use sha2::{Digest, Sha256};

use crate::archive_readback_rules::{
    archive_bson_extent, archive_bson_record, archive_database_extent, archive_digest_agrees,
    archive_file_contents, archive_file_rebuilt, archive_manifest_header, archive_original_bytes,
    archive_policy_agrees, archive_reconstruction_size, archive_role_has_records,
    archive_role_retained, ArchiveFileContents, ArchivePolicy,
};

pub type Result<T> = std::result::Result<T, &'static str>;
const REFUSED: &str =
    "retirement archive command refused or incomplete; reconcile the original operation";

pub struct ArchiveReadbackRequest<'a> {
    pub operation: &'a str,
    pub source_sha256: &'a str,
    pub exclusion_sha256: &'a str,
}

pub struct ArchiveReadbackManifest<'a, Receipt, Policy, FileRecord, DatabaseRecord, ExternalRecord>
{
    pub format: u32,
    pub operation: &'a str,
    pub request_sha256: &'a str,
    pub original_request: &'a Receipt,
    pub original_source: &'a Receipt,
    pub exclusion: &'a Receipt,
    pub policy: &'a Policy,
    pub files: &'a [FileRecord],
    pub database: &'a [DatabaseRecord],
    pub external_records: &'a [ExternalRecord],
}

pub struct ArchiveReadbackFile<'a, Entry, Receipt> {
    pub entry: &'a Entry,
    pub sha256: &'a str,
    pub objects: &'a [Receipt],
    pub regular: bool,
    pub length: u64,
}

pub struct ArchiveReadbackDatabase<'a, Receipt> {
    pub collection: &'a str,
    pub sha256: &'a str,
    pub documents: u64,
    pub bytes: u64,
    pub objects: &'a [Receipt],
}

pub struct ArchiveReadbackExternal<'a, Receipt> {
    pub sha256: &'a str,
    pub object: &'a Receipt,
}

pub enum ArchiveReadbackRecord<'a, Manifest, FileRecord, DatabaseRecord, ExternalRecord> {
    Manifest(&'a Manifest),
    File(&'a FileRecord),
    Database(&'a DatabaseRecord),
    External(&'a ExternalRecord),
}

pub struct ArchiveReadbackEvidence {
    pub custody_sha256: String,
    pub objects: u64,
    pub files: u64,
    pub documents: u64,
    pub bytes: u64,
    pub restore_sha256: String,
}

/// Adapters retain the existing provider receipts, archive codecs and descriptor-based restore driver.
#[async_trait::async_trait]
pub trait ArchiveReadbackBackend: Sync {
    type Receipt: Sync;
    type Policy;
    type Manifest;
    type FileRecord;
    type DatabaseRecord;
    type ExternalRecord;
    type Entry;
    type Tree;

    async fn read(&self, receipt: &Self::Receipt) -> Result<Vec<u8>>;
    async fn policy(&self) -> Result<Self::Policy>;
    fn policy_digest(&self, policy: &Self::Policy) -> Result<String>;
    fn policy_facts<'a>(&self, policy: &'a Self::Policy) -> ArchivePolicy<'a>;
    fn decode_manifest(&self, bytes: &[u8]) -> Result<Self::Manifest>;
    fn validate_census(&self, manifest: &Self::Manifest) -> Result<()>;
    fn manifest<'a>(
        &self,
        manifest: &'a Self::Manifest,
    ) -> ArchiveReadbackManifest<
        'a,
        Self::Receipt,
        Self::Policy,
        Self::FileRecord,
        Self::DatabaseRecord,
        Self::ExternalRecord,
    >;
    fn file_role<'a>(&self, record: &'a Self::FileRecord) -> &'a str;
    fn file<'a>(
        &self,
        record: &'a Self::FileRecord,
    ) -> ArchiveReadbackFile<'a, Self::Entry, Self::Receipt>;
    fn database<'a>(
        &self,
        record: &'a Self::DatabaseRecord,
    ) -> ArchiveReadbackDatabase<'a, Self::Receipt>;
    fn external_record<'a>(
        &self,
        record: &'a Self::ExternalRecord,
    ) -> ArchiveReadbackExternal<'a, Self::Receipt>;
    fn encode(
        &self,
        record: ArchiveReadbackRecord<
            '_,
            Self::Manifest,
            Self::FileRecord,
            Self::DatabaseRecord,
            Self::ExternalRecord,
        >,
    ) -> Result<Vec<u8>>;

    fn create_tree(&self, path: &Path) -> Result<Self::Tree>;
    fn tree_path<'a>(&self, tree: &'a Self::Tree) -> &'a Path;
    fn add_entry(&self, tree: &mut Self::Tree, entry: &Self::Entry) -> Result<Option<File>>;
    fn write_chunk(&self, output: &mut File, bytes: &[u8]) -> Result<()>;
    fn verify_file(&self, tree: &Self::Tree, entry: &Self::Entry, sha256: &str) -> Result<()>;
    fn finish_tree(&self, tree: &Self::Tree) -> Result<()>;
}

// formal: blocked — The async archive driver, Serde and SHA-256 supply original observations to archive_manifest_header, archive_digest_agrees, archive_original_bytes and archive_policy_agrees before the census check. | archive_readback_boundary::archive_binding_checks_exact_wire_evidence
pub async fn load<Backend: ArchiveReadbackBackend>(
    backend: &Backend,
    receipt: &Backend::Receipt,
    request: &ArchiveReadbackRequest<'_>,
    bytes: &[u8],
) -> Result<Backend::Manifest> {
    let manifest = backend.decode_manifest(&backend.read(receipt).await?)?;
    let view = backend.manifest(&manifest);
    if !archive_manifest_header(view.format, view.operation, request.operation) {
        return Err(REFUSED);
    }
    if !archive_digest_agrees(&digest(bytes), view.request_sha256) {
        return Err(REFUSED);
    }
    if !archive_original_bytes(&backend.read(view.original_request).await?, bytes) {
        return Err(REFUSED);
    }
    if !archive_digest_agrees(
        &digest(&backend.read(view.original_source).await?),
        request.source_sha256,
    ) {
        return Err(REFUSED);
    }
    if !archive_digest_agrees(
        &digest(&backend.read(view.exclusion).await?),
        request.exclusion_sha256,
    ) {
        return Err(REFUSED);
    }
    let policy = backend.policy().await?;
    if !archive_policy_agrees(
        backend.policy_facts(view.policy),
        backend.policy_facts(&policy),
    ) {
        return Err(REFUSED);
    }
    backend.validate_census(&manifest)?;
    Ok(manifest)
}

// formal: blocked — The restore driver and async custody calls execute the unchanged order using archive_file_contents, archive_file_rebuilt, archive_role_retained, archive_database_extent and archive_policy_agrees at observed records. | archive_readback_boundary::archive_file_reconstruction_requires_the_actual_digest_and_length
pub async fn restore<Backend: ArchiveReadbackBackend>(
    backend: &Backend,
    receipt: &Backend::Receipt,
    request: &ArchiveReadbackRequest<'_>,
    bytes: &[u8],
    roles: &[&str],
    destination: &Path,
) -> Result<ArchiveReadbackEvidence> {
    let manifest = load(backend, receipt, request, bytes).await?;
    let root = backend.create_tree(destination)?;
    let view = backend.manifest(&manifest);
    let mut result = ArchiveReadbackEvidence {
        custody_sha256: backend.policy_digest(view.policy)?,
        objects: 3,
        files: 0,
        documents: 0,
        bytes: 0,
        restore_sha256: String::new(),
    };
    let mut proof = Sha256::new();
    let root_path = backend.tree_path(&root);
    for role in roles {
        let mut tree = backend.create_tree(&root_path.join(*role))?;
        let records = view
            .files
            .iter()
            .filter(|record| {
                archive_role_retained(std::slice::from_ref(role), backend.file_role(record))
            })
            .collect::<Vec<_>>();
        if !archive_role_has_records(records.len()) {
            return Err(REFUSED);
        }
        for record in records {
            let file = backend.file(record);
            let mut output = backend.add_entry(&mut tree, file.entry)?;
            let contents = archive_file_contents(file.regular, file.objects.len(), file.length)
                .ok_or(REFUSED)?;
            let mut hash = Sha256::new();
            let mut length = 0;
            for object in file.objects {
                let data = backend.read(object).await?;
                hash.update(&data);
                length += data.len() as u64;
                if let Some(file) = output.as_mut() {
                    backend.write_chunk(file, &data)?;
                }
                result.objects += 1;
                result.bytes += data.len() as u64;
            }
            if !archive_file_rebuilt(
                &contents,
                length,
                &format!("{:x}", hash.finalize()),
                file.sha256,
            ) {
                return Err(REFUSED);
            }
            if let ArchiveFileContents::Regular { .. } = contents {
                if let Some(file) = output {
                    file.sync_all().map_err(|_| REFUSED)?;
                }
                backend.verify_file(&tree, file.entry, file.sha256)?;
            }
            result.files += 1;
            proof.update(backend.encode(ArchiveReadbackRecord::File(record))?);
        }
        backend.finish_tree(&tree)?;
    }
    for record in view.files {
        if !archive_role_retained(roles, backend.file_role(record)) {
            return Err(REFUSED);
        }
    }

    let db = backend.create_tree(&root_path.join("database"))?;
    for record in view.database {
        let row = backend.database(record);
        let path = backend
            .tree_path(&db)
            .join(format!("{}.bson", row.collection));
        let mut output = private_output(&path)?;
        let mut hash = Sha256::new();
        let mut length = 0;
        let mut count = 0;
        let mut ids = BTreeSet::new();
        for object in row.objects {
            let data = backend.read(object).await?;
            count += validate_bson(&data, &mut ids)?;
            hash.update(&data);
            length += data.len() as u64;
            output.write_all(&data).map_err(|_| REFUSED)?;
            result.objects += 1;
        }
        output.sync_all().map_err(|_| REFUSED)?;
        drop(output);
        if !archive_database_extent(count, row.documents, length, row.bytes) {
            return Err(REFUSED);
        }
        if !archive_digest_agrees(&format!("{:x}", hash.finalize()), row.sha256) {
            return Err(REFUSED);
        }
        verify_reconstruction(&path, row.sha256, row.bytes)?;
        result.documents += count;
        result.bytes += length;
        proof.update(backend.encode(ArchiveReadbackRecord::Database(record))?);
    }

    let external_tree = backend.create_tree(&root_path.join("external"))?;
    for (index, record) in view.external_records.iter().enumerate() {
        let object = backend.external_record(record);
        let data = backend.read(object.object).await?;
        if !archive_digest_agrees(&digest(&data), object.sha256) {
            return Err(REFUSED);
        }
        let path = backend.tree_path(&external_tree).join(index.to_string());
        let _file = write_private(&path, &data)?;
        verify_reconstruction(&path, object.sha256, data.len() as u64)?;
        result.objects += 1;
        result.bytes += data.len() as u64;
        proof.update(backend.encode(ArchiveReadbackRecord::External(record))?);
    }

    // The original metadata is evidence. Reconstructed files remain private data.
    let metadata = backend.encode(ArchiveReadbackRecord::Manifest(&manifest))?;
    let _file = write_private(&root_path.join("manifest.json"), &metadata)?;
    result.restore_sha256 = format!("{:x}", proof.finalize());
    let policy = backend.policy().await?;
    if !archive_policy_agrees(
        backend.policy_facts(view.policy),
        backend.policy_facts(&policy),
    ) {
        return Err(REFUSED);
    }
    Ok(result)
}

// formal: blocked — The sha2 library hashes the original bytes, its output converts to the complete 32-byte array, and the proved Runtime Wire digest_hex renders it in lowercase. | archive_readback_boundary::archive_load_checks_the_original_sha256
pub(crate) fn digest(bytes: &[u8]) -> String {
    cma_runtime_wire::byte_sink::digest_hex(&Sha256::digest(bytes).into())
}

// formal: blocked — The filesystem creates the exclusive file using the proved archive_private_output mode. | archive_readback_boundary::archive_private_outputs_use_the_original_mode
fn private_output(path: &Path) -> Result<File> {
    let mode = crate::archive_readback_rules::archive_private_output();
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)
        .map_err(|_| REFUSED)
}

// formal: blocked — Filesystem write and fsync apply archive_private_output to the original bytes. | archive_readback_boundary::archive_private_outputs_use_the_original_mode
fn write_private(path: &Path, data: &[u8]) -> Result<File> {
    let mut file = private_output(path)?;
    file.write_all(data)
        .and_then(|()| file.sync_all())
        .map_err(|_| REFUSED)?;
    Ok(file)
}

// formal: blocked — Filesystem read and SHA-256 supply the observed byte count and digest to archive_reconstruction_size and archive_digest_agrees. | archive_readback_boundary::archive_file_reconstruction_requires_the_actual_digest_and_length
fn verify_reconstruction(path: &Path, expected: &str, length: u64) -> Result<()> {
    let mut file = File::open(path).map_err(|_| REFUSED)?;
    let mut hash = Sha256::new();
    let mut count = 0;
    let mut buffer = vec![0; 1024 * 1024];
    loop {
        let n = file.read(&mut buffer).map_err(|_| REFUSED)?;
        if n == 0 {
            break;
        }
        count += n as u64;
        hash.update(&buffer[..n]);
    }
    if !archive_reconstruction_size(count, length) {
        return Err(REFUSED);
    }
    if !archive_digest_agrees(&format!("{:x}", hash.finalize()), expected) {
        return Err(REFUSED);
    }
    Ok(())
}

// formal: blocked — BSON decoding and ordered set insertion supply the observed width and identity uniqueness to archive_bson_extent and archive_bson_record. | archive_readback_boundary::archive_bson_requires_exact_frames_and_distinct_ids
pub fn validate_bson(data: &[u8], ids: &mut BTreeSet<Vec<u8>>) -> Result<u64> {
    let mut offset = 0;
    let mut count = 0;
    while offset < data.len() {
        let header_end = archive_bson_extent(data.len(), offset, None).ok_or(REFUSED)?;
        let size = i32::from_le_bytes(
            data.get(offset..header_end)
                .ok_or(REFUSED)?
                .try_into()
                .map_err(|_| REFUSED)?,
        );
        let end = archive_bson_extent(data.len(), offset, Some(size)).ok_or(REFUSED)?;
        let document: Document =
            bson::deserialize_from_slice(data.get(offset..end).ok_or(REFUSED)?)
                .map_err(|_| REFUSED)?;
        let id = document.get("_id").ok_or(REFUSED)?.clone();
        let key = bson::serialize_to_vec(&doc! {"_id":id}).map_err(|_| REFUSED)?;
        count = archive_bson_record(ids.insert(key), count).ok_or(REFUSED)?;
        offset = end;
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::digest;
    use sha2::{Digest, Sha256};

    #[test]
    fn archive_digest_preserves_the_previous_lowercase_format() {
        assert_eq!(
            digest(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        for bytes in [b"".as_slice(), b"\x00\x80\xff"] {
            assert_eq!(digest(bytes), format!("{:x}", Sha256::digest(bytes)));
        }
    }
}
