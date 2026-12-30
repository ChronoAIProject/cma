use mongodb::bson::{doc, Bson};

use cma_platform::profiles::default_metadata::{
    default_publication_matches, default_revision_matches, published_profile,
};

#[test]
fn default_publication_uses_exact_revision_and_timestamp_mirrors() {
    let published = published_profile(doc! {
        "_id": "agp_example",
        "last_revision": 4_i32,
        "latest_published_at": Bson::Null,
    });
    assert_eq!(
        published,
        doc! {
            "_id": "agp_example",
            "last_revision": 1_i64,
            "latest_published_at": "2026-09-05T00:00:00Z",
        }
    );
    assert!(matches!(
        published.get("last_revision"),
        Some(Bson::Int64(1))
    ));
    assert!(default_publication_matches(&published));
    for (field, value) in [
        ("last_revision", Bson::Int32(1)),
        ("last_revision", Bson::Int64(2)),
        ("latest_published_at", Bson::Null),
        (
            "latest_published_at",
            Bson::String("2026-09-06T00:00:00Z".into()),
        ),
    ] {
        let mut wrong = published.clone();
        wrong.insert(field, value);
        assert!(!default_publication_matches(&wrong), "{field}");
    }
    let mut missing = published;
    missing.remove("latest_published_at");
    assert!(!default_publication_matches(&missing));
}

#[test]
fn default_revision_requires_exact_profile_and_int64_revision_one() {
    let exact = doc! { "profile_id": "agp_example", "revision": 1_i64 };
    assert!(default_revision_matches(&exact, "agp_example"));
    assert!(!default_revision_matches(&exact, "agp_other"));
    for wrong in [
        doc! { "profile_id": "agp_example", "revision": 1_i32 },
        doc! { "profile_id": "agp_example", "revision": 2_i64 },
        doc! { "profile_id": "agp_example" },
        doc! { "revision": 1_i64 },
    ] {
        assert!(!default_revision_matches(&wrong, "agp_example"));
    }
}
