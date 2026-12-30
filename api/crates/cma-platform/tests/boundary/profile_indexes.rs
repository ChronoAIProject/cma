use mongodb::bson::doc;

use cma_platform::profiles::indexes::{profile_indexes, revision_indexes};

#[test]
fn required_profile_indexes_have_exact_keys() {
    let indexes = profile_indexes("profiles");
    assert_eq!(indexes.len(), 4);
    let expected_names = [
        "profiles_owner_updated",
        "profiles_marketplace",
        "profiles_marketplace_order",
        "profiles_marketplace_text",
    ];
    for (index, name) in indexes.iter().zip(expected_names) {
        let options = index.options.as_ref().unwrap();
        assert_eq!(options.name.as_deref(), Some(name));
        assert_eq!(options.unique, None);
    }
    assert_eq!(
        indexes[0]
            .keys
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["owner", "updated_at"]
    );
    assert_eq!(
        indexes[1]
            .keys
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["visibility", "kind", "updated_at"]
    );
    assert_eq!(
        indexes[2]
            .keys
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        [
            "visibility",
            "retired_at",
            "latest_published_at",
            "name",
            "_id"
        ]
    );
    assert_eq!(
        indexes[3]
            .keys
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["name", "description"]
    );
    assert_eq!(indexes[0].keys, doc! { "owner": 1, "updated_at": -1 });
    assert_eq!(
        indexes[1].keys,
        doc! { "visibility": 1, "kind": 1, "updated_at": -1 }
    );
    assert_eq!(
        indexes[2].keys,
        doc! {
            "visibility": 1,
            "retired_at": 1,
            "latest_published_at": -1,
            "name": 1,
            "_id": 1,
        }
    );
    assert_eq!(
        indexes[3].keys,
        doc! { "name": "text", "description": "text" }
    );
    let mut revision_indexes = revision_indexes("revisions");
    assert_eq!(revision_indexes.len(), 1);
    let revision = revision_indexes.remove(0);
    assert_eq!(revision.keys, doc! { "profile_id": 1, "revision": 1 });
    assert_eq!(
        revision.keys.keys().map(String::as_str).collect::<Vec<_>>(),
        ["profile_id", "revision"]
    );
    let options = revision.options.unwrap();
    assert_eq!(options.name.as_deref(), Some("revisions_profile_revision"));
    assert_eq!(options.unique, Some(true));
}
