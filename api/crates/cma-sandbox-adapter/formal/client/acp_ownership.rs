use cma_sandbox_adapter::acp_ownership::captured_acp_owner_allows_write;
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

}
