use super::archive::{archive_read_holds, needs_legacy_lifecycle};
use mongodb::bson::{doc, Bson};

#[test]
fn only_missing_lifecycle_is_normalized() {
    assert!(needs_legacy_lifecycle(doc! {}.contains_key("lifecycle")));
    assert!(!needs_legacy_lifecycle(
        doc! {"lifecycle": Bson::Null}.contains_key("lifecycle")
    ));
    assert!(!needs_legacy_lifecycle(
        doc! {"lifecycle": {}}.contains_key("lifecycle")
    ));
}

#[test]
fn unreadable_archive_holds() {
    assert!(archive_read_holds::<u8>(Ok(true)));
    assert!(!archive_read_holds::<u8>(Ok(false)));
    assert!(archive_read_holds(Err(17_u8)));
}
