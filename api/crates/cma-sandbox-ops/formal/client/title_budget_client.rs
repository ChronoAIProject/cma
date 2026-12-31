use cma_sandbox_ops::title_budget::reply::title_budget_reply;
use vstd::prelude::*;

verus! {
pub fn check_title_budget_reply_rule(observed: &Result<Option<u64>, u8>) {
    let result = title_budget_reply(observed, 17u8);
    assert(result == Ok(true) <==> *observed == Ok(None)); // checks title_budget_reply_rule with title_budget_client::check_title_budget_reply_rule in title_budget_respects_the_persisted_limit
    assert(observed.is_err() ==> result == Err(17u8));
    let allowed = title_budget_reply(&Ok::<Option<u64>, u8>(None), 17u8);
    assert(allowed == Ok(true));
    let retry = title_budget_reply(&Ok::<Option<u64>, u8>(Some(0)), 17u8);
    assert(retry == Ok(false));
    let unavailable = title_budget_reply(&Err::<Option<u64>, u8>(81), 17u8);
    assert(unavailable == Err(17u8));
}
}
