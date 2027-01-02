use std::{collections::BTreeSet, fs::File, path::Path};

use cma_ops::{
    archive_readback::{
        self, load, validate_bson, ArchiveReadbackBackend, ArchiveReadbackDatabase,
        ArchiveReadbackExternal, ArchiveReadbackFile, ArchiveReadbackManifest,
        ArchiveReadbackRecord, ArchiveReadbackRequest,
    },
    archive_readback_rules::*,
};
use mongodb::bson::{doc, serialize_to_vec};

#[tokio::test]
async fn archive_load_checks_the_original_sha256() {
    const REQUEST_DIGEST: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    const EMPTY_DIGEST: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    let manifest_receipt: &[u8] = b"manifest";
    let request = ArchiveReadbackRequest {
        operation: "original",
        source_sha256: EMPTY_DIGEST,
        exclusion_sha256: EMPTY_DIGEST,
    };

    assert_eq!(
        load(
            &ReadbackFixture(REQUEST_DIGEST),
            &manifest_receipt,
            &request,
            b"abc"
        )
        .await,
        Ok(REQUEST_DIGEST)
    );
    assert_eq!(
        load(
            &ReadbackFixture(EMPTY_DIGEST),
            &manifest_receipt,
            &request,
            b"abc"
        )
        .await,
        Err("retirement archive command refused or incomplete; reconcile the original operation")
    );
}

struct ReadbackFixture(&'static str);

#[async_trait::async_trait]
impl ArchiveReadbackBackend for ReadbackFixture {
    type Receipt = &'static [u8];
    type Policy = ();
    type Manifest = &'static str;
    type FileRecord = std::convert::Infallible;
    type DatabaseRecord = std::convert::Infallible;
    type ExternalRecord = std::convert::Infallible;
    type Entry = std::convert::Infallible;
    type Tree = std::convert::Infallible;

    async fn read(&self, receipt: &Self::Receipt) -> archive_readback::Result<Vec<u8>> {
        Ok(receipt.to_vec())
    }

    async fn policy(&self) -> archive_readback::Result<()> {
        Ok(())
    }

    fn policy_digest(&self, _: &()) -> archive_readback::Result<String> {
        unreachable!("load does not publish a policy digest")
    }

    fn policy_facts<'a>(&self, _: &'a ()) -> ArchivePolicy<'a> {
        ArchivePolicy {
            format: 1,
            bucket: "fixture",
            metageneration: "2",
            permanent_hold: true,
            private_uniform_access: true,
            independent_read_only: true,
        }
    }

    fn decode_manifest(&self, bytes: &[u8]) -> archive_readback::Result<Self::Manifest> {
        assert_eq!(bytes, b"manifest");
        Ok(self.0)
    }

    fn validate_census(&self, _: &Self::Manifest) -> archive_readback::Result<()> {
        Ok(())
    }

    fn manifest<'a>(
        &self,
        request_sha256: &'a Self::Manifest,
    ) -> ArchiveReadbackManifest<
        'a,
        Self::Receipt,
        Self::Policy,
        Self::FileRecord,
        Self::DatabaseRecord,
        Self::ExternalRecord,
    > {
        ArchiveReadbackManifest {
            format: 1,
            operation: "original",
            request_sha256,
            original_request: &(b"abc" as &[u8]),
            original_source: &(b"" as &[u8]),
            exclusion: &(b"" as &[u8]),
            policy: &(),
            files: &[],
            database: &[],
            external_records: &[],
        }
    }

    fn file_role<'a>(&self, record: &'a Self::FileRecord) -> &'a str {
        match *record {}
    }

    fn file<'a>(
        &self,
        record: &'a Self::FileRecord,
    ) -> ArchiveReadbackFile<'a, Self::Entry, Self::Receipt> {
        match *record {}
    }

    fn database<'a>(
        &self,
        record: &'a Self::DatabaseRecord,
    ) -> ArchiveReadbackDatabase<'a, Self::Receipt> {
        match *record {}
    }

    fn external_record<'a>(
        &self,
        record: &'a Self::ExternalRecord,
    ) -> ArchiveReadbackExternal<'a, Self::Receipt> {
        match *record {}
    }

    fn encode(
        &self,
        _: ArchiveReadbackRecord<
            '_,
            Self::Manifest,
            Self::FileRecord,
            Self::DatabaseRecord,
            Self::ExternalRecord,
        >,
    ) -> archive_readback::Result<Vec<u8>> {
        unreachable!("load does not encode records")
    }

    fn create_tree(&self, _: &Path) -> archive_readback::Result<Self::Tree> {
        unreachable!("load does not restore a tree")
    }

    fn tree_path<'a>(&self, tree: &'a Self::Tree) -> &'a Path {
        match *tree {}
    }

    fn add_entry(
        &self,
        tree: &mut Self::Tree,
        _: &Self::Entry,
    ) -> archive_readback::Result<Option<File>> {
        match *tree {}
    }

    fn write_chunk(&self, _: &mut File, _: &[u8]) -> archive_readback::Result<()> {
        unreachable!("load does not write file contents")
    }

    fn verify_file(
        &self,
        tree: &Self::Tree,
        _: &Self::Entry,
        _: &str,
    ) -> archive_readback::Result<()> {
        match *tree {}
    }

    fn finish_tree(&self, tree: &Self::Tree) -> archive_readback::Result<()> {
        match *tree {}
    }
}

