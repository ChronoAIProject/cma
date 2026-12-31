//! Require exact immutable evidence for an Agent discovered from a Launch.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("admitted_agent_readback_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AdmissionKeyIdentity<'a> {
    pub id: &'a str,
    pub owner: &'a str,
    pub key: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StoredAdmissionKeyIdentity<'a> {
    pub id: Option<&'a str>,
    pub owner: Option<&'a str>,
    pub key: Option<&'a str>,
    pub fingerprint: &'a [u8],
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AdmissionAgentParent<'a> {
    pub owner: &'a str,
    pub sandbox: Option<&'a str>,
    pub workspace: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AdmissionAgentIdentity<'a> {
    pub id: &'a str,
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub workspace: &'a str,
    pub key: &'a str,
    pub origin: AdmissionAgentOrigin<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AdmissionAgentReceipt<'a> {
    pub agent: Option<&'a str>,
    pub sandbox: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum AdmissionAgentOrigin<'a> {
    Manual,
    Lifecycle(&'a str),
    WorkspaceProfile(u16),
    Trigger(&'a str, &'a str),
}

// Rule — A receipt must carry the exact key identity and a valid hexadecimal fingerprint.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admitted_agent_receipt_result(expected, observed, result)))]
pub fn admitted_agent_receipt(
    expected: AdmissionKeyIdentity<'_>,
    observed: StoredAdmissionKeyIdentity<'_>,
) -> bool {
    crate::rules::valid_admission_receipt(
        observed.id == Some(expected.id),
        observed.owner == Some(expected.owner),
        observed.key == Some(expected.key),
        observed.fingerprint,
    )
}

// Rule — Keep the original origin kind and every payload field.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures same_admission_origin_result(expected, actual, result)))]
pub fn same_admission_origin(
    expected: AdmissionAgentOrigin<'_>,
    actual: AdmissionAgentOrigin<'_>,
) -> bool {
    use AdmissionAgentOrigin::*;
    match (expected, actual) {
        (Manual, Manual) => true,
        (Lifecycle(a), Lifecycle(b)) => a == b,
        (WorkspaceProfile(a), WorkspaceProfile(b)) => a == b,
        (Trigger(a, b), Trigger(c, d)) => a == c && b == d,
        _ => false,
    }
}

// Rule — Match the exact owner and parent IDs. A present receipt also requires the original Agent and Sandbox IDs. Without a receipt, require the exact origin and key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admitted_agent_lineage_result(expected, agent, receipt, origin, key, result)))]
pub fn admitted_agent_lineage(
    expected: AdmissionAgentParent<'_>,
    agent: AdmissionAgentIdentity<'_>,
    receipt: Option<AdmissionAgentReceipt<'_>>,
    origin: AdmissionAgentOrigin<'_>,
    key: &str,
) -> bool {
    if expected.owner != agent.owner
        || expected.sandbox != Some(agent.sandbox)
        || expected.workspace != Some(agent.workspace)
    {
        return false;
    }
    match receipt {
        Some(row) => row.agent == Some(agent.id) && row.sandbox == Some(agent.sandbox),
        None => agent.key == key && same_admission_origin(origin, agent.origin),
    }
}

// Rule — A missing Agent is ordinary only when no receipt asserted it existed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures require_admitted_agent_result(receipt, observed, missing, result)))]
pub fn require_admitted_agent<T, E>(
    receipt: bool,
    observed: Option<T>,
    missing: E,
) -> Result<Option<T>, E> {
    if receipt && observed.is_none() {
        Err(missing)
    } else {
        Ok(observed)
    }
}
