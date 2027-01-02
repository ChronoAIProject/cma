//! Select the original authority for releasing a Sandbox's owner slot.

use crate::agent_access_requests::owner_authority::is_control_free;
use cma_sandbox_domain::lease::MajorOpKind;
use cma_types::nonblank;

#[cfg(verus_keep_ghost)]
use vstd::{prelude::*, string::StringSliceAdditionalSpecFns};
#[cfg(verus_keep_ghost)]
include!("retirement_slot_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SlotField<T> {
    Missing,
    Null,
    WrongType,
    Value(T),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SlotOriginSource<T, L> {
    Fresh,
    Stored(T),
    LegacyLease(L),
    LegacyCounter,
    Refused,
}

/// Choose the original source before any of the source-specific field decoding.
#[cfg_attr(verus_keep_ghost, verus_spec(source =>
    ensures retirement_slot_source_result(&released, &retained, acknowledged, &status, &lease, &source),
))]
pub fn retirement_slot_source<T, L, E>(
    released: SlotField<bool>,
    retained: SlotField<T>,
    acknowledged: bool,
    status: Result<&str, E>,
    lease: SlotField<L>,
) -> SlotOriginSource<T, L> {
    match (released, retained) {
        (SlotField::Missing | SlotField::Value(false), SlotField::Missing) => {
            if acknowledged {
                SlotOriginSource::Refused
            } else {
                SlotOriginSource::Fresh
            }
        }
        (SlotField::Value(true), SlotField::Value(origin)) => SlotOriginSource::Stored(origin),
        (SlotField::Value(true), SlotField::Missing) if matches!(status, Ok(label) if label == "failed") => {
            match lease {
                SlotField::Value(lease) => SlotOriginSource::LegacyLease(lease),
                _ => SlotOriginSource::LegacyCounter,
            }
        }
        _ => SlotOriginSource::Refused,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotOperation<'a> {
    Null,
    Text(&'a str),
    Missing,
    WrongType,
}

/// A historical no-lease origin uses the previous positive counter value.
#[cfg_attr(verus_keep_ghost, verus_spec(fence =>
    ensures retirement_slot_previous_result(next, fence),
))]
pub fn retirement_slot_previous(next: u64) -> Option<u64> {
    if next > 1 {
        Some(next - 1)
    } else {
        None
    }
}

/// An earlier failed creator can retain a Provision or Prepared Claim lease.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures retirement_slot_lease_result(kind, allowed)))]
pub fn retirement_slot_lease_allowed(kind: MajorOpKind) -> bool {
    matches!(
        kind,
        MajorOpKind::ProvisionSandbox | MajorOpKind::ClaimPreparedSandbox
    )
}

/// Keep the original text (or explicit null) only when it could name a release.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures retirement_slot_operation_result(operation, allowed)))]
pub fn retirement_slot_operation_allowed(operation: SlotOperation<'_>) -> bool {
    match operation {
        SlotOperation::Null => true,
        SlotOperation::Text(text) => nonblank(text) && is_control_free(text.as_bytes()),
        _ => false,
    }
}

/// Check the original authority before the acknowledgement. Keep its fence read error.
#[cfg_attr(verus_keep_ghost, verus_spec(answer =>
    ensures retirement_slot_ack_result(operation, fence, &ack, &answer),
))]
pub fn retirement_slot_ack<E>(
    operation: SlotOperation<'_>,
    fence: u64,
    ack: SlotField<(SlotOperation<'_>, Result<u64, E>)>,
) -> Result<bool, E> {
    if matches!(operation, SlotOperation::Missing)
        || !retirement_slot_operation_allowed(operation)
        || fence == 0
    {
        return Ok(false);
    }
    match ack {
        SlotField::Missing => Ok(true),
        SlotField::Value((observed, result)) => {
            let same = match (operation, observed) {
                (SlotOperation::Null, SlotOperation::Null) => true,
                (SlotOperation::Text(a), SlotOperation::Text(b)) => a == b,
                _ => false,
            };
            if !same {
                Ok(false)
            } else {
                match result {
                    Err(error) => Err(error),
                    Ok(original) => Ok(original == fence),
                }
            }
        }
        _ => Ok(false),
    }
}
