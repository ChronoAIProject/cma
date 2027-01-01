use cma_core_store::agent_observation_refresh_round::rules::{
    next_refresh_round, refresh_member_plan, refresh_round_time_available,
};
use vstd::prelude::*;

verus! {

fn millisecond_budget_is_strictly_positive(remaining_ms: u128) {
    let observed = refresh_round_time_available(remaining_ms);
    let one = refresh_round_time_available(1);
    let expired = refresh_round_time_available(0);
    assert((observed <==> remaining_ms >= 1) && one && !expired); // checks refresh_round_time_rule with agent_observation_refresh_round_client::millisecond_budget_is_strictly_positive in agent_observation_refresh_round::refresh_round_rejects_an_expired_budget
}

fn round_advances_once_without_wrapping(current: i64) {
    let result = next_refresh_round(current);
    let first = next_refresh_round(1);
    let exhausted = next_refresh_round(i64::MAX);
    assert((current < i64::MAX ==> result is Some && result.unwrap() as int == current as int + 1) && first == Some(2i64) && exhausted.is_none()); // checks refresh_round_successor_rule with agent_observation_refresh_round_client::round_advances_once_without_wrapping in agent_observation_refresh_round::refresh_round_counter_stops_before_wraparound
}

fn member_filter_binds_the_current_live_identity(member: &str, protocol: i64) {
    let filter = refresh_member_plan(member, protocol);
    let example = refresh_member_plan("member-a", 7);
    assert(filter.member@ == member@ && filter.protocol == protocol && !filter.draining && filter.comparison@ == "$gt"@ && filter.current_time@ == "$$NOW"@ && example.member@ == "member-a"@ && example.protocol == 7); // checks refresh_member_filter_rule with agent_observation_refresh_round_client::member_filter_binds_the_current_live_identity in agent_observation_refresh_round::refresh_query_keeps_the_exact_member_and_database_clock
}

}
