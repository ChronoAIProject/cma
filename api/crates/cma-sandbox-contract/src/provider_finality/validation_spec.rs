use cma_runtime_wire::provider_finality::{
    provider_finality_digest_rule, provider_finality_identifier_rule,
};
use vstd::string::StringSliceAdditionalSpecFns;

use super::provider_handle_matches_rule;

verus! {

pub open spec fn runtime_provider_incarnation_rule(
    scope: &str,
    namespace: &str,
    name: &str,
    uid: &str,
    generation: i64,
    version: &str,
    identity: &str,
    result: Result<(), &str>,
) -> bool {
    if !provider_finality_digest_rule(scope.spec_bytes()) {
        result matches Err(detail) && detail@ == "home provider scope is invalid"@
    } else if provider_finality_identifier_rule(namespace@)
        && provider_finality_identifier_rule(name@)
        && provider_finality_identifier_rule(uid@)
        && generation > 0
        && provider_finality_identifier_rule(version@)
        && provider_finality_digest_rule(identity.spec_bytes())
    {
        result is Ok
    } else {
        result matches Err(detail) && detail@ == "provider finality receipt has invalid bound identity"@
    }
}

pub open spec fn runtime_provision_receipt_rule(
    incarnation: Result<(), &str>,
    operation: &str,
    pre_dispatch_version: &str,
    request: &str,
    response: &str,
    handle: &str,
    coordinates: (&str, &str),
    result: Result<(), &str>,
) -> bool {
    if incarnation is Err {
        result == incarnation
    } else if provider_finality_identifier_rule(operation@)
        && provider_finality_identifier_rule(pre_dispatch_version@)
        && provider_finality_digest_rule(request.spec_bytes())
        && provider_finality_digest_rule(response.spec_bytes())
        && provider_handle_matches_rule(handle, coordinates.0, coordinates.1)
    {
        result is Ok
    } else {
        result matches Err(detail) && detail@ == "provider finality receipt has invalid bound identity"@
    }
}

pub open spec fn runtime_finality_receipt_rule(
    provision: Result<(), &str>,
    operation: &str,
    version: &str,
    response: &str,
    runtime_list_version: &str,
    pods_list_version: &str,
    result: Result<(), &str>,
) -> bool {
    if provision is Err {
        result == provision
    } else if provider_finality_identifier_rule(operation@)
        && provider_finality_identifier_rule(version@)
        && provider_finality_digest_rule(response.spec_bytes())
        && provider_finality_identifier_rule(runtime_list_version@)
        && provider_finality_identifier_rule(pods_list_version@)
    {
        result is Ok
    } else {
        result matches Err(detail) && detail@ == "provider finality receipt has invalid bound identity"@
    }
}

}
