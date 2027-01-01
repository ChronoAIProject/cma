use cma_core_store::checkpoint_objects::model_rules::*;
use cma_core_store::checkpoint_objects::model::{object_key, read_manifest};
use mongodb::bson::{doc, DateTime};

const DIGEST: &[u8; 64] = b"0000000000000000000000000000000000000000000000000000000000000000";
const REFERENCE: &[u8; 73] =
    b"home-0000000000000000000000000000000000000000000000000000000000000000.cma";

#[test]
fn decoding_requires_the_whole_manifest() {
    let id = "cpa_00000000000000000000000000000000";
    let row = doc! {
        "_id": id, "document_schema_version": 1_i64, "sandbox_id": "sbx_a",
        "object_reference": std::str::from_utf8(REFERENCE).unwrap(),
        "sha256": std::str::from_utf8(DIGEST).unwrap(), "size_bytes": 16_i64,
        "object_key": object_key("sbx_a", id), "state": "published",
        "upload_confirmed": true, "cleanup_after": DateTime::from_millis(9),
    };
    assert_eq!(read_manifest(row.clone()).unwrap().size_bytes, 16);
    for change in [
        doc! {"document_schema_version": 2_i64},
        doc! {"object_key": "another"},
        doc! {"upload_confirmed": false},
        doc! {"size_bytes": -1_i64},
        doc! {"sha256": "1".repeat(64)},
    ] {
        let mut manifest = row.clone();
        manifest.extend(change);
        assert!(read_manifest(manifest).is_err());
    }
}

#[test]
fn historical_sandbox_uses_a_128_byte_limit() {
    let longest = format!("sbx_{}", "A".repeat(124));
    assert!(checkpoint_archive_sandbox_id_valid(longest.as_bytes()));
    assert!(!checkpoint_archive_sandbox_id_valid(
        format!("{longest}a").as_bytes()
    ));
    assert!(checkpoint_archive_sandbox_id_valid(b"sbx_A-9"));
    assert!(!checkpoint_archive_sandbox_id_valid(b"sbx_"));
    assert!(!checkpoint_archive_sandbox_id_valid(b"sbx_a.b"));
}

#[test]
fn capture_coordinates_must_both_be_positive() {
    assert!(checkpoint_archive_capture_valid(1, u64::MAX));
    assert!(!checkpoint_archive_capture_valid(0, 1));
    assert!(!checkpoint_archive_capture_valid(1, 0));
}

#[test]
fn reference_has_one_exact_digest() {
    assert_eq!(
        checkpoint_archive_reference_digest(REFERENCE),
        Some(DIGEST.as_slice())
    );
    assert_eq!(checkpoint_archive_reference_digest(&REFERENCE[..72]), None);
    let mut uppercase = *REFERENCE;
    uppercase[5] = b'A';
    assert_eq!(checkpoint_archive_reference_digest(&uppercase), None);
}

#[test]
fn archive_size_and_digest_match() {
    assert!(checkpoint_archive_digest_and_size_valid(
        REFERENCE, DIGEST, 16, 16
    ));
    assert!(!checkpoint_archive_digest_and_size_valid(
        REFERENCE, DIGEST, 17, 16
    ));
    assert!(!checkpoint_archive_digest_and_size_valid(
        REFERENCE, DIGEST, 0, 16
    ));
    let mut foreign = *DIGEST;
    foreign[63] = b'f';
    assert!(!checkpoint_archive_digest_and_size_valid(
        REFERENCE, &foreign, 16, 16
    ));
}

#[test]
fn manifest_requires_exact_schema_and_archive_id() {
    let id = b"cpa_00000000000000000000000000000000";
    assert!(checkpoint_archive_manifest_identity_valid(1, b"sbx_a", id));
    assert!(!checkpoint_archive_manifest_identity_valid(0, b"sbx_a", id));
    assert!(!checkpoint_archive_manifest_identity_valid(
        1,
        b"sbx_a",
        b"cpa_0000000000000000000000000000000A"
    ));
}

#[test]
fn snapshot_exports_cannot_use_the_legacy_key() {
    let matches = |stored, derived| {
        checkpoint_archive_storage_key_matches(stored, "original", "legacy", "current", derived)
    };
    assert!(matches("legacy", None));
    assert!(matches("current", None));
    assert!(matches("current", Some(Some("original"))));
    assert!(!matches("legacy", Some(Some("original"))));
    assert!(!matches("current", Some(Some("foreign"))));
    assert!(!matches("current", Some(None)));
}

#[test]
fn manifest_state_binds_the_upload_fence() {
    assert!(checkpoint_archive_lifecycle_valid(
        CHECKPOINT_ARCHIVE_UPLOADING,
        false,
        1
    ));
    assert!(checkpoint_archive_lifecycle_valid(
        CHECKPOINT_ARCHIVE_PUBLISHED,
        true,
        1
    ));
    assert!(checkpoint_archive_lifecycle_valid(
        CHECKPOINT_ARCHIVE_DELETING,
        true,
        1
    ));
    assert!(checkpoint_archive_lifecycle_valid(
        CHECKPOINT_ARCHIVE_DELETING,
        false,
        1
    ));
    assert!(!checkpoint_archive_lifecycle_valid(
        CHECKPOINT_ARCHIVE_PUBLISHED,
        false,
        1
    ));
    assert!(!checkpoint_archive_lifecycle_valid(
        CHECKPOINT_ARCHIVE_UPLOADING,
        true,
        1
    ));
    assert!(!checkpoint_archive_lifecycle_valid(
        CHECKPOINT_ARCHIVE_DELETING,
        true,
        0
    ));
}

#[test]
fn object_key_keeps_the_namespace_and_coordinates() {
    assert_eq!(
        checkpoint_archive_object_key("owner", "stage"),
        "cma/checkpoints/owner/stage.cma"
    );
}

#[test]
fn lookup_is_published_and_sandbox_scoped() {
    let filter = checkpoint_archive_published_lookup("sbx_fixture", "fixture-reference");
    assert_eq!(filter.sandbox_id, "sbx_fixture");
    assert_eq!(filter.object_reference, "fixture-reference");
    assert_eq!(filter.state, "published");
}
