use crate::store::SandboxStoreError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("macros_spec.rs");

/// A new record starts at revision one. An invalid initial revision wins over a duplicate.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures create_record_rule(revision, occupied, result)))]
pub fn check_record_creation(revision: u64, occupied: bool) -> Result<(), SandboxStoreError> {
    if revision != 1 {
        return Err(SandboxStoreError::Conflict);
    }
    if occupied {
        return Err(SandboxStoreError::Duplicate);
    }
    Ok(())
}

/// The existing row must match the expected revision and advance exactly once.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures save_record_rule(current, expected, submitted, result)))]
pub fn check_record_save(
    current: Option<u64>,
    expected: u64,
    submitted: u64,
) -> Result<(), SandboxStoreError> {
    let current = current.ok_or(SandboxStoreError::NotFound)?;
    let next_revision = expected.checked_add(1).ok_or(SandboxStoreError::Conflict)?;
    if current != expected || submitted != next_revision {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}

#[macro_export]
macro_rules! create_record {
    ($state:expr, $collection:ident, $id:expr, $record:expr) => {{
        $crate::store::check_record_creation(
            $record.revision,
            $state.$collection.contains_key(&$id),
        )?;
        $state.$collection.insert($id, $record);
        Ok::<(), $crate::store::SandboxStoreError>(())
    }};
}

#[macro_export]
macro_rules! save_record {
    ($state:expr, $collection:ident, $id:expr, $expected:expr, $record:expr) => {{
        $crate::store::check_record_save(
            $state.$collection.get(&$id).map(|row| row.revision),
            $expected,
            $record.revision,
        )?;
        $state.$collection.insert($id, $record);
        Ok::<(), $crate::store::SandboxStoreError>(())
    }};
}
