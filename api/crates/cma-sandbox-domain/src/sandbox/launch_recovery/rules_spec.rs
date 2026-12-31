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

pub open spec fn launch_bound_time_rule(bound: &str, updated: &str, result: bool) -> bool {
    result <==> exists|bound_seconds: u64, update_seconds: u64|
        #[trigger] cma_types::clock::utc_text_result(bound, Some(bound_seconds))
        && #[trigger] cma_types::clock::utc_text_result(updated, Some(update_seconds))
        && bound_seconds <= update_seconds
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
    result <==> exists|issue: u64, update: u64|
        #[trigger] cma_types::clock::checked::timestamp(issued, Some(issue))
        && #[trigger] cma_types::clock::utc_text_result(updated, Some(update))
        && issue <= update
        && (source is Provided || source is Binding
            || exists|end: u64| #[trigger] cma_types::clock::checked::timestamp(expiry, Some(end))
                && issue < end)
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

}
