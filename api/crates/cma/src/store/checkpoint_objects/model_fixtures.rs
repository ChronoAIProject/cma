//! Application fixtures for retained checkpoint manifests.

use layer3_adapter::Result as AdapterResult;
use mongodb::bson::{DateTime, Document};
use sha2::{Digest, Sha256};

use super::model::{
    object_key, valid_archive_identity, validate_sandbox_id, ArchiveState, ManifestDoc,
    SnapshotExportOrigin,
};
use super::rejected;
use super::unavailable;
use crate::store::checkpoint_storage::{checkpoint_object_key, UPLOAD_LIFETIME};
use crate::store::schema::DOCUMENT_SCHEMA_VERSION;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ArchiveIdentity {
    pub object_reference: String,
    pub sha256: String,
    pub size_bytes: u64,
}

impl ArchiveIdentity {
    pub(super) fn from_input(
        object_reference: String,
        sha256: String,
        size_bytes: u64,
    ) -> AdapterResult<Self> {
        if !valid_archive_identity(&object_reference, &sha256, size_bytes) {
            return Err(rejected("checkpoint archive metadata is invalid"));
        }
        Ok(Self {
            object_reference,
            sha256,
            size_bytes,
        })
    }
}

pub(super) trait ManifestFixture {
    fn historical_snapshot_fixture(
        sandbox_id: &str,
        identity: &ArchiveIdentity,
        origin: SnapshotExportOrigin,
        now: DateTime,
    ) -> AdapterResult<Self>
    where
        Self: Sized;
    fn new(sandbox_id: &str, identity: &ArchiveIdentity, now: DateTime) -> Self;
    fn matches(&self, sandbox_id: &str, identity: &ArchiveIdentity) -> bool;
}

impl ManifestFixture for ManifestDoc {
    fn historical_snapshot_fixture(
        sandbox_id: &str,
        identity: &ArchiveIdentity,
        origin: SnapshotExportOrigin,
        now: DateTime,
    ) -> AdapterResult<Self> {
        validate_sandbox_id(sandbox_id)?;
        Ok(stage(
            origin.stage_id(sandbox_id)?,
            sandbox_id,
            identity,
            Some(origin),
            now,
        ))
    }

    fn new(sandbox_id: &str, identity: &ArchiveIdentity, now: DateTime) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT_STAGE: AtomicU64 = AtomicU64::new(0);
        let sequence = NEXT_STAGE.fetch_add(1, Ordering::Relaxed);
        stage(
            format!("cpa_{sequence:032x}"),
            sandbox_id,
            identity,
            None,
            now,
        )
    }

    fn matches(&self, sandbox_id: &str, identity: &ArchiveIdentity) -> bool {
        self.sandbox_id == sandbox_id
            && self.object_reference == identity.object_reference
            && self.sha256 == identity.sha256
            && self.size_bytes == identity.size_bytes as i64
    }
}

fn stage(
    id: String,
    sandbox_id: &str,
    identity: &ArchiveIdentity,
    snapshot_export: Option<SnapshotExportOrigin>,
    now: DateTime,
) -> ManifestDoc {
    ManifestDoc {
        object_key: checkpoint_object_key(object_key(sandbox_id, &id), identity.size_bytes),
        id,
        document_schema_version: DOCUMENT_SCHEMA_VERSION,
        sandbox_id: sandbox_id.to_owned(),
        object_reference: identity.object_reference.clone(),
        sha256: identity.sha256.clone(),
        size_bytes: identity.size_bytes as i64,
        state: ArchiveState::Uploading,
        upload_confirmed: false,
        snapshot_export,
        cleanup_after: DateTime::from_millis(
            now.timestamp_millis()
                .saturating_add(UPLOAD_LIFETIME.as_millis() as i64),
        ),
    }
}

pub(super) fn manifest_document(manifest: &ManifestDoc) -> AdapterResult<Document> {
    mongodb::bson::serialize_to_document(manifest)
        .map_err(|_| unavailable("checkpoint archive metadata could not be encoded"))
}

pub(super) fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

mod snapshot_export_tests {
    use super::super::model::read_manifest;
    use super::*;

    #[test]
    fn historical_snapshot_stage_validates_capture_authority_and_storage_key() {
        let digest = sha256_hex(b"exported home");
        let identity =
            ArchiveIdentity::from_input(format!("home-{digest}.cma"), digest, 13).unwrap();
        let stage = |capture_epoch, claim_fence| {
            ManifestDoc::historical_snapshot_fixture(
                "sbx_offline_export",
                &identity,
                SnapshotExportOrigin {
                    capture_epoch,
                    claim_fence,
                },
                DateTime::from_millis(1),
            )
        };
        let original = stage(3, 4).unwrap();
        let replay = stage(3, 4).unwrap();
        assert_eq!(original, replay);
        assert_ne!(original.object_key, stage(3, 5).unwrap().object_key);
        assert_ne!(original.object_key, stage(4, 4).unwrap().object_key);
        assert!(stage(0, 4).is_err());
        assert!(stage(3, 0).is_err());
        assert_eq!(
            read_manifest(manifest_document(&original).unwrap()).unwrap(),
            original
        );

        let mut changed = original.clone();
        changed.snapshot_export.as_mut().unwrap().claim_fence += 1;
        assert!(read_manifest(manifest_document(&changed).unwrap()).is_err());

        let historical =
            ManifestDoc::new("sbx_offline_export", &identity, DateTime::from_millis(1));
        let document = manifest_document(&historical).unwrap();
        assert!(!document.contains_key("snapshot_export"));
        assert_eq!(read_manifest(document).unwrap(), historical);
    }
}
