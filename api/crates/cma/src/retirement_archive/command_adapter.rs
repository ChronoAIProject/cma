//! Bind the Ops command to the original archive codec, provider and guarded store.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use cma_ops::{
    archive_command::{
        self, ArchiveCommandBackend, ArchiveCommandRequest, ArchiveConfiguration,
        ArchiveCredentialInput, ArchiveDryRun, ArchiveVerified,
    },
    archive_command_rules::{
        archive_command_selected, ArchiveCompletionReceipt, ArchiveObjectIdentity,
    },
};
use layer2_core::{
    document_artifacts::DocumentBlobStore, sandbox::retirement_archive::RetirementArchiveReceipt,
};
use layer3_adapter::{
    archive_source::{publish_private_file, read_private_file},
    permanent_custody::{digest, GcsCustody, ObjectReceipt, PermanentCustody},
};
use serde::Deserialize;
use serde_json::Value;

use crate::store::retirement_archive::ArchiveStore;

use super::{export, hash, verify, Manifest, Request, Result, Verification, REFUSED};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Invocation {
    #[serde(default)]
    enabled: bool,
    request_file: PathBuf,
    output_file: PathBuf,
    #[serde(default)]
    custody: Option<Custody>,
    #[serde(default)]
    restore_directory: Option<PathBuf>,
    #[serde(default)]
    manifest_reference: Option<ObjectReceipt>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Custody {
    bucket: String,
    #[serde(default)]
    create_token_file: Option<PathBuf>,
    verify_token_file: PathBuf,
}

struct Application;

// formal: no decision — Forward each original setting and use the configured read-only store.
fn archive_document_storage(
    mut read: impl FnMut(&str) -> std::result::Result<String, std::env::VarError>,
) -> Result<<Application as ArchiveCommandBackend>::Blobs> {
    crate::config::document_storage_config(&mut |name| document_storage_setting(read(name)))
        .map_err(|_| REFUSED)?
        .map(crate::document_storage::StorageDocuments::read_only)
        .transpose()
        .map_err(|_| REFUSED)
        .map(|storage| storage.map(|storage| storage as Arc<dyn DocumentBlobStore>))
}

// formal: no decision — Keep the original environment outcomes. Only a missing variable is absent. | cma_core_store::stored_value::rules::readable
fn document_storage_setting(
    observed: std::result::Result<String, std::env::VarError>,
) -> std::result::Result<Option<String>, String> {
    use cma_core_store::stored_value::{readable, StoredValue};

    let value = match observed {
        Ok(setting) => StoredValue::Present(setting),
        Err(std::env::VarError::NotPresent) => StoredValue::Absent,
        Err(std::env::VarError::NotUnicode(_)) => StoredValue::Malformed,
    };
    readable(
        value,
        "Document storage environment setting is not Unicode".into(),
    )
}

#[async_trait::async_trait]
impl ArchiveCommandBackend for Application {
    type Request = Request;
    type Store = ArchiveStore;
    type Custody = GcsCustody;
    type Receipt = ObjectReceipt;
    type Manifest = Manifest;
    type Blobs = Option<Arc<dyn DocumentBlobStore>>;
    type Readback = Verification;

    // formal: no decision — Read the original private file through the existing descriptor-based reader.
    fn read_private(&self, path: &Path, max_bytes: usize) -> Result<Vec<u8>> {
        read_private_file(path, max_bytes)
    }

    // formal: no decision — Use the same immutable private evidence publisher for the exact bytes.
    fn publish_private(&self, path: &Path, bytes: &[u8]) -> Result<()> {
        publish_private_file(path, bytes)
    }

    // formal: no decision — Decode the original configuration and carry its fields into Ops unchanged.
    fn decode_invocation(&self, bytes: &[u8]) -> Result<ArchiveConfiguration<ObjectReceipt>> {
        let invocation: Invocation = serde_json::from_slice(bytes).map_err(|_| REFUSED)?;
        Ok(ArchiveConfiguration {
            enabled: invocation.enabled,
            request_file: invocation.request_file,
            output_file: invocation.output_file,
            custody: invocation.custody.map(|custody| ArchiveCredentialInput {
                bucket: custody.bucket,
                create_token_file: custody.create_token_file,
                verify_token_file: custody.verify_token_file,
            }),
            restore_directory: invocation.restore_directory,
            manifest_reference: invocation.manifest_reference,
        })
    }

    // formal: no decision — Decode the original archive request with its existing codec.
    fn decode_request(&self, bytes: &[u8]) -> Result<Request> {
        serde_json::from_slice(bytes).map_err(|_| REFUSED)
    }

    // formal: no decision — Borrow the original operation, exclusion path and ordered roots.
    fn request<'a>(&self, request: &'a Request) -> ArchiveCommandRequest<'a> {
        ArchiveCommandRequest {
            operation: &request.operation_id,
            exclusion_receipt: &request.exclusion_receipt,
            roots: request
                .roots
                .iter()
                .map(|root| root.path.as_path())
                .collect(),
        }
    }

    // formal: no decision — Forward the typed original request to the existing validator.
    fn require_request(&self, request: &Request) -> Result<()> {
        request.validate()
    }

    // formal: no decision — Construct the original historical credential and preserve the writer-token prohibition in Ops.
    fn read_only_custody(
        &self,
        bucket: String,
        operation: String,
        verify_token_file: PathBuf,
    ) -> Result<GcsCustody> {
        verify::historical_custody(bucket, operation, verify_token_file)
    }

    // formal: no decision — Use the original configuration reader and preserve the malformed setting refusal. | cma_core_store::stored_value::rules::readable
    fn document_storage(&self) -> Result<Self::Blobs> {
        archive_document_storage(|name| std::env::var(name))
    }

    // formal: no decision — Open the original database with its existing transaction barrier.
    async fn open_store(&self) -> Result<ArchiveStore> {
        let name = std::env::var("CHRONO_MONGODB_DATABASE").map_err(|_| REFUSED)?;
        let mut options = mongodb::options::ClientOptions::parse(
            std::env::var("CHRONO_MONGODB_URI").map_err(|_| REFUSED)?,
        )
        .await
        .map_err(|_| REFUSED)?;
        crate::store::transaction_barrier::bind(&mut options, &name);
        let client = mongodb::Client::with_options(options).map_err(|_| REFUSED)?;
        let database = client.database(&name);
        Ok(ArchiveStore { client, database })
    }

    // formal: blocked — MongoDB supplies the current Sandbox and latest retiring intent for the original read-only inspection. This effect is reached through archive_command_invocation. | retirement_archive::command::boundary_tests::archive_inspection_binds_the_requested_sandbox_and_latest_intent
    async fn inspect(&self, store: &ArchiveStore, request: &Request) -> Result<Value> {
        let current = store.inspect(&request.sandbox_id).await?;
        let source = mongodb::bson::serialize_to_vec(&current).map_err(|_| REFUSED)?;
        let intent = store.database.collection::<mongodb::bson::Document>("sandbox_events")
            .find_one(mongodb::bson::doc!{"sandbox_id":&request.sandbox_id,"record.kind.type":"status_changed","record.kind.to":"retiring"})
            .sort(mongodb::bson::doc!{"seq":-1}).await.map_err(|_| REFUSED)?.ok_or(REFUSED)?;
        Ok(
            serde_json::json!({"format":1,"source_sha256":digest(&source),"revision":current.get_i64("revision").map_err(|_|REFUSED)?,
            "retirement_intent_sha256":digest(&mongodb::bson::serialize_to_vec(&intent).map_err(|_|REFUSED)?),
            "schema_sha256":crate::store::retirement_archive::schema_sha256()}),
        )
    }

    // formal: no decision — Forward the original receipt, bytes and destination to the qualified readback.
    async fn readback(
        &self,
        custody: &GcsCustody,
        manifest: &ObjectReceipt,
        request: &Request,
        bytes: &[u8],
        destination: &Path,
    ) -> Result<Verification> {
        verify::restore(custody, manifest, request, bytes, destination).await
    }

    // formal: no decision — Encode the same original readback wire record directly to bytes.
    fn encode_readback(&self, result: &Verification) -> Result<Vec<u8>> {
        serde_json::to_vec(result).map_err(|_| REFUSED)
    }

    // formal: no decision — Read the retained manifest receipt through its existing store.
    async fn manifest_receipt(
        &self,
        store: &ArchiveStore,
        request: &Request,
        bytes: &[u8],
    ) -> Result<ObjectReceipt> {
        store.manifest(request, bytes).await
    }

    // formal: no decision — Load the exact retained manifest using the qualified custody readback.
    async fn read_manifest(
        &self,
        custody: &GcsCustody,
        receipt: &ObjectReceipt,
        request: &Request,
        bytes: &[u8],
    ) -> Result<Manifest> {
        verify::load(custody, receipt, request, bytes).await
    }

    // formal: no decision — Retain the same current-evidence read and existing independent Document custody.
    async fn verify_current(
        &self,
        store: &ArchiveStore,
        request: &Request,
        bytes: &[u8],
        custody: &GcsCustody,
        blobs: &Self::Blobs,
        manifest: &Manifest,
    ) -> Result<()> {
        export::verify_current(store, request, bytes, custody, blobs.as_deref(), manifest).await
    }

    // formal: no decision — Project the original file and object counts, total documents and encoded manifest.
    fn dry_run(&self, manifest: &Manifest) -> Result<ArchiveDryRun> {
        Ok(ArchiveDryRun {
            files: manifest.files.len(),
            documents: manifest.database.iter().map(|row| row.documents).sum(),
            external_objects: manifest.external_objects.len(),
            manifest_bytes: serde_json::to_vec(manifest).map_err(|_| REFUSED)?,
        })
    }

    // formal: no decision — Read the original retained restoration receipt.
    async fn restore_receipt(
        &self,
        store: &ArchiveStore,
        request: &Request,
        bytes: &[u8],
    ) -> Result<ObjectReceipt> {
        store.restore(request, bytes).await
    }

    // formal: no decision — Read the original generation-bound restoration receipt through custody.
    async fn read_receipt(&self, custody: &GcsCustody, receipt: &ObjectReceipt) -> Result<Vec<u8>> {
        custody.read(receipt).await
    }

    // formal: no decision — Decode the original verification record and carry its original fields into Ops.
    fn decode_verification(&self, bytes: &[u8]) -> Result<ArchiveVerified<ObjectReceipt>> {
        let verification: Verification = serde_json::from_slice(bytes).map_err(|_| REFUSED)?;
        Ok(ArchiveVerified {
            format: verification.format,
            operation_id: verification.operation_id,
            manifest: verification.manifest,
            custody_sha256: verification.custody_sha256,
            restore_sha256: verification.restore_sha256,
        })
    }

    // formal: no decision — Borrow the exact key, generation, digest and byte length.
    fn receipt<'a>(&self, receipt: &'a ObjectReceipt) -> ArchiveObjectIdentity<'a> {
        ArchiveObjectIdentity {
            key: &receipt.key,
            generation: &receipt.generation,
            sha256: &receipt.sha256,
            bytes: receipt.bytes,
        }
    }

    // formal: no decision — Preserve the exact existing manifest custody digest.
    fn custody_sha256(&self, manifest: &Manifest) -> Result<String> {
        manifest.custody.sha256()
    }

    // formal: no decision — Apply the existing exact lowercase SHA-256 text validator.
    fn valid_restore_sha256(&self, digest: &str) -> bool {
        hash(digest)
    }

    // formal: no decision — Observe whether the original accepted parent still requires completion.
    async fn archive_pending(
        &self,
        store: &ArchiveStore,
        request: &Request,
        bytes: &[u8],
    ) -> Result<bool> {
        let current = store.inspect(&request.sandbox_id).await?;
        let parent = crate::store::retirement_archive::accepted(&current, request, bytes)?;
        Ok(parent.retirement_archive_pending())
    }

    // formal: no decision — Retain the original verification bytes under the exact admitted archive operation.
    async fn retain_verification(
        &self,
        store: &ArchiveStore,
        request: &Request,
        bytes: &[u8],
        verification: &[u8],
    ) -> Result<()> {
        store
            .retain_verification_evidence(request, bytes, verification)
            .await
    }

    // formal: no decision — Send the exact Ops receipt fields to the original completion transition.
    async fn complete(
        &self,
        store: &ArchiveStore,
        request: &Request,
        bytes: &[u8],
        receipt: ArchiveCompletionReceipt<'_>,
    ) -> Result<()> {
        store
            .complete(
                request,
                bytes,
                RetirementArchiveReceipt {
                    manifest_sha256: receipt.manifest_sha256.to_owned(),
                    custody_sha256: receipt.custody_sha256.to_owned(),
                    verification_sha256: receipt.verification_sha256.to_owned(),
                },
            )
            .await
    }
}

