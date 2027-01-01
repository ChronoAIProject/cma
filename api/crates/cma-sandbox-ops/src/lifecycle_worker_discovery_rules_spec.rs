verus! {

pub open spec fn discovery_recovery_required_rule(wake: DiscoveryWake, result: bool) -> bool {
    result <==> wake is Membership
}

}
