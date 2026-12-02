use layer2_core::sandbox::store::{
    SandboxCheckpointMutation, SandboxLifecycleExecutionStore, SandboxMutationGuard, SandboxStore,
};
use layer2_core::sandbox::{RuntimeBinding, Sandbox, SandboxCheckpointRef, SandboxWorkState};
use layer3_adapter::hosted::{CheckpointArchiveDownload, CheckpointArchiveUpload};
use layer3_adapter::{AdapterError, CheckpointReceipt, Result as AdapterResult, WriterState};
use mongodb::bson::{doc, DateTime};
use mongodb::options::ClientOptions;
use mongodb::Client;
use tokio::sync::mpsc;

use crate::store::sandbox_mongo::MongoSandboxStore;
use crate::store::sandbox_mongo_integration_tests::sandbox;

use super::model::{manifest_document, sha256_hex, ArchiveIdentity, ArchiveState, ManifestDoc};
use super::MongoCheckpointObjectStore;
#[path = "channel_retention_tests.rs"]
mod channel_retention;
#[path = "deletion_fence_tests.rs"]
mod deletion_fence_tests;
#[path = "legacy_history_tests.rs"]
mod legacy_history_tests;

struct FailedDeleteStore {
    delegate: std::sync::Arc<dyn crate::store::CheckpointBlobStore>,
    fail_next: std::sync::atomic::AtomicBool,
}

#[async_trait::async_trait]
impl crate::store::CheckpointBlobStore for FailedDeleteStore {
    async fn upload(&self, key: &str, archive: CheckpointArchiveUpload) -> AdapterResult<()> {
        self.delegate.upload(key, archive).await
    }

    async fn download(
        &self,
        key: &str,
        reference: &str,
        sha256: &str,
        size: u64,
    ) -> AdapterResult<CheckpointArchiveDownload> {
        self.delegate.download(key, reference, sha256, size).await
    }

    async fn delete(&self, key: &str) -> AdapterResult<()> {
        if self
            .fail_next
            .swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            return Err(AdapterError::Unavailable(
                "injected uncertain deletion".into(),
            ));
        }
        self.delegate.delete(key).await
    }
}

async fn test_store(prefix: &str) -> (Client, MongoCheckpointObjectStore, String) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI")
        .expect("ignored test requires CHRONO_TEST_MONGODB_URI");
    let client = Client::with_uri_str(uri)
        .await
        .expect("test MongoDB connects");
    let database = format!("cma_checkpoint_{prefix}_{}", uuid::Uuid::new_v4().simple());
    let store = MongoCheckpointObjectStore::open(&client, &database)
        .await
        .unwrap();
    (client, store, database)
}

fn sealed(bytes: &[u8]) -> (String, String) {
    let sha256 = sha256_hex(bytes);
    (format!("home-{sha256}.cma"), sha256)
}

fn upload(bytes: Vec<u8>) -> CheckpointArchiveUpload {
    let (object_reference, sha256) = sealed(&bytes);
    upload_as(bytes, object_reference, sha256)
}

fn upload_as(bytes: Vec<u8>, object_reference: String, sha256: String) -> CheckpointArchiveUpload {
    let size_bytes = bytes.len() as u64;
    let (sender, chunks) = mpsc::channel(2);
    tokio::spawn(async move {
        for chunk in bytes.chunks(192 * 1024) {
            if sender.send(Ok(chunk.to_vec())).await.is_err() {
                return;
            }
        }
    });
    CheckpointArchiveUpload {
        object_reference,
        sha256,
        size_bytes,
        chunks,
    }
}

async fn bytes(download: CheckpointArchiveDownload) -> AdapterResult<Vec<u8>> {
    let mut chunks = download.chunks;
    let mut result = Vec::new();
    while let Some(chunk) = chunks.recv().await {
        result.extend_from_slice(&chunk?);
    }
    Ok(result)
}

async fn seed_manifest(store: &MongoCheckpointObjectStore, manifest: &ManifestDoc) {
    store
        .manifests
        .insert_one(manifest_document(manifest).unwrap())
        .await
        .unwrap();
}

async fn seed_legacy_archive(
    store: &MongoCheckpointObjectStore,
    sandbox_id: &str,
    bytes: &[u8],
) -> ManifestDoc {
    let (reference, sha256) = sealed(bytes);
    let identity = ArchiveIdentity::from_input(reference, sha256, bytes.len() as u64).unwrap();
    let mut manifest = ManifestDoc::new(sandbox_id, &identity, DateTime::now());
    manifest.state = ArchiveState::Published;
    manifest.upload_confirmed = true;
    store
        .objects
        .upload(&manifest.object_key, upload(bytes.to_vec()))
        .await
        .unwrap();
    seed_manifest(store, &manifest).await;
    manifest
}

