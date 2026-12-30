use cma_sandbox_domain::removal::*;

verus! {

pub fn check_removal_identity(input: RemovalLease<'_>)
    requires input.originating_fence > input.authority_fence,
{
    let valid = valid_removal_lease(input);
    assert(!valid); // checks removal_lease_result with check_removal_identity in removal_identity::removal_requires_its_custody_and_accepts_the_deadline_boundary
}

pub fn check_removal_restart_deadline(input: RemovalLease<'_>)
    requires removal_lease_result(input, true),
        input.originating_fence <= input.authority_fence,
{
    let before = removal_restart_due(input, 60, 59);
    assert(!before); // checks removal_restart_result with check_removal_restart_deadline in removal_identity::removal_requires_its_custody_and_accepts_the_deadline_boundary
    let on_time = removal_restart_due(input, 60, 60);
    assert(on_time);
}

pub fn check_removal_prefix() {
    let input: &[u8] = b"ab";
    assert(!removal_prefix_result(input@, b"a"@, Some(input))); // checks removal_prefix_result with check_removal_prefix in removal_identity::removal_identity_is_exact_and_canonical
}

pub fn check_removal_number(tail: &[u8], revision: u64, origin: u64)
    requires !has_prefix(tail@, b":remove:"@), !has_prefix(tail@, b":remove-after:"@),
{
    assert(!removal_number_result(tail@, revision, origin, true)); // checks removal_number_result with check_removal_number in removal_identity::removal_identity_is_exact_and_canonical
}

pub fn check_canonical_removal_number(bytes: &[u8], wrong: u64)
    requires bytes@.len() == 1, decimal_value(bytes@, 1) != wrong as int,
{
    assert(!canonical_removal_number_result(bytes@, Some(wrong))); // checks canonical_removal_number_result with check_canonical_removal_number in removal_identity::removal_identity_is_exact_and_canonical
}

pub fn check_removal_overflow(bytes: &[u8])
    requires !canonical_removal_number_bytes(bytes@),
{
    assert(!removal_overflow_result(bytes@, Some(0))); // checks removal_overflow_result with check_removal_overflow in removal_identity::removal_identity_is_exact_and_canonical
}

}
