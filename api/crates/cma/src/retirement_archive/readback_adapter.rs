//! Bind Ops verification to the original retained manifest and restoration driver.

use std::{
    fs::File,
    path::{Path, PathBuf},
};

use cma_ops::archive_readback::{
    self, ArchiveReadbackBackend, ArchiveReadbackDatabase, ArchiveReadbackExternal,
    ArchiveReadbackFile, ArchiveReadbackManifest, ArchiveReadbackRecord, ArchiveReadbackRequest,
};
use cma_ops::archive_readback_rules::ArchivePolicy;
use layer3_adapter::{
    archive_source::{Entry, Kind, RestoreTree},
    permanent_custody::{CustodyPolicy, GcsCustody, ObjectReceipt, PermanentCustody},
};

use super::{
    DatabaseRecord, ExternalRecord, FileRecord, Manifest, Request, Result, Verification, REFUSED,
};

struct Readback<'a>(&'a dyn PermanentCustody);

#[async_trait::async_trait]
impl ArchiveReadbackBackend for Readback<'_> {
    type Receipt = ObjectReceipt;
    type Policy = CustodyPolicy;
    type Manifest = Manifest;
    type FileRecord = FileRecord;
    type DatabaseRecord = DatabaseRecord;
    type ExternalRecord = ExternalRecord;
    type Entry = Entry;
    type Tree = RestoreTree;

    // formal: no decision — Read the supplied generation-bound receipt through the original custody port.
    async fn read(&self, receipt: &Self::Receipt) -> Result<Vec<u8>> {
        self.0.read(receipt).await
    }

    // formal: no decision — Observe the original complete policy through the custody port.
    async fn policy(&self) -> Result<Self::Policy> {
        self.0.policy().await
    }

    // formal: no decision — Use the original JSON policy digest.
    fn policy_digest(&self, policy: &Self::Policy) -> Result<String> {
        policy.sha256()
    }

    // formal: no decision — Borrow the six stored custody policy fields for the comparison.
    fn policy_facts<'a>(&self, policy: &'a Self::Policy) -> ArchivePolicy<'a> {
        ArchivePolicy {
            format: policy.format,
            bucket: &policy.bucket,
            metageneration: &policy.metageneration,
            permanent_hold: policy.permanent_hold,
            private_uniform_access: policy.private_uniform_access,
            independent_read_only: policy.independent_read_only,
        }
    }

    // formal: no decision — Decode the original manifest wire representation.
    fn decode_manifest(&self, bytes: &[u8]) -> Result<Self::Manifest> {
        serde_json::from_slice(bytes).map_err(|_| REFUSED)
    }

    // formal: no decision — Apply the existing schema compatibility and census checks.
    fn validate_census(&self, manifest: &Self::Manifest) -> Result<()> {
        crate::store::retirement_archive::validate_manifest_census(manifest)
    }

    // formal: no decision — Borrow the original manifest fields and original ordered records.
    fn manifest<'a>(
        &self,
        manifest: &'a Manifest,
    ) -> ArchiveReadbackManifest<
        'a,
        ObjectReceipt,
        CustodyPolicy,
        FileRecord,
        DatabaseRecord,
        ExternalRecord,
    > {
        ArchiveReadbackManifest {
            format: manifest.format,
            operation: &manifest.operation_id,
            request_sha256: &manifest.request_sha256,
            original_request: &manifest.original_request,
            original_source: &manifest.original_source,
            exclusion: &manifest.exclusion,
            policy: &manifest.custody,
            files: &manifest.files,
            database: &manifest.database,
            external_records: &manifest.external_objects,
        }
    }

    // formal: no decision — Borrow the original file role.
    fn file_role<'a>(&self, record: &'a FileRecord) -> &'a str {
        &record.role
    }

    // formal: no decision — Observe the original entry tag, length, digest and object sequence.
    fn file<'a>(&self, record: &'a FileRecord) -> ArchiveReadbackFile<'a, Entry, ObjectReceipt> {
        ArchiveReadbackFile {
            entry: &record.entry,
            sha256: &record.sha256,
            objects: &record.objects,
            regular: matches!(record.entry.kind, Kind::File),
            length: record.entry.metadata.length,
        }
    }

    // formal: no decision — Borrow the original census coordinates and object sequence.
    fn database<'a>(
        &self,
        record: &'a DatabaseRecord,
    ) -> ArchiveReadbackDatabase<'a, ObjectReceipt> {
        ArchiveReadbackDatabase {
            collection: &record.collection,
            sha256: &record.sha256,
            documents: record.documents,
            bytes: record.bytes,
            objects: &record.objects,
        }
    }

    // formal: no decision — Borrow the original external receipt and digest.
    fn external_record<'a>(
        &self,
        record: &'a ExternalRecord,
    ) -> ArchiveReadbackExternal<'a, ObjectReceipt> {
        ArchiveReadbackExternal {
            sha256: &record.sha256,
            object: &record.object,
        }
    }

    // formal: no decision — Pass the selected original record to the same JSON codec.
    fn encode(
        &self,
        record: ArchiveReadbackRecord<'_, Manifest, FileRecord, DatabaseRecord, ExternalRecord>,
    ) -> Result<Vec<u8>> {
        match record {
            ArchiveReadbackRecord::Manifest(record) => serde_json::to_vec(record),
            ArchiveReadbackRecord::File(record) => serde_json::to_vec(record),
            ArchiveReadbackRecord::Database(record) => serde_json::to_vec(record),
            ArchiveReadbackRecord::External(record) => serde_json::to_vec(record),
        }
        .map_err(|_| REFUSED)
    }

    // formal: no decision — Bind the supplied path to the existing descriptor-relative restore tree.
    fn create_tree(&self, path: &Path) -> Result<RestoreTree> {
        RestoreTree::create(path)
    }

    // formal: no decision — Borrow the original tree root.
    fn tree_path<'a>(&self, tree: &'a RestoreTree) -> &'a Path {
        tree.path()
    }

    // formal: no decision — Add the original entry using the existing restore driver.
    fn add_entry(&self, tree: &mut RestoreTree, entry: &Entry) -> Result<Option<File>> {
        tree.add(entry)
    }

    // formal: no decision — Write the original bytes to the descriptor opened by the tree.
    fn write_chunk(&self, output: &mut File, bytes: &[u8]) -> Result<()> {
        RestoreTree::write_chunk(output, bytes)
    }

    // formal: no decision — Verify the exact entry and digest through the existing driver.
    fn verify_file(&self, tree: &RestoreTree, entry: &Entry, sha256: &str) -> Result<()> {
        tree.verify_file(entry, sha256)
    }

    // formal: no decision — Finish the original tree through its driver.
    fn finish_tree(&self, tree: &RestoreTree) -> Result<()> {
        tree.finish()
    }
}

