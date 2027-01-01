use cma_sandbox_adapter::hosted_acp_identity_policy::*;
use vstd::prelude::*;

verus! {

pub fn register(admitted: bool, entries: usize, duplicate: Option<bool>) {
    let value = pending_registration_allowed(admitted, entries, duplicate);
    let legacy = pending_registration_allowed(false,128,Some(true));
    let available = pending_registration_allowed(true,127,Some(false));
    let full = pending_registration_allowed(true,128,None);
    let occupied = pending_registration_allowed(true,4,Some(true));
    assert(value == (!admitted || (entries != 128 && duplicate == Some(false))) && legacy && available && !full && !occupied); // checks pending_registration_rule with acp_identity_policy::register in acp_identity_policy::original_pending_and_correlation_bounds
}

pub fn descriptor(bytes: usize) {
    let value = descriptor_layout_expansion(bytes);
    let regular = descriptor_layout_expansion(25);
    let overflow = descriptor_layout_expansion(usize::MAX);
    assert((match value { Some(size) => size as int == 4 * bytes as int, None => 4 * bytes as int > usize::MAX as int }) && regular == Some(100) && overflow is None); // checks descriptor_layout_expansion_rule with acp_identity_policy::descriptor in acp_identity_policy::original_pending_and_correlation_bounds
}

pub fn handshake(total: usize, bytes: usize) {
    let value = handshake_descriptor_add(total, bytes);
    let regular = handshake_descriptor_add(5,7);
    let overflow = handshake_descriptor_add(usize::MAX,1);
    assert((match value { Some(size) => size as int == total as int + bytes as int, None => total as int + bytes as int > usize::MAX as int }) && regular == Some(12) && overflow is None); // checks handshake_descriptor_add_rule with acp_identity_policy::handshake in acp_identity_policy::original_pending_and_correlation_bounds
}

pub fn rpc(namespace: usize) {
    let value = rpc_correlation_bytes(namespace);
    let short = rpc_correlation_bytes(10);
    let long = rpc_correlation_bytes(100);
    let overflow = rpc_correlation_bytes(usize::MAX);
    assert((match value { Some(size) => size as int == if namespace as int + 32 < 77 { 77 } else { namespace as int + 32 }, None => namespace as int + 32 > usize::MAX as int }) && short == Some(77) && long == Some(132) && overflow is None); // checks rpc_correlation_bytes_rule with acp_identity_policy::rpc in acp_identity_policy::original_pending_and_correlation_bounds
}

}
