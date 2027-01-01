use cma_sandbox_adapter::hosted_subscription_policy::*;
use vstd::prelude::*;

verus! {

pub fn account(previous: Option<usize>) {
    let actual = subscription_account_allowed(previous);
    let absent = subscription_account_allowed(None);
    let max = subscription_account_allowed(Some(256));
    let empty = subscription_account_allowed(Some(0));
    let excess = subscription_account_allowed(Some(257));
    assert(actual == (match previous { Some(n) => 1 <= n <= 256, None => true }) && absent && max && !empty && !excess); // checks subscription_account_rule with subscription_policy::account in subscription_policy::exact_account_and_warm_boundaries
}

pub fn warm(refresh: bool, previous: bool) {
    let actual = subscription_warm_allowed(refresh, previous);
    let warm = subscription_warm_allowed(false,false);
    let refreshed = subscription_warm_allowed(true,false);
    let retained = subscription_warm_allowed(false,true);
    assert(actual == (!refresh && !previous) && warm && !refreshed && !retained); // checks subscription_warm_rule with subscription_policy::warm in subscription_policy::exact_account_and_warm_boundaries
}

}
