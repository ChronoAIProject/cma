verus! {

pub open spec fn poke_recent_wake_rule<T>(
    warm_pool: bool,
    recent: &Option<T>,
    next: &Result<Option<T>, ()>,
) -> bool {
    match next {
        Ok(Some(until)) => warm_pool && recent == &Some(*until),
        Ok(None) => recent is None,
        Err(()) => !warm_pool && recent is Some,
    }
}

pub open spec fn poke_route_rule(
    view_owner: Option<Option<&str>>,
    local: &str,
    peer_installed: bool,
    route: WakeRoute<&str>,
) -> bool {
    match route {
        WakeRoute::NoCurrentView => view_owner is None,
        WakeRoute::NoOwner => view_owner == Some(None),
        WakeRoute::Local => (view_owner matches Some(Some(owner)) && owner@ == local@),
        WakeRoute::Peer(peer) => peer_installed && (
            view_owner matches Some(Some(owner)) && owner@ != local@ && owner@ == peer@
        ),
        WakeRoute::Unrouted => !peer_installed && (
            view_owner matches Some(Some(owner)) && owner@ != local@
        ),
    }
}

pub open spec fn poke_delivered_rule(status: u16, delivered: bool) -> bool {
    delivered <==> status == 204
}

}
