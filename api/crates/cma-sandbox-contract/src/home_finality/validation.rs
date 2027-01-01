//! Check the exact retained acknowledgement fields and Home scope.

use cma_runtime_wire::provider_finality::{digest, identifier};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("validation_spec.rs");

// Rule — Refuse a different recorded provider scope before checking creation acknowledgement fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_provision_fields_rule(
    recorded_scope, attachment_scope, operation, version, response, result,
)))]
pub fn check_home_provision(
    recorded_scope: &str,
    attachment_scope: Option<&str>,
    operation: &str,
    version: &str,
    response: &str,
) -> Result<(), &'static str> {
    if let Some(scope) = attachment_scope {
        if scope != recorded_scope {
            return Err("home creation receipt has another provider scope");
        }
    }
    if !identifier(operation) || !identifier(version) || !digest(response) {
        return Err("original home creation acknowledgement is invalid");
    }
    Ok(())
}

// Rule — Check the original Delete operation, resource version and response digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_delete_fields_rule(
    operation, version, response, result,
)))]
pub fn check_home_delete(
    operation: &str,
    version: &str,
    response: &str,
) -> Result<(), &'static str> {
    if !identifier(operation) || !identifier(version) || !digest(response) {
        return Err("home delete acknowledgement is invalid");
    }
    Ok(())
}

// Rule — Match the recorded absence observation against the digest of the exact Delete acknowledgement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_absence_fields_rule(
    recorded, expected, result,
)))]
pub fn check_home_absence(recorded: &str, expected: &str) -> Result<(), &'static str> {
    if recorded != expected {
        return Err("home claim absence observation does not match its original acknowledgement");
    }
    Ok(())
}

// Rule — Bind the validated provision to the same operation, full legacy request and exact provider scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires home_original_has_one_answer(validated, recorded_operation, requested_operation, compare_request),
    ensures home_original_match_rule(
        validated, recorded_operation, requested_operation, native_authority, requested_scope,
        recorded_scope, compare_request, result,
    ),
))]
pub fn matches_home_original<F: FnOnce() -> bool>(
    validated: bool,
    recorded_operation: &str,
    requested_operation: &str,
    native_authority: bool,
    requested_scope: Option<&str>,
    recorded_scope: &str,
    compare_request: F,
) -> bool {
    validated
        && recorded_operation == requested_operation
        && compare_request()
        && !native_authority
        && matches!(requested_scope, Some(scope) if scope == recorded_scope)
}
