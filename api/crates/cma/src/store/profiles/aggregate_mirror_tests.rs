use super::aggregate_mirrors::require_aggregate_mirrors;
use crate::store::profile_documents::ProfileDocumentInput;
use layer2_core::{
    ids::SubjectId,
    profiles::{ProfileStoreError, ProfileVisibility},
};
use mongodb::bson::{doc, Bson, Document};

fn input<'a>(owner: &'a SubjectId, kind: &'a str) -> ProfileDocumentInput<'a, ()> {
    ProfileDocumentInput {
        id: "profile-a",
        owner,
        name: "Profile A",
        description: "",
        visibility: ProfileVisibility::Private,
        kind,
        uses_count: 4,
        draft_version: 7,
        updated_at: "2026-11-14T00:00:00Z",
        retired_at: None,
        record: &(),
    }
}

fn row(kind: &str) -> Document {
    doc! {
        "_id": "profile-a", "owner": "owner-a", "name": "Profile A", "description": "",
        "visibility": "private", "kind": kind, "uses_count": 4_i64, "draft_version": 7_i64,
        "updated_at": "2026-11-14T00:00:00Z", "retired_at": Bson::Null,
    }
}

#[test]
fn profile_aggregate_mirrors_accept_exact_fields_for_all_three_profile_kinds() {
    let owner = SubjectId::new("owner-a");
    for (kind, detail) in [
        (
            "agent",
            "agent profile query fields disagree with its aggregate",
        ),
        (
            "workspace",
            "workspace profile query fields disagree with its aggregate",
        ),
        (
            "sandbox",
            "sandbox profile query fields disagree with its aggregate",
        ),
    ] {
        let expected = input(&owner, kind);
        let stored = row(kind);
        assert_eq!(require_aggregate_mirrors(&stored, &expected), Ok(()));
        let refusal = Err(ProfileStoreError::Corrupt(detail.into()));

        for field in [
            "_id",
            "owner",
            "name",
            "description",
            "visibility",
            "kind",
            "uses_count",
            "draft_version",
            "updated_at",
            "retired_at",
        ] {
            let mut missing = stored.clone();
            missing.remove(field);
            assert_eq!(
                require_aggregate_mirrors(&missing, &expected),
                refusal,
                "{field}"
            );
        }

        let mut wrong_type = stored.clone();
        wrong_type.insert("uses_count", 4_i32);
        assert_eq!(require_aggregate_mirrors(&wrong_type, &expected), refusal);
        let mut wrong_version = stored;
        wrong_version.insert("draft_version", 6_i64);
        assert_eq!(
            require_aggregate_mirrors(&wrong_version, &expected),
            refusal
        );
    }
}

#[test]
fn profile_aggregate_mirrors_distinguish_retirement_and_bson_range_errors() {
    let owner = SubjectId::new("owner-a");
    let retired_at = "2026-11-15T00:00:00Z".to_owned();
    let mut expected = input(&owner, "sandbox");
    expected.visibility = ProfileVisibility::Public;
    expected.retired_at = Some(&retired_at);
    let mut stored = row("sandbox");
    stored.insert("visibility", "public");
    stored.insert("retired_at", &retired_at);
    assert_eq!(require_aggregate_mirrors(&stored, &expected), Ok(()));

    stored.insert("retired_at", Bson::Null);
    assert_eq!(
        require_aggregate_mirrors(&stored, &expected),
        Err(ProfileStoreError::Corrupt(
            "sandbox profile query fields disagree with its aggregate".into()
        ))
    );

    expected.draft_version = u64::MAX;
    expected.uses_count = u64::MAX;
    assert_eq!(
        require_aggregate_mirrors(&stored, &expected),
        Err(ProfileStoreError::Corrupt(
            "sandbox profile draft version exceeds the BSON integer range".into()
        ))
    );
    expected.draft_version = 7;
    assert_eq!(
        require_aggregate_mirrors(&stored, &expected),
        Err(ProfileStoreError::Corrupt(
            "sandbox profile use count exceeds the BSON integer range".into()
        ))
    );
}
