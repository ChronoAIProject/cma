use cma_core_store::work_schema::writer_floor::rules::*;
use vstd::prelude::*;

verus! {
    pub fn each_floor_has_its_original_identity_and_bson_fields(floor: WriterFloor) {
        let row = writer_floor_record(floor);
        let ordinary = writer_floor_record(WriterFloor::Ordinary);
        let migration = writer_floor_record(WriterFloor::RuntimeMigration);
        let image = writer_floor_record(WriterFloor::RuntimeImageOrigin);
        let machine = writer_floor_record(WriterFloor::ManagedMachineOrigin);
        assert(row.version == 3); // checks writer_floor_record_rule as writer-floor-record with writer_floor_client::each_floor_has_its_original_identity_and_bson_fields in writer_floor::writer_floors_keep_exact_bson_and_classify_every_observation
        assert(ordinary.id@ == "ordinary-work-writer-floor-v1"@ && ordinary.protocol@ == "ordinary-work-renewed-v1"@ && ordinary.generation is None);
        assert(migration.id@ == "runtime-migration-writer-floor-v1"@ && migration.protocol@ == "custom-runtime-authority-v1"@ && migration.generation == Some(-2i64));
        assert(image.id@ == "runtime-image-origin-writer-floor-v1"@ && image.protocol@ == "runtime-image-origin-v1"@ && image.generation == Some(-3i64));
        assert(machine.id@ == "managed-machine-origin-writer-floor-v1"@ && machine.protocol@ == "managed-machine-origin-v1"@ && machine.generation == Some(-4i64));
    }

    pub fn only_an_absent_floor_needs_protected_rows(observed: Option<bool>) {
        let state = startup_floor(observed);
        let valid = startup_floor(Some(true));
        let malformed = startup_floor(Some(false));
        let missing = startup_floor(None);
        assert((state is CheckProtectedRows <==> observed is None) && valid is Accepted && malformed is Malformed && missing is CheckProtectedRows); // checks writer_floor_startup_rule as writer-floor-startup with writer_floor_client::only_an_absent_floor_needs_protected_rows in writer_floor::writer_floors_keep_exact_bson_and_classify_every_observation
    }

    pub fn only_migration_can_skip_the_original_read() {
        let ordinary = retention_reads_before_upsert(WriterFloor::Ordinary);
        let migration = retention_reads_before_upsert(WriterFloor::RuntimeMigration);
        let image = retention_reads_before_upsert(WriterFloor::RuntimeImageOrigin);
        let machine = retention_reads_before_upsert(WriterFloor::ManagedMachineOrigin);
        assert(ordinary && !migration && image && machine); // checks writer_floor_retention_rule as writer-floor-retention with writer_floor_client::only_migration_can_skip_the_original_read in writer_floor::writer_floor_retention_keeps_the_same_session_read_plan
    }
}
