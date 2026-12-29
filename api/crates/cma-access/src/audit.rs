//! Capture historical evidence after checking the exact live capability.

use std::time::SystemTime;

use cma_sandbox_domain::access_audit::ResourceAuthorizationAudit;
use cma_types::{
    resource_access::{
        AccessError, ResourceActor, ResourceCapability, ResourceOwner, ResourceTarget,
    },
    SandboxId,
};

use crate::AccessDecision;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AuditResource<'a> {
    pub sandbox_id: SandboxId,
    pub sandbox_created_at: &'a str,
    pub owner: ResourceOwner,
    pub policy_revision: u64,
}

// formal: blocked — Require the live capability before reading scope and record the exact authority and resource fields. | audit projection | AccessDecision::require checks the capability and authorized_scope proves gating of the FnOnce resource read. SystemTime::now and the RFC 3339 formatter supply the timestamp. build_audit proves the exact fields of the historical record. | audit::authorization_audit_fields_and_refusals
pub fn authorization_audit<'a, E: From<AccessError>>(
    decision: &AccessDecision,
    actor: &ResourceActor,
    target: &ResourceTarget,
    capability: ResourceCapability,
    scope: impl FnOnce() -> Result<AuditResource<'a>, E>,
) -> Result<ResourceAuthorizationAudit, E> {
    let read_scope =
        crate::rules::authorized_scope(decision.require(capability).map_err(E::from), scope)?;
    let scope = read_scope()?;
    Ok(crate::rules::build_audit(
        scope,
        target.clone(),
        actor.clone(),
        capability,
        cma_types::rfc3339_at(SystemTime::now()),
        decision.audit_observations().to_vec(),
    ))
}
