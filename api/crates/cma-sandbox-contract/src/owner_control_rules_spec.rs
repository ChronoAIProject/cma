verus! {

pub open spec fn owner_route_rule(target: Option<&str>, owner_present: bool) -> bool {
    !(target is None || owner_present)
}

}
