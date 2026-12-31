use crate::permissions::permission_requirement;
use crate::bounded_text::bounded_text_eligible;

verus! {

pub open spec fn nyx_public_debug_rule(identity: &NyxPublicIdentity, result: (&str, &str)) -> bool {
    result.0@ == identity.issuer@ && result.1@ == identity.resource@
}

pub closed spec fn bearer_admin(principal: &Principal) -> Seq<char> {
    principal.admin_permission@
}

pub closed spec fn bearer_grants(principal: &Principal) -> Vec<String> {
    principal.permissions
}

pub closed spec fn bearer_subject(principal: &Principal) -> String {
    principal.subject
}

pub closed spec fn bearer_expiry(principal: &Principal) -> u64 {
    principal.expires_at
}

pub open spec fn bearer_requirement(
    principal: &Principal,
    permission: &str,
    result: Result<(), AuthError>,
) -> bool {
    permission_requirement(bearer_grants(principal)@, permission@, bearer_admin(principal), result)
}

pub open spec fn auth_refusal_rule(refusal: EvidenceRefusal, result: AuthError) -> bool {
    (result is Unauthenticated <==> refusal is Unauthenticated)
        && (result is Unavailable <==> refusal is Unavailable)
}

pub open spec fn bearer_introspection_rule(
    issuer: &str,
    resource: &str,
    service: Service,
    observation: &Introspection,
    now: u64,
    result: Result<Principal, AuthError>,
) -> bool {
    let resource_ok = observation.resource.is_none() || {
        let resources = observation.resource->Some_0@;
        exists |i: int| 0 <= i < resources.len() && (#[trigger] resources[i])@ == resource@
    };
    let subject_ok = observation.sub.is_some() && bounded_text_eligible(observation.sub->Some_0@, 512);
    let valid = observation.active && subject_ok
        && observation.iss.is_some() && observation.iss->Some_0@ == issuer@
        && observation.token_type.is_some() && observation.token_type->Some_0@ == "access"@
        && resource_ok && observation.exp.is_some() && observation.exp->Some_0 > now;
    match result {
        Err(AuthError::Unauthenticated) => !valid,
        Err(AuthError::Unavailable) => valid && observation.permissions.is_none(),
        Ok(principal) => valid && observation.permissions.is_some()
            && observation.sub == Some(bearer_subject(&principal))
            && observation.permissions == Some(bearer_grants(&principal))
            && observation.exp == Some(bearer_expiry(&principal))
            && (service is EventGateway && bearer_admin(&principal) == "cma-eg:admin"@),
        _ => false,
    }
}

}