fn active_sandbox(id: &str) -> Sandbox {
    let mut value = sandbox(id);
    value.runtime = Some(RuntimeBinding {
        boot_id: None,
        runtime_id: format!("runtime-{id}"),
        runtime_version: "image-v1".into(),
        provision_generation: Some(1),
        bound_at: "2026-09-05T00:00:00Z".into(),
    });
    value.lifecycle.runtime_generation_high_water = 1;
    value.work = SandboxWorkState::settled("2026-09-05T00:00:00Z".into());
    value
}

fn retired_sandbox(id: &str) -> Sandbox {
    let mut value = sandbox(id);
    value.status = layer2_core::sandbox::SandboxStatus::Retired;
    value.runtime = None;
    value.credential.current = None;
    value.credential.delivered = false;
    value.retired_at = Some("2026-09-05T00:00:00Z".into());
    value.purge_after = Some("2026-10-05T00:00:00Z".into());
    value.work = SandboxWorkState::settled("2026-10-05T00:00:00Z".into());
    value
}
async fn stored_checkpoint(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
    epoch: u64,
    bytes: &[u8],
) -> SandboxCheckpointRef {
    let objects = &store.checkpoint_objects;
    let (reference, _) = sealed(bytes);
    let manifest = match super::model::find_manifest(objects, sandbox.id.as_str(), &reference)
        .await
        .unwrap()
    {
        Some(existing) => existing,
        None => seed_legacy_archive(objects, sandbox.id.as_str(), bytes).await,
    };
    SandboxCheckpointRef::seal(
        &CheckpointReceipt {
            epoch,
            object_reference: manifest.object_reference,
            sha256: manifest.sha256,
            writers: WriterState::Held,
        },
        &[],
        "2026-09-05T00:00:00Z",
    )
    .unwrap()
}

async fn publish(
    store: &MongoSandboxStore,
    current: &mut Sandbox,
    checkpoint: SandboxCheckpointRef,
) {
    *current = publish_result(store, current, checkpoint).await.unwrap();
}

async fn publish_result(
    store: &MongoSandboxStore,
    current: &Sandbox,
    checkpoint: SandboxCheckpointRef,
) -> Result<Sandbox, layer2_core::sandbox::store::SandboxStoreError> {
    let mut next = current.clone();
    next.publish_opportunistic_checkpoint(checkpoint.clone(), "2026-09-05T00:00:00Z".into())
        .unwrap();
    store
        .publish_sandbox_checkpoint(SandboxCheckpointMutation {
            guard: SandboxMutationGuard::capture(current),
            agents: Vec::new(),
            nonblocking: false,
            checkpoint,
            sandbox: next.clone(),
            appended_at: "2026-09-05T00:00:00Z".into(),
        })
        .await?;
    Ok(next)
}

async fn object_key(store: &MongoSandboxStore, sandbox: &Sandbox, reference: &str) -> String {
    store
        .checkpoint_objects
        .manifests
        .find_one(doc! {
            "sandbox_id": sandbox.id.as_str(),
            "object_reference": reference,
            "state": "published",
        })
        .await
        .unwrap()
        .unwrap()
        .get_str("object_key")
        .unwrap()
        .to_owned()
}

async fn assert_archive_present(store: &MongoSandboxStore, sandbox: &Sandbox, reference: &str) {
    let authority = store
        .checkpoint_objects
        .for_sandbox(sandbox.id.as_str())
        .unwrap();
    assert!(!bytes(authority.download(reference).await.unwrap())
        .await
        .unwrap()
        .is_empty());
}

async fn assert_archive_absent(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
    reference: &str,
    key: &str,
) {
    assert!(store
        .checkpoint_objects
        .manifests
        .find_one(doc! {
            "sandbox_id": sandbox.id.as_str(),
            "object_reference": reference,
        })
        .await
        .unwrap()
        .is_none());
    assert!(store
        .checkpoint_objects
        .objects
        .download(key, reference, "unused", 1)
        .await
        .is_err());
}

async fn configure_commit_ambiguity(admin: &Client, app_name: &str) {
    admin
        .database("admin")
        .run_command(doc! {
            "configureFailPoint": "failCommand",
            "mode": { "times": 5_i32 },
            "data": {
                "failCommands": ["commitTransaction"],
                "appName": app_name,
                "writeConcernError": {
                    "code": 50_i32,
                    "codeName": "MaxTimeMSExpired",
                    "errmsg": "injected ambiguous checkpoint retention commit",
                },
            },
        })
        .await
        .unwrap();
}

async fn disable_failpoint(admin: &Client) {
    admin
        .database("admin")
        .run_command(doc! { "configureFailPoint": "failCommand", "mode": "off" })
        .await
        .expect("commit failpoint must be disabled before assertions");
}

include!("mongo_integration_tests/archive_writes.rs");
include!("mongo_integration_tests/cleanup.rs");
include!("mongo_integration_tests/ambiguous_commits.rs");