#[test]
fn archive_binding_checks_exact_wire_evidence() {
    assert!(archive_manifest_header(1, "original", "original"));
    assert!(!archive_manifest_header(2, "original", "original"));
    assert!(!archive_manifest_header(1, "other", "original"));
    assert!(archive_digest_agrees("digest", "digest"));
    assert!(!archive_digest_agrees("different", "digest"));
    assert!(archive_original_bytes(b"literal", b"literal"));
    assert!(!archive_original_bytes(b"literaL", b"literal"));
    assert!(!archive_original_bytes(b"literal\0", b"literal"));
    assert!(archive_original_bytes(&[], &[]));
}

#[test]
fn archive_file_reconstruction_requires_the_actual_digest_and_length() {
    assert!(matches!(
        archive_file_contents(false, 0, 19),
        Some(ArchiveFileContents::NonFile)
    ));
    assert!(archive_file_contents(false, 1, 19).is_none());
    let expected = archive_file_contents(true, 2, 8).unwrap();
    assert!(matches!(
        expected,
        ArchiveFileContents::Regular { length: 8 }
    ));
    assert!(archive_file_rebuilt(&expected, 8, "exact", "exact"));
    assert!(!archive_file_rebuilt(&expected, 7, "exact", "exact"));
    assert!(!archive_file_rebuilt(&expected, 8, "other", "exact"));
    assert!(!archive_file_rebuilt(
        &ArchiveFileContents::NonFile,
        0,
        "other",
        "exact"
    ));
    assert!(archive_reconstruction_size(8, 8));
    assert!(!archive_reconstruction_size(7, 8));
}

#[test]
fn archive_database_requires_both_complete_totals() {
    assert!(archive_database_extent(2, 2, 100, 100));
    assert!(!archive_database_extent(1, 2, 100, 100));
    assert!(!archive_database_extent(2, 2, 99, 100));
    assert!(!archive_database_extent(1, 2, 101, 100));
}

#[test]
fn archive_roles_are_exact_and_nonempty() {
    assert!(!archive_role_has_records(0));
    assert!(archive_role_has_records(1));
    assert!(!archive_role_retained(&[], "home"));
    assert!(archive_role_retained(&["other", "home"], "home"));
    assert!(!archive_role_retained(&["other", "home"], "Home"));
}

#[test]
fn archive_bson_requires_exact_frames_and_distinct_ids() {
    assert_eq!(archive_bson_extent(9, 5, None), Some(9));
    assert_eq!(archive_bson_extent(10, 5, Some(5)), Some(10));
    for (bytes, offset, width) in [
        (9, 5, Some(5)),
        (10, 5, Some(4)),
        (9, 6, None),
        (9, 0, Some(-1)),
        (9, 10, None),
    ] {
        assert_eq!(archive_bson_extent(bytes, offset, width), None);
    }
    assert_eq!(archive_bson_record(true, 12), Some(13));
    assert_eq!(archive_bson_record(false, 12), None);
    assert_eq!(archive_bson_record(true, u64::MAX), None);

    let first = serialize_to_vec(&doc! {"_id":"original","value":1}).unwrap();
    let other = serialize_to_vec(&doc! {"_id":"other","value":1}).unwrap();
    let duplicate = serialize_to_vec(&doc! {"_id":"original","value":2}).unwrap();
    let mut ids = BTreeSet::new();
    assert_eq!(validate_bson(&first, &mut ids), Ok(1));
    assert_eq!(validate_bson(&other, &mut ids), Ok(1));
    assert!(validate_bson(&duplicate, &mut ids).is_err());
    assert!(validate_bson(&first[..first.len() - 1], &mut BTreeSet::new()).is_err());
    assert!(validate_bson(
        &serialize_to_vec(&doc! {"value":1}).unwrap(),
        &mut BTreeSet::new()
    )
    .is_err());
}

#[test]
fn archive_policy_requires_every_retained_field() {
    let retained = || ArchivePolicy {
        format: 1,
        bucket: "fixture",
        metageneration: "2",
        permanent_hold: true,
        private_uniform_access: true,
        independent_read_only: true,
    };
    assert!(archive_policy_agrees(retained(), retained()));
    for changed in [
        ArchivePolicy {
            format: 2,
            ..retained()
        },
        ArchivePolicy {
            bucket: "other",
            ..retained()
        },
        ArchivePolicy {
            metageneration: "3",
            ..retained()
        },
        ArchivePolicy {
            permanent_hold: false,
            ..retained()
        },
        ArchivePolicy {
            private_uniform_access: false,
            ..retained()
        },
        ArchivePolicy {
            independent_read_only: false,
            ..retained()
        },
    ] {
        assert!(!archive_policy_agrees(retained(), changed));
    }
}

#[test]
fn archive_private_outputs_use_the_original_mode() {
    assert_eq!(archive_private_output(), 0o600);
}
