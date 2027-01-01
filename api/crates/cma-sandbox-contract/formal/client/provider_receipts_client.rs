use cma_sandbox_contract::provider_finality::validation::{
    check_finality, check_incarnation, check_provision,
};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_incarnation_scope_first(
    scope: &str,
    namespace: &str,
    name: &str,
    uid: &str,
    version: &str,
    identity: &str,
)
    requires scope.spec_bytes().len() != 64,
{
    let result = check_incarnation(scope, namespace, name, uid, 0, version, identity);
    assert(result matches Err(detail) && detail@ == "home provider scope is invalid"@); // checks runtime_provider_incarnation_rule with provider_receipts_client::check_incarnation_scope_first in provider_finality::incarnation_receipt_keeps_wire_scope_and_first_refusal
}

pub fn check_provision_preserves_incarnation(
    detail: &'static str,
    operation: &str,
    version: &str,
    request: &str,
    response: &str,
    handle: &str,
    name: &str,
    uid: &str,
) {
    let result = check_provision(Err(detail), operation, version, request, response, handle, (name, uid));
    assert(result == Err(detail)); // checks runtime_provision_receipt_rule with provider_receipts_client::check_provision_preserves_incarnation in provider_finality::provision_receipt_keeps_the_original_wire_fields_and_refusals
}

pub fn check_finality_preserves_provision(
    detail: &'static str,
    operation: &str,
    version: &str,
    response: &str,
    runtime_list: &str,
    pods_list: &str,
) {
    let result = check_finality(Err(detail), operation, version, response, runtime_list, pods_list);
    assert(result == Err(detail)); // checks runtime_finality_receipt_rule with provider_receipts_client::check_finality_preserves_provision in provider_finality::finality_receipt_keeps_original_provision_and_rejects_malformed_finality
}

}
