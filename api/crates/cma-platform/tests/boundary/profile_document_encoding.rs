use cma_platform::profiles::document_encoding::{
    profile_document, revision_document, revision_key, ProfileDocumentInput,
};
use cma_platform::profiles::{store::ProfileStoreError, ProfileVisibility};
use cma_types::SubjectId;
use mongodb::bson::{doc, Bson};
use serde::Serialize;

#[test]
fn profile_encoders_preserve_bson_fields_and_revision_identity() {
    let owner = SubjectId::new("owner-a");
    let record = doc! { "data": "record-a" };
    let input = ProfileDocumentInput {
        id: "agp_a",
        owner: &owner,
        name: "profile name",
        description: "description",
        visibility: ProfileVisibility::Private,
        kind: "agent",
        uses_count: 3,
        draft_version: 9,
        updated_at: "timestamp",
        retired_at: None,
        record: &record,
    };
    assert_eq!(
        profile_document(&input, 7).unwrap(),
        doc! {
            "_id": "agp_a",
            "document_schema_version": 7_i64,
            "owner": "owner-a",
            "name": "profile name",
            "description": "description",
            "visibility": "private",
            "kind": "agent",
            "uses_count": 3_i64,
            "draft_version": 9_i64,
            "last_revision": 0_i64,
            "latest_published_at": Bson::Null,
            "updated_at": "timestamp",
            "retired_at": Bson::Null,
            "record": record.clone(),
        }
    );
    assert_eq!(revision_key("agp_a", 0), "agp_a:0000000000");
    assert_eq!(revision_key("agp_a", 42), "agp_a:0000000042");
    assert_eq!(
        revision_document("agp_a", u32::MAX, &record, 7).unwrap(),
        doc! {
            "_id": "agp_a:4294967295",
            "document_schema_version": 7_i64,
            "profile_id": "agp_a",
            "revision": 4_294_967_295_i64,
            "record": record.clone(),
        }
    );
}

struct InvalidRecord;

impl Serialize for InvalidRecord {
    fn serialize<S>(&self, _: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        Err(serde::ser::Error::custom(
            "synthetic record encoding refusal",
        ))
    }
}

#[test]
fn profile_encoder_checks_use_count_before_draft_version_and_record() {
    let owner = SubjectId::new("owner-a");
    let mut input = ProfileDocumentInput {
        id: "agp_a",
        owner: &owner,
        name: "profile name",
        description: "",
        visibility: ProfileVisibility::Public,
        kind: "agent",
        uses_count: i64::MAX as u64 + 1,
        draft_version: i64::MAX as u64 + 1,
        updated_at: "timestamp",
        retired_at: None,
        record: &InvalidRecord,
    };
    assert_eq!(
        profile_document(&input, 7),
        Err(ProfileStoreError::Corrupt(
            "profile use count exceeds the BSON integer range".into()
        ))
    );
    input.uses_count = i64::MAX as u64;
    assert_eq!(
        profile_document(&input, 7),
        Err(ProfileStoreError::Corrupt(
            "profile draft version exceeds the BSON integer range".into()
        ))
    );
    input.draft_version = i64::MAX as u64;
    assert!(
        matches!(profile_document(&input, 7), Err(ProfileStoreError::Corrupt(detail))
        if detail.contains("synthetic record encoding refusal"))
    );
    assert!(matches!(revision_document("agp_a", 1, &InvalidRecord, 7),
        Err(ProfileStoreError::Corrupt(detail)) if detail.contains("synthetic record encoding refusal")));
}
