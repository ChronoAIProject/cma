verus! {

pub open spec fn writer_floor_record_rule(floor: WriterFloor, record: FloorRecord) -> bool {
    &&& record.version == 3
    &&& (floor is Ordinary ==> (
        record.id@ == "ordinary-work-writer-floor-v1"@
        && record.protocol@ == "ordinary-work-renewed-v1"@
        && record.generation is None
    ))
    &&& (floor is RuntimeMigration ==> (
        record.id@ == "runtime-migration-writer-floor-v1"@
        && record.protocol@ == "custom-runtime-authority-v1"@
        && record.generation == Some(-2i64)
    ))
    &&& (floor is RuntimeImageOrigin ==> (
        record.id@ == "runtime-image-origin-writer-floor-v1"@
        && record.protocol@ == "runtime-image-origin-v1"@
        && record.generation == Some(-3i64)
    ))
    &&& (floor is ManagedMachineOrigin ==> (
        record.id@ == "managed-machine-origin-writer-floor-v1"@
        && record.protocol@ == "managed-machine-origin-v1"@
        && record.generation == Some(-4i64)
    ))
}

/// Only a retained floor is compared. The comparison then has one answer.
#[verifier::prophetic]
pub open spec fn retained_floor_answers<'a, D, F: Fn(&'a D, &'a D) -> bool>(
    retained: Option<&'a D>, expected: &'a D, equal: F,
) -> bool {
    retained matches Some(row) ==> crate::rules::answers_one_result_for(equal, row, expected)
}

#[verifier::prophetic]
pub open spec fn writer_floor_startup_rule<'a, D, F: Fn(&'a D, &'a D) -> bool>(
    retained: Option<&'a D>, expected: &'a D, equal: F, state: StartupFloor,
) -> bool {
    match retained {
        None => state is CheckProtectedRows,
        Some(retained) => (equal.ensures((retained, expected), true) && state is Accepted)
            || (equal.ensures((retained, expected), false) && state is Malformed),
    }
}

pub open spec fn floor_id_listed(ids: [&'static str; 4], id: Seq<char>) -> bool {
    id == ids@[0]@ || id == ids@[1]@ || id == ids@[2]@ || id == ids@[3]@
}

pub open spec fn writer_floor_ids_rule(ids: [&'static str; 4]) -> bool {
    forall |id: Seq<char>| #[trigger] floor_id_listed(ids, id) <==> (
        id == "managed-machine-origin-writer-floor-v1"@
        || id == "runtime-image-origin-writer-floor-v1"@
        || id == "runtime-migration-writer-floor-v1"@
        || id == "ordinary-work-writer-floor-v1"@
    )
}

/// An unread row is read next. A present one refuses without another read.
pub open spec fn protected_answer(rows: ProtectedRows, present: Option<bool>) -> MissingFloor {
    match present {
        None => MissingFloor::Read(rows),
        Some(_) => MissingFloor::Refused,
    }
}

/// The ordinary floor reads issuance, Sandboxes and Workspaces in this order, every other floor only Sandboxes.
/// The first row that is not known to be absent gives the answer, whatever is known of the later ones.
pub open spec fn writer_floor_missing_rule(floor: WriterFloor, found: ProtectedRowsFound, next: MissingFloor) -> bool {
    if floor is Ordinary && found.credential_issuance != Some(false) {
        next == protected_answer(ProtectedRows::CredentialIssuance, found.credential_issuance)
    } else if found.sandboxes != Some(false) {
        next == protected_answer(ProtectedRows::Sandboxes, found.sandboxes)
    } else if floor is Ordinary && found.workspaces != Some(false) {
        next == protected_answer(ProtectedRows::Workspaces, found.workspaces)
    } else {
        next is NeverActivated
    }
}

pub open spec fn writer_floor_retention_rule(floor: WriterFloor, read: bool) -> bool {
    read <==> (floor is Ordinary || floor is RuntimeImageOrigin || floor is ManagedMachineOrigin)
}

pub open spec fn writer_floor_kept_rule(floor: WriterFloor, found: bool, kept: bool) -> bool {
    kept <==> found && !(floor is RuntimeMigration)
}

}
