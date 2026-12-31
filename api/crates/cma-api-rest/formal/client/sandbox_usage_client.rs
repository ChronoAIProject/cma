use cma_api_rest::sandbox_usage_rules::{sandbox_usage_observation_time, sandbox_usage_page};
use vstd::prelude::*;

verus! {

pub fn check_sandbox_usage_observation(requested: u64, observed: u64) {
    let at = sandbox_usage_observation_time(requested, observed);
    let late_observation = sandbox_usage_observation_time(1, u64::MAX);
    let late_request = sandbox_usage_observation_time(5, 2);
    assert(at >= observed && late_observation == u64::MAX); // checks sandbox_usage_observation_rule with sandbox_usage_client::check_sandbox_usage_observation in sandbox_usage_snapshot_preserves_observed_time_and_cursor
    assert(at >= requested && (at == requested || at == observed) && late_request == 5);
}

pub fn check_sandbox_usage_page(limit: Option<u16>, cursor: &Option<u8>) {
    let result = sandbox_usage_page(limit, cursor);
    let defaulted = sandbox_usage_page(None, &Some(11u8));
    let selected = sandbox_usage_page(Some(17), &None::<u8>);
    assert((limit.is_none() ==> result.0 == 50) && defaulted.0 == 50); // checks sandbox_usage_page_rule with sandbox_usage_client::check_sandbox_usage_page in sandbox_usage_snapshot_preserves_observed_time_and_cursor
    assert(result.1 == cursor && defaulted.1 == &Some(11u8));
    assert(selected == (17u16, &None::<u8>));
}

}
