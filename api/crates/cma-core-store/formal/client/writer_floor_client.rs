use cma_core_store::work_schema::writer_floor::rules::*;
use vstd::prelude::*;

verus! {
    pub struct Row { pub id: u64, pub protocol: u64 }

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

    pub fn only_an_absent_floor_needs_protected_rows() {
        let expected = Row { id: 1, protocol: 2 };
        let other = Row { id: 1, protocol: 3 };
        let equal = |left: &Row, right: &Row| -> (same: bool)
            ensures same <==> *left == *right,
        { left.id == right.id && left.protocol == right.protocol };
        let valid = startup_floor(Some(&expected), &expected, equal);
        let malformed = startup_floor(Some(&other), &expected, equal);
        let missing = startup_floor(None, &expected, |left: &Row, right: &Row| -> bool requires false, { true });
        assert(valid is Accepted && malformed is Malformed && missing is CheckProtectedRows); // checks writer_floor_startup_rule as writer-floor-startup with writer_floor_client::only_an_absent_floor_needs_protected_rows in writer_floor::writer_floors_keep_exact_bson_and_classify_every_observation
    }

    pub fn an_unknown_floor_id_is_not_listed() {
        proof { reveal_strlit("ordinary-work-writer-floor-v1"); reveal_strlit("runtime-migration-writer-floor-v1"); reveal_strlit("runtime-image-origin-writer-floor-v1"); reveal_strlit("managed-machine-origin-writer-floor-v1"); reveal_strlit("other"); }
        let ids = known_floor_ids();
        assert("other"@.len() == 5 && "ordinary-work-writer-floor-v1"@.len() == 29 && "runtime-migration-writer-floor-v1"@.len() == 33 && "runtime-image-origin-writer-floor-v1"@.len() == 36 && "managed-machine-origin-writer-floor-v1"@.len() == 38);
        assert(floor_id_listed(ids, "ordinary-work-writer-floor-v1"@) && floor_id_listed(ids, "managed-machine-origin-writer-floor-v1"@) && !floor_id_listed(ids, "other"@)); // checks writer_floor_ids_rule as writer-floor-ids with writer_floor_client::an_unknown_floor_id_is_not_listed in writer_floor::writer_floors_keep_exact_bson_and_classify_every_observation
    }

    pub fn the_first_protected_row_decides_an_absent_floor() {
        let unread = ProtectedRowsFound { credential_issuance: None, sandboxes: None, workspaces: None };
        let issued = missing_floor(WriterFloor::Ordinary, ProtectedRowsFound { credential_issuance: Some(true), ..unread });
        let sandbox = missing_floor(WriterFloor::Ordinary, ProtectedRowsFound { credential_issuance: Some(false), sandboxes: Some(true), workspaces: None });
        let workspace = missing_floor(WriterFloor::Ordinary, ProtectedRowsFound { credential_issuance: Some(false), sandboxes: Some(false), workspaces: Some(true) });
        let first = missing_floor(WriterFloor::Ordinary, unread);
        let second = missing_floor(WriterFloor::Ordinary, ProtectedRowsFound { credential_issuance: Some(false), ..unread });
        let third = missing_floor(WriterFloor::Ordinary, ProtectedRowsFound { credential_issuance: Some(false), sandboxes: Some(false), workspaces: None });
        let empty = missing_floor(WriterFloor::Ordinary, ProtectedRowsFound { credential_issuance: Some(false), sandboxes: Some(false), workspaces: Some(false) });
        let image = missing_floor(WriterFloor::RuntimeImageOrigin, unread);
        let image_empty = missing_floor(WriterFloor::RuntimeImageOrigin, ProtectedRowsFound { sandboxes: Some(false), ..unread });
        let machine = missing_floor(WriterFloor::ManagedMachineOrigin, ProtectedRowsFound { sandboxes: Some(true), ..unread });
        assert(issued is Refused && sandbox is Refused && workspace is Refused && first == MissingFloor::Read(ProtectedRows::CredentialIssuance) && second == MissingFloor::Read(ProtectedRows::Sandboxes) && third == MissingFloor::Read(ProtectedRows::Workspaces) && empty is NeverActivated && image == MissingFloor::Read(ProtectedRows::Sandboxes) && image_empty is NeverActivated && machine is Refused); // checks writer_floor_missing_rule as writer-floor-missing with writer_floor_client::the_first_protected_row_decides_an_absent_floor in writer_floor::an_absent_floor_reads_its_protected_rows_in_order
    }

    pub fn only_migration_can_skip_the_original_read() {
        let ordinary = retention_reads_before_upsert(WriterFloor::Ordinary);
        let migration = retention_reads_before_upsert(WriterFloor::RuntimeMigration);
        let image = retention_reads_before_upsert(WriterFloor::RuntimeImageOrigin);
        let machine = retention_reads_before_upsert(WriterFloor::ManagedMachineOrigin);
        assert(ordinary && !migration && image && machine); // checks writer_floor_retention_rule as writer-floor-retention with writer_floor_client::only_migration_can_skip_the_original_read in writer_floor::writer_floor_retention_keeps_the_same_session_read_plan
    }

    pub fn a_migration_floor_is_always_written() {
        let ordinary = floor_is_kept(WriterFloor::Ordinary, true);
        let image = floor_is_kept(WriterFloor::RuntimeImageOrigin, true);
        let machine = floor_is_kept(WriterFloor::ManagedMachineOrigin, true);
        let absent = floor_is_kept(WriterFloor::Ordinary, false);
        let migration = floor_is_kept(WriterFloor::RuntimeMigration, true);
        assert(ordinary && image && machine && !absent && !migration); // checks writer_floor_kept_rule with writer_floor_client::a_migration_floor_is_always_written in writer_floor::writer_floor_retention_keeps_the_same_session_read_plan
    }

    /// The same retained floor has one state.
    proof fn a_floor_has_one_state<'a, D, F: Fn(&'a D, &'a D) -> bool>(
        retained: Option<&'a D>, expected: &'a D, equal: F, one: StartupFloor, other: StartupFloor,
    )
        requires
            retained_floor_answers(retained, expected, equal),
            writer_floor_startup_rule(retained, expected, equal, one),
            writer_floor_startup_rule(retained, expected, equal, other),
        ensures
            one == other,
    {
    }
}
