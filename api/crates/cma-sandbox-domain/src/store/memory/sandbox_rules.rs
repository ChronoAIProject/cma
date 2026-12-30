use crate::status::SandboxStatus;
use crate::store::SandboxStoreError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sandbox_rules_spec.rs");

/// Ordinary creation cannot confer retained runtime, service, or replay authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures direct_sandbox_admission_rule(custom_runtime, migration, service_grants, service_scope, origin_bound, result)))]
pub fn check_direct_sandbox_admission(
    custom_runtime: bool,
    migration: bool,
    service_grants: bool,
    service_scope: bool,
    origin_bound: bool,
) -> Result<(), SandboxStoreError> {
    if custom_runtime || migration {
        return Err(SandboxStoreError::InvalidTransaction(
            "custom runtime authority requires retained migration admission",
        ));
    }
    if service_grants || service_scope {
        return Err(SandboxStoreError::InvalidTransaction(
            "service access requires an existing sandbox and an atomic grant",
        ));
    }
    if origin_bound {
        return Err(SandboxStoreError::InvalidTransaction(
            "origin-bound sandboxes require atomic admission",
        ));
    }
    Ok(())
}

/// Only a Sandbox without a recorded retirement still reserves its owner's name.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_name_reserved_rule(stored_owner, stored_name, owner, name, retired, result)))]
pub fn sandbox_name_reserved(
    stored_owner: &str,
    stored_name: &str,
    owner: &str,
    name: &str,
    retired: bool,
) -> bool {
    stored_owner == owner && stored_name == name && !retired
}

/// Check the key only for records eligible for global maintenance discovery.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures maintenance_candidate_rule(status, stored, identity, result)))]
pub fn maintenance_candidate(
    status: SandboxStatus,
    stored: &str,
    identity: &str,
) -> Result<bool, &'static str> {
    if !matches!(status, SandboxStatus::Active | SandboxStatus::Paused) {
        return Ok(false);
    }
    if stored != identity {
        return Err("stored Sandbox key disagrees with its identity");
    }
    Ok(true)
}
