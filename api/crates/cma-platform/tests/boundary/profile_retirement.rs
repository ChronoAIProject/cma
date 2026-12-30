use cma_platform::profiles::retirement::{owner_retirement_readback, prepare_owner_retirement};
use cma_types::SubjectId;
use mongodb::bson::{doc, Bson};

#[test]
fn owner_retirement_preserves_the_owner_fence_and_first_timestamp() {
    let planned = prepare_owner_retirement(
        "profile-a",
        &SubjectId::new("owner-a"),
        "2026-01-01T00:00:00Z",
        7,
    );
    assert_eq!(
        planned.filter,
        doc! {
            "_id": "profile-a",
            "owner": "owner-a",
            "record.internal": { "$ne": true },
            "document_schema_version": 7_i64,
            "retired_at": Bson::Null,
        }
    );
    assert_eq!(
        planned.update,
        doc! {
            "$set": {
                "updated_at": "2026-01-01T00:00:00Z",
                "retired_at": "2026-01-01T00:00:00Z",
                "record.updated_at": "2026-01-01T00:00:00Z",
                "record.retired_at": "2026-01-01T00:00:00Z",
            }
        }
    );
    assert_eq!(
        owner_retirement_readback(planned.filter),
        doc! {
            "_id": "profile-a",
            "owner": "owner-a",
            "record.internal": { "$ne": true },
            "document_schema_version": 7_i64,
            "retired_at": { "$ne": Bson::Null },
        }
    );
}
