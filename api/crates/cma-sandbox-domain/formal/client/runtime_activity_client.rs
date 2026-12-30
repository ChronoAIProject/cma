use cma_sandbox_domain::store::runtime_activity::{
    activity_source_qualified, activity_watermark_preserved, activity_window_is_current,
    capture_lease_active, capture_watermark_seconds,
    valid_activity_header, valid_activity_identity, valid_activity_source_context, valid_activity_source_name,
    valid_capture_interval, RuntimeActivityCoverage, RuntimeActivityDesktop, RuntimeActivitySourceContext,
    RuntimeActivityStamp,
};
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::prelude::*;

verus! {

pub fn check_capture_watermark_seconds(at_ms: i64) {
    let negative_subsecond = capture_watermark_seconds(-999);
    let negative_second = capture_watermark_seconds(-1_000);
    let latest = capture_watermark_seconds(4_294_967_295_999);
    let overflow = capture_watermark_seconds(4_294_967_296_000);
    assert(negative_subsecond == Some(0) && negative_second is None && latest == Some(u32::MAX) && overflow is None); // checks capture_watermark_seconds_rule with runtime_activity_client::check_capture_watermark_seconds in store_cases::activity_window_respects_uncertainty_and_checked_time
    let result = capture_watermark_seconds(at_ms);
    assert(result is Some <==> -999 <= at_ms <= 4_294_967_295_999);
    assert(result is Some && at_ms < 0 ==> result == Some(0));
    assert(result is Some && at_ms >= 0 ==> {
        let first = result->0 as int * 1_000;
        first <= at_ms as int && at_ms as int - first < 1_000
    });
}

pub fn check_retained_activity_stamp(left: &RuntimeActivityStamp<'_>, right: &RuntimeActivityStamp<'_>) {
    let original = RuntimeActivityStamp {
        capture_started_at_ms: 1, capture_completed_at_ms: 3,
        watermark_seconds: 1, watermark_increment: 0, storage_incarnation: "storage",
    };
    let advanced = RuntimeActivityStamp {
        capture_started_at_ms: 1, capture_completed_at_ms: 3,
        watermark_seconds: 1, watermark_increment: 1, storage_incarnation: "storage",
    };
    let same = original.matches_retained(&original);
    let changed = original.matches_retained(&advanced);
    assert(same && !changed); // checks retained_activity_stamp_rule with runtime_activity_client::check_retained_activity_stamp in store_cases::activity_window_respects_uncertainty_and_checked_time
    let equal = left.matches_retained(right);
    assert(equal ==> left.capture_started_at_ms == right.capture_started_at_ms
        && left.capture_completed_at_ms == right.capture_completed_at_ms);
    assert(equal ==> left.watermark_seconds == right.watermark_seconds
        && left.watermark_increment == right.watermark_increment);
    assert(equal ==> left.storage_incarnation@ == right.storage_incarnation@);
}

pub fn check_capture_lease(expiry: Option<u64>, at_ms: i64) {
    let live = capture_lease_active(Some(1), 999);
    let exact = capture_lease_active(Some(1), 1_000);
    assert(live == Some(true) && exact == Some(false)); // checks capture_lease_rule with runtime_activity_client::check_capture_lease in store_cases::activity_window_respects_uncertainty_and_checked_time
    let absent = capture_lease_active(None, 0);
    let overflow = capture_lease_active(Some(u64::MAX), 0);
    assert(absent is None && overflow is None);
    let result = capture_lease_active(expiry, at_ms);
    assert(result is Some <==> expiry is Some && expiry->0 <= 9_223_372_036_854_775);
    assert(result == Some(true) <==> expiry is Some && expiry->0 <= 9_223_372_036_854_775
        && expiry->0 as int * 1_000 > at_ms as int);
}

pub fn check_observation_source(first: &RuntimeActivitySourceContext, next: &RuntimeActivitySourceContext) {
    let original = RuntimeActivitySourceContext {
        source_id: "s".to_owned(), adapter_version: "1".to_owned(), policy_id: "p".to_owned(),
        producer_id: "p".to_owned(), database_id: "db".to_owned(), api_image: "i".to_owned(),
        source_revision: "1".to_owned(), process_incarnation: "p".to_owned(),
        serving_processes: 1, replica_mode: false, clock_uncertainty_ms: 0,
        coverage: RuntimeActivityCoverage::MemoryFixtureV1,
    };
    let switched = RuntimeActivitySourceContext {
        source_id: "s".to_owned(), adapter_version: "1".to_owned(), policy_id: "p".to_owned(),
        producer_id: "p".to_owned(), database_id: "db".to_owned(), api_image: "i".to_owned(),
        source_revision: "1".to_owned(), process_incarnation: "p".to_owned(),
        serving_processes: 1, replica_mode: false, clock_uncertainty_ms: 0,
        coverage: RuntimeActivityCoverage::MonotonicWritersV1,
    };
    let same = original.matches_observation(&original);
    let incompatible = original.matches_observation(&switched);
    assert(same && !incompatible); // checks activity_source_equality_rule with runtime_activity_client::check_observation_source in store_cases::activity_source_and_watermark_boundaries
    let result = first.matches_observation(next);
    assert(result ==> first.coverage == next.coverage);
    assert(result ==> first.source_revision@ == next.source_revision@ && first.policy_id@ == next.policy_id@);
    assert(result ==> first.process_incarnation@ == next.process_incarnation@ && first.clock_uncertainty_ms == next.clock_uncertainty_ms);
    assert(result ==> first.serving_processes == next.serving_processes && first.replica_mode == next.replica_mode);
    assert(result ==> first.source_id@ == next.source_id@ && first.adapter_version@ == next.adapter_version@);
    assert(result ==> first.producer_id@ == next.producer_id@ && first.database_id@ == next.database_id@ && first.api_image@ == next.api_image@);
}

pub fn check_observation_desktop(first: &RuntimeActivityDesktop, next: &RuntimeActivityDesktop) {
    let initial = RuntimeActivityDesktop {
        process_incarnation: "p".to_owned(), tracking_incarnation: "t".to_owned(),
        activity_epoch: 1, opening_or_open: 0,
    };
    let reopened = RuntimeActivityDesktop {
        process_incarnation: "p".to_owned(), tracking_incarnation: "t".to_owned(),
        activity_epoch: 2, opening_or_open: 0,
    };
    let same = initial.matches_observation(&initial);
    let changed = initial.matches_observation(&reopened);
    assert(same && !changed); // checks activity_desktop_equality_rule with runtime_activity_client::check_observation_desktop in store_cases::activity_source_and_watermark_boundaries
    let result = first.matches_observation(next);
    assert(result <==> first.activity_epoch == next.activity_epoch && first.opening_or_open == next.opening_or_open
        && first.process_incarnation@ == next.process_incarnation@ && first.tracking_incarnation@ == next.tracking_incarnation@);
}

pub fn check_capture_interval(start: i64, completed: i64) {
    let exact = valid_capture_interval(1, 5_001);
    let late = valid_capture_interval(1, 5_002);
    assert(exact && !late); // checks capture_interval_rule with runtime_activity_client::check_capture_interval in store_cases::activity_window_respects_uncertainty_and_checked_time
    let reversed = valid_capture_interval(2, 1);
    let epoch = valid_capture_interval(0, 0);
    assert(!reversed && !epoch);
    let result = valid_capture_interval(start, completed);
    assert(result <==> 0 < start <= completed && completed as int - start as int <= 5_000);
}

pub fn check_activity_window(first_end: i64, last_start: i64, last_end: i64, uncertainty: u32, at: i64) {
    let exact = activity_window_is_current(100_000, 1_002_000, 1_003_000, 1_000, 1_031_000);
    let stale = activity_window_is_current(100_000, 1_002_000, 1_003_000, 1_000, 1_031_001);
    assert(exact && !stale); // checks activity_window_rule with runtime_activity_client::check_activity_window in store_cases::activity_window_respects_uncertainty_and_checked_time
    let short = activity_window_is_current(100_001, 1_002_000, 1_003_000, 1_000, 1_004_000);
    let early = activity_window_is_current(100_000, 1_002_000, 1_003_000, 1_000, 1_003_999);
    let overflow = activity_window_is_current(1, i64::MAX - 1, i64::MAX, 1, i64::MAX);
    assert(!short && !early && !overflow);
    let result = activity_window_is_current(first_end, last_start, last_end, uncertainty, at);
    assert(result ==> last_start as int >= first_end as int + 900_000 + 2 * uncertainty as int);
    assert(result ==> last_end as int + uncertainty as int <= at as int);
    assert(result ==> at as int <= last_start as int + 30_000 - uncertainty as int);
}

pub fn check_activity_source(
    count: u32, replica: bool, skew: u32, coverage: &RuntimeActivityCoverage,
) {
    let fixture = activity_source_qualified(1, false, 1_000, &RuntimeActivityCoverage::MemoryFixtureV1);
    let missing = activity_source_qualified(1, false, 0, &RuntimeActivityCoverage::Unqualified);
    assert(fixture && !missing); // checks activity_source_rule with runtime_activity_client::check_activity_source in store_cases::activity_source_and_watermark_boundaries
    let production = activity_source_qualified(1, false, 0, &RuntimeActivityCoverage::MonotonicWritersV1);
    let replica_only = activity_source_qualified(1, true, 0, &RuntimeActivityCoverage::MonotonicWritersV1);
    let excess = activity_source_qualified(1, false, 1_001, &RuntimeActivityCoverage::MemoryFixtureV1);
    assert(production && !replica_only && !excess);
    let result = activity_source_qualified(count, replica, skew, coverage);
    assert(result <==> count == 1 && !replica && skew <= 1_000 && !(coverage is Unqualified));
}

pub fn check_activity_context(
    count: u32, replica: bool, skew: u32, coverage: &RuntimeActivityCoverage, fields: &[&str; 8],
) {
    proof {
        reveal_strlit("a");
        reveal_strlit("");
        vstd::string::is_ascii_spec_bytes("a");
        vstd::string::is_ascii_spec_bytes("");
    }
    let names = ["a"; 8];
    let incomplete = ["a", "a", "a", "a", "a", "a", "a", ""];
    let valid = valid_activity_source_context(1, false, 1_000, &RuntimeActivityCoverage::MemoryFixtureV1, &names);
    let invalid = valid_activity_source_context(1, false, 1_000, &RuntimeActivityCoverage::MemoryFixtureV1, &incomplete);
    assert(valid && !invalid); // checks activity_context_rule with runtime_activity_client::check_activity_context in store_cases::activity_source_and_watermark_boundaries
    let result = valid_activity_source_context(count, replica, skew, coverage, fields);
    assert(result ==> count == 1 && !replica && skew <= 1_000 && !(coverage is Unqualified));
    assert(result ==> forall|i: int| 0 <= i < 8 ==> 0 < (#[trigger] fields@[i]).spec_bytes().len() <= 512);
}

pub fn check_activity_source_name(name: &str) {
    proof {
        reveal_strlit("a");
        reveal_strlit("");
        vstd::string::is_ascii_spec_bytes("a");
        vstd::string::is_ascii_spec_bytes("");
    }
    let ordinary = valid_activity_source_name("a");
    let absent = valid_activity_source_name("");
    assert(ordinary && !absent); // checks activity_source_name_rule with runtime_activity_client::check_activity_source_name in store_cases::activity_source_and_watermark_boundaries
    let result = valid_activity_source_name(name);
    assert(result ==> name.spec_bytes().len() <= 512);
    assert(result ==> exists|i: int| 0 <= i < name@.len() && !(#[trigger] name@[i]).is_whitespace());
    assert(result ==> forall|i: int| 0 <= i < name@.len() ==> {
        let code = (#[trigger] name@[i]) as u32;
        !(code < 32 || 127 <= code <= 159)
    });
}

pub fn check_activity_identity(id: &str) {
    proof {
        reveal_strlit(" ");
        reveal_strlit("");
        vstd::string::is_ascii_spec_bytes(" ");
        vstd::string::is_ascii_spec_bytes("");
    }
    let value = valid_activity_identity(" ");
    let missing = valid_activity_identity("");
    assert(value && !missing); // checks activity_identity_rule with runtime_activity_client::check_activity_identity in store_cases::activity_source_and_watermark_boundaries
    let result = valid_activity_identity(id);
    assert(result <==> id.spec_bytes().len() != 0 && id.spec_bytes().len() < 513);
}

pub fn check_activity_header(
    start: i64, end: i64, seconds: u32, storage: &str, producer: &str, desktop: &str, tracker: &str,
) {
    proof {
        reveal_strlit("s");
        reveal_strlit("p");
        reveal_strlit("q");
        reveal_strlit("t");
        vstd::string::is_ascii_spec_bytes("s");
        vstd::string::is_ascii_spec_bytes("t");
    }
    let exact = valid_activity_header(1, 5_001, 1, "s", "p", "p", "t");
    let mismatch = valid_activity_header(1, 5_001, 1, "s", "p", "q", "t");
    assert(exact && !mismatch); // checks activity_header_rule with runtime_activity_client::check_activity_header in store_cases::activity_source_and_watermark_boundaries
    let result = valid_activity_header(start, end, seconds, storage, producer, desktop, tracker);
    assert(result ==> start > 0 && end >= start && end as int <= start as int + 5_000);
    assert(result ==> seconds != 0 && producer@ == desktop@);
    assert(result ==> 0 < storage.spec_bytes().len() <= 512 && 0 < tracker.spec_bytes().len() <= 512);
}

pub fn check_activity_watermark(s1: u32, i1: u32, s2: u32, i2: u32) {
    let equal = activity_watermark_preserved(10, 5, 10, 5);
    let regressed = activity_watermark_preserved(10, 5, 10, 4);
    assert(equal && !regressed); // checks activity_watermark_rule with runtime_activity_client::check_activity_watermark in store_cases::activity_source_and_watermark_boundaries
    let rollover = activity_watermark_preserved(10, u32::MAX, 11, 0);
    assert(rollover);
    let result = activity_watermark_preserved(s1, i1, s2, i2);
    assert(result <==> s2 > s1 || (s2 == s1 && i1 <= i2));
}

}
