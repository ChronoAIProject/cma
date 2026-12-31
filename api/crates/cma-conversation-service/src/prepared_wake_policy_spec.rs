verus! {

pub open spec fn prepared_handoff_available_rule(held: usize, available: bool) -> bool {
    available <==> held < 1024
}

pub open spec fn prepared_bucket_owned_rule(owned: &[u16], bucket: u16, retain: bool) -> bool {
    retain <==> exists|i: int| 0 <= i < owned@.len() && #[trigger] owned@[i] == bucket
}

pub open spec fn prepared_wake_route_rule<P>(
    observed: &WakeRoute<P>,
    plan: &WakePlan<P>,
) -> bool {
    match plan {
        WakePlan::Forward(peer) => observed == WakeRoute::Peer(*peer),
        WakePlan::Hold { notify: true, log_missing_owner: false } => observed is Local,
        WakePlan::Hold { notify: false, log_missing_owner: true } => observed is NoOwner || observed is NoCurrentView,
        WakePlan::Hold { notify: false, log_missing_owner: false } => observed is Unrouted,
        WakePlan::Hold { notify: true, log_missing_owner: true } => false,
    }
}

}
