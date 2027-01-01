//! Explicit read-only Home Backup catalog export and private receipt publication.
use crate::catalog_export_command_rules::{
    catalog_artifact_size, catalog_command_effects, catalog_destination, catalog_executable_step,
    catalog_file, catalog_identity, catalog_invocation, catalog_payload_digest,
    catalog_publication_receipt, catalog_readback,
};
use crate::catalog_projection_rules::{BACKUPS_COLLECTION, SCHEDULES_COLLECTION};
use mongodb::{options::ClientOptions, Client, Database};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::{fs, io::Read, os::unix::fs::MetadataExt, path::Path, time::Duration};

pub type Result<T> = std::result::Result<T, &'static str>;
pub const CATALOG_COLLECTIONS: [&str; 3] = ["sandboxes", SCHEDULES_COLLECTION, BACKUPS_COLLECTION];

/// The application supplies the original snapshot reader and private-file writer.
#[async_trait::async_trait]
pub trait CatalogExportBackend: Sync {
    fn bind_client(&self, options: &mut ClientOptions, database: &str);
    fn require_private_parent(&self, path: &Path) -> Result<()>;
    fn publish_private(&self, path: &Path, bytes: &[u8]) -> Result<()>;
    async fn observe(
        &self,
        client: &Client,
        database: &Database,
        source_revision_claim: String,
        executable_sha256: String,
    ) -> Result<Vec<u8>>;
}

pub use crate::catalog_export_command_rules::catalog_route as is_command;

// formal: core — Exact invocation selects the destination. The file and environment supply identity, then the MongoDB driver and Tokio execute the existing timed read-only observation and publication. | catalog_export_command_rules::catalog_invocation
pub async fn command(backend: &impl CatalogExportBackend, arguments: &[String]) -> Result<String> {
    let output = Path::new(catalog_invocation(arguments)?);
    require_destination(backend, output)?;
    let source = std::env::var("CHRONO_HOME_BACKUP_EXPORT_SOURCE_SHA")
        .map_err(|_| "catalog_export_identity_required")?;
    let executable = executable_digest()?;
    catalog_identity(source.as_bytes(), executable.as_bytes())?;
    let effects = catalog_command_effects();
    tokio::time::timeout(Duration::from_secs(effects.timeout_seconds), async {
        let uri = std::env::var("CHRONO_MONGODB_URI")
            .map_err(|_| "catalog_export_configuration_required")?;
        let name = std::env::var("CHRONO_MONGODB_DATABASE")
            .map_err(|_| "catalog_export_configuration_required")?;
        let mut options = ClientOptions::parse(uri)
            .await
            .map_err(|_| "catalog_export_connection_failed")?;
        backend.bind_client(&mut options, &name);
        options.server_selection_timeout = Some(Duration::from_secs(effects.selection_seconds));
        options.connect_timeout = Some(Duration::from_secs(effects.connect_seconds));
        options.retry_reads = Some(effects.retry_reads);
        options.retry_writes = Some(effects.retry_writes);
        options.app_name = Some(effects.app_name.into());
        let client =
            Client::with_options(options).map_err(|_| "catalog_export_connection_failed")?;
        let bytes = backend
            .observe(&client, &client.database(&name), source, executable)
            .await?;
        publish(backend, output, &bytes)
    })
    .await
    .map_err(|_| "catalog_export_timeout")?
}

// formal: core — Pass each actual file-read count to the executable size and EOF rule before hashing its bytes. | catalog_export_command_rules::catalog_executable_step
fn executable_digest() -> Result<String> {
    let path = std::env::current_exe().map_err(|_| "catalog_export_executable_unavailable")?;
    let mut file = fs::File::open(path).map_err(|_| "catalog_export_executable_unavailable")?;
    let mut hash = Sha256::new();
    let mut total = 0_u64;
    let mut buffer = [0; 64 * 1024];
    loop {
        let count = file
            .read(&mut buffer)
            .map_err(|_| "catalog_export_executable_unavailable")?;
        let Some(next) = catalog_executable_step(total, count as u64)? else {
            break;
        };
        total = next;
        hash.update(&buffer[..count]);
    }
    Ok(format!("{:x}", hash.finalize()))
}

// formal: core — Read the canonical parent and actual destination absence after the existing private parent check. | catalog_export_command_rules::catalog_destination
fn require_destination(backend: &impl CatalogExportBackend, path: &Path) -> Result<()> {
    backend
        .require_private_parent(path)
        .map_err(|_| "catalog_export_private_path_required")?;
    let parent = path
        .parent()
        .ok_or("catalog_export_private_path_required")?;
    let canonical = fs::canonicalize(parent).ok().as_deref() == Some(parent);
    let found = canonical.then(|| fs::symlink_metadata(path));
    let absent = matches!(found, Some(Err(error)) if error.kind() == std::io::ErrorKind::NotFound);
    catalog_destination(canonical, absent)
}

// formal: core — Compare the original envelope and payload before publication. Check the opened file and exact retained bytes before projecting the receipt. | catalog_export_command_rules::catalog_artifact_size
pub fn publish(backend: &impl CatalogExportBackend, path: &Path, bytes: &[u8]) -> Result<String> {
    require_destination(backend, path)?;
    let digest = |value: &[u8]| format!("{:x}", Sha256::digest(value));
    let envelope: Value =
        serde_json::from_slice(bytes).map_err(|_| "catalog_export_output_invalid")?;
    let payload_json = envelope["payload_json"]
        .as_str()
        .ok_or("catalog_export_output_invalid")?;
    catalog_artifact_size(bytes.len())?;
    catalog_payload_digest(
        envelope["payload_sha256"].as_str(),
        &digest(payload_json.as_bytes()),
    )?;
    let payload: Value =
        serde_json::from_str(payload_json).map_err(|_| "catalog_export_output_invalid")?;
    backend
        .publish_private(path, bytes)
        .map_err(|_| "catalog_export_publication_failed")?;
    let before = fs::symlink_metadata(path).map_err(|_| "catalog_export_publication_failed")?;
    let file = fs::File::open(path).map_err(|_| "catalog_export_publication_failed")?;
    let opened = file
        .metadata()
        .map_err(|_| "catalog_export_publication_failed")?;
    catalog_file(
        before.is_file(),
        before.mode(),
        before.nlink(),
        (before.dev(), before.ino()),
        (opened.dev(), opened.ino()),
    )?;
    let mut retained = Vec::new();
    file.take(catalog_command_effects().readback_bytes)
        .read_to_end(&mut retained)
        .map_err(|_| "catalog_export_publication_failed")?;
    catalog_readback(&retained, bytes)?;
    let counts: Map<String, Value> = CATALOG_COLLECTIONS
        .iter()
        .map(|name| {
            (
                (*name).into(),
                payload["collections"][*name]["count"].clone(),
            )
        })
        .collect();
    let artifact_sha256 = digest(bytes);
    let run_id = payload["run_id"]
        .as_str()
        .ok_or("catalog_export_output_invalid")?;
    let fields = catalog_publication_receipt(
        json!(artifact_sha256),
        envelope["payload_sha256"].clone(),
        json!(digest(run_id.as_bytes())),
        payload["identity"]["source_revision_claim"].clone(),
        payload["identity"]["executable_sha256"].clone(),
        Value::Object(counts),
    );
    let mut receipt = Map::new();
    receipt.insert(
        fields.format.0.into(),
        Value::String(fields.format.1.into()),
    );
    receipt.extend(fields.fields.map(|(key, value)| (key.into(), value)));
    Ok(Value::Object(receipt).to_string())
}
