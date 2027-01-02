verus! {

pub open spec fn cold_provision_owner_rule(owner: Option<String>, fallback: &str, chosen: String) -> bool {
    &&& (owner matches Some(member) ==> chosen@ == member@)
    &&& (owner is None ==> chosen@ == fallback@)
}

pub open spec fn cold_target_wake_rule(status: WarmPoolStatus, wake: bool) -> bool {
    wake <==> !(status is Active)
}

}
