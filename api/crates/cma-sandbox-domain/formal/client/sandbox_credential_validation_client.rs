use cma_sandbox_domain::{
    lease::ActiveOpLease,
    sandbox_credential_validation::*,
    status::SandboxStatus,
};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_retirement_credential_route(status: SandboxStatus, held: Option<&ActiveOpLease>, managed: bool) {
    let valid = retirement_credential_route(status, held, managed);
    assert(status is Retiring && held is Some && managed ==> valid); // checks retirement_credential_route_result with check_retirement_credential_route in sandbox_credential_validation::retirement_credential_requires_live_managed_operation_and_original_consent
    assert(held is None ==> !valid);
}

pub fn check_retirement_credential_admission(
    newer: u64, scope: &[u8; 32], previous: Option<u64>, updated: bool,
    candidate: RetirementCredential<'_>,
) {
    let ghost candidate_generation = candidate.generation;
    let ghost candidate_scope = candidate.scope@;
    let valid = retirement_credential_admission(newer, scope, previous, updated, candidate);
    assert(candidate_generation is None && previous is Some ==> !valid); // checks retirement_credential_admission_result with check_retirement_credential_admission in sandbox_credential_validation::retirement_credential_requires_live_managed_operation_and_original_consent
    assert(candidate_generation == Some(8u64) && previous == Some(8u64) && updated && candidate_scope == scope@ ==> valid);
}

pub fn check_sandbox_credential_source(source: CredentialSource<'_>) {
    let valid = sandbox_credential_source(source);
    assert(source is Managed ==> valid); // checks sandbox_credential_source_result with check_sandbox_credential_source in sandbox_credential_validation::credential_sources_preserve_binding_and_provided_receipts
    assert((source matches CredentialSource::Binding { identifier_valid, .. } && !identifier_valid) ==> !valid);
}

pub fn check_supplied_credential_key(key: &[u8], expected: &[u8]) {
    let valid = supplied_credential_key(key, expected);
    assert(key@.len() != 73 ==> !valid); // checks supplied_credential_key_result with check_supplied_credential_key in sandbox_credential_validation::credential_sources_preserve_binding_and_provided_receipts
    assert(expected@.len() == 63 ==> !valid);
}

pub fn check_sandbox_credential_accepts(source: CredentialSource<'_>, authority: RecordedCredential<'_>) {
    let valid = sandbox_credential_accepts(source, authority);
    assert(source is Managed ==> valid == (authority.expiry.spec_bytes().len() > 0)); // checks sandbox_credential_accepts_result with check_sandbox_credential_accepts in sandbox_credential_validation::credential_sources_preserve_binding_and_provided_receipts
    assert(!(source is Managed) && authority.provider_version != 1 ==> !valid);
}

pub fn check_sandbox_credential_authority(source: CredentialSource<'_>, authority: RecordedCredential<'_>, reserved: u64) {
    let valid = sandbox_credential_authority(source, authority, reserved);
    assert(authority.generation > reserved ==> !valid); // checks sandbox_credential_authority_result with check_sandbox_credential_authority in sandbox_credential_validation::credential_state_preserves_delivery_generation_and_debt
    assert(authority.grant_fingerprint.spec_bytes().len() != 64 ==> !valid);
}

pub fn check_sandbox_credential_access(source: CredentialSource<'_>, grants: &[u8], scope: Option<&u8>) {
    let valid = sandbox_credential_access(source, grants, scope);
    assert(source is Managed ==> valid); // checks sandbox_credential_access_result with check_sandbox_credential_access in sandbox_credential_validation::credential_state_preserves_delivery_generation_and_debt
    assert(!(source is Managed) && scope is Some ==> !valid);
}

pub fn check_sandbox_credential_delivery(delivered: bool, current: Option<&u8>, pending: Option<u64>, reserved: u64) {
    let valid = sandbox_credential_delivery(delivered, current, pending, reserved);
    assert(delivered && current is None ==> !valid); // checks sandbox_credential_delivery_result with check_sandbox_credential_delivery in sandbox_credential_validation::credential_state_preserves_delivery_generation_and_debt
    assert(!delivered && current is None && pending is None ==> valid);
}

pub fn check_sandbox_credential_debt(debt: &str, current: Option<&str>, pending: Option<&str>) {
    let valid = sandbox_credential_debt(debt, current, pending);
    assert((pending matches Some(key) && key@ == debt@) ==> !valid); // checks sandbox_credential_debt_result with check_sandbox_credential_debt in sandbox_credential_validation::credential_state_preserves_delivery_generation_and_debt
}

pub fn check_sandbox_credential_work(fence: u64, installation: Option<&str>) {
    let valid = sandbox_credential_work(fence, installation);
    assert(fence == 0 ==> !valid); // checks sandbox_credential_work_result with check_sandbox_credential_work in sandbox_credential_validation::credential_state_preserves_delivery_generation_and_debt
    assert(fence > 0 && installation is None ==> valid);
}

pub fn check_sandbox_retirement_recovery(
    status: SandboxStatus,
    held: Option<&ActiveOpLease>,
    managed: bool,
    recovery: Option<RecordedRetirementRecovery<'_>>,
) {
    let ghost retained = recovery is Some;
    let valid = sandbox_retirement_recovery(status, held, managed, recovery);
    assert(retained && held is None ==> !valid); // checks sandbox_retirement_recovery_result with check_sandbox_retirement_recovery in sandbox_credential_validation::sandbox_retirement_keeps_the_optional_original_recovery
    assert(!retained ==> valid);
}

}
