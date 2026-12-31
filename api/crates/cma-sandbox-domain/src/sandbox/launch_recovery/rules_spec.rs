use crate::sandbox_origin::valid_origin_text_rule;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn launch_origin_match_rule(origin: &SandboxOrigin, launch_id: &str, result: bool) -> bool {
    result <==> {
        &&& match origin {
            SandboxOrigin::Trigger { launch_id: bound } => bound@ == launch_id@,
            _ => false,
        }
        &&& valid_origin_text_rule(launch_id@, true)
    }
}

pub open spec fn launch_control(scalar: char) -> bool {
    let code = scalar as u32;
    code <= 31 || 127 <= code <= 159
}

pub open spec fn launch_has_control(text: Seq<char>) -> bool {
    exists|i: int| 0 <= i < text.len() && launch_control(#[trigger] text[i])
}

pub open spec fn launch_trimmed(text: Seq<char>) -> bool {
    text.len() == 0 || !text[0].is_whitespace() && !text.last().is_whitespace()
}

pub open spec fn launch_safe_text_rule(value: &str, maximum_bytes: usize, result: bool) -> bool {
    result <==> {
        &&& 0 < vstd::utf8::encode_utf8(value@).len() <= maximum_bytes
        &&& launch_trimmed(value@)
        &&& !launch_has_control(value@)
    }
}

pub open spec fn launch_work_schedule_rule(
    ready_at: &str, next_fence: u64, lease: &Option<SandboxWorkLease>, result: bool,
) -> bool {
    result <==> {
        &&& !cma_types::clock::utc_text_result(ready_at, None)
        &&& next_fence > 0
        &&& match lease {
            None => true,
            Some(stored) => {
                &&& !cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(stored.expires_at@), None)
                &&& 0 < stored.fence < next_fence
                &&& 0 < vstd::utf8::encode_utf8(stored.holder@).len() <= MAX_WORKER_HOLDER_BYTES
                &&& launch_trimmed(stored.holder@)
                &&& !launch_has_control(stored.holder@)
            },
        }
    }
}

pub open spec fn launch_sign_in_rule(access: ModelAccess, sign_in: SandboxSignInState, result: bool) -> bool {
    result == ((sign_in is NotRequired) == (access is ChronoaiManaged))
}

pub open spec fn launch_initial_credential_rule(
    credential: LaunchCredentialSnapshot, access: ModelAccess, result: bool,
) -> bool {
    result <==> {
        &&& credential.generation == 0
        &&& credential.reaches@.len() > 0
        &&& credential.revocations@.len() == 0
        &&& credential.current is None
        &&& credential.pending is None
        &&& !credential.delivered
        &&& launch_sign_in_rule(access, credential.sign_in, true)
    }
}

pub open spec fn launch_unique_service_rule(service: &str, services: Seq<ServiceId>, result: bool) -> bool {
    result <==> exists|matched: int| 0 <= matched < services.len()
        && services[matched].0@ == service@
        && forall|i: int| 0 <= i < services.len() && i != matched
            ==> #[trigger] services[i].0@ != service@
}

pub open spec fn launch_failed_grant_rule(
    failure: &Option<TypedFailure>, services: Seq<ServiceId>, result: bool,
) -> bool {
    result <==> {
        &&& failure is Some
        &&& failure->Some_0.class@ == "service_not_granted"@
        &&& 0 < vstd::utf8::encode_utf8(failure->Some_0.detail@).len() <= MAX_FAILURE_DETAIL_BYTES
        &&& launch_trimmed(failure->Some_0.detail@)
        &&& !launch_has_control(failure->Some_0.detail@)
        &&& exists|found: int| 0 <= found < services.len()
            && services[found].0@ == failure->Some_0.detail@
            && forall|other: int| 0 <= other < services.len() && other != found
                ==> #[trigger] services[other].0@ != failure->Some_0.detail@
    }
}

