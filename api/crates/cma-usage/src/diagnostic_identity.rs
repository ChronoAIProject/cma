use super::diagnostic_freshness::option_binary64_equal;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("diagnostic_identity_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DiagnosticBinding<'a> {
    pub id: &'a String,
    pub deployment: &'a String,
    pub cluster: &'a String,
    pub namespace: &'a String,
    pub native_sandbox_uid: &'a String,
    pub claim_uid: &'a String,
    pub sandbox_id: &'a String,
    pub owner_subject: &'a String,
    pub pod_name: Option<&'a String>,
    pub pod_uid: Option<&'a String>,
    pub runtime_container_id: Option<&'a String>,
    pub restart_count: Option<i32>,
    pub runtime_generation: Option<u64>,
    pub volume_name: &'a String,
    pub volume_uid: &'a String,
    pub compute: bool,
    pub cpu_limit: Option<u64>,
    pub memory_limit: Option<u64>,
    pub schema_version: u32,
    pub revision: u64,
    pub valid_until: Option<u64>,
    pub proof_version: u32,
    pub verified: bool,
    pub valid_from: u64,
    pub observed_at: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures diagnostic_optional_text_equal_rule(left, right, result)
))]
pub fn same_optional_text(left: Option<&String>, right: Option<&String>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => *left == *right,
        (None, None) => true,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures diagnostic_optional_number_equal_rule(left, right, result)
))]
pub fn same_optional_number(left: Option<u64>, right: Option<u64>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => left == right,
        (None, None) => true,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures diagnostic_optional_restart_equal_rule(left, right, result)
))]
pub fn same_optional_restart(left: Option<i32>, right: Option<i32>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => left == right,
        (None, None) => true,
        _ => false,
    }
}

/// Compare the exact binding apart from the two observation timestamps.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result <==> same_normalized_binding(left, right)
))]
pub fn same_diagnostic_binding(left: &DiagnosticBinding<'_>, right: &DiagnosticBinding<'_>) -> bool {
    left.id == right.id
        && left.deployment == right.deployment
        && left.cluster == right.cluster
        && left.namespace == right.namespace
        && left.native_sandbox_uid == right.native_sandbox_uid
        && left.claim_uid == right.claim_uid
        && left.sandbox_id == right.sandbox_id
        && left.owner_subject == right.owner_subject
        && same_optional_text(left.pod_name, right.pod_name)
        && same_optional_text(left.pod_uid, right.pod_uid)
        && same_optional_text(left.runtime_container_id, right.runtime_container_id)
        && same_optional_restart(left.restart_count, right.restart_count)
        && same_optional_number(left.runtime_generation, right.runtime_generation)
        && left.volume_name == right.volume_name
        && left.volume_uid == right.volume_uid
        && left.compute == right.compute
        && left.schema_version == right.schema_version
        && left.revision == right.revision
        && same_optional_number(left.valid_until, right.valid_until)
        && left.proof_version == right.proof_version
        && left.verified == right.verified
        && option_binary64_equal(left.cpu_limit, right.cpu_limit)
        && option_binary64_equal(left.memory_limit, right.memory_limit)
}

/// Keep the original start on an otherwise identical, recent observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures diagnostic_start_rule(prior, incoming, result)
))]
pub fn diagnostic_start(
    prior: Option<&DiagnosticBinding<'_>>,
    incoming: &DiagnosticBinding<'_>,
) -> u64 {
    if let Some(prior) = prior {
        if same_diagnostic_binding(prior, incoming)
            && incoming.observed_at.saturating_sub(prior.observed_at) <= 90
        {
            return prior.valid_from;
        }
    }
    incoming.valid_from
}
