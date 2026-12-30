use crate::permissions::permission_requirement;
use vstd::string::StringSliceAdditionalSpecFns;
verus! {

pub closed spec fn service_key_admin(principal: &ServiceKeyPrincipal) -> Seq<char> {
    principal.admin_permission@
}

pub closed spec fn service_key_grants(principal: &ServiceKeyPrincipal) -> Vec<String> {
    principal.permissions
}

pub open spec fn service_key_requirement(
    principal: &ServiceKeyPrincipal,
    permission: &str,
    result: Result<(), AuthError>,
) -> bool {
    permission_requirement(service_key_grants(principal)@, permission@, service_key_admin(principal), result)
}

pub open spec fn service_key_token_classification(token: &str, result: bool) -> bool {
    prefix::service_key_prefix(token.spec_bytes(), result)
}

}
