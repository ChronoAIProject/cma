#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("backend_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MutationStamp<'a> {
    pub fence: u64,
    pub operation: &'a str,
    pub slot: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures restart_receipt_rule(requested, observed, conversation, returned, accepted)))]
pub fn restart_receipt(
    requested: MutationStamp<'_>,
    observed: MutationStamp<'_>,
    conversation: &str,
    returned: &str,
) -> bool {
    requested.fence == observed.fence && requested.operation == observed.operation
        && requested.slot == observed.slot && conversation == returned
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures stop_receipt_rule(requested, observed, live, accepted)))]
pub fn stop_receipt(requested: MutationStamp<'_>, observed: MutationStamp<'_>, live: u32) -> bool {
    requested.fence == observed.fence && requested.operation == observed.operation
        && requested.slot == observed.slot && live == 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(missing => ensures scoped_home_routes_missing_rule(configured, scoped, missing)))]
pub fn scoped_home_routes_missing(configured: bool, scoped: bool) -> bool {
    !configured && scoped
}

#[cfg_attr(verus_keep_ghost, verus_spec(deadline => ensures funded_deadline_rule(funded, deadline)))]
pub fn funded_deadline(funded: Option<u64>) -> bool {
    funded.is_some()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct IdleBootstrapView<'a> {
    pub version: u32,
    pub pid_start_ticks: u64,
    pub binary_sha256: &'a str,
    pub process_sha256: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct NonexecutingProofView<'a> {
    pub version: u32,
    pub idle_bootstrap: Option<IdleBootstrapView<'a>>,
    pub handle: &'a str,
    pub request_sha256: &'a str,
    pub home_identity: &'a str,
    pub sandbox_generation: i64,
    pub sandbox_resource_version: &'a str,
    pub pod_name: &'a str,
    pub pod_uid: &'a str,
    pub pod_resource_version: &'a str,
    pub runtime_container_id: &'a str,
    pub runtime_restart_count: i32,
    pub state_sha256: &'a str,
}

/// The optional bootstrap observation must also be precisely the original one.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures hosted_idle_bootstrap_readback_rule(observed, expected, matches)))]
pub fn idle_bootstrap_proof_matches(observed: Option<IdleBootstrapView<'_>>, expected: Option<IdleBootstrapView<'_>>) -> bool {
    match (observed, expected) {
        (None, None) => true,
        (Some(observed), Some(expected)) => observed.version == expected.version
            && observed.pid_start_ticks == expected.pid_start_ticks
            && observed.binary_sha256 == expected.binary_sha256
            && observed.process_sha256 == expected.process_sha256,
        _ => false,
    }
}

/// A suspension readback must carry every original field of its observed evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures nonexecuting_proof_rule(observed, expected, matches)))]
pub fn nonexecuting_proof_matches(observed: Option<NonexecutingProofView<'_>>, expected: NonexecutingProofView<'_>) -> bool {
    let Some(observed) = observed else { return false; };
    observed.version == expected.version
        && idle_bootstrap_proof_matches(observed.idle_bootstrap, expected.idle_bootstrap)
        && observed.handle == expected.handle
        && observed.request_sha256 == expected.request_sha256
        && observed.home_identity == expected.home_identity
        && observed.sandbox_generation == expected.sandbox_generation
        && observed.sandbox_resource_version == expected.sandbox_resource_version
        && observed.pod_name == expected.pod_name
        && observed.pod_uid == expected.pod_uid
        && observed.pod_resource_version == expected.pod_resource_version
        && observed.runtime_container_id == expected.runtime_container_id
        && observed.runtime_restart_count == expected.runtime_restart_count
        && observed.state_sha256 == expected.state_sha256
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SuspensionObservation {
    Retirement,
    Ordinary,
}

/// A retirement caller requires the dedicated retirement suspension readback.
#[cfg_attr(verus_keep_ghost, verus_spec(observation => ensures retained_suspension_observation_rule(for_retirement, observation)))]
pub fn retained_suspension_observation(for_retirement: bool) -> SuspensionObservation {
    if for_retirement { SuspensionObservation::Retirement } else { SuspensionObservation::Ordinary }
}
