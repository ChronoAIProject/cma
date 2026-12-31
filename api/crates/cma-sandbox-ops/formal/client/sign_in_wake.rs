use cma_sandbox_ops::sign_in_wake::retry_after_sign_in;
use vstd::prelude::*;

verus! {
    pub fn check_sign_in_wake_rule<'a>(services: &[&'a str])
        requires services@.len() == 1, services@[0]@ == "cma-credentials"@,
    {
        let other = retry_after_sign_in("a", "b", "waiting_for_connection", services, false, Some(30), 1);
        assert(other == Some(30i64)); // checks sign_in_wake_rule with sign_in_wake::check_sign_in_wake_rule in review_contracts::sign_in_wake_advances_only_a_matching_future_retry
        let due = retry_after_sign_in("a", "a", "waiting_for_connection", services, false, Some(30), 1);
        assert(due == Some(1i64));
        let past = retry_after_sign_in("a", "a", "waiting_for_connection", services, false, Some(1), 30);
        assert(past == Some(1i64));
    }
}
