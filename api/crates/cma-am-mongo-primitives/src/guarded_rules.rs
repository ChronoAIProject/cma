use super::{FenceCheck, PreemptionOutcome, RuntimeGenerationField, TransitionOutcome};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("guarded_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct GuardedLifecycleRead<'a> {
    pub id: &'a str,
    pub projection: [(&'static str, i32); 3],
    pub comment: &'static str,
}

/// Rule — Read only the requested record's lease and status using the existing command comment.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guarded_lifecycle_read_rule(id, result)))]
pub fn guarded_lifecycle_read(id: &str) -> GuardedLifecycleRead<'_> {
    GuardedLifecycleRead {
        id,
        projection: [("_id", 0), ("op_lease", 1), ("status", 1)],
        comment: "lifecycle.read_fence",
    }
}

/// A BSON path includes the field itself and descendants separated by a dot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guarded_path_contains_rule(parent@, path@, result)))]
pub fn guarded_path_contains(parent: &[u8], path: &[u8]) -> bool {
    if path.len() < parent.len() {
        return false;
    }
    if path.len() > parent.len() && path[parent.len()] != b'.' {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= parent.len(),
            parent.len() <= path.len(),
            parent.len() < path.len() ==> path@[parent.len() as int] == 46u8,
            forall |i: int| 0 <= i < index ==> #[trigger] parent@[i] == #[trigger] path@[i],
        decreases parent.len() - index,
    ))]
    while index < parent.len() {
        if parent[index] != path[index] {
            return false;
        }
        index += 1;
    }
    true
}

/// Protect both a field's contents and any enclosing object replacement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guarded_path_overlap_rule(path@, protected@, result)))]
pub fn guarded_path_overlap(path: &[u8], protected: &[u8]) -> bool {
    guarded_path_contains(path, protected) || guarded_path_contains(protected, path)
}

/// Only a present stored fence can match or supersede the expected fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guarded_fence_read_rule(stored, expected, result)))]
pub fn guarded_fence_read(stored: Option<i64>, expected: Option<i64>) -> FenceCheck {
    match stored {
        Some(current) if Some(current) != expected => FenceCheck::StaleFence,
        Some(_) => FenceCheck::Current,
        None => FenceCheck::Superseded,
    }
}

/// A missing lease starts at fence one. Every existing fence advances once.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guarded_next_fence_rule(current, result)))]
pub fn guarded_next_fence(current: Option<i64>) -> Option<i64> {
    let current = current.unwrap_or(0);
    current.checked_add(1)
}

/// Only a stale fence changes a zero-match transition into a stale result.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guarded_transition_miss_rule(fence, result)))]
pub fn guarded_transition_miss(fence: FenceCheck) -> TransitionOutcome {
    match fence {
        FenceCheck::StaleFence => TransitionOutcome::StaleFence,
        FenceCheck::Current | FenceCheck::Superseded => TransitionOutcome::Superseded,
    }
}

/// Only the persisted closed states permit a terminal metadata write.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guarded_terminal_rule(status, result)))]
pub fn guarded_terminal(status: &str) -> bool {
    let [retired, deleted, removed] = guarded_terminal_statuses();
    status == retired || status == deleted || status == removed
}

/// Each generation is read at the field written by its owning lifecycle.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guarded_generation_path_rule(field, result)))]
pub fn guarded_generation_path(field: RuntimeGenerationField) -> &'static str {
    match field {
        RuntimeGenerationField::AgentConversation => "record.conversation.runtime_generation",
        RuntimeGenerationField::SandboxProvision => "record.runtime.provision_generation",
    }
}

/// Statuses for which no fresh lifecycle claim or metadata write can start.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guarded_terminal_statuses_rule(result)))]
pub fn guarded_terminal_statuses() -> [&'static str; 3] {
    ["retired", "deleted", "removed"]
}

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum GuardedUpdateOperator {
    InvalidDocument,
    InvalidOperator,
    Rename,
    Update,
}

/// Refuse non-document values before checking the leading dollar sign.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guarded_update_operator_rule(operator@, has_document, result)))]
pub fn guarded_update_operator(operator: &[u8], has_document: bool) -> GuardedUpdateOperator {
    if !has_document {
        return GuardedUpdateOperator::InvalidDocument;
    }
    if operator.is_empty() || operator[0] != b'$' {
        return GuardedUpdateOperator::InvalidOperator;
    }
    if operator.len() == 7
        && operator[1] == b'r'
        && operator[2] == b'e'
        && operator[3] == b'n'
        && operator[4] == b'a'
        && operator[5] == b'm'
        && operator[6] == b'e'
    {
        return GuardedUpdateOperator::Rename;
    }
    GuardedUpdateOperator::Update
}

