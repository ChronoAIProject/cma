use cma_sandbox_ops::runtime_proof_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_fleet_runtime_scope_rule(ids: Vec<String>, wanted: &str)
    requires runtime_scope_contains(ids@, 0, wanted@),
{
    let scope = RuntimeProofScope::fleet(ids);
    assert(runtime_proof_live(&scope).contains(wanted@)); // checks fleet_runtime_scope_rule with runtime_proof_scope::check_fleet_runtime_scope_rule in fleet_runtime_scope_rule
}

pub fn check_candidate_runtime_scope_rule(id: String) {
    let scope = RuntimeProofScope::for_candidate(id, false);
    assert(!runtime_proof_live(&scope).contains(id@)); // checks candidate_runtime_scope_rule with runtime_proof_scope::check_candidate_runtime_scope_rule in candidate_runtime_scope_rule
}

pub fn check_runtime_release_capacity_rule() {
    let scope = RuntimeProofScope::fleet(Vec::new());
    let capacity = scope.release_capacity();
    assert(capacity == 32); // checks runtime_release_capacity_rule with runtime_proof_scope::check_runtime_release_capacity_rule in runtime_release_capacity_rule
}

pub fn check_runtime_candidate_identity_rule(id: String) {
    let scope = RuntimeProofScope::for_candidate(id, true);
    let candidate = scope.candidate();
    assert(candidate.is_some() && candidate.unwrap()@ == id@); // checks runtime_candidate_identity_rule with runtime_proof_scope::check_runtime_candidate_identity_rule in runtime_candidate_identity_rule
}

pub fn check_runtime_scope_protects_rule(wanted: &str) {
    let scope = RuntimeProofScope::fleet(Vec::new());
    let protected = scope.protects(wanted);
    assert(!protected); // checks runtime_scope_protects_rule with runtime_proof_scope::check_runtime_scope_protects_rule in runtime_scope_protects_rule
}

pub fn check_runtime_release_status_rule() {
    proof { reveal_strlit("sandbox"); reveal_strlit("foreign"); }
    let use_before = release_status(1, true, Some("sandbox"), ReleaseRequest::Use("sandbox"));
    assert(use_before);
    let at_deadline = release_status(1, false, Some("sandbox"), ReleaseRequest::Use("sandbox"));
    assert(!at_deadline); // checks runtime_release_status_rule with runtime_proof_scope::check_runtime_release_status_rule in public_runtime_proof_expires_and_cannot_be_reused_for_other_sandbox
    let exhausted = release_status(0, false, Some("sandbox"), ReleaseRequest::CandidateExpired("sandbox"));
    assert(!exhausted);
    let foreign = release_status(1, false, Some("sandbox"), ReleaseRequest::CandidateExpired("foreign"));
    assert(!foreign);
    let fleet = release_status(0, false, None, ReleaseRequest::FleetExpired);
    assert(fleet);
}
}
