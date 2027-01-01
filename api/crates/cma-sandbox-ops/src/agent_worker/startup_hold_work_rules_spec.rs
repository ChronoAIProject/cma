verus! {

pub open spec fn startup_hold_before_rollback_rule(
    eligible: bool,
    now: Option<i64>,
    deadline: Option<i64>,
    result: bool,
) -> bool {
    result <==> eligible && now.is_some() && deadline.is_some() && now->Some_0 < deadline->Some_0
}

}
