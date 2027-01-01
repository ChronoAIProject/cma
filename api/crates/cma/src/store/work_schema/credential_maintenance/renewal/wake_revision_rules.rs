#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("wake_revision_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WakeRevisionField {
    Missing,
    Signed(i64),
    WrongType,
}

/// Read the initial zero for an absent fence. Only a nonnegative persisted Int64 is usable.
#[cfg_attr(verus_keep_ghost, verus_spec(revision =>
    ensures stored_wake_revision_rule(field, revision)
))]
pub fn stored_wake_revision(field: WakeRevisionField) -> Option<i64> {
    match field {
        WakeRevisionField::Missing => Some(0),
        WakeRevisionField::Signed(value) if value >= 0 => Some(value),
        WakeRevisionField::Signed(_) | WakeRevisionField::WrongType => None,
    }
}
