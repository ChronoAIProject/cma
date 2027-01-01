use cma_runtime_wire::provider_finality::{digest, identifier};

use super::provider_handle_matches;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("validation_spec.rs");

// Rule — Validate the recorded scope before checking all incarnation fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_provider_incarnation_rule(
    scope, namespace, name, uid, generation, version, identity, result,
)))]
pub fn check_incarnation(
    scope: &str,
    namespace: &str,
    name: &str,
    uid: &str,
    generation: i64,
    version: &str,
    identity: &str,
) -> Result<(), &'static str> {
    if !digest(scope) {
        return Err("home provider scope is invalid");
    }
    if !identifier(namespace)
        || !identifier(name)
        || !identifier(uid)
        || generation <= 0
        || !identifier(version)
        || !digest(identity)
    {
        return Err("provider finality receipt has invalid bound identity");
    }
    Ok(())
}

// Rule — Keep the original incarnation refusal and require the exact provision fields and handle.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_provision_receipt_rule(
    incarnation, operation, pre_dispatch_version, request, response, handle, coordinates, result,
)))]
pub fn check_provision(
    incarnation: Result<(), &'static str>,
    operation: &str,
    pre_dispatch_version: &str,
    request: &str,
    response: &str,
    handle: &str,
    coordinates: (&str, &str),
) -> Result<(), &'static str> {
    incarnation?;
    if !identifier(operation)
        || !identifier(pre_dispatch_version)
        || !digest(request)
        || !digest(response)
        || !provider_handle_matches(handle, coordinates.0, coordinates.1)
    {
        return Err("provider finality receipt has invalid bound identity");
    }
    Ok(())
}

// Rule — Keep the original provision refusal and require the exact finality fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_finality_receipt_rule(
    provision, operation, version, response, runtime_list_version, pods_list_version, result,
)))]
pub fn check_finality(
    provision: Result<(), &'static str>,
    operation: &str,
    version: &str,
    response: &str,
    runtime_list_version: &str,
    pods_list_version: &str,
) -> Result<(), &'static str> {
    provision?;
    if !identifier(operation)
        || !identifier(version)
        || !digest(response)
        || !identifier(runtime_list_version)
        || !identifier(pods_list_version)
    {
        return Err("provider finality receipt has invalid bound identity");
    }
    Ok(())
}
