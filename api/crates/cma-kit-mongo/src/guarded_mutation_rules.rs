//! Decisions over the BSON observations from guarded lifecycle writes.

use crate::guarded_write_rules::LifecycleFenceRead;
use crate::integer::unsigned_value;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("guarded_mutation_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleUpdateOperator {
    InvalidDocument,
    InvalidOperator,
    ReadFields,
}

// Rule — Validate the update envelope before the operator and inspect fields only for an operator.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures
    lifecycle_update_operator_result(operator@, document, action),
))]
pub fn lifecycle_update_operator(operator: &[u8], document: bool) -> LifecycleUpdateOperator {
    if !document {
        LifecycleUpdateOperator::InvalidDocument
    } else if !operator.is_empty() && operator[0] == b'$' {
        LifecycleUpdateOperator::ReadFields
    } else {
        LifecycleUpdateOperator::InvalidOperator
    }
}

// Rule — A protected field contains its exact path and descendants beginning at a dot.
#[cfg_attr(verus_keep_ghost, verus_spec(contains => ensures
    lifecycle_path_contains_result(parent@, path@, contains),
))]
pub fn lifecycle_path_contains(parent: &[u8], path: &[u8]) -> bool {
    if parent.len() > path.len() || (parent.len() < path.len() && path[parent.len()] != b'.') {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= parent.len() <= path.len(),
            parent.len() < path.len() ==> path@[parent.len() as int] == b'.',
            forall |j: int| 0 <= j < index ==> parent@[j] == path@[j],
        decreases parent.len() - index
    ))]
    while index < parent.len() {
        if parent[index] != path[index] {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Refuse overlap in either direction for a source field or an actual rename destination.
#[cfg_attr(verus_keep_ghost, verus_spec(hit => ensures
    lifecycle_mutation_touches_result(operator, path, destination, protected@, hit),
))]
pub fn lifecycle_mutation_touches(
    operator: &str,
    path: &[u8],
    destination: Option<&[u8]>,
    protected: &[&[u8]],
) -> bool {
    let rename = operator == "$rename";
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= protected.len(), rename == (operator@ == "$rename"@),
            forall |j: int| 0 <= j < index ==>
                !lifecycle_update_hits(operator, path, destination, #[trigger] protected@[j]),
        decreases protected.len() - index
    ))]
    while index < protected.len() {
        let field = protected[index];
        let touches_source =
            lifecycle_path_contains(field, path) || lifecycle_path_contains(path, field);
        let touches_destination = match destination {
            Some(target) if rename => {
                lifecycle_path_contains(field, target) || lifecycle_path_contains(target, field)
            }
            _ => false,
        };
        if touches_source || touches_destination {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(lifecycle_update_hits(operator, path, destination, protected@[index as int]));
            }
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleWriteObservation {
    Matched(u64),
    Fence(LifecycleFenceRead),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleWriteReply {
    Applied,
    ReadFence,
    Stale,
    Superseded,
}

// Rule — A matched write applies immediately. An unmatched write reads its fence before returning.
#[cfg_attr(verus_keep_ghost, verus_spec(reply => ensures
    lifecycle_guarded_reply_result(observation, reply),
))]
pub fn lifecycle_guarded_reply(observation: LifecycleWriteObservation) -> LifecycleWriteReply {
    match observation {
        LifecycleWriteObservation::Matched(0) => LifecycleWriteReply::ReadFence,
        LifecycleWriteObservation::Matched(_) => LifecycleWriteReply::Applied,
        LifecycleWriteObservation::Fence(LifecycleFenceRead::Stale) => LifecycleWriteReply::Stale,
        LifecycleWriteObservation::Fence(_) => LifecycleWriteReply::Superseded,
    }
}

// Rule — Read a preemption fence only on a present row whose status is not a terminal string.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures
    lifecycle_preemption_source_result(status, terminal, read),
))]
pub fn lifecycle_preemption_source(status: Option<Option<&str>>, terminal: [&str; 3]) -> bool {
    match status {
        None => false,
        Some(None) => true,
        Some(Some(status)) => {
            status != terminal[0] && status != terminal[1] && status != terminal[2]
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleLeaseObservation {
    Vacant,
    InvalidEnvelope,
    Document(Option<i64>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleFenceInvalid {
    Envelope,
    Field,
    Negative,
}

// Rule — A vacant lease has no fence. A present lease must contain a nonnegative integer fence.
#[cfg_attr(verus_keep_ghost, verus_spec(fence => ensures
    lifecycle_stored_fence_result(observation, fence),
))]
pub fn lifecycle_stored_fence(
    observation: LifecycleLeaseObservation,
) -> Result<Option<i64>, LifecycleFenceInvalid> {
    match observation {
        LifecycleLeaseObservation::Vacant => Ok(None),
        LifecycleLeaseObservation::InvalidEnvelope => Err(LifecycleFenceInvalid::Envelope),
        LifecycleLeaseObservation::Document(None) => Err(LifecycleFenceInvalid::Field),
        LifecycleLeaseObservation::Document(Some(value)) => {
            if unsigned_value(value).is_some() {
                Ok(Some(value))
            } else {
                Err(LifecycleFenceInvalid::Negative)
            }
        }
    }
}
