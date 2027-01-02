//! Pure choices used by the guarded lifecycle MongoDB adapter.

use crate::guarded_write_rules::lifecycle_preemption;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
use vstd::string::StringSliceAdditionalSpecFns;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — A retired, deleted, or removed row is terminal.
#[cfg_attr(verus_keep_ghost, verus_spec(retired => ensures retired_status_rule(status, retired)))]
pub fn retired_status(status: &str) -> bool {
    status == "retired" || status == "deleted" || status == "removed"
}

/// The fence field inside a stored BSON lease document.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FenceCell {
    Missing,
    Null,
    Int32(i32),
    Int64(i64),
    Other,
}

/// The BSON value at the operation lease field of a stored lifecycle row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LeaseCell {
    Missing,
    Null,
    Record(FenceCell),
    Other,
}

/// The operation lease as the lifecycle row has it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StoredLease {
    /// Missing or null.
    Absent,
    Fence(i64),
    /// A lease without an integer fence.
    Unfenced,
    /// Not a document.
    Other,
}

// Rule — Normalize the exact BSON envelope and integer width before reading or advancing its fence.
#[cfg_attr(verus_keep_ghost, verus_spec(stored => ensures retirement_stored_lease_rule(field, stored)))]
pub fn lease_of(field: LeaseCell) -> StoredLease {
    match field {
        LeaseCell::Missing | LeaseCell::Null => StoredLease::Absent,
        LeaseCell::Record(FenceCell::Int32(value)) => StoredLease::Fence(value as i64),
        LeaseCell::Record(FenceCell::Int64(value)) => StoredLease::Fence(value),
        LeaseCell::Record(FenceCell::Missing | FenceCell::Null | FenceCell::Other) => {
            StoredLease::Unfenced
        }
        LeaseCell::Other => StoredLease::Other,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FenceRefusal {
    InvalidFence,
    InvalidLease,
    Exhausted,
}

/// The fence that the row must still have and the one that the retirement takes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RetirementFence {
    pub current: Option<i64>,
    pub next: i64,
}

// Rule — A retirement takes the fence after the stored one. A row without a lease starts at one.
#[cfg_attr(verus_keep_ghost, verus_spec(fence => ensures retirement_fence_rule(stored, fence)))]
pub fn retirement_fence(stored: StoredLease) -> Result<RetirementFence, FenceRefusal> {
    let current = readable_fence(stored)?;
    match lifecycle_preemption(current, false) {
        Some(plan) => Ok(RetirementFence {
            current: plan.current,
            next: plan.next,
        }),
        None => Err(FenceRefusal::Exhausted),
    }
}

/// The write requires the previous fence on a nonterminal row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RetirementCondition {
    pub fence: (&'static str, Option<i64>),
    /// The row must have none of these statuses.
    pub closed: (&'static str, [&'static str; 3]),
}

// Rule — The write needs the fence that was read and a row that is not retired already.
#[cfg_attr(verus_keep_ghost, verus_spec(condition => ensures retirement_condition_rule(current, condition)))]
pub fn retirement_condition(current: Option<i64>) -> RetirementCondition {
    RetirementCondition {
        fence: ("op_lease.op_fence", current),
        closed: ("status", ["retired", "deleted", "removed"]),
    }
}

/// Rule — Confirm a driver update exactly when the driver reports a row match.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures update_matched_rule(matched, confirmed)))]
pub fn update_matched(matched: u64) -> bool {
    matched != 0
}

