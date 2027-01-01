//! Exact retained identities for a native runtime proof.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_proof_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_runtime_home_scope_rule(native_vct, observed, expected, result)))]
pub fn native_runtime_home_scope(native_vct: bool, observed: Option<&str>, expected: &str) -> bool {
    native_vct && matches!(observed, Some(scope) if scope == expected)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_runtime_origin_matches_rule(recorded_name, recorded_uid, runtime_name, runtime_uid, result)))]
pub fn native_runtime_origin_matches(
    recorded_name: Option<&str>,
    recorded_uid: &str,
    runtime_name: &str,
    runtime_uid: &str,
) -> bool {
    matches!(recorded_name, Some(name) if name == runtime_name) && recorded_uid == runtime_uid
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_runtime_template_rule(retained_upgrade, template, result)))]
pub fn native_runtime_template<E>(
    retained_upgrade: bool,
    template: Result<(), E>,
) -> Result<(), E> {
    if retained_upgrade {
        Ok(())
    } else {
        template
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_runtime_proof_identity_rule(retained, observed, result)))]
pub fn native_runtime_proof_identity(retained: &str, observed: &str) -> bool {
    retained == observed
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_runtime_identities_rule(retained_request, observed_request, retained_home, observed_home, result)))]
pub fn native_runtime_identities(
    retained_request: &str,
    observed_request: &str,
    retained_home: &str,
    observed_home: Option<&str>,
) -> Option<bool> {
    if !native_runtime_proof_identity(retained_request, observed_request) {
        return Some(false);
    }
    match observed_home {
        Some(home) => Some(native_runtime_proof_identity(retained_home, home)),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_status_scope_rule(requested, retained, result)))]
pub fn native_status_scope(
    requested: (&str, u64, &str),
    retained: (&str, u64, Option<&str>),
) -> bool {
    requested.0 == retained.0
        && requested.1 == retained.1
        && matches!(retained.2, Some(home) if home == requested.2)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_status_reply_rule(pod_matches, assignment_matches, result)))]
pub fn native_status_reply(pod_matches: bool, assignment_matches: Option<bool>) -> bool {
    pod_matches && assignment_matches == Some(true)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_status_requires_assignment_rule(prepared, native_home, result)))]
pub fn native_status_requires_assignment(prepared: bool, native_home: bool) -> bool {
    prepared || native_home
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeStatusAdmission {
    InvalidPlan,
    RequiresAdmittedReads,
    Exchange,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_status_admission_rule(belongs, needs_status_reads, result)))]
pub fn native_status_admission(belongs: bool, needs_status_reads: bool) -> NativeStatusAdmission {
    match (belongs, needs_status_reads) {
        (false, _) => NativeStatusAdmission::InvalidPlan,
        (true, true) => NativeStatusAdmission::RequiresAdmittedReads,
        (true, false) => NativeStatusAdmission::Exchange,
    }
}
