use cma_core_store::sandbox_storage::{i64_field_matches, string_field_matches};
use mongodb::bson::doc;

#[test]
fn retained_fields_require_the_original_type_and_value() {
    let row = doc! { "revision": 13_i64, "owner": "owner-one" };
    assert!(i64_field_matches(&row, "revision", 13));
    assert!(!i64_field_matches(&row, "revision", 14));
    assert!(!i64_field_matches(
        &doc! { "revision": 13_i32 },
        "revision",
        13
    ));
    assert!(!i64_field_matches(&row, "missing", 13));
    assert!(string_field_matches(&row, "owner", "owner-one"));
    assert!(!string_field_matches(&row, "owner", "owner-two"));
    assert!(!string_field_matches(&row, "revision", "13"));
    assert!(!string_field_matches(&row, "missing", ""));
}
