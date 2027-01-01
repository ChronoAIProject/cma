verus! {

pub open spec fn subscription_account_rule(previous: Option<usize>, allowed: bool) -> bool {
    allowed <==> previous is None || previous is Some && 1 <= previous->0 <= 256
}

pub open spec fn subscription_warm_rule(refresh: bool, previous: bool, allowed: bool) -> bool {
    allowed <==> !refresh && !previous
}

}
