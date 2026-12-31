use cma_core_store::work_schema::writer_floor::{
    floor_document, observe_floor,
    rules::{retention_reads_before_upsert, StartupFloor, WriterFloor},
};
use mongodb::bson::doc;

#[test]
fn writer_floors_keep_exact_bson_and_classify_every_observation() {
    for (floor, expected) in [
        (
            WriterFloor::Ordinary,
            doc! {"_id":"ordinary-work-writer-floor-v1", "document_schema_version":3_i64,
            "protocol":"ordinary-work-renewed-v1"},
        ),
        (
            WriterFloor::RuntimeMigration,
            doc! {"_id":"runtime-migration-writer-floor-v1", "document_schema_version":3_i64,
            "protocol":"custom-runtime-authority-v1", "generation":-2_i64},
        ),
        (
            WriterFloor::RuntimeImageOrigin,
            doc! {"_id":"runtime-image-origin-writer-floor-v1", "document_schema_version":3_i64,
            "protocol":"runtime-image-origin-v1", "generation":-3_i64},
        ),
        (
            WriterFloor::ManagedMachineOrigin,
            doc! {"_id":"managed-machine-origin-writer-floor-v1", "document_schema_version":3_i64,
            "protocol":"managed-machine-origin-v1", "generation":-4_i64},
        ),
    ] {
        assert_eq!(floor_document(floor), expected);
        assert_eq!(observe_floor(floor, None), StartupFloor::CheckProtectedRows);
        assert_eq!(
            observe_floor(floor, Some(expected.clone())),
            StartupFloor::Accepted
        );
        let mut wrong_width = expected.clone();
        wrong_width.insert("document_schema_version", 3_i32);
        assert_eq!(
            observe_floor(floor, Some(wrong_width)),
            StartupFloor::Malformed
        );
        let mut extra_or_wrong_generation = expected;
        extra_or_wrong_generation.insert("generation", -1_i64);
        assert_eq!(
            observe_floor(floor, Some(extra_or_wrong_generation)),
            StartupFloor::Malformed
        );
    }
}

#[test]
fn writer_floor_retention_keeps_the_same_session_read_plan() {
    assert!(retention_reads_before_upsert(WriterFloor::Ordinary));
    assert!(!retention_reads_before_upsert(
        WriterFloor::RuntimeMigration
    ));
    assert!(retention_reads_before_upsert(
        WriterFloor::RuntimeImageOrigin
    ));
    assert!(retention_reads_before_upsert(
        WriterFloor::ManagedMachineOrigin
    ));
}
