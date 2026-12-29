use crate::NATIVE_POOL_API_VERSION;

pub(crate) mod aborted_descendants;
pub(crate) mod claim_receipt;
pub(crate) mod cleanup_watch;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("native_ownership_spec.rs");

/// Provider fields used to verify a live pool or template before retirement.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ObservedRetirementDefinition<'a> {
    pub namespace: Option<&'a str>,
    pub deployment: Option<&'a str>,
    pub uid: Option<&'a str>,
    pub kind: Option<&'a str>,
    pub config_digest: Option<&'a str>,
}

/// Retained authority for retiring a pool or template.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetirementDefinition<'a> {
    pub namespace: &'a str,
    pub deployment: &'a str,
    pub uid: Option<&'a str>,
    pub kind: &'a str,
    pub config_digest: &'a str,
}

/// Ordered reasons a live definition cannot be retired.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RetirementDefinitionRefusal {
    ForeignDeployment,
    BindingUidMismatch,
    ChangedDefinition,
}

// Rule — Require the exact deployment, retained UID when recorded, and definition kind and digest in that order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_definition_rule(&observed, &retained, result)))]
pub fn verify_retirement_definition(
    observed: ObservedRetirementDefinition<'_>,
    retained: RetirementDefinition<'_>,
) -> Result<(), RetirementDefinitionRefusal> {
    if observed.namespace != Some(retained.namespace)
        || observed.deployment != Some(retained.deployment)
    {
        return Err(RetirementDefinitionRefusal::ForeignDeployment);
    }
    if let Some(uid) = retained.uid {
        if observed.uid != Some(uid) {
            return Err(RetirementDefinitionRefusal::BindingUidMismatch);
        }
    }
    if observed.kind != Some(retained.kind)
        || observed.config_digest != Some(retained.config_digest)
    {
        return Err(RetirementDefinitionRefusal::ChangedDefinition);
    }
    Ok(())
}

// Rule — An aborted Claim is eligible to establish its UID only if its namespace, deployment and claim key agree.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == aborted_claim_matches_rule(namespace, deployment, claim_key, expected_namespace, expected_deployment, expected_claim_key)))]
pub fn aborted_claim_matches(
    namespace: Option<&str>,
    deployment: Option<&str>,
    claim_key: Option<&str>,
    expected_namespace: &str,
    expected_deployment: &str,
    expected_claim_key: &str,
) -> bool {
    namespace == Some(expected_namespace)
        && deployment == Some(expected_deployment)
        && claim_key == Some(expected_claim_key)
}

// Rule — A native Claim controller conflicts only when it carries a nonempty UID different from the retained Claim UID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == different_claim_controller_rule(version, kind, controller, observed_uid, claim_uid)))]
pub fn different_claim_controller(
    version: &str,
    kind: &str,
    controller: Option<bool>,
    observed_uid: &str,
    claim_uid: &str,
) -> bool {
    version == NATIVE_POOL_API_VERSION
        && kind == "SandboxClaim"
        && controller == Some(true)
        && !observed_uid.is_empty()
        && observed_uid != claim_uid
}