// formal: no decision — Construct the original read-only GCS custody adapter from the supplied coordinates.
pub(crate) fn historical_custody(
    bucket: String,
    operation: String,
    verifier_file: PathBuf,
) -> Result<GcsCustody> {
    GcsCustody::new(bucket, operation, None, verifier_file)
}

// formal: no decision — Project the original operation, source and exclusion for the Ops verifier.
fn requested(request: &Request) -> ArchiveReadbackRequest<'_> {
    ArchiveReadbackRequest {
        operation: &request.operation_id,
        source_sha256: &request.source_sha256,
        exclusion_sha256: &request.exclusion_sha256,
    }
}

// formal: no decision — Bind the original request, receipt and custody port to Ops manifest loading.
pub(crate) async fn load(
    custody: &dyn PermanentCustody,
    receipt: &ObjectReceipt,
    request: &Request,
    bytes: &[u8],
) -> Result<Manifest> {
    archive_readback::load(&Readback(custody), receipt, &requested(request), bytes).await
}

// formal: no decision — Bind the original restore roles and destination and project the prior verification wire form.
pub(crate) async fn restore(
    custody: &dyn PermanentCustody,
    receipt: &ObjectReceipt,
    request: &Request,
    bytes: &[u8],
    destination: &Path,
) -> Result<Verification> {
    let roles: Vec<_> = request
        .roots
        .iter()
        .map(|role| role.role.as_str())
        .collect();
    let evidence = archive_readback::restore(
        &Readback(custody),
        receipt,
        &requested(request),
        bytes,
        &roles,
        destination,
    )
    .await?;
    Ok(Verification {
        format: 1,
        operation_id: request.operation_id.clone(),
        manifest: receipt.clone(),
        custody_sha256: evidence.custody_sha256,
        objects: evidence.objects,
        files: evidence.files,
        documents: evidence.documents,
        bytes: evidence.bytes,
        restore_sha256: evidence.restore_sha256,
    })
}

#[cfg(test)]
pub(crate) use archive_readback::validate_bson;
