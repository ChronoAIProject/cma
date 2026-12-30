use cma_platform::profiles::page_reads::{
    list_profiles, list_revisions, profile_listing_filter, read_page_rows, revision_listing_filter,
};
use cma_platform::profiles::store::{ProfilePageRequest, ProfileStoreError};
use cma_types::SubjectId;
use futures_util::stream;
use mongodb::{
    bson::{doc, Bson, Document},
    error::Error,
};

#[test]
fn profile_pages_keep_visibility_owner_and_revision_cursor_query() {
    assert_eq!(
        profile_listing_filter(None, false, None),
        doc! { "record.internal": { "$ne": true } }
    );
    assert_eq!(
        profile_listing_filter(Some(&SubjectId::new("owner-a")), true, Some("profile-a")),
        doc! {
            "record.internal": { "$ne": true },
            "owner": "owner-a",
            "visibility": "public",
            "retired_at": Bson::Null,
            "_id": { "$gt": "profile-a" },
        }
    );
    assert_eq!(
        profile_listing_filter(Some(&SubjectId::new("owner-a")), false, None),
        doc! { "record.internal": { "$ne": true }, "owner": "owner-a" }
    );
    assert_eq!(
        profile_listing_filter(None, true, None),
        doc! { "record.internal": { "$ne": true }, "visibility": "public", "retired_at": Bson::Null }
    );
    assert_eq!(
        revision_listing_filter(true, "profile-a", None).unwrap(),
        doc! { "profile_id": "profile-a" }
    );
    assert_eq!(
        revision_listing_filter(true, "profile-a", Some("+001")).unwrap(),
        doc! { "profile_id": "profile-a", "revision": { "$lt": 1_i64 } }
    );
    assert_eq!(
        revision_listing_filter(true, "profile-a", Some("4294967295")).unwrap(),
        doc! { "profile_id": "profile-a", "revision": { "$lt": 4_294_967_295_i64 } }
    );
    assert_eq!(
        revision_listing_filter(false, "profile-a", Some("invalid")),
        Err(ProfileStoreError::NotFound)
    );
    assert!(
        matches!(revision_listing_filter(true, "profile-a", Some("4294967296")),
        Err(ProfileStoreError::Validation(error))
        if error.code == "invalid_page" && error.field == "cursor")
    );
}

fn profile_id(row: &Document) -> Result<String, ProfileStoreError> {
    row.get_str("_id")
        .map(str::to_owned)
        .map_err(|_| ProfileStoreError::Corrupt("id refused".into()))
}

fn decode(row: &Document) -> Result<String, ProfileStoreError> {
    row.get_str("record")
        .map(str::to_owned)
        .map_err(|_| ProfileStoreError::Corrupt("decoder refused".into()))
}

#[tokio::test]
async fn profile_page_rows_use_the_last_retained_key_and_decode_the_lookahead() {
    let rows = [
        Ok(doc! { "_id": "a", "record": "first" }),
        Ok(doc! { "_id": "b", "record": "lookahead" }),
    ];
    let page = read_page_rows(stream::iter(rows), 1, profile_id, decode, String::clone)
        .await
        .unwrap();
    assert_eq!(page.items, ["first"]);
    assert_eq!(page.next.as_deref(), Some("a"));

    let rows = [
        Ok(doc! { "_id": "a", "record": "first" }),
        Ok(doc! { "_id": "b", "record": 8 }),
    ];
    assert!(matches!(
        read_page_rows(stream::iter(rows), 1, profile_id, decode, String::clone).await,
        Err(ProfileStoreError::Corrupt(detail)) if detail == "decoder refused"
    ));

    let error = Error::custom("late cursor error");
    let expected = error.to_string();
    let rows = [Ok(doc! { "_id": "a", "record": "first" }), Err(error)];
    assert!(matches!(
        read_page_rows(stream::iter(rows), 1, profile_id, decode, String::clone).await,
        Err(ProfileStoreError::Unavailable(detail)) if detail == expected
    ));
}

#[tokio::test]
async fn profile_page_rejects_bad_limits_before_any_lookup() {
    let client =
        mongodb::Client::with_uri_str("mongodb://127.0.0.1:1/?serverSelectionTimeoutMS=20")
            .await
            .unwrap();
    let db = client.database("profile_page_test");
    let profiles = db.collection("profiles");
    let revisions = db.collection("revisions");
    for limit in [0, 201] {
        let page = ProfilePageRequest {
            limit,
            cursor: Some("invalid".into()),
        };
        for result in [
            list_profiles(&profiles, None, false, &page, decode).await,
            list_revisions(&profiles, &revisions, "profile-a", &page, decode).await,
        ] {
            assert!(matches!(result, Err(ProfileStoreError::Validation(error))
                if error.code == "invalid_page" && error.field == "limit"));
        }
    }
}

#[tokio::test]
async fn profile_page_rows_keep_exact_pages_and_propagate_key_failures_first() {
    let rows = [Ok(doc! { "_id": "a", "record": "first" })];
    let page = read_page_rows(stream::iter(rows), 1, profile_id, decode, String::clone)
        .await
        .unwrap();
    assert_eq!(page.items, ["first"]);
    assert_eq!(page.next, None);

    let rows = [Ok(doc! { "_id": 1_i32, "record": 8_i32 })];
    assert!(matches!(
        read_page_rows(stream::iter(rows), 1, profile_id, decode, String::clone).await,
        Err(ProfileStoreError::Corrupt(detail)) if detail == "id refused"
    ));
}
