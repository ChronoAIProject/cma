use cma_sandbox_adapter::acp_ownership::{
    captured_acp_owner_allows_write, captured_revocation_plan, CapturedRevocation,
};
use vstd::prelude::*;

verus! {

pub fn check_captured_acp_owner(current: Option<bool>) {
    let allowed = captured_acp_owner_allows_write(current);
    assert(!allowed == (current == Some(false))); // checks captured_acp_owner_rule with check_captured_acp_owner in acp_ownership::only_an_expired_captured_owner_refuses
    let legacy = captured_acp_owner_allows_write(None);
    let active = captured_acp_owner_allows_write(Some(true));
    let expired = captured_acp_owner_allows_write(Some(false));
    assert(legacy && active && !expired);
}

pub fn check_captured_revocation_plan(observed: Option<u8>) {
    let result = captured_revocation_plan(observed);
    assert({ // checks captured_revocation_plan_rule with check_captured_revocation_plan in acp_ownership::no_owner_leaves_revocation_pending
        &&& (result is Legacy) == (observed is None)
        &&& match result {
            CapturedRevocation::Captured(original) => observed == Some(original),
            CapturedRevocation::Legacy => true,
        }
    });
    let ownerless = captured_revocation_plan::<u8>(None);
    let owned = captured_revocation_plan(Some(42u8));
    assert(ownerless is Legacy && owned == CapturedRevocation::Captured(42u8));
}

}