/// An existing nonnegative fence is readable even when the next fence would overflow.
#[cfg_attr(verus_keep_ghost, verus_spec(value => ensures readable_fence_rule(stored, value)))]
pub fn readable_fence(stored: StoredLease) -> Result<Option<i64>, FenceRefusal> {
    match stored {
        StoredLease::Absent => Ok(None),
        StoredLease::Fence(fence) if fence >= 0 => Ok(Some(fence)),
        StoredLease::Fence(_) | StoredLease::Unfenced => Err(FenceRefusal::InvalidFence),
        StoredLease::Other => Err(FenceRefusal::InvalidLease),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FenceCheck {
    Current,
    Superseded,
    StaleFence,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UnmatchedWrite {
    Superseded,
    StaleFence,
}

/// An unmatched atomic update reports stale custody only on a stale-fence read.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures unmatched_write_rule(readback, outcome)))]
pub fn unmatched_write(readback: FenceCheck) -> UnmatchedWrite {
    match readback {
        FenceCheck::StaleFence => UnmatchedWrite::StaleFence,
        FenceCheck::Current | FenceCheck::Superseded => UnmatchedWrite::Superseded,
    }
}

/// Preemption reads the lease only for a present row outside the terminal statuses.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures preemption_row_rule(row, selected)))]
pub fn preemption_row<T, E>(row: Option<(T, Result<&str, E>)>) -> Option<T> {
    match row {
        Some((_, Ok(status))) if retired_status(status) => None,
        Some((row, _)) => Some(row),
        None => None,
    }
}

/// A path and its ancestor share the first complete dotted segments.
#[cfg_attr(verus_keep_ghost, verus_spec(inside => ensures descendant_path_rule(path, parent, inside)))]
pub fn descendant_path(path: &[u8], parent: &[u8]) -> bool {
    if path.len() <= parent.len() || path[parent.len()] != b'.' {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant parent.len() < path.len(), path@[parent.len() as int] == b'.', index <= parent.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] parent@[i] == path@[i],
        decreases parent.len() - index,
    ))]
    while index < parent.len() {
        if path[index] != parent[index] {
            return false;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(parent@ =~= path@.take(parent.len() as int)); }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(overlap => ensures protected_path_rule(path, protected, overlap)))]
pub fn protected_path(path: &str, protected: &str) -> bool {
    path == protected
        || descendant_path(path.as_bytes(), protected.as_bytes())
        || descendant_path(protected.as_bytes(), path.as_bytes())
}

/// The original validation refusal for one update operator or field.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MutationRefusal {
    DocumentRequired,
    OperatorRequired,
    ProtectedField,
}

/// Preserve the driver payload while rejecting a scalar update before validating the operator.
#[cfg_attr(verus_keep_ghost, verus_spec(fields => ensures update_fields_rule(operator, document, fields)))]
pub fn update_fields<T>(operator: &str, document: Option<T>) -> Result<T, MutationRefusal> {
    let prefix = operator.as_bytes();
    match document {
        None => Err(MutationRefusal::DocumentRequired),
        Some(fields) if prefix.len() > 0 && prefix[0] == b'$' => Ok(fields),
        Some(_) => Err(MutationRefusal::OperatorRequired),
    }
}

/// A rename protects its destination as well as its source. Other update payloads are opaque.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures mutation_path_rule(operator, source, string_value, protected, accepted),
))]
pub fn mutation_path(
    operator: &str,
    source: &str,
    string_value: Option<&str>,
    protected: &str,
) -> Result<(), MutationRefusal> {
    if protected_path(source, protected) {
        return Err(MutationRefusal::ProtectedField);
    }
    if operator == "$rename" {
        if let Some(destination) = string_value {
            if protected_path(destination, protected) {
                return Err(MutationRefusal::ProtectedField);
            }
        }
    }
    Ok(())
}

/// Include the caller's original predicate exactly when it has a field.
#[cfg_attr(verus_keep_ghost, verus_spec(additional =>
    ensures additional_lifecycle_predicate_rule(predicate, empty, additional),
))]
pub fn additional_lifecycle_predicate<T>(predicate: T, empty: bool) -> Option<T> {
    if empty {
        None
    } else {
        Some(predicate)
    }
}

/// The exact diagnostic associated with the original BSON lease refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(message => ensures fence_diagnostic_rule(stored, refusal, message)))]
pub fn fence_diagnostic(stored: StoredLease, refusal: FenceRefusal) -> &'static str {
    match (refusal, stored) {
        (FenceRefusal::InvalidFence, StoredLease::Fence(_)) => "op_fence must not be negative",
        (FenceRefusal::InvalidFence, _) => "invalid stored op_fence",
        (FenceRefusal::InvalidLease, _) => "invalid stored op_lease",
        (FenceRefusal::Exhausted, _) => "op_fence exceeds the BSON integer range",
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(message => ensures mutation_diagnostic_rule(refusal, message)))]
pub fn mutation_diagnostic(refusal: MutationRefusal) -> &'static str {
    match refusal {
        MutationRefusal::DocumentRequired => "expected an update document",
        MutationRefusal::OperatorRequired => "expected an update operator",
        MutationRefusal::ProtectedField => "guarded mutation touches a protected lifecycle field",
    }
}
