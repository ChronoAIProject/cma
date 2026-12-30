use cma_platform::profiles::store::{
    ProfilePage, ProfilePageRequest, ProfileStoreError, ProfileSummary, PublishedProfileSummary,
};
use cma_platform::profiles::summaries::{collect_summary_rows, SummaryReader};
use cma_types::SubjectId;
use futures_util::stream;
use mongodb::bson::{doc, Document};
use mongodb::error::{Error, Result as MongoResult};

fn profile_row(id: &str, owner: &str) -> Document {
    doc! { "source": { "_id": id, "owner": owner, "label": id }, "publication": false }
}

fn revision_row(id: &str, number: i32) -> Document {
    doc! { "source": { "profile_id": id, "revision": number }, "publication": true }
}

fn decode_profile(row: &Document) -> Result<String, ProfileStoreError> {
    row.get_str("label")
        .map(str::to_owned)
        .map_err(|_| ProfileStoreError::Corrupt("profile decoder refused".into()))
}

fn decode_revision(row: &Document) -> Result<PublishedProfileSummary, ProfileStoreError> {
    let number = row
        .get_i32("revision")
        .ok()
        .and_then(|number| u32::try_from(number).ok())
        .ok_or_else(|| ProfileStoreError::Corrupt("revision decoder refused".into()))?;
    Ok(PublishedProfileSummary::new(number, "digest", "timestamp"))
}

async fn read_rows(
    rows: impl IntoIterator<Item = MongoResult<Document>, IntoIter: Unpin>,
    limit: u16,
) -> Result<ProfilePage<ProfileSummary<String>>, ProfileStoreError> {
    collect_summary_rows(
        stream::iter(rows),
        &SubjectId::new("owner"),
        limit,
        decode_profile,
        decode_revision,
    )
    .await
}

async fn corrupt(rows: impl IntoIterator<Item = Document, IntoIter: Unpin>, expected: &str) {
    let error = read_rows(rows.into_iter().map(Ok), 1).await.unwrap_err();
    assert!(matches!(error, ProfileStoreError::Corrupt(detail) if detail == expected));
}

#[tokio::test]
async fn summary_rows_use_last_retained_id_and_check_lookahead_shape() {
    let empty = read_rows([], 1).await.unwrap();
    assert!(empty.items.is_empty());
    assert_eq!(empty.next, None);

    let exact = read_rows([Ok(profile_row("a", "owner"))], 1).await.unwrap();
    assert_eq!(exact.items.len(), 1);
    assert_eq!(exact.items[0].latest_revision, None);
    assert_eq!(exact.next, None);

    let mut middle = profile_row("bb", "owner");
    middle
        .get_document_mut("source")
        .unwrap()
        .insert("label", "decoded profile");
    let page = read_rows(
        [
            Ok(profile_row("b", "owner")),
            Ok(revision_row("b", 7)),
            Ok(revision_row("b", 6)),
            Ok(middle),
            Ok(profile_row("é", "owner")),
            Ok(revision_row("wrong source", -1)),
            Ok(revision_row("wrong source", -2)),
        ],
        2,
    )
    .await
    .unwrap();
    assert_eq!(page.items.len(), 2);
    assert_eq!(page.items[0].profile, "b");
    assert_eq!(
        page.items[0].latest_revision,
        Some(PublishedProfileSummary::new(7, "digest", "timestamp"))
    );
    assert_eq!(page.items[1].profile, "decoded profile");
    assert_eq!(page.items[1].latest_revision, None);
    assert_eq!(page.next.as_deref(), Some("bb"));

    corrupt(
        [
            profile_row("a", "owner"),
            profile_row("b", "owner"),
            revision_row("b", -1),
            revision_row("b", -1),
            revision_row("b", -1),
        ],
        "profile summary revision is outside its source page",
    )
    .await;
    corrupt(
        [
            profile_row("a", "owner"),
            doc! { "source": { "_id": "b", "owner": "owner" }, "publication": false },
        ],
        "profile decoder refused",
    )
    .await;
}

#[tokio::test]
async fn summary_rows_preserve_refusal_precedence_and_strict_order() {
    corrupt([doc! {}], "profile summary source is missing").await;
    corrupt(
        [doc! { "source": {} }],
        "profile summary source kind is missing",
    )
    .await;
    corrupt(
        [doc! { "source": { "label": "x" }, "publication": false }],
        "profile summary id is missing",
    )
    .await;
    corrupt(
        [profile_row("a", "other")],
        "profile summary is outside its owner page",
    )
    .await;
    for (first, second) in [("a", "a"), ("é", "z")] {
        corrupt(
            [profile_row(first, "owner"), profile_row(second, "owner")],
            "profile summary is outside its owner page",
        )
        .await;
    }
    corrupt(
        [
            profile_row("a", "owner"),
            profile_row("b", "owner"),
            profile_row("c", "owner"),
        ],
        "profile summary is outside its owner page",
    )
    .await;
    corrupt(
        [profile_row("a", "owner"), revision_row("other", -1)],
        "profile summary revision has the wrong source",
    )
    .await;
    corrupt(
        [profile_row("a", "owner"), revision_row("a", -1)],
        "revision decoder refused",
    )
    .await;
    for next in [7, 8] {
        corrupt(
            [
                profile_row("a", "owner"),
                revision_row("a", 7),
                revision_row("a", next),
            ],
            "profile summary revisions are not newest first",
        )
        .await;
    }
    corrupt(
        [doc! { "source": { "revision": 7 }, "publication": true }],
        "profile summary has no profile",
    )
    .await;
}

#[tokio::test]
async fn summary_rows_fail_the_whole_page_on_a_late_stream_error() {
    let failure = Error::custom("injected stream error");
    let expected = failure.to_string();
    let error = read_rows(
        [
            Ok(profile_row("a", "owner")),
            Ok(profile_row("b", "owner")),
            Err(failure),
        ],
        1,
    )
    .await
    .unwrap_err();
    assert!(matches!(error, ProfileStoreError::Unavailable(detail) if detail == expected));
}

#[tokio::test]
async fn summary_reader_refuses_invalid_page_limits_before_opening_a_snapshot() {
    let client =
        mongodb::Client::with_uri_str("mongodb://127.0.0.1:1/?serverSelectionTimeoutMS=20")
            .await
            .unwrap();
    let db = client.database("summary_test");
    let profiles = db.collection("profiles");
    let revisions = db.collection("revisions");
    let reader = SummaryReader {
        client: &client,
        profiles: &profiles,
        revisions: &revisions,
        profile: decode_profile,
        revision: decode_revision,
    };
    for limit in [0, 201] {
        let error = reader
            .read(
                &SubjectId::new("owner"),
                &ProfilePageRequest {
                    limit,
                    cursor: Some("cursor".into()),
                },
            )
            .await
            .unwrap_err();
        assert!(matches!(error, ProfileStoreError::Validation(error)
            if error.code == "invalid_page" && error.field == "limit"));
    }
}
