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

/// Issuance and Workspaces belong to the ordinary floor, Sandboxes to every floor.
pub open spec fn protected_found(floor: WriterFloor, rows: ProtectedRows, found: ProtectedRowsFound) -> Option<bool> {
    match rows {
        ProtectedRows::Sandboxes => found.sandboxes,
        ProtectedRows::CredentialIssuance => if floor is Ordinary { found.credential_issuance } else { Some(false) },
        ProtectedRows::Workspaces => if floor is Ordinary { found.workspaces } else { Some(false) },
    }
}

pub open spec fn writer_floor_missing_rule(floor: WriterFloor, found: ProtectedRowsFound, next: MissingFloor) -> bool {
    match next {
        MissingFloor::Read(rows) => protected_found(floor, rows, found) is None,
        MissingFloor::Refused => protected_found(floor, ProtectedRows::CredentialIssuance, found) == Some(true)
            || protected_found(floor, ProtectedRows::Sandboxes, found) == Some(true)
            || protected_found(floor, ProtectedRows::Workspaces, found) == Some(true),
        MissingFloor::NeverActivated => {
            &&& protected_found(floor, ProtectedRows::CredentialIssuance, found) == Some(false)
            &&& protected_found(floor, ProtectedRows::Sandboxes, found) == Some(false)
            &&& protected_found(floor, ProtectedRows::Workspaces, found) == Some(false)
        }
    }
}

pub open spec fn writer_floor_retention_rule(floor: WriterFloor, read: bool) -> bool {
    read <==> (floor is Ordinary || floor is RuntimeImageOrigin || floor is ManagedMachineOrigin)
}

}
