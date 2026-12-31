use crate::runtime_binding::exact_runtime_binding_fields;

verus! {

pub open spec fn service_access_settled_rule(
    status: SandboxStatus, has_runtime: bool, has_capture: bool, has_pending: bool, result: bool,
) -> bool {
    !result <==> !(status is Paused) || has_runtime || has_capture || has_pending
}

pub open spec fn service_access_rotation_rule(
    floor: u64, current: Option<u64>, result: bool,
) -> bool {
    !result <==> floor == 0 || exists|generation: u64| current == Some(generation) && floor < generation
}

pub open spec fn revive_credential_generation_rule(
    floor: u64, current: Option<u64>, has_pending: bool, reserved: u64, incoming: u64, result: bool,
) -> bool {
    result == (
        floor > 0
        && match current { Some(generation) => generation <= floor, None => true }
        && !has_pending
        && incoming as int == reserved as int + 1
    )
}

pub open spec fn additive_service_name_rule(name: Seq<char>, result: bool) -> bool {
    result <==> {
        &&& name.len() > 0
        &&& vstd::utf8::encode_utf8(name).len() <= 256
        &&& !name[0].is_whitespace()
        &&& !name.last().is_whitespace()
        &&& forall|index: int| 0 <= index < name.len() ==> {
            let code = (#[trigger] name[index]) as u32;
            32 <= code && !(127 <= code < 160)
        }
    }
}

pub open spec fn stored_grant_header_rule(header: StoredServiceGrantHeader<'_>, result: bool) -> bool {
    !result <==> header.owner@ != header.author@
        || header.issued_time < header.previous_time || header.updated_time < header.issued_time
        || header.floor <= header.previous_floor || header.reserved < header.floor
}

pub open spec fn service_access_request_time_rule(issued: Option<u64>, updated: Option<u64>, result: bool) -> bool {
    result <==> exists |now: u64, prior: u64|
        issued == Some(now) && updated == Some(prior) && prior <= now
}

pub open spec fn delivery_authority_fields(authority: &SandboxCredentialAuthority)
    -> (u64, Seq<char>, i64, Seq<char>, Seq<char>, Seq<char>)
{
    (authority.generation, authority.provider_key_id@, authority.provider_state_version,
     authority.issued_at@, authority.expires_at@, authority.grant_fingerprint@)
}

pub open spec fn live_delivery_authority_rule(
    recorded: &SandboxCredentialAuthority, delivered: &SandboxCredentialAuthority, result: bool,
) -> bool {
    result == (delivery_authority_fields(recorded) == delivery_authority_fields(delivered))
}

pub open spec fn live_service_delivery_rule(
    current: Option<&SandboxCredentialAuthority>, pending: Option<&SandboxCredentialAuthority>,
    delivered: &SandboxCredentialAuthority, result: LiveServiceDelivery<'_>,
) -> bool {
    let replay = current is Some && pending is None
        && delivery_authority_fields(current->Some_0) == delivery_authority_fields(delivered);
    let install = current is Some && pending is Some
        && current->Some_0.provider_key_id@ != delivered.provider_key_id@
        && delivery_authority_fields(pending->Some_0) == delivery_authority_fields(delivered);
    &&& (result is Replay) == replay
    &&& (result is Install) == install
    &&& (result is Refuse) == !(replay || install)
    &&& match result {
        LiveServiceDelivery::Install { previous } => current == Some(previous),
        _ => true,
    }
}

pub open spec fn live_service_delivery_runtime_rule(
    status: SandboxStatus, retained: Option<&RuntimeBinding>, reported: &RuntimeBinding,
    reserved: u64, delivered: u64, result: bool,
) -> bool {
    result <==> status is Active && retained is Some
        && exact_runtime_binding_fields(retained->Some_0) == exact_runtime_binding_fields(reported)
        && (reported.provision_generation is Some && reported.provision_generation->Some_0 > 0)
        && reserved == delivered
}

pub open spec fn scoped_live_service_delivery_rule(
    fingerprint: &str,
    current: Option<&SandboxCredentialAuthority>,
    pending: Option<&SandboxCredentialAuthority>,
    delivered: &SandboxCredentialAuthority,
    result: LiveServiceDelivery<'_>,
) -> bool {
    if fingerprint@ == delivered.grant_fingerprint@ {
        live_service_delivery_rule(current, pending, delivered, result)
    } else {
        result is Refuse
    }
}

pub open spec fn revive_service_access_authority_rule(
    runtime: Option<&RuntimeBinding>, high_water: u64, lease: Option<LeaseObservation<'_>>,
    holder: &str, fence: u64, result: bool,
) -> bool {
    result <==> high_water > 0 && runtime is Some
        && runtime->Some_0.provision_generation == Some(high_water)
        && lease is Some && lease->Some_0.kind is ReviveSandbox
        && lease->Some_0.phase is Executing && lease->Some_0.owner@ == holder@
        && lease->Some_0.fence == fence
}

}
