//! Decisions on retained Home authority after the provider validates its request.

use crate::SandboxModelError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_custody_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct NativeClaimState {
    pub cleaned: bool,
    pub cleanup_started: bool,
}

/// The allocation must belong to the original Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_sandbox_rule(stored, requested, result)))]
pub fn validate_home_sandbox(stored: &str, requested: &str) -> Result<(), SandboxModelError> {
    if stored == requested {
        Ok(())
    } else {
        Err(SandboxModelError::InvalidValue { field: "sandbox.home" })
    }
}

/// Released native storage must be cleaned. A retained receipt must use the assigned storage.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures native_home_storage_rule(released, cleaned, assigned, storage, result)
))]
pub fn validate_native_home_storage(
    released: bool,
    cleaned: bool,
    assigned: Option<&[u8]>,
    storage: Option<&[u8]>,
) -> Result<(), SandboxModelError> {
    if released && !cleaned
        || matches!(storage, Some(storage) if !home_storage_reference_matches(assigned, storage))
    {
        Err(SandboxModelError::InvalidValue { field: "sandbox.home" })
    } else {
        Ok(())
    }
}

/// Return the original request and receipt together while the Home is retained.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_home_attachment_rule(released, request, receipt, result)))]
pub fn retained_home_attachment<'a, Request, Receipt>(
    released: bool,
    request: &'a Request,
    receipt: Option<&'a Receipt>,
) -> Option<(&'a Request, &'a Receipt)> {
    if released {
        return None;
    }
    let receipt = receipt?;
    Some((request, receipt))
}

/// A released Home or a native pool in cleanup cannot advertise a current Claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_claim_visible_rule(released, pool, result)))]
pub fn native_claim_visible(released: bool, pool: Option<NativeClaimState>) -> bool {
    if released {
        return false;
    }
    match pool {
        None => true,
        Some(pool) => !pool.cleaned && !pool.cleanup_started,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct NativeClaimIdentity<'a> {
    pub name: &'a str,
    pub uid: &'a str,
    pub sandbox_name: Option<&'a str>,
}

/// The retained Claim must have nonempty identity and version fields, including any assignment.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_claim_complete_rule(name, uid, version, sandbox, result)))]
pub fn native_claim_identity_complete(
    name: &str,
    uid: &str,
    version: &str,
    sandbox: Option<&str>,
) -> bool {
    !name.is_empty() && !uid.is_empty() && !version.is_empty()
        && match sandbox {
            Some(sandbox) => !sandbox.is_empty(),
            None => true,
        }
}

/// A native Home marked cleaned must retain the cleanup record.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_cleanup_recorded_rule(cleaned, cleanup, result)))]
pub fn native_cleanup_recorded<T>(cleaned: bool, cleanup: Option<&T>) -> bool {
    !cleaned || cleanup.is_some()
}

/// A recorded Claim keeps its name and UID. A recorded Sandbox may not change.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_claim_matches_rule(recorded, observed, result)))]
pub fn cleanup_claim_matches(
    recorded: Option<NativeClaimIdentity<'_>>,
    observed: Option<NativeClaimIdentity<'_>>,
) -> bool {
    let Some(recorded) = recorded else {
        return true;
    };
    let Some(observed) = observed else {
        return false;
    };
    if recorded.name != observed.name || recorded.uid != observed.uid {
        return false;
    }
    match (recorded.sandbox_name, observed.sandbox_name) {
        (None, _) => true,
        (Some(expected), Some(actual)) => expected == actual,
        _ => false,
    }
}

/// Match the persisted storage reference to the exact assigned native Sandbox name.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_storage_reference_rule(assigned, storage, result)))]
pub fn home_storage_reference_matches(assigned: Option<&[u8]>, storage: &[u8]) -> bool {
    let Some(name) = assigned else {
        return false;
    };
    if storage.len() < 5 || storage.len() - 5 != name.len() {
        return false;
    }
    if storage[0] != b'h'
        || storage[1] != b'o'
        || storage[2] != b'm'
        || storage[3] != b'e'
        || storage[4] != b'-'
    {
        return false;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            assigned == Some(name),
            storage.len() == name.len() + 5,
            storage@[0] == b'h',
            storage@[1] == b'o',
            storage@[2] == b'm',
            storage@[3] == b'e',
            storage@[4] == b'-',
            forall |i: int| 0 <= i < index ==> #[trigger] name@[i] == storage@[i + 5],
    ))]
    for index in 0..name.len() {
        if name[index] != storage[index + 5] {
            return false;
        }
    }
    true
}