pub open spec fn launch_replay_route_rule(
    status: SandboxStatus, lease: Option<&LeaseObservation>, attempts: u32, result: LaunchRepairReplay,
) -> bool {
    let provision = lease is Some && lease->Some_0.kind is ProvisionSandbox;
    &&& (result is Provisioning) <==> (status is Provisioning && provision && lease->Some_0.phase is Executing)
    &&& (result is Settled) <==> (status is Active && provision && attempts == 0)
}

pub open spec fn launch_provision_credential_rule(
    custody: LaunchCredentialSnapshot, result: Option<ReplayCredentialAuthority>,
) -> bool {
    if custody.generation != 1 || custody.reaches@.len() == 0 || custody.revocations@.len() != 0 {
        result is None
    } else {
        match (custody.current, custody.pending) {
            (Some(current), None) if custody.delivered => result == Some(ReplayCredentialAuthority { authority: current, generation: custody.generation }),
            (None, Some(pending)) if !custody.delivered => result == Some(ReplayCredentialAuthority { authority: pending, generation: custody.generation }),
            _ => result is None,
        }
    }
}

pub open spec fn launch_settled_credential_rule(
    custody: LaunchCredentialSnapshot, result: Option<ReplayCredentialAuthority>,
) -> bool {
    if custody.generation > 0 && custody.delivered && custody.pending is None
        && custody.reaches@.len() > 0 && custody.revocations@.len() == 0
    {
        result == match custody.current {
            Some(authority) => Some(ReplayCredentialAuthority { authority, generation: custody.generation }),
            None => None,
        }
    } else {
        result is None
    }
}

pub open spec fn launch_bound_time_rule(bound: Seq<char>, updated: &str, result: bool) -> bool {
    let start = choose |value: Option<u64>| cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(bound), value);
    let end = choose |value: Option<u64>| cma_types::clock::utc_text_result(updated, value);
    result <==> start is Some && end is Some && start->Some_0 <= end->Some_0
}

pub open spec fn launch_repair_revision_rule(revision: u64, result: Option<u64>) -> bool {
    match result {
        Some(next) => next as int == revision as int + 1,
        None => revision == u64::MAX,
    }
}

pub open spec fn launch_credential_time_rule(
    source: &SandboxCredentialSource, authority: &SandboxCredentialAuthority, updated: &str, result: bool,
) -> bool {
    let issued = vstd::utf8::encode_utf8(authority.issued_at@);
    let expiry = vstd::utf8::encode_utf8(authority.expires_at@);
    let issue = choose |value: Option<u64>| cma_types::clock::checked::timestamp(issued, value);
    let update = choose |value: Option<u64>| cma_types::clock::utc_text_result(updated, value);
    let end = choose |value: Option<u64>| cma_types::clock::checked::timestamp(expiry, value);
    result <==> {
        &&& issue is Some
        &&& update is Some
        &&& issue->Some_0 <= update->Some_0
        &&& source is Provided || source is Binding || (end is Some && issue->Some_0 < end->Some_0)
    }
}

pub open spec fn launch_quiescent_work_rule(
    operation: Option<&LeaseObservation>, worker: &Option<SandboxWorkLease>,
    attempts: u32, ready_at: &str, result: bool,
) -> bool {
    result <==> {
        &&& operation is None || operation->Some_0.kind is ProvisionSandbox
        &&& worker is None
        &&& attempts == 0
        &&& !cma_types::clock::utc_text_result(ready_at, None)
    }
}

pub open spec fn launch_runtime_identity_rule(runtime: &RuntimeBinding, high_water: u64, result: bool) -> bool {
    result <==> {
        &&& runtime.provision_generation == Some(high_water)
        &&& high_water != 0
        &&& runtime.boot_id is Some
        &&& crate::runtime_binding::runtime_boot_id_shape_rule(runtime, true)
    }
}