/// A matched write can publish its result without a second fence read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guarded_write_matched_rule(matches, result)))]
pub fn guarded_write_matched(matches: u64) -> bool {
    matches > 0
}

/// A side write reports zero matches as superseded without a fence reread.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guarded_side_write_outcome_rule(matches, result)))]
pub fn guarded_side_write_outcome(matches: u64) -> TransitionOutcome {
    if guarded_write_matched(matches) {
        TransitionOutcome::Applied
    } else {
        TransitionOutcome::Superseded
    }
}

/// A failed preemption CAS is stale only when the original fence changed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guarded_preemption_miss_rule(fence, result)))]
pub fn guarded_preemption_miss(fence: FenceCheck) -> PreemptionOutcome {
    match guarded_transition_miss(fence) {
        TransitionOutcome::StaleFence => PreemptionOutcome::StaleFence,
        TransitionOutcome::Applied | TransitionOutcome::Superseded => PreemptionOutcome::Superseded,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum GuardedLeaseFilter {
    Vacant,
    Exact(i64),
}

/// Admission under a previously read fence requires that integer. Initial
/// admission requires an absent or null predecessor lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guarded_lease_filter_rule(expected, result)))]
pub fn guarded_lease_filter(expected: Option<i64>) -> GuardedLeaseFilter {
    match expected {
        Some(fence) => GuardedLeaseFilter::Exact(fence),
        None => GuardedLeaseFilter::Vacant,
    }
}

/// An empty BSON predicate contributes no clause. Preserve every other clause.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guarded_additional_predicate_rule(predicate, empty, result)))]
pub fn guarded_additional_predicate<T>(predicate: T, empty: bool) -> Option<T> {
    if empty {
        None
    } else {
        Some(predicate)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ObservedLease<T> {
    Vacant,
    Envelope(T),
    Malformed,
}

/// A present lease must be a document and its contents go to the fence decoder.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guarded_lease_record_rule(observed, result)))]
pub fn guarded_lease_record<T>(observed: ObservedLease<T>) -> Result<Option<T>, &'static str> {
    match observed {
        ObservedLease::Vacant => Ok(None),
        ObservedLease::Envelope(lease) => Ok(Some(lease)),
        ObservedLease::Malformed => Err("invalid stored op_lease"),
    }
}

/// Only a nonnegative BSON integer is a valid stored fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guarded_lease_integer_rule(observed, result)))]
pub fn guarded_lease_integer(observed: Option<i64>) -> Result<i64, &'static str> {
    match observed {
        Some(fence) if fence >= 0 => Ok(fence),
        Some(_) => Err("op_fence must not be negative"),
        None => Err("invalid stored op_fence"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct GuardedPreemptionWrite {
    pub next_fence: i64,
    pub create_set: bool,
}

/// Install the advanced fence, creating a set operator only when absent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guarded_preemption_write_rule(current, has_set, result)))]
pub fn guarded_preemption_write(
    current: Option<i64>,
    has_set: bool,
) -> Option<GuardedPreemptionWrite> {
    let next_fence = guarded_next_fence(current)?;
    Some(GuardedPreemptionWrite {
        next_fence,
        create_set: !has_set,
    })
}

/// Protect the source of every update and the destination of a rename.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guarded_update_touches_rule(operator, path@, destination, protected@, result)))]
pub fn guarded_update_touches(
    operator: GuardedUpdateOperator,
    path: &[u8],
    destination: Option<&[u8]>,
    protected: &[u8],
) -> bool {
    if guarded_path_overlap(path, protected) {
        return true;
    }
    match (operator, destination) {
        (GuardedUpdateOperator::Rename, Some(destination)) => {
            guarded_path_overlap(destination, protected)
        }
        _ => false,
    }
}

/// Preserve the observed record only while it is eligible for preemption.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guarded_preemption_read_rule(observed, result)))]
pub fn guarded_preemption_read<T>(observed: Option<(T, Option<&str>)>) -> Option<T> {
    match observed {
        Some((_, Some(status))) if guarded_terminal(status) => None,
        Some((record, _)) => Some(record),
        None => None,
    }
}
