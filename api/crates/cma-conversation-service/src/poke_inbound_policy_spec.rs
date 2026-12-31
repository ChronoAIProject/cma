verus! {

pub open spec fn poke_target_rule(expected: &str, target: Option<&str>, allowed: bool) -> bool {
    allowed <==> (target matches Some(actual) && actual@ == expected@)
}

pub open spec fn poke_peer_rule(local: &str, sender: &str, receiver: &str, allowed: bool) -> bool {
    allowed <==> (sender@ != local@ && receiver@ == local@)
}

}
