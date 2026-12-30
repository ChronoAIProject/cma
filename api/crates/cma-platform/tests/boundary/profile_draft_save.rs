use cma_platform::profiles::draft_save::classify_draft_readback;
use cma_platform::profiles::ProfileStoreError;
use mongodb::bson::{doc, Document};

fn require_version(row: &Document) -> Result<(), String> {
    if row.get_i64("document_schema_version").ok() == Some(7) {
        Ok(())
    } else {
        Err("validator refused schema".into())
    }
}

#[test]
fn missed_profile_draft_distinguishes_absence_stale_write_and_bad_schema() {
    assert_eq!(
        classify_draft_readback(None, |_| panic!("no row to validate")),
        Ok(ProfileStoreError::NotFound)
    );
    assert_eq!(
        classify_draft_readback(
            Some(doc! { "document_schema_version": 7_i64 }),
            require_version
        ),
        Ok(ProfileStoreError::Conflict)
    );
    assert_eq!(
        classify_draft_readback(
            Some(doc! { "document_schema_version": 8_i64 }),
            require_version
        ),
        Err(ProfileStoreError::Corrupt(
            "validator refused schema".into()
        ))
    );
}
