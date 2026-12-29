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

pub struct AuditResource<'a> {
    pub sandbox_id: SandboxId,
    pub sandbox_created_at: &'a str,
    pub owner: ResourceOwner,
    pub policy_revision: u64,
}

// formal: blocked — Require the live capability before reading scope and record the exact authority and resource fields. | audit projection | AccessDecision::require checks the capability using the proved refusal rule. FnOnce supplies the resource and SystemTime::now supplies the clock. The exact field projection is open. | audit::authorization_audit_fields_and_refusals
pub fn authorization_audit<'a, E: From<AccessError>>(
    decision: &AccessDecision,
    actor: &ResourceActor,
    target: &ResourceTarget,
    capability: ResourceCapability,
    scope: impl FnOnce() -> Result<AuditResource<'a>, E>,
) -> Result<ResourceAuthorizationAudit, E> {
    decision.require(capability)?;
    let scope = scope()?;
    Ok(ResourceAuthorizationAudit {
        target: target.clone(),
        sandbox_id: scope.sandbox_id,
        sandbox_created_at: scope.sandbox_created_at.to_owned(),
        owner: scope.owner,
        actor: actor.clone(),
        policy_revision: scope.policy_revision,
        capability,
        captured_at: cma_types::rfc3339_at(SystemTime::now()),
        observations: decision.audit_observations().to_vec(),
    })
}
