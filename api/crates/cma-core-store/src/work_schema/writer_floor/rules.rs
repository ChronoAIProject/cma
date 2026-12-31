//! Exact identity and effect choices for persistent work writer floors.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WriterFloor {
    Ordinary,
    RuntimeMigration,
    RuntimeImageOrigin,
    ManagedMachineOrigin,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FloorRecord {
    pub id: &'static str,
    pub version: i64,
    pub protocol: &'static str,
    pub generation: Option<i64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StartupFloor {
    Accepted,
    Malformed,
    CheckProtectedRows,
}

#[cfg_attr(verus_keep_ghost, verus_spec(record => ensures writer_floor_record_rule(floor, record)))]
pub fn writer_floor_record(floor: WriterFloor) -> FloorRecord {
    let (id, protocol, generation) = match floor {
        WriterFloor::Ordinary => (
            "ordinary-work-writer-floor-v1",
            "ordinary-work-renewed-v1",
            None,
        ),
        WriterFloor::RuntimeMigration => (
            "runtime-migration-writer-floor-v1",
            "custom-runtime-authority-v1",
            Some(-2),
        ),
        WriterFloor::RuntimeImageOrigin => (
            "runtime-image-origin-writer-floor-v1",
            "runtime-image-origin-v1",
            Some(-3),
        ),
        WriterFloor::ManagedMachineOrigin => (
            "managed-machine-origin-writer-floor-v1",
            "managed-machine-origin-v1",
            Some(-4),
        ),
    };
    FloorRecord {
        id,
        version: 3,
        protocol,
        generation,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(state => ensures writer_floor_startup_rule(observed, state)))]
pub fn startup_floor(observed: Option<bool>) -> StartupFloor {
    match observed {
        Some(true) => StartupFloor::Accepted,
        Some(false) => StartupFloor::Malformed,
        None => StartupFloor::CheckProtectedRows,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures writer_floor_retention_rule(floor, read)))]
pub fn retention_reads_before_upsert(floor: WriterFloor) -> bool {
    !matches!(floor, WriterFloor::RuntimeMigration)
}
