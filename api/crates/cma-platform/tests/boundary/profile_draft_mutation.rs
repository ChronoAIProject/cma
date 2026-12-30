use cma_platform::profiles::{
    document_encoding::ProfileDocumentInput, draft_mutation::draft_mutation,
};
use cma_platform::profiles::{store::ProfileStoreError, ProfileVisibility};
use cma_types::SubjectId;
use mongodb::bson::{doc, Bson, Document};

fn record() -> Document {
    doc! {
        "id": "profile-a", "owner": "owner-a", "visibility": "private",
        "uses_count": 4_i64, "created_at": "created", "name": "name",
        "description": "description", "draft": { "content": "new" },
        "draft_version": 8_i64, "updated_at": "updated",
    }
}

fn input<'a>(
    owner: &'a SubjectId,
    record: &'a Document,
    kind: &'a str,
) -> ProfileDocumentInput<'a, Document> {
    ProfileDocumentInput {
        id: "profile-a",
        owner,
        kind,
        name: "name",
        description: "description",
        visibility: ProfileVisibility::Private,
        uses_count: 4,
        draft_version: 8,
        updated_at: "updated",
        retired_at: None,
        record,
    }
}

#[test]
fn profile_draft_mutation_preserves_ownership_mirrors_and_account_fence() {
    let owner = SubjectId::new("owner-a");
    let record = record();
    let (filter, update) = draft_mutation(7, &input(&owner, &record, "agent"), 11).unwrap();
    assert_eq!(
        filter,
        doc! {
            "_id": "profile-a", "document_schema_version": 11_i64,
            "owner": "owner-a", "visibility": "private", "kind": "agent",
            "uses_count": 4_i64, "draft_version": 7_i64, "record.draft_version": 7_i64,
            "retired_at": Bson::Null, "account_erasure_fenced": { "$ne": true },
            "record.id": "profile-a", "record.owner": "owner-a", "record.visibility": "private",
            "record.uses_count": 4_i64, "record.created_at": "created",
            "record.internal": Bson::Null, "record.forked_from": Bson::Null,
            "record.retired_at": Bson::Null,
        }
    );
    assert_eq!(
        update,
        doc! {
            "$set": {
                "name": "name", "description": "description", "draft_version": 8_i64,
                "updated_at": "updated", "record.name": "name",
                "record.description": "description", "record.draft": { "content": "new" },
                "record.draft_version": 8_i64, "record.updated_at": "updated",
            }
        }
    );
}

#[test]
fn profile_draft_mutation_requires_successor_and_preserves_field_refusal_order() {
    let owner = SubjectId::new("owner-a");
    let bad_record = doc! {};
    let mut request = input(&owner, &bad_record, "agent");
    assert_eq!(
        draft_mutation(u64::MAX, &request, 11),
        Err(ProfileStoreError::Conflict)
    );
    assert_eq!(
        draft_mutation(6, &request, 11),
        Err(ProfileStoreError::Conflict)
    );
    let retired = "retired".to_owned();
    request.retired_at = Some(&retired);
    assert_eq!(
        draft_mutation(7, &request, 11),
        Err(ProfileStoreError::Conflict)
    );
    request.retired_at = None;
    assert_eq!(
        draft_mutation(7, &request, 11),
        Err(ProfileStoreError::Corrupt(
            "profile aggregate has no id".into()
        ))
    );
}

#[test]
fn only_sandbox_warmup_requires_an_existing_publication_and_availability_update() {
    let owner = SubjectId::new("owner-a");
    let mut stored = record();
    stored.insert("availability", doc! { "warmup_enabled": true });
    let (filter, update) = draft_mutation(7, &input(&owner, &stored, "sandbox"), 11).unwrap();
    assert_eq!(
        filter.get_document("last_revision").unwrap(),
        &doc! { "$gt": 0_i64 }
    );
    assert_eq!(
        update
            .get_document("$set")
            .unwrap()
            .get_document("record.availability")
            .unwrap(),
        &doc! { "warmup_enabled": true }
    );
    let (filter, update) = draft_mutation(7, &input(&owner, &stored, "workspace"), 11).unwrap();
    assert!(!filter.contains_key("last_revision"));
    assert!(!update
        .get_document("$set")
        .unwrap()
        .contains_key("record.availability"));
    stored.insert("availability", doc! { "warmup_enabled": false });
    let (filter, update) = draft_mutation(7, &input(&owner, &stored, "sandbox"), 11).unwrap();
    assert!(!filter.contains_key("last_revision"));
    assert_eq!(
        update
            .get_document("$set")
            .unwrap()
            .get_document("record.availability")
            .unwrap(),
        &doc! { "warmup_enabled": false }
    );
    stored.remove("availability");
    assert_eq!(
        draft_mutation(7, &input(&owner, &stored, "sandbox"), 11),
        Err(ProfileStoreError::Corrupt(
            "profile aggregate has no availability".into()
        ))
    );
}
