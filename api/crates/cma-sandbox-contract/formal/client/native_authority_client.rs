use cma_sandbox_contract::native_authority::{ClaimField, same_claim_fields};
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

}
