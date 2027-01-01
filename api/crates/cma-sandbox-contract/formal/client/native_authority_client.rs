use cma_sandbox_contract::native_authority::{
    ClaimField, CleanupRefusal, claim_requests_agree, cleanup_decision, same_claim_fields,
};
use cma_sandbox_contract::native_pool::NativePoolMember;
use vstd::prelude::*;

verus! {

pub fn check_native_claim_identity(left: &[ClaimField<'_>], right: &[ClaimField<'_>], port: usize)
    requires
        port < left@.len(),
        port < right@.len(),
        match (left@[port as int], right@[port as int]) {
            (ClaimField::Text(a), ClaimField::Text(b)) => a@ != b@,
            _ => false,
        },
{
    let matches = same_claim_fields(left, right);
    assert(!matches); // checks native_claim_identity with native_authority_client::check_native_claim_identity in boundary::native_authority::claim_identity_preserves_boundaries_and_order
}

pub fn check_concrete_claim_identity() {
    let left = [ClaimField::Count(1)];
    let equal = [ClaimField::Count(1)];
    let other = [ClaimField::Number(1), ClaimField::Count(1)];
    let matches = same_claim_fields(&left, &equal);
    assert(matches);
    let matches = same_claim_fields(&left, &other);
    assert(!matches);
}

pub fn check_claim_request_agrees(current: &[ClaimField<'_>]) {
    let allowed = claim_requests_agree(None, current);
    assert(allowed); // checks claim_request_agrees with native_authority_client::check_claim_request_agrees in boundary::native_pool::claim_identity_preserves_boundaries_and_order
}

pub fn check_cleanup_refusal(recorded: &[ClaimField<'_>], current: &[ClaimField<'_>], members: &[NativePoolMember])
    requires
        !cma_sandbox_contract::native_authority::same_native_claim_fields(recorded, current),
        !cma_sandbox_contract::native_pool::cleanup_names_distinct(members@),
{
    let result = cleanup_decision(Some(recorded), current, members);
    assert(result == Err(CleanupRefusal::InvalidAuthority)); // checks cleanup_refusal with native_authority_client::check_cleanup_refusal in boundary::native_pool::cleanup_preserves_authority_and_refuses_invalid_data_before_repeated_names
}

}
