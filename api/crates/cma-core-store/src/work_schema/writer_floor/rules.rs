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

/// `equal` compares two complete rows.
#[cfg_attr(verus_keep_ghost, verus_spec(state =>
    requires forall |left: &'a D, right: &'a D| #[trigger] equal.requires((left, right)),
    ensures writer_floor_startup_rule(retained, expected, equal, state),
))]
pub fn startup_floor<'a, D, F: Fn(&'a D, &'a D) -> bool>(
    retained: Option<&'a D>,
    expected: &'a D,
    equal: F,
) -> StartupFloor {
    match retained {
        Some(retained) => {
            if equal(retained, expected) {
                StartupFloor::Accepted
            } else {
                StartupFloor::Malformed
            }
        }
        None => StartupFloor::CheckProtectedRows,
    }
}

/// Every floor that this version knows. A row of the floor version with another id is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(ids => ensures writer_floor_ids_rule(ids)))]
pub fn known_floor_ids() -> [&'static str; 4] {
    [
        writer_floor_record(WriterFloor::Ordinary).id,
        writer_floor_record(WriterFloor::RuntimeMigration).id,
        writer_floor_record(WriterFloor::RuntimeImageOrigin).id,
        writer_floor_record(WriterFloor::ManagedMachineOrigin).id,
    ]
}

/// The rows that only a writer above an absent floor can have left.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProtectedRows {
    CredentialIssuance,
    Sandboxes,
    Workspaces,
}

/// Which protected rows were found so far. `None` is not read yet.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ProtectedRowsFound {
    pub credential_issuance: Option<bool>,
    pub sandboxes: Option<bool>,
    pub workspaces: Option<bool>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MissingFloor {
    Read(ProtectedRows),
    Refused,
    NeverActivated,
}

/// An absent floor is refused at the first protected row and accepted once all of its reads found none.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures writer_floor_missing_rule(floor, found, next)))]
pub fn missing_floor(floor: WriterFloor, found: ProtectedRowsFound) -> MissingFloor {
    let ordinary = matches!(floor, WriterFloor::Ordinary);
    if ordinary {
        match found.credential_issuance {
            None => return MissingFloor::Read(ProtectedRows::CredentialIssuance),
            Some(true) => return MissingFloor::Refused,
            Some(false) => {}
        }
    }
    match found.sandboxes {
        None => return MissingFloor::Read(ProtectedRows::Sandboxes),
        Some(true) => return MissingFloor::Refused,
        Some(false) => {}
    }
    if ordinary {
        match found.workspaces {
            None => return MissingFloor::Read(ProtectedRows::Workspaces),
            Some(true) => return MissingFloor::Refused,
            Some(false) => {}
        }
    }
    MissingFloor::NeverActivated
}

#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures writer_floor_retention_rule(floor, read)))]
pub fn retention_reads_before_upsert(floor: WriterFloor) -> bool {
    !matches!(floor, WriterFloor::RuntimeMigration)
}

/// Rule — Only a floor that is read first and was found needs no upsert.
#[cfg_attr(verus_keep_ghost, verus_spec(kept => ensures writer_floor_kept_rule(floor, found, kept)))]
pub fn floor_is_kept(floor: WriterFloor, found: bool) -> bool {
    retention_reads_before_upsert(floor) && found
}
