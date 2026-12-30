use cma_sandbox_adapter::{body_chunk_fits, declared_body_fits, proof_status, ProofStatus};
use vstd::prelude::*;

verus! {

pub fn check_capacity_proof_status(status: u16) {
    let actual = proof_status(status);
    let first = proof_status(200);
    let last = proof_status(299);
    let redirect = proof_status(300);
    let bad_request = proof_status(400);
    let missing = proof_status(404);
    let conflict = proof_status(409);
    let unavailable = proof_status(500);
    let unsupported = proof_status(501);
    assert(((actual is Success) == (200 <= status < 300))
        && ((actual is Unsupported) == (status == 404 || status == 501))
        && ((actual is IdentityConflict) == (status == 400 || status == 409))
        && first is Success && last is Success && redirect is Unavailable
        && bad_request is IdentityConflict && missing is Unsupported && conflict is IdentityConflict
        && unavailable is Unavailable && unsupported is Unsupported); // checks capacity_proof_status_rule with hosted_capacity_proof::check_capacity_proof_status in hosted::provider_transport::capacity_proof::tests::capacity_proof_bounds_and_status_preserve_exact_limits
}

pub fn check_capacity_proof_declared_body(length: Option<u64>) {
    let actual = declared_body_fits(length);
    let absent = declared_body_fits(None);
    let exact = declared_body_fits(Some(262_144));
    let too_large = declared_body_fits(Some(262_145));
    assert(actual == (match length { Some(n) => n <= 262_144, None => true })
        && absent && exact && !too_large); // checks capacity_proof_declared_body_rule with hosted_capacity_proof::check_capacity_proof_declared_body in hosted::provider_transport::capacity_proof::tests::capacity_proof_bounds_and_status_preserve_exact_limits
}

pub fn check_capacity_proof_chunk(retained: usize, incoming: usize) {
    let actual = body_chunk_fits(retained, incoming);
    let exact = body_chunk_fits(262_143, 1);
    let empty = body_chunk_fits(262_144, 0);
    let beyond = body_chunk_fits(262_144, 1);
    let large = body_chunk_fits(usize::MAX, 1);
    assert(actual == (incoming == 0 || retained as int + incoming as int <= 262_144)
        && exact && empty && !beyond && !large); // checks capacity_proof_chunk_rule with hosted_capacity_proof::check_capacity_proof_chunk in hosted::provider_transport::capacity_proof::tests::capacity_proof_bounds_and_status_preserve_exact_limits
}

}
