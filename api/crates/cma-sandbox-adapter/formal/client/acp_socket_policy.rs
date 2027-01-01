use cma_sandbox_adapter::hosted_acp_socket_policy::*;
use vstd::prelude::*;

verus! {

pub fn write_scope(observed: Option<bool>) {
    let route = write_scope_route(observed);
    let missing = write_scope_route(None);
    let foreign = write_scope_route(Some(false));
    let owned = write_scope_route(Some(true));
    assert((match route { // checks socket_write_scope_rule with acp_socket_policy::write_scope in acp_socket_policy::original_socket_custody_routes
        WriteScopeRoute::Missing => observed is None,
        WriteScopeRoute::Foreign => observed == Some(false),
        WriteScopeRoute::Owned => observed == Some(true),
    }) && missing is Missing && foreign is Foreign && owned is Owned);
}

pub fn frame(owned: bool) {
    let observed = socket_frame_owned(owned);
    let allowed = socket_frame_owned(true);
    let foreign = socket_frame_owned(false);
    assert(observed == owned && allowed && !foreign); // checks socket_frame_owner_rule with acp_socket_policy::frame in acp_socket_policy::original_socket_custody_routes
}

pub fn outgoing(admitted: bool, charged: bool, owned: Option<bool>) {
    let observed = outgoing_socket_matches(admitted, charged, owned);
    let legacy = outgoing_socket_matches(false, false, None);
    let admitted_frame = outgoing_socket_matches(true, true, Some(true));
    let downgrade = outgoing_socket_matches(true, false, None);
    let foreign = outgoing_socket_matches(true, true, Some(false));
    assert(observed == ((!admitted && !charged) || (admitted && charged && owned == Some(true))) && legacy && admitted_frame && !downgrade && !foreign); // checks socket_outgoing_route_rule with acp_socket_policy::outgoing in acp_socket_policy::original_socket_custody_routes
}

}
