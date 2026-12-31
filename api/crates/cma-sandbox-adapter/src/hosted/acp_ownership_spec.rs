verus! {

pub open spec fn captured_acp_owner_rule(current: Option<bool>, allowed: bool) -> bool {
    allowed == (current is None || current->Some_0)
}

}
