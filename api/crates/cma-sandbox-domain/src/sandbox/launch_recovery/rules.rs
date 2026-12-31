use crate::credential::{
    SandboxCredentialAuthority, SandboxCredentialSource, SandboxRevokeDebt, SandboxSignInState,
};
use crate::SandboxModelError;
use super::initial::LaunchRuntimeStart;
use crate::execution::ProvisioningExecution;
use crate::lease::{ActiveOpLease, LeaseObservation, MajorOpKind, OpExecPhase};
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

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_bound_time_rule(bound@, updated, result)))]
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

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_authority_rule(source, selected, updated, result)))]
pub fn launch_authority_matches(
    source: &SandboxCredentialSource,
    selected: ReplayCredentialAuthority<'_>,
    updated: &str,
) -> bool {
    let authority = selected.authority;
    authority.generation == selected.generation
        && valid_safe_text(authority.provider_key_id.as_str(), 512)
        && source.accepts(authority)
        && launch_credential_time_matches(source, authority, updated)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_replay_custody_rule(status, lease, attempts, custody, source, access, updated, result)))]
pub fn launch_replay_credentials_match(
    status: SandboxStatus,
    lease: Option<&LeaseObservation<'_>>,
    attempts: u32,
    custody: LaunchCredentialSnapshot<'_>,
    source: &SandboxCredentialSource,
    access: ModelAccess,
    updated: &str,
) -> bool {
    let selected = match launch_replay_route(status, lease, attempts) {
        LaunchRepairReplay::Provisioning => {
            if initial_credential_matches(custody, access) {
                return true;
            }
            provision_replay_credential(custody)
        }
        LaunchRepairReplay::Settled => settled_replay_credential(custody),
        LaunchRepairReplay::Ineligible => return false,
    };
    match selected {
        None => false,
        Some(selected) => {
            launch_authority_matches(source, selected, updated)
                && sign_in_matches_model(access, custody.sign_in)
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LaunchRepairChange {
    pub revision: u64,
    pub status: SandboxStatus,
    pub failure: Option<TypedFailure>,
    pub updated_at: String,
    pub ready_at: String,
    pub attempts: u32,
    pub worker: Option<SandboxWorkLease>,
    pub operation: ActiveOpLease,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_repair_change_rule(origin, launch_id, permit, requested_at@, previous, lease, revision, result)))]
pub fn plan_launch_repair(
    origin: &SandboxOrigin,
    launch_id: &str,
    permit: Option<LaunchRepairPermit<'_>>,
    requested_at: String,
    previous: Option<&ActiveOpLease>,
    lease: ActiveOpLease,
    revision: u64,
) -> Result<LaunchRepairChange, SandboxModelError> {
    let invalid = SandboxModelError::InvalidValue { field: "sandbox.launch_recovery" };
    if !launch_origin_matches(origin, launch_id)
        || permit.is_none()
        || seconds_from_rfc3339(requested_at.as_str()).is_none()
    {
        return Err(invalid);
    }
    let wrong_lease = SandboxModelError::InvalidValue { field: "sandbox.operation_lease" };
    if !lease.matches_admission(previous, MajorOpKind::ProvisionSandbox) {
        return Err(wrong_lease);
    }
    let Some(revision) = next_launch_repair_revision(revision) else {
        return Err(invalid);
    };
    Ok(LaunchRepairChange {
        revision,
        status: SandboxStatus::Provisioning,
        failure: None,
        updated_at: requested_at.clone(),
        ready_at: requested_at,
        attempts: 0,
        worker: None,
        operation: lease,
    })
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_runtime_details_rule(runtime, execution, updated, result)))]
pub fn launch_runtime_details_match(
    runtime: &RuntimeBinding,
    execution: Option<ProvisioningExecution>,
    updated: &str,
) -> bool {
    let Some(execution) = execution else {
        return false;
    };
    execution.validate().is_ok()
        && valid_safe_text(runtime.runtime_id.as_str(), 512)
        && valid_safe_text(runtime.runtime_version.as_str(), 512)
        && launch_bound_time_matches(runtime.bound_at.as_str(), updated)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_failure_admission_rule(status, failure, reaches@, result)))]
