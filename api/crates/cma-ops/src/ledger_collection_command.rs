//! Explicit read-only entry point. No server loop or executing collector is enabled.
use cma_runtime_wire::runtime_ledger_collection::{
    CollectionObservation, CollectionRequest, MAX_COLLECTION_REQUEST_BYTES,
};
use cma_service_auth::mongodb_authority::MongoAuthorityMode;
use mongodb::{options::ClientOptions, Client, Database};
use sha2::{Digest, Sha256};
use std::{
    fs::OpenOptions,
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::Path,
    time::Duration,
};

/// Application-owned scope verification and the existing snapshot observer.
#[async_trait::async_trait]
pub trait LedgerCollectionBackend: Sync {
    fn bind_client(&self, options: &mut ClientOptions, database: &str);
    async fn verify_scope(&self, database: &Database, mode: MongoAuthorityMode) -> Result<()>;
    async fn observe(
        &self,
        client: &Client,
        database: &Database,
        request: &CollectionRequest,
    ) -> Result<CollectionObservation>;
}

pub use crate::decisions::{
    ledger_destination_allowed, ledger_effects, ledger_input_path_allowed,
    ledger_request_file_allowed, ledger_same_open_file, ledger_summary, ledger_truncate,
    LedgerEffects, LedgerSummary, LedgerWrite,
};

const UNAVAILABLE: &str = "bounded ledger collection command refused";
pub type Result<T> = std::result::Result<T, &'static str>;

// formal: core — Filesystem metadata supplies destination observations. ledger_destination_allowed checks the destination; ledger_truncate and ledger_summary govern failure and reporting. Mongo, Tokio and the filesystem consume the exact ordered effects. | decisions::ledger_effects
pub async fn command(
    backend: &impl LedgerCollectionBackend,
    request: &Path,
    destination: &Path,
) -> Result<()> {
    let request = read_request(request)?;
    let parent = destination.parent().ok_or(UNAVAILABLE)?;
    let directory = std::fs::symlink_metadata(parent).map_err(|_| UNAVAILABLE)?;
    let is_directory = directory.is_dir();
    let canonical_parent =
        is_directory && std::fs::canonicalize(parent).map_err(|_| UNAVAILABLE)? == parent;
    if !ledger_destination_allowed(
        is_directory,
        canonical_parent,
        destination.is_absolute(),
        destination.file_name().is_some(),
        directory.permissions().mode(),
    ) {
        return Err(UNAVAILABLE);
    }
    let effects = ledger_effects();
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(effects.output_mode)
        .open(destination)
        .map_err(|_| UNAVAILABLE)?;
    let uri = std::env::var("CHRONO_MONGODB_URI").map_err(|_| UNAVAILABLE)?;
    let name = std::env::var("CHRONO_MONGODB_DATABASE").map_err(|_| UNAVAILABLE)?;
    let mode = std::env::var("CHRONO_MONGODB_AUTHORITY_MODE").ok();
    let authority = MongoAuthorityMode::parse(mode.as_deref()).map_err(|_| UNAVAILABLE)?;
    let observation = tokio::time::timeout(
        Duration::from_secs(effects.observation_timeout_secs),
        async {
            let mut options = ClientOptions::parse(uri).await.map_err(|_| UNAVAILABLE)?;
            backend.bind_client(&mut options, &name);
            let client = Client::with_options(options).map_err(|_| UNAVAILABLE)?;
            let database = client.database(&name);
            backend
                .verify_scope(&database, authority)
                .await
                .map_err(|_| UNAVAILABLE)?;
            backend
                .observe(&client, &database, &request)
                .await
                .map_err(|_| UNAVAILABLE)
        },
    )
    .await
    .map_err(|_| UNAVAILABLE)??;
    let bytes = serde_json::to_vec(&observation).map_err(|_| UNAVAILABLE)?;
    for step in effects.writes {
        let result = match step {
            LedgerWrite::Bytes => output.write_all(&bytes),
            LedgerWrite::FileSync => output.sync_all(),
            LedgerWrite::DirectorySync => {
                std::fs::File::open(parent).and_then(|dir| dir.sync_all())
            }
        };
        if ledger_truncate(result.is_err()) {
            let _ = output.set_len(0);
            return Err(UNAVAILABLE);
        }
    }
    let summary = ledger_summary(
        format!("{:x}", Sha256::digest(&bytes)),
        observation.groups.len(),
        observation.dependencies_read,
        observation.source_bytes,
    );
    println!(
        "{}",
        serde_json::json!({
            "format": summary.format,
            "observation_sha256": summary.digest,
            "groups": summary.groups,
            "dependencies_read": summary.dependencies_read,
            "source_bytes": summary.source_bytes,
            "apply_authority": summary.apply_authority,
        })
    );
    Ok(())
}

// formal: core — std::fs supplies the path, file metadata and bytes. ledger_request_file_allowed and ledger_same_open_file check mode, size and identity before Runtime Wire decoding. | decisions::ledger_input_path_allowed
fn read_request(path: &Path) -> Result<CollectionRequest> {
    let absolute = path.is_absolute();
    let canonical = absolute && std::fs::canonicalize(path).map_err(|_| UNAVAILABLE)? == path;
    if !ledger_input_path_allowed(absolute, canonical) {
        return Err(UNAVAILABLE);
    }
    let before = std::fs::symlink_metadata(path).map_err(|_| UNAVAILABLE)?;
    if !ledger_request_file_allowed(
        before.is_file(),
        before.permissions().mode(),
        before.len(),
        MAX_COLLECTION_REQUEST_BYTES as u64,
    ) {
        return Err(UNAVAILABLE);
    }
    let file = std::fs::File::open(path).map_err(|_| UNAVAILABLE)?;
    let opened = file.metadata().map_err(|_| UNAVAILABLE)?;
    if !ledger_same_open_file((before.dev(), before.ino()), (opened.dev(), opened.ino())) {
        return Err(UNAVAILABLE);
    }
    let mut bytes = Vec::new();
    file.take((MAX_COLLECTION_REQUEST_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| UNAVAILABLE)?;
    CollectionRequest::decode(&bytes).ok_or(UNAVAILABLE)
}
