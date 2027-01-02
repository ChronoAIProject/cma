use cma_sandbox_domain::sandbox_service_validation::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_sandbox_service_grant(grant: ServiceGrant<'_>) {
    let ghost unchanged = grant.floor == grant.previous_floor;
    let checked = sandbox_service_grant(grant);
    assert(unchanged ==> checked is Err); // checks sandbox_service_grant_result with check_sandbox_service_grant in sandbox_service_validation::sandbox_service_grant_checks_authority_time_and_total
}

pub fn check_sandbox_additional_service(service: &str) {
    let allowed = sandbox_additional_service(service);
    assert(service.spec_bytes().len() > 256 ==> !allowed); // checks sandbox_additional_service_result with check_sandbox_additional_service in sandbox_service_validation::sandbox_service_names_keep_both_historical_grammars
}

pub fn check_sandbox_runtime_service(service: &str) {
    let allowed = sandbox_runtime_service(service);
    assert(service.spec_bytes().len() > 512 ==> !allowed); // checks sandbox_runtime_service_result with check_sandbox_runtime_service in sandbox_service_validation::sandbox_service_names_keep_both_historical_grammars
}

pub fn check_sandbox_service_pair(first: &str, second: &str) {
    let ordered = sandbox_service_pair(first, second);
    assert(first.spec_bytes() == second.spec_bytes() ==> !ordered); // checks sandbox_service_pair_result with check_sandbox_service_pair in sandbox_service_validation::sandbox_service_names_keep_both_historical_grammars
}

pub fn check_sandbox_service_count(prior: usize, additional: usize) {
    let total = sandbox_service_count(prior, additional);
    assert(prior == 32 && additional == 0 ==> total == Some(32usize)); // checks sandbox_service_count_result with check_sandbox_service_count in sandbox_service_validation::sandbox_service_grant_checks_authority_time_and_total
    assert(prior as int + additional as int > 32 ==> total is None);
}

pub fn check_sandbox_service_scope_identity(managed: bool, revision: u64, owner: &str, author: &str) {
    let valid = sandbox_service_scope_identity(managed, revision, owner, author);
    assert(revision == 0 ==> !valid); // checks sandbox_service_scope_identity_result with check_sandbox_service_scope_identity in sandbox_service_validation::sandbox_service_scope_binds_owner_time_and_generation
}

pub fn check_sandbox_service_scope_stamps(bound: &str, authorized: &str, created: &str, updated: &str) {
    let valid = sandbox_service_scope_stamps(bound, authorized, created, updated);
    assert(cma_types::clock::utc_text_result(authorized, None) ==> !valid); // checks sandbox_service_scope_stamps_result with check_sandbox_service_scope_stamps in sandbox_service_validation::sandbox_service_scope_binds_owner_time_and_generation
}

pub fn check_sandbox_service_scope_floor(floor: u64, reserved: u64, prior: Option<u64>) {
    let valid = sandbox_service_scope_floor(floor, reserved, prior);
    assert(prior == Some(floor) ==> !valid); // checks sandbox_service_scope_floor_result with check_sandbox_service_scope_floor in sandbox_service_validation::sandbox_service_scope_binds_owner_time_and_generation
    assert(floor == reserved && floor > 0 && prior is None ==> valid);
}

}
