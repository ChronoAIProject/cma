use crate::credential::{
    SandboxCredentialAuthority, SandboxCredentialSource, SandboxRevokeDebt, SandboxSignInState,
};
use crate::lease::{LeaseObservation, MajorOpKind, OpExecPhase};
use crate::status::SandboxStatus;
use crate::runtime_binding::RuntimeBinding;
use crate::profiles::ModelAccess;
use crate::provision::SandboxWorkLease;
use crate::typed_failure::TypedFailure;
use crate::sandbox_origin::{valid_origin_text, SandboxOrigin};
use cma_types::{seconds_from_rfc3339, ServiceId};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_origin_match_rule(origin, launch_id, result)))]
pub fn launch_origin_matches(origin: &SandboxOrigin, launch_id: &str) -> bool {
    valid_origin_text(launch_id)
        && matches!(origin, SandboxOrigin::Trigger { launch_id: bound } if bound.as_str() == launch_id)
}

#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_safe_text_rule(value, maximum_bytes, result)))]
pub fn valid_safe_text(value: &str, maximum_bytes: usize) -> bool {
    let mut scalars = value.chars();
    let Some(first) = scalars.next() else {
        return false;
    };
    let last = scalars.next_back().unwrap_or(first);
    !first.is_whitespace()
        && !last.is_whitespace()
        && value.as_bytes().len() <= maximum_bytes
        && !value.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == launch_control(scalar)))]
            |scalar: char| matches!(scalar, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}'),
        )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_WORKER_HOLDER_BYTES: usize = 128;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_work_schedule_rule(ready_at, next_fence, lease, result)))]
pub fn valid_work_schedule(ready_at: &str, next_fence: u64, lease: &Option<SandboxWorkLease>) -> bool {
    if seconds_from_rfc3339(ready_at).is_none() || next_fence == 0 {
        return false;
    }
    match lease {
        None => true,
        Some(lease) => {
            valid_safe_text(lease.holder.as_str(), MAX_WORKER_HOLDER_BYTES)
                && lease.fence > 0 && lease.fence < next_fence
                && seconds_from_rfc3339(lease.expires_at.as_str()).is_some()
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_sign_in_rule(access, sign_in, result)))]
pub fn sign_in_matches_model(access: ModelAccess, sign_in: SandboxSignInState) -> bool {
    matches!((access, sign_in),
        (ModelAccess::ChronoaiManaged, SandboxSignInState::NotRequired)
        | (ModelAccess::OwnCredentials, SandboxSignInState::Required | SandboxSignInState::Complete)
    )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LaunchCredentialSnapshot<'a> {
    pub reaches: &'a [ServiceId],
    pub generation: u64,
    pub delivered: bool,
    pub current: &'a Option<SandboxCredentialAuthority>,
    pub pending: &'a Option<SandboxCredentialAuthority>,
    pub revocations: &'a [SandboxRevokeDebt],
    pub sign_in: SandboxSignInState,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_initial_credential_rule(credential, access, result)))]
pub fn initial_credential_matches(credential: LaunchCredentialSnapshot<'_>, access: ModelAccess) -> bool {
    !credential.reaches.is_empty()
        && credential.generation == 0
        && !credential.delivered
        && credential.current.is_none()
        && credential.pending.is_none()
        && credential.revocations.is_empty()
        && sign_in_matches_model(access, credential.sign_in)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_FAILURE_DETAIL_BYTES: usize = 256;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_failed_grant_rule(failure, services@, result)))]
pub fn failed_service_grant_is_bound(failure: &Option<TypedFailure>, services: &[ServiceId]) -> bool {
    let Some(failure) = failure else {
        return false;
    };
    failure.class.as_str() == "service_not_granted"
        && valid_safe_text(failure.detail.as_str(), MAX_FAILURE_DETAIL_BYTES)
        && unique_reached_service(failure.detail.as_str(), services)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_unique_service_rule(service, services@, result)))]
pub fn unique_reached_service(service: &str, services: &[ServiceId]) -> bool {
    let mut at = 0;
    let mut matched = None;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant at <= services.len(),
            matched is Some ==> matched->Some_0 < at,
            forall|i: int| 0 <= i < at ==> (
                (#[trigger] services@[i].0@ == service@) <==>
                    (matched is Some && matched->Some_0 == i)
            ),
        decreases services.len() - at,
    ))]
    while at < services.len() {
        if services[at].as_str() == service {
            if matched.is_some() {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    let first = matched->Some_0 as int;
                    assert(services@[first].0@ == service@);
                    assert(services@[at as int].0@ == service@);
                }
                return false;
            }
            matched = Some(at);
        }
        at += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        if matched is Some {
            let selected = matched->Some_0 as int;
            assert(services@[selected].0@ == service@);
            assert forall|i: int| 0 <= i < services@.len() && i != selected implies
                #[trigger] services@[i].0@ != service@ by {};
            assert(exists|index: int| 0 <= index < services@.len()
                && services@[index].0@ == service@
                && forall|i: int| 0 <= i < services@.len() && i != index
                    ==> #[trigger] services@[i].0@ != service@);
        } else {
            assert forall|i: int| 0 <= i < services@.len() implies
                #[trigger] services@[i].0@ != service@ by {};
        }
    }
    matched.is_some()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchRepairReplay {
    Provisioning,
    Settled,
    Ineligible,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_replay_route_rule(status, lease, attempts, result)))]
