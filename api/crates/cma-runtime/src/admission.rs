//! Admission and identity checks for retained runtime authority.

use crate::decisions::valid_origin_fence;
use crate::enforcement::{exact_bytes, lower_hex};

#[cfg(verus_keep_ghost)]
include!("admission_spec.rs");

/// A named GitHub route is selected by slug. A bare route uses either service identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures github_route_rule(selector@, named, catalog@, service@, result)))]
pub fn github_route_matches(selector: &[u8], named: bool, catalog: &[u8], service: &[u8]) -> bool {
    if named {
        exact_bytes(selector, b"api-github")
    } else {
        exact_bytes(selector, catalog) || exact_bytes(selector, service)
    }
}

/// Scoped ledger identities use a bounded nonempty string without Unicode control characters.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mutation_scope_id_rule(id.spec_bytes(), result)))]
pub fn mutation_scope_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.is_empty() || bytes.len() > 256 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant bytes@ == id.spec_bytes(), 1 <= bytes@.len() <= 256, index <= bytes@.len(),
            forall|i: int| 0 <= i < index ==> !#[trigger] scope_control_at(bytes@, i),
        decreases bytes@.len() - index,
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        // Unicode controls are the ASCII C0 and DEL bytes and UTF-8 C1 pairs.
        if byte <= 31
            || byte == 127
            || (byte == 0xc2 && index + 1 < bytes.len() && matches!(bytes[index + 1], 0x80..=0x9f))
        {
            #[cfg(verus_keep_ghost)]
            proof! { assert(scope_control_at(bytes@, index as int)); }
            return false;
        }
        index += 1;
    }
    true
}

/// Validate the envelope before looking up any ledger receipt or fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mutation_envelope_rule(origin, accepted, operation@, action_length, result)))]
pub fn mutation_envelope(
    origin: u64,
    accepted: u64,
    operation: &[u8],
    action_length: usize,
) -> bool {
    valid_origin_fence(origin, accepted)
        && lower_hex(operation, 64)
        && action_length > 0
        && action_length <= 64
}

/// How an admitted mutation affects its descendants.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Descendants {
    Preserve,
    Invalidate,
    ActivateOnSuccess,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl Descendants {
    /// Stable discriminant stored in mutation receipts.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures descendants_code_rule(self, result)))]
    pub fn value(self) -> i64 {
        match self {
            Self::Preserve => 0,
            Self::Invalidate => 1,
            Self::ActivateOnSuccess => 2,
        }
    }
}

/// Only subtree-changing Workspace mutations check the latest admission.
/// Invalidation also requires the subtree to be closed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_admission_rule(workspace, descendants, result)))]
pub fn workspace_admission(workspace: bool, descendants: Descendants) -> Option<bool> {
    match (workspace, descendants) {
        (true, Descendants::Invalidate) => Some(true),
        (true, Descendants::ActivateOnSuccess) => Some(false),
        _ => None,
    }
}

/// Validate the disk binding against the configured version and identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_binding_rule(disk, expected, generation, restore, result)))]
pub fn home_binding_valid(
    disk: (u8, &[u8], &[u8]),
    expected: (u8, &[u8], &[u8]),
    generation: u64,
    restore: Option<&[u8]>,
) -> bool {
    disk.0 == expected.0
        && exact_bytes(disk.1, expected.1)
        && exact_bytes(disk.2, expected.2)
        && generation != 0
        && match restore {
            Some(digest) => lower_hex(digest, 64),
            None => true,
        }
}

/// Confirm that the persisted record belongs to this runtime and uses its current format.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures install_record_identity_rule(disk, expected, result)))]
pub fn install_record_identity(disk: (u8, &[u8]), expected: (u8, &[u8])) -> bool {
    disk.0 == expected.0 && exact_bytes(disk.1, expected.1)
}

/// The install receipt binds the exact request and accounts for every command.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures install_receipt_identity_rule(disk, expected, result)))]
pub fn install_receipt_identity(
    disk: (&[u8], &[u8], usize),
    expected: (&[u8], &[u8], usize),
) -> bool {
    exact_bytes(disk.0, expected.0) && exact_bytes(disk.1, expected.1) && disk.2 == expected.2
}

/// A zero fence cannot start an admission lookup.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_fence_present_rule(accepted, result)))]
pub fn admission_fence_present(accepted: u64) -> bool {
    accepted != 0
}

/// The scoped fence takes priority over any historical fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_fence_rule(accepted, scoped, historical, result)))]
pub fn admission_fence_refusal(accepted: u64, scoped: u64, historical: Option<u64>) -> Option<u64> {
    if let Some(refusal) = crate::decisions::stale_fence(accepted, scoped) {
        return Some(refusal);
    }
    match historical {
        Some(fence) => crate::decisions::stale_fence(accepted, fence),
        None => None,
    }
}
