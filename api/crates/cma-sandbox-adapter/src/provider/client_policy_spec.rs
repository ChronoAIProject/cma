verus! {

pub open spec fn cleanup_preflight_rule<A, R>(
    authority: Option<A>, reclaimer: Option<R>, selection: Option<(A, R)>,
) -> bool {
    selection == match (authority, reclaimer) {
        (Some(authority), Some(reclaimer)) => Some((authority, reclaimer)),
        _ => None,
    }
}

pub open spec fn cleanup_authority_rule(verification: Option<bool>, allowed: bool) -> bool {
    allowed == (verification is None || verification == Some(true))
}

pub open spec fn cleanup_delete_route_rule<R, H>(
    reclaimer: Option<R>, handle: H, route: CleanupDeleteRoute<R, H>,
) -> bool {
    route == match reclaimer {
        Some(reclaimer) => CleanupDeleteRoute::Fenced(reclaimer, handle),
        None => CleanupDeleteRoute::Unfenced(handle),
    }
}

}
