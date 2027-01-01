verus! {

pub open spec fn socket_write_scope_rule(observed: Option<bool>, route: WriteScopeRoute) -> bool {
    route == match observed {
        None => WriteScopeRoute::Missing,
        Some(false) => WriteScopeRoute::Foreign,
        Some(true) => WriteScopeRoute::Owned,
    }
}

pub open spec fn socket_frame_owner_rule(owned: bool, allowed: bool) -> bool {
    allowed <==> owned
}

pub open spec fn socket_outgoing_route_rule(admitted: bool, charged: bool, owned: Option<bool>, allowed: bool) -> bool {
    allowed <==> (!admitted && !charged) || (admitted && charged && owned == Some(true))
}

}