pub fn launch_replay_route(
    status: SandboxStatus,
    lease: Option<&LeaseObservation<'_>>,
    attempts: u32,
) -> LaunchRepairReplay {
    let Some(lease) = lease else {
        return LaunchRepairReplay::Ineligible;
    };
    if !matches!(lease.kind, MajorOpKind::ProvisionSandbox) {
        return LaunchRepairReplay::Ineligible;
    }
    match status {
        SandboxStatus::Provisioning if matches!(lease.phase, OpExecPhase::Executing) => {
            LaunchRepairReplay::Provisioning
        }
        SandboxStatus::Active if attempts == 0 => LaunchRepairReplay::Settled,
        _ => LaunchRepairReplay::Ineligible,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReplayCredentialAuthority<'a> {
    pub authority: &'a SandboxCredentialAuthority,
    pub generation: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_provision_credential_rule(credential, result)))]
pub fn provision_replay_credential(credential: LaunchCredentialSnapshot<'_>) -> Option<ReplayCredentialAuthority<'_>> {
    if credential.reaches.is_empty() || credential.generation != 1 || !credential.revocations.is_empty() {
        return None;
    }
    match (credential.delivered, credential.current, credential.pending) {
        (false, None, Some(authority)) | (true, Some(authority), None) => {
            Some(ReplayCredentialAuthority { authority, generation: 1 })
        }
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_settled_credential_rule(credential, result)))]
pub fn settled_replay_credential(credential: LaunchCredentialSnapshot<'_>) -> Option<ReplayCredentialAuthority<'_>> {
    if credential.reaches.is_empty() || credential.generation == 0
        || !credential.delivered || credential.pending.is_some() || !credential.revocations.is_empty()
    {
        return None;
    }
    match credential.current {
        Some(authority) => Some(ReplayCredentialAuthority { authority, generation: credential.generation }),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_bound_time_rule(bound, updated, result)))]
pub fn launch_bound_time_matches(bound: &str, updated: &str) -> bool {
    let Some(bound) = seconds_from_rfc3339(bound) else {
        return false;
    };
    match seconds_from_rfc3339(updated) {
        Some(updated) => bound <= updated,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_repair_revision_rule(revision, result)))]
pub fn next_launch_repair_revision(revision: u64) -> Option<u64> {
    revision.checked_add(1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_credential_time_rule(source, authority, updated, result)))]
pub fn launch_credential_time_matches(
    source: &SandboxCredentialSource,
    authority: &SandboxCredentialAuthority,
    updated: &str,
) -> bool {
    let Some(issued) = seconds_from_rfc3339(authority.issued_at.as_str()) else {
        return false;
    };
    let Some(updated) = seconds_from_rfc3339(updated) else {
        return false;
    };
    if issued > updated {
        return false;
    }
    match source {
        SandboxCredentialSource::Managed | SandboxCredentialSource::ManagedConnection { .. } => {
            match seconds_from_rfc3339(authority.expires_at.as_str()) {
                Some(expires) => issued < expires,
                None => false,
            }
        }
        SandboxCredentialSource::Provided { .. } | SandboxCredentialSource::Binding { .. } => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_quiescent_work_rule(operation, worker, attempts, ready_at, result)))]
pub fn repair_work_is_quiescent(
    operation: Option<&LeaseObservation<'_>>,
    worker: &Option<SandboxWorkLease>,
    attempts: u32,
    ready_at: &str,
) -> bool {
    if let Some(retained) = operation {
        if !matches!(retained.kind, MajorOpKind::ProvisionSandbox) {
            return false;
        }
    }
    worker.is_none() && attempts == 0 && seconds_from_rfc3339(ready_at).is_some()
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_runtime_identity_rule(runtime, high_water, result)))]
pub fn launch_runtime_identity_matches(runtime: &RuntimeBinding, high_water: u64) -> bool {
    runtime.provision_generation == Some(high_water)
        && high_water > 0
        && runtime.boot_id.is_some()
        && runtime.valid_boot_id()
}