// formal: no decision — Pass the original first argument to the Ops recognition rule.
pub(crate) fn is_command(args: &[String]) -> bool {
    archive_command_selected(args.first().map(String::as_str))
}

// formal: no decision — Pass the original argument slice to the Ops command and the application ports above.
pub(crate) async fn command(args: &[String]) -> Result<String> {
    archive_command::command(&Application, args).await
}

#[cfg(test)]
#[path = "command_adapter_tests.rs"]
mod boundary_tests;

#[cfg(test)]
mod storage_configuration_tests {
    use super::*;
    use std::env::VarError;
    use std::ffi::OsString;

    #[test]
    fn archive_document_storage_refuses_unreadable_settings() {
        assert!(archive_document_storage(|_| Err(VarError::NotPresent))
            .unwrap()
            .is_none());
        let mut actual = Vec::new();
        let captured = archive_document_storage(|name| {
            actual.push(name.to_owned());
            if name == "CHRONO_DOCUMENT_BUCKET" {
                Err(VarError::NotUnicode(OsString::new()))
            } else {
                Err(VarError::NotPresent)
            }
        });
        assert!(matches!(captured, Err(REFUSED)));
        assert_eq!(
            actual,
            [
                "CHRONO_DOCUMENT_STORAGE_RESILIENCE_ENABLED",
                "CHRONO_DOCUMENT_BUCKET",
            ]
        );
    }
}
