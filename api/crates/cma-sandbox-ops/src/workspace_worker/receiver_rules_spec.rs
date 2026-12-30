verus! {

pub open spec fn workspace_receiver_parent_rule(status: &str, result: bool) -> bool {
    result == set!["active"@, "provisioning"@].contains(status@)
}

pub open spec fn workspace_receiver_handle_rule(expected: &str, confirmed: &str, result: bool) -> bool {
    result == (expected@ == confirmed@)
}

pub open spec fn workspace_receiver_lease_rule(now_to_deadline: Ordering, result: bool) -> bool {
    (!result) == (now_to_deadline == Ordering::Equal || now_to_deadline == Ordering::Greater)
}

}
