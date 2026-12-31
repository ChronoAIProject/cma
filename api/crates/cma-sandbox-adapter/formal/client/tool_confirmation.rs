use cma_sandbox_adapter::tool_confirmation_policy::{
    tool_confirmation_delay_ms, tool_confirmation_retry,
};
use vstd::prelude::*;

verus! {

pub fn check_tool_confirmation_delay(attempt: usize) {
    let delay = tool_confirmation_delay_ms(attempt);
    assert(delay is None ==> attempt != 1 && attempt != 2);
    let second = tool_confirmation_delay_ms(1);
    assert(second == Some(50)); // checks tool_confirmation_delay_rule with check_tool_confirmation_delay in tool_confirmation::tool_confirmation_preserves_backoff_and_attempt_limit
    let third = tool_confirmation_delay_ms(2);
    assert(third == Some(100));
    let initial = tool_confirmation_delay_ms(0);
    assert(initial is None);
}

pub fn check_tool_confirmation_retry(attempt: usize, unavailable: bool) {
    let retry = tool_confirmation_retry(attempt, unavailable);
    assert(!retry == (!unavailable || attempt >= 2)); // checks tool_confirmation_retry_rule with check_tool_confirmation_retry in tool_confirmation::tool_confirmation_preserves_backoff_and_attempt_limit
    let first = tool_confirmation_retry(0, true);
    let second = tool_confirmation_retry(1, true);
    let last = tool_confirmation_retry(2, true);
    let authority = tool_confirmation_retry(0, false);
    assert(first && second && !last && !authority);
}

}
