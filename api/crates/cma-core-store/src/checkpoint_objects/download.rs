//! Locate one published checkpoint archive for its own sandbox.

use layer3_adapter::Result as AdapterResult;
use mongodb::bson::Document;
use mongodb::Collection;

use super::model::{find_manifest, rejected, unavailable, validate_reference};
use super::retention_rules::checkpoint_archive_scope_matches;

/// Storage coordinates whose sandbox and reference were confirmed.
pub struct PublishedArchive {
    pub object_key: String,
    pub sha256: String,
    pub size_bytes: u64,
}

// formal: core — Release storage coordinates only from the manifest of the requested sandbox and reference. | checkpoint_objects::retention_rules::checkpoint_archive_scope_matches
pub async fn published_archive(
    manifests: &Collection<Document>,
    sandbox_id: &str,
    object_reference: &str,
) -> AdapterResult<PublishedArchive> {
    validate_reference(object_reference)?;
    let manifest = find_manifest(manifests, sandbox_id, object_reference)
        .await?
        .ok_or_else(|| rejected("checkpoint archive was not found"))?;
    if !checkpoint_archive_scope_matches(
        &manifest.sandbox_id,
        &manifest.object_reference,
        sandbox_id,
        object_reference,
    ) {
        return Err(unavailable(
            "checkpoint archive manifest ownership is corrupt",
        ));
    }
    Ok(PublishedArchive {
        object_key: manifest.object_key,
        sha256: manifest.sha256,
        size_bytes: manifest.size_bytes as u64,
    })
}
