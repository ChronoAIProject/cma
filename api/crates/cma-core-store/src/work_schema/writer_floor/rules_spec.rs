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

pub open spec fn writer_floor_startup_rule(observed: Option<bool>, state: StartupFloor) -> bool {
    &&& (state is Accepted <==> observed == Some(true))
    &&& (state is Malformed <==> observed == Some(false))
    &&& (state is CheckProtectedRows <==> observed is None)
}

pub open spec fn writer_floor_retention_rule(floor: WriterFloor, read: bool) -> bool {
    read <==> (floor is Ordinary || floor is RuntimeImageOrigin || floor is ManagedMachineOrigin)
}

}