pub open spec fn launch_authority_rule(
    source: &SandboxCredentialSource, selected: ReplayCredentialAuthority, updated: &str, result: bool,
) -> bool {
    let authority = selected.authority;
    result <==> {
        &&& authority.generation == selected.generation
        &&& 0 < vstd::utf8::encode_utf8(authority.provider_key_id@).len() <= 512
        &&& launch_trimmed(authority.provider_key_id@)
        &&& !launch_has_control(authority.provider_key_id@)
        &&& crate::credential::credential_receipt_rule(source, authority, true)
        &&& launch_credential_time_rule(source, authority, updated, true)
    }
}

pub open spec fn launch_replay_custody_rule(
    status: SandboxStatus, lease: Option<&LeaseObservation>, attempts: u32,
    custody: LaunchCredentialSnapshot, source: &SandboxCredentialSource,
    access: ModelAccess, updated: &str, result: bool,
) -> bool {
    let provision = launch_replay_route_rule(status, lease, attempts, LaunchRepairReplay::Provisioning);
    let settled = launch_replay_route_rule(status, lease, attempts, LaunchRepairReplay::Settled);
    let selected = choose |candidate: Option<ReplayCredentialAuthority>|
        if provision { launch_provision_credential_rule(custody, candidate) }
        else { launch_settled_credential_rule(custody, candidate) };
    result <==> {
        &&& provision || settled
        &&& launch_sign_in_rule(access, custody.sign_in, true)
        &&& (provision && launch_initial_credential_rule(custody, access, true))
            || (selected is Some && launch_authority_rule(source, selected->Some_0, updated, true))
    }
}

pub open spec fn launch_repair_change_rule(
    origin: &SandboxOrigin, launch_id: &str, permit: Option<LaunchRepairPermit>,
    requested: Seq<char>, previous: Option<&ActiveOpLease>, lease: ActiveOpLease,
    revision: u64, result: Result<LaunchRepairChange, SandboxModelError>,
) -> bool {
    let valid_time = !cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(requested), None);
    let valid_lease = crate::lease::lease_admission_matches_rule(
        previous, &lease, MajorOpKind::ProvisionSandbox, true,
    );
    if !launch_origin_match_rule(origin, launch_id, true) || permit is None || !valid_time {
        result == Err(SandboxModelError::InvalidValue { field: "sandbox.launch_recovery" })
    } else if !valid_lease {
        result == Err(SandboxModelError::InvalidValue { field: "sandbox.operation_lease" })
    } else if revision == u64::MAX {
        result == Err(SandboxModelError::InvalidValue { field: "sandbox.launch_recovery" })
    } else {
        &&& result is Ok
        &&& result->Ok_0.revision as int == revision as int + 1
        &&& result->Ok_0.status is Provisioning
        &&& result->Ok_0.failure is None
        &&& result->Ok_0.updated_at@ == requested
        &&& result->Ok_0.ready_at@ == requested
        &&& result->Ok_0.attempts == 0
        &&& result->Ok_0.worker is None
        &&& crate::lease::exact_lease_equality_rule(&result->Ok_0.operation, &lease, true)
    }
}

pub open spec fn launch_runtime_details_rule(
    runtime: &RuntimeBinding, execution: Option<ProvisioningExecution>, updated: &str, result: bool,
) -> bool {
    let identifier = runtime.runtime_id@;
    let version = runtime.runtime_version@;
    result <==> {
        &&& execution is Some
        &&& crate::execution::provisioning_execution_bounds(execution->Some_0)
        &&& 0 < vstd::utf8::encode_utf8(identifier).len() <= 512
        &&& launch_trimmed(identifier) && !launch_has_control(identifier)
        &&& 0 < vstd::utf8::encode_utf8(version).len() <= 512
        &&& launch_trimmed(version) && !launch_has_control(version)
        &&& launch_bound_time_rule(runtime.bound_at@, updated, true)
    }
}

pub open spec fn launch_failure_admission_rule(
    status: SandboxStatus, failure: &Option<TypedFailure>, reaches: Seq<ServiceId>, result: bool,
) -> bool {
    result <==> status is Failed && launch_failed_grant_rule(failure, reaches, true)
}

