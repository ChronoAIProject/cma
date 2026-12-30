use cma_platform::profiles::lookup::{
    decode_profile_lookup, profile_lookup_filter, profile_revision_lookup_filter,
};
use cma_platform::profiles::store::ProfileStoreError;
use mongodb::bson::{doc, Document};
use mongodb::error::Error;

fn decode(row: &Document) -> Result<String, ProfileStoreError> {
    row.get_str("value")
        .map(str::to_owned)
        .map_err(|_| ProfileStoreError::Corrupt("decoder refused".into()))
}

#[test]
fn direct_profile_lookup_keeps_id_fields_and_numeric_revision_type() {
    assert_eq!(profile_lookup_filter("a"), doc! { "_id": "a" });
    assert_eq!(
        profile_revision_lookup_filter("a", 0),
        doc! { "profile_id": "a", "revision": 0_i64 }
    );
    assert_eq!(
        profile_revision_lookup_filter("b", u32::MAX),
        doc! { "profile_id": "b", "revision": 4_294_967_295_i64 }
    );
}

#[test]
fn direct_profile_lookup_preserves_absence_decoder_failure_and_driver_failure() {
    assert_eq!(decode_profile_lookup(Ok(None), decode), Ok(None));
    assert_eq!(
        decode_profile_lookup(Ok(Some(doc! { "value": "found" })), decode),
        Ok(Some("found".into()))
    );
    assert_eq!(
        decode_profile_lookup(Ok(Some(doc! { "value": 5 })), decode),
        Err(ProfileStoreError::Corrupt("decoder refused".into()))
    );
    let driver_error = Error::custom("driver refused");
    let expected = driver_error.to_string();
    assert_eq!(
        decode_profile_lookup(Err(driver_error), decode),
        Err(ProfileStoreError::Unavailable(expected))
    );
}
