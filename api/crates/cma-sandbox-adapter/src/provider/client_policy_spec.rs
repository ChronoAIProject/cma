verus! {

pub open spec fn cleanup_preflight_rule<A, R>(
    authority: Option<A>, reclaimer: Option<R>, selection: Option<(A, R)>,
) -> bool {
    &&& (selection is Some) <==> (authority is Some && reclaimer is Some)
    &&& (selection is Some) ==> selection->Some_0 == (authority->Some_0, reclaimer->Some_0)
}

pub open spec fn cleanup_authority_rule(verification: Option<bool>, allowed: bool) -> bool {
    allowed == (verification is None || verification == Some(true))
}

pub open spec fn cleanup_delete_route_rule<R, H>(
    reclaimer: Option<R>, handle: H, route: CleanupDeleteRoute<R, H>,
) -> bool {
    &&& (route is Fenced) <==> (reclaimer is Some)
    &&& match route {
        CleanupDeleteRoute::Fenced(selected, target) => {
            selected == reclaimer->Some_0 && target == handle
        }
        CleanupDeleteRoute::Unfenced(target) => target == handle,
    }
}

}