pub closed spec fn launch_repair_runtime(permit: LaunchRepairPermit, runtime: LaunchRuntimeReady) -> bool {
    permit.runtime == runtime
}

pub open spec fn launch_repair_work_rule(
    runtime: Option<LaunchRuntimeReady>, work: LaunchWorkObservation, custody: LaunchCredentialSnapshot,
    access: ModelAccess, result: Option<LaunchRepairPermit>,
) -> bool {
    if runtime is Some && launch_initial_credential_rule(custody, access, true)
        && launch_quiescent_work_rule(work.operation, work.worker, work.attempts, work.ready_at, true) {
        result is Some && launch_repair_runtime(result->Some_0, runtime->Some_0)
    } else {
        result is None
    }
}

pub closed spec fn launch_ready_update(ready: LaunchRuntimeReady<'_>) -> &str {
    ready.updated
}

pub open spec fn launch_replay_admission_rule(
    runtime: Option<LaunchRuntimeReady>, work: LaunchWorkObservation, status: SandboxStatus, custody: LaunchCredentialSnapshot,
    source: &SandboxCredentialSource, access: ModelAccess, result: bool,
) -> bool {
    result <==> {
        &&& runtime is Some
        &&& launch_work_schedule_rule(work.ready_at, work.next_fence, work.worker, true)
        &&& launch_replay_custody_rule(status, work.operation, work.attempts, custody, source, access, launch_ready_update(runtime->Some_0), true)
    }
}

pub open spec fn launch_runtime_candidate_rule<Home, Attachment>(
    start: Option<LaunchRuntimeStart>, home: Option<&Home>,
    attachment: Option<&Attachment>, result: Option<(&RuntimeBinding, &Home, &Attachment)>,
) -> bool {
    match (start, home, attachment) {
        (Some(start), Some(home), Some(attachment)) if launch_runtime_identity_rule(start.runtime, start.high_water, true) =>
            result == Some((start.runtime, home, attachment)),
        _ => result is None,
    }
}

pub open spec fn launch_scoped_home_rule<Scope>(
    validation: Result<(), SandboxModelError>, scope: Option<&Scope>, result: bool,
) -> bool {
    result <==> validation is Ok && scope is Some
}

pub closed spec fn launch_ready_runtime(ready: LaunchRuntimeReady, runtime: &RuntimeBinding, updated: &str) -> bool {
    ready.runtime == runtime && ready.updated@ == updated@
}

pub open spec fn launch_checked_runtime_rule<Error>(
    identity: Result<Result<String, Error>, Error>,
    runtime: &RuntimeBinding, execution: Option<ProvisioningExecution>, updated: &str,
    result: Option<LaunchRuntimeReady>,
) -> bool {
    if identity is Ok && identity->Ok_0 is Ok
        && launch_runtime_details_rule(runtime, execution, updated, true) {
        result is Some && launch_ready_runtime(result->Some_0, runtime, updated)
    } else {
        result is None
    }
}

pub open spec fn launch_publication_rule<Candidate>(
    candidate: Candidate, validation: Result<(), SandboxModelError>,
    result: Result<Candidate, SandboxModelError>,
) -> bool {
    match validation {
        Ok(()) => result == Ok(candidate),
        Err(reason) => result == Err(reason),
    }
}

pub open spec fn launch_install_rule(
    change: LaunchRepairChange, revision: u64, status: SandboxStatus,
    failure: Option<TypedFailure>, updated_at: String, ready_at: String,
    attempts: u32, worker: Option<SandboxWorkLease>, operation: Option<ActiveOpLease>,
) -> bool {
    &&& revision == change.revision
    &&& status == change.status
    &&& failure == change.failure
    &&& updated_at == change.updated_at
    &&& ready_at == change.ready_at
    &&& attempts == change.attempts
    &&& worker == change.worker
    &&& operation == Some(change.operation)
}

}
