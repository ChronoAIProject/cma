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

pub fn check_sandbox_usage_display(uptime: u64, cpu: u64, memory: u64, disk: u64) {
    use cma_api_rest::sandbox_usage_rules::sandbox_usage_display;
    let plan = sandbox_usage_display(uptime, cpu, memory, disk);
    let separate = sandbox_usage_display(7, 3_600_000, 7_372_800, 10_800);
    assert(plan.memory.count == memory && plan.memory.units_per_hour == 3_686_400 && separate.memory.count == 7_372_800); // checks sandbox_usage_display_rule with sandbox_usage_client::check_sandbox_usage_display in sandbox_usage_keeps_each_authoritative_counter_and_unit
    assert(plan.cpu.count == cpu && plan.cpu.units_per_hour == 3_600_000);
    assert(plan.disk.count == disk && plan.disk.units_per_hour == 3_600);
    assert(plan.uptime_seconds == uptime);
}

pub fn check_sandbox_usage_clock(observed: Result<u64, ()>) {
    use cma_api_rest::sandbox_usage_rules::sandbox_usage_clock_seconds;
    let result = sandbox_usage_clock_seconds(observed);
    let before_epoch = sandbox_usage_clock_seconds(Err(()));
    let max = sandbox_usage_clock_seconds(Ok::<_, ()>(u64::MAX));
    assert((observed is Err ==> result == 0) && before_epoch == 0); // checks sandbox_usage_clock_rule with sandbox_usage_client::check_sandbox_usage_clock in sandbox_usage_clock_preserves_epoch_observation
    assert((observed is Ok ==> result == observed->Ok_0) && max == u64::MAX);
}

pub fn check_usage_snapshot_time(retained: Option<u64>) {
    use cma_api_rest::sandbox_usage_rules::{usage_snapshot_time, UsageSnapshotTime};
    let result = usage_snapshot_time(retained);
    let missing = usage_snapshot_time(None);
    let epoch = usage_snapshot_time(Some(0));
    assert((retained.is_none() ==> result is ReadClock) && missing is ReadClock); // checks usage_snapshot_time_rule with sandbox_usage_client::check_usage_snapshot_time in sandbox_usage_query_keeps_snapshot_time_and_invalid_page
    assert((retained.is_some() ==> result == UsageSnapshotTime::Retained(retained.unwrap())) && epoch == UsageSnapshotTime::Retained(0));
}

pub fn check_usage_query(decoded: Result<u8, ()>) {
    use cma_api_rest::sandbox_usage_rules::usage_query;
    let result = usage_query(decoded, 400u16);
    let malformed = usage_query(Err::<u8, _>(()), 400u16);
    let accepted = usage_query(Ok::<_, ()>(17u8), 400u16);
    assert((decoded is Err ==> result == Err(400u16)) && malformed == Err(400u16)); // checks usage_query_rule with sandbox_usage_client::check_usage_query in sandbox_usage_query_keeps_snapshot_time_and_invalid_page
    assert((decoded is Ok ==> result == Ok(decoded->Ok_0)) && accepted == Ok(17u8));
}

}
