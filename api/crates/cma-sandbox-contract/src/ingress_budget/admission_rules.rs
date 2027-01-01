//! Fixed root and attachment admission decisions before any semaphore operation.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("admission_rules_spec.rs");

/// The initial admission route selected before acquiring a process slot.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttachmentAdmission {
    Unconfigured,
    Attached,
    Acquire(usize),
}

// Rule — A root policy needs an unscoped budget with the identical original capacity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ingress_policy_root_rule(class_scoped, attached, bound_bytes, root_bytes, result)))]
pub fn policy_root_admitted(
    class_scoped: bool, attached: bool, bound_bytes: usize, root_bytes: usize,
) -> bool {
    !class_scoped && !attached && bound_bytes == root_bytes
}

// Rule — Missing configuration wins, then reject an attached receiver, otherwise use the original limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_admission_rule(maximum, attached, result)))]
pub fn attachment_admission(maximum: Option<usize>, attached: bool) -> AttachmentAdmission {
    match maximum {
        None => AttachmentAdmission::Unconfigured,
        Some(_) if attached => AttachmentAdmission::Attached,
        Some(maximum) => AttachmentAdmission::Acquire(maximum),
    }
}

// Rule — Advance the original active count exactly once and only within the configured maximum.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_slot_rule(active, maximum, result)))]
pub fn next_attachment_slot(active: usize, maximum: usize) -> Option<usize> {
    let next = active.checked_add(1)?;
    if next <= maximum {
        Some(next)
    } else {
        None
    }
}