pub fn launch_failure_is_eligible(
    status: SandboxStatus,
    failure: &Option<TypedFailure>,
    reaches: &[ServiceId],
) -> bool {
    matches!(status, SandboxStatus::Failed) && failed_service_grant_is_bound(failure, reaches)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LaunchWorkObservation<'a> {
    pub ready_at: &'a str,
    pub next_fence: u64,
    pub worker: &'a Option<SandboxWorkLease>,
    pub attempts: u32,
    pub operation: Option<&'a LeaseObservation<'a>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LaunchRepairPermit<'a> {
    runtime: LaunchRuntimeReady<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_repair_work_rule(runtime, work, custody, access, result)))]
pub fn launch_repair_work_matches<'a>(
    runtime: Option<LaunchRuntimeReady<'a>>,
    work: LaunchWorkObservation<'_>,
    custody: LaunchCredentialSnapshot<'_>,
    access: ModelAccess,
) -> Option<LaunchRepairPermit<'a>> {
    let runtime = runtime?;
    if initial_credential_matches(custody, access)
        && repair_work_is_quiescent(work.operation, work.worker, work.attempts, work.ready_at)
    {
        Some(LaunchRepairPermit { runtime })
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_replay_admission_rule(runtime, work, status, custody, source, access, result)))]
pub fn launch_replay_is_admitted(
    runtime: Option<LaunchRuntimeReady<'_>>,
    work: LaunchWorkObservation<'_>,
    status: SandboxStatus,
    custody: LaunchCredentialSnapshot<'_>,
    source: &SandboxCredentialSource,
    access: ModelAccess,
) -> bool {
    let Some(runtime) = runtime else {
        return false;
    };
    valid_work_schedule(work.ready_at, work.next_fence, work.worker)
        && launch_replay_credentials_match(
            status, work.operation, work.attempts, custody, source, access, runtime.updated,
        )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_runtime_candidate_rule(start, home, attachment, result)))]
pub fn launch_runtime_candidate<'a, 'b, Home, Attachment>(
    start: Option<LaunchRuntimeStart<'a>>,
    home: Option<&'a Home>,
    attachment: Option<&'b Attachment>,
) -> Option<(&'a RuntimeBinding, &'a Home, &'b Attachment)> {
    let LaunchRuntimeStart { runtime, high_water } = start?;
    let home = home?;
    let attachment = attachment?;
    if launch_runtime_identity_matches(runtime, high_water) {
        Some((runtime, home, attachment))
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_scoped_home_rule(validation, scope, result)))]
pub fn launch_scoped_home<Scope>(
    validation: Result<(), SandboxModelError>,
    scope: Option<&Scope>,
) -> bool {
    validation.is_ok() && scope.is_some()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LaunchRuntimeReady<'a> {
    runtime: &'a RuntimeBinding,
    updated: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_checked_runtime_rule(identity, runtime, execution, updated, result)))]
pub fn launch_checked_runtime<'a, Error>(
    identity: Result<Result<String, Error>, Error>,
    runtime: &'a RuntimeBinding,
    execution: Option<ProvisioningExecution>,
    updated: &'a str,
) -> Option<LaunchRuntimeReady<'a>> {
    if matches!(identity, Ok(Ok(_)))
        && launch_runtime_details_match(runtime, execution, updated)
    {
        Some(LaunchRuntimeReady { runtime, updated })
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_publication_rule(candidate, validation, result)))]
pub fn validated_launch_candidate<Candidate>(
    candidate: Candidate,
    validation: Result<(), SandboxModelError>,
) -> Result<Candidate, SandboxModelError> {
    match validation {
        Ok(()) => Ok(candidate),
        Err(error) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures launch_install_rule(change,
        *final(revision), *final(status), *final(failure), *final(updated_at),
        *final(ready_at), *final(attempts), *final(worker), *final(operation),
    )
))]
pub fn install_launch_change(
    change: LaunchRepairChange,
    revision: &mut u64,
    status: &mut SandboxStatus,
    failure: &mut Option<TypedFailure>,
    updated_at: &mut String,
    ready_at: &mut String,
    attempts: &mut u32,
    worker: &mut Option<SandboxWorkLease>,
    operation: &mut Option<ActiveOpLease>,
) {
    *revision = change.revision;
    *status = change.status;
    *failure = change.failure;
    *updated_at = change.updated_at;
    *ready_at = change.ready_at;
    *attempts = change.attempts;
    *worker = change.worker;
    *operation = Some(change.operation);
}
