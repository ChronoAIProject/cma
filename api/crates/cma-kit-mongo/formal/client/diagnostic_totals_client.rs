use cma_kit_mongo::{bounded_micros, diagnostics::{checkout_admission, command_label, connection_id, connection_port, diagnostic_detail, diagnostic_retention, diagnostic_sample_ordinal, exception_label, next_wake_delay_ns, pool_latency_bucket, record_pool_latency, PoolLatencySample, Totals}, group_limit_reached, record_sample, window_ready};

verus! {

pub fn check_diagnostic_group_limit(groups: usize) {
    let full = group_limit_reached(groups);
    let last_open = group_limit_reached(1023);
    let first_full = group_limit_reached(1024);
    assert(full == (groups >= 1024) && !last_open && first_full); // checks group_limit_rule as diagnostic-group-limit with check_diagnostic_group_limit in diagnostic_totals::diagnostic_totals_keep_existing_groups_and_saturate
}

pub fn check_diagnostic_summary_window(elapsed: u128) {
    let ready = window_ready(elapsed);
    let early = window_ready(9_999_999_999);
    let at_deadline = window_ready(10_000_000_000);
    assert(ready == (elapsed >= 10_000_000_000) && !early && at_deadline); // checks summary_window_rule as diagnostic-summary-window with check_diagnostic_summary_window in diagnostic_totals::diagnostic_totals_keep_existing_groups_and_saturate
}

pub fn check_diagnostic_micros(input: u128) {
    let narrowed = bounded_micros(input);
    let small = bounded_micros(154);
    let maximum = bounded_micros(18_446_744_073_709_551_615);
    let saturated = bounded_micros(18_446_744_073_709_551_616);
    assert(narrowed as u128 <= input);
    assert(small == 154 && maximum == u64::MAX && saturated == u64::MAX); // checks bounded_micros_rule as diagnostic-micros with check_diagnostic_micros in diagnostic_totals::diagnostic_totals_keep_existing_groups_and_saturate
}

pub fn check_diagnostic_sample_totals() {
    let mut totals = Totals {
        count: 9, total_us: u64::MAX - 1, max_us: 5,
        docs: 6, failures: 4, docs_known: 2, outcomes_unknown: 3,
        duration_buckets: [7; 11],
    };
    record_sample(&mut totals, 3, Some(0), true, true, false);
    assert(totals.count == 10 && totals.total_us == u64::MAX && totals.max_us == 5);
    assert(totals.docs == 6 && totals.docs_known == 3 && totals.outcomes_unknown == 4 && totals.failures == 5); // checks sample_totals_rule as diagnostic-sample-totals with check_diagnostic_sample_totals in diagnostic_totals::diagnostic_totals_keep_existing_groups_and_saturate
    assert(totals.duration_buckets@[0] == 7 && totals.duration_buckets@[10] == 7);

    record_sample(&mut totals, 8, None, false, false, false);
    assert(totals.count == 11 && totals.total_us == u64::MAX && totals.max_us == 8);
    assert(totals.docs == 6 && totals.docs_known == 3 && totals.outcomes_unknown == 4 && totals.failures == 5);
}


pub fn check_diagnostic_command_label(name: &str) {
    proof {
        reveal_strlit("find");
        reveal_strlit("getMore");
        reveal_strlit("Find");
        reveal_strlit("private-command");
    }
    let actual = command_label(name);
    let find = command_label("find");
    let more = command_label("getMore");
    let wrong_case = command_label("Find");
    let unknown = command_label("private-command");
    assert(actual@ == "other"@ || actual@ == name@);
    assert(find@ == "find"@ && more@ == "getMore"@ && wrong_case@ == "other"@ && unknown@ == "other"@); // checks command_label_rule as diagnostic-command-label with check_diagnostic_command_label in diagnostic_totals::diagnostic_labels_keep_only_known_driver_names
}

pub fn check_diagnostic_exception_label() {
    proof {
        reveal_strlit("Command");
        reveal_strlit("BsonDeserialization");
        reveal_strlit("BsonSerialization");
        reveal_strlit("private-exception");
    }
    let command = exception_label("Command");
    let decode = exception_label("BsonDeserialization");
    let encode = exception_label("BsonSerialization");
    let unknown = exception_label("private-exception");
    assert(command@ == "command"@ && decode@ == "bson"@ && encode@ == "bson"@ && unknown@ == "other"@); // checks exception_label_rule as diagnostic-exception-label with check_diagnostic_exception_label in diagnostic_totals::diagnostic_labels_keep_only_known_driver_names
}


pub fn check_diagnostic_connection_id(value: i64) {
    let actual = connection_id(value);
    let below = connection_id(-1);
    let zero = connection_id(0);
    let upper = connection_id(4_294_967_295);
    let above = connection_id(4_294_967_296);
    assert((actual is Some) == (0 <= value <= 4_294_967_295) && below is None && zero == Some(0u32) && upper == Some(4_294_967_295u32) && above is None); // checks connection_id_rule as diagnostic-connection-id with check_diagnostic_connection_id in diagnostic_totals::connection_pairing_preserves_driver_addresses_and_numeric_bounds
}

pub fn check_diagnostic_connection_port(value: i64) {
    let actual = connection_port(value);
    let below = connection_port(-1);
    let zero = connection_port(0);
    let upper = connection_port(65_535);
    let above = connection_port(65_536);
    assert((actual is Some) == (0 <= value <= 65_535) && below is None && zero == Some(0u16) && upper == Some(65_535u16) && above is None); // checks connection_port_rule as diagnostic-connection-port with check_diagnostic_connection_port in diagnostic_totals::connection_pairing_preserves_driver_addresses_and_numeric_bounds
}


pub fn check_pool_checkout(tracked_count: usize, tracking_limit: usize) {
    let actual = checkout_admission(true, tracked_count, tracking_limit, 2, 3);
    let below = checkout_admission(false, 2, 4096, 1, 3);
    let limit = checkout_admission(false, 2, 4096, 2, 3);
    let full = checkout_admission(false, 4096, 4096, 0, 3);
    let incomplete = checkout_admission(true, 1, 4096, 0, 3);
    let zero = checkout_admission(false, 0, 4096, 0, 0);
    assert(actual.1 == (tracked_count < tracking_limit) && actual.0@ == "unknown"@ && below.0@ == "below_limit"@ && below.1 && limit.0@ == "at_limit"@ && limit.1 && full.0@ == "unknown"@ && !full.1 && incomplete.0@ == "unknown"@ && incomplete.1 && zero.0@ == "at_limit"@ && zero.1); // checks pool_checkout_rule as diagnostic-pool-checkout with check_pool_checkout in diagnostic_totals::pool_checkout_preserves_capacity_and_per_server_occupancy
}


pub fn check_pool_latency_bucket(micros: u64) {
    let index = pool_latency_bucket(micros);
    let lower = pool_latency_bucket(1_000);
    let upper = pool_latency_bucket(1_001);
    let last = pool_latency_bucket(1_000_000);
    let overflow = pool_latency_bucket(1_000_001);
    assert(index <= 6 && ((index == 0) == (micros <= 1_000)) && lower == 0 && upper == 1 && last == 5 && overflow == 6); // checks pool_latency_bucket_rule as diagnostic-pool-latency-bucket with check_pool_latency_bucket in diagnostic_totals::pool_latency_keeps_the_exact_buckets_and_saturating_counts
}

pub fn check_pool_latency_sample() {
    let mut sample = PoolLatencySample {
        count: 3, failures: 1, total_us: 10, max_us: 5,
        buckets: [1, 2, 3, 4, 5, 6, 7],
    };
    record_pool_latency(&mut sample, 1_001, false);
    assert(sample.count == 4 && sample.failures == 1 && sample.total_us == 1_011 && sample.max_us == 1_001);
    assert(sample.buckets@[0] == 1 && sample.buckets@[1] == 3 && sample.buckets@[6] == 7); // checks pool_latency_sample_rule as diagnostic-pool-latency-sample with check_pool_latency_sample in diagnostic_totals::pool_latency_keeps_the_exact_buckets_and_saturating_counts
    record_pool_latency(&mut sample, u128::MAX, true);
    assert(sample.count == 5 && sample.failures == 2 && sample.total_us == u64::MAX && sample.max_us == u64::MAX);
    assert(sample.buckets@[1] == 3 && sample.buckets@[6] == 8);
}

pub fn check_diagnostic_wake_delay(lag_ns: u128) {
    let delay = next_wake_delay_ns(lag_ns);
    let on_time = next_wake_delay_ns(0);
    let just_before_deadline = next_wake_delay_ns(999_999_999);
    let whole_second_late = next_wake_delay_ns(1_000_000_000);
    let fractional_wake = next_wake_delay_ns(2_500_000_000);
    assert(0 < delay <= 1_000_000_000);
    assert(on_time == 1_000_000_000 && just_before_deadline == 1 && whole_second_late == 1_000_000_000 && fractional_wake == 500_000_000); // checks wake_delay_rule as diagnostic-wake-delay with check_diagnostic_wake_delay in diagnostic_totals::wake_timer_preserves_phase_and_skips_missed_wakes
}

pub fn check_diagnostic_sample_ordinal(previous: u64, cadence: u64) {
    let actual = diagnostic_sample_ordinal(previous, cadence);
    let first = diagnostic_sample_ordinal(0, 100);
    let sampled = diagnostic_sample_ordinal(99, 100);
    let wrapped = diagnostic_sample_ordinal(u64::MAX, 100);
    assert(actual.0 as int == (previous as int + 1) % 18_446_744_073_709_551_616int);
    assert(first == (1, false) && sampled == (100, true) && wrapped == (0, true)); // checks diagnostic_sample_ordinal_rule as diagnostic-sample-ordinal with check_diagnostic_sample_ordinal in diagnostic_totals::diagnostic_sampling_and_retention_preserve_wrap_and_thresholds
}

pub fn check_diagnostic_retention(pending: usize, limit: usize, untracked: u64) {
    let actual = diagnostic_retention(pending, limit, untracked);
    let admitted = diagnostic_retention(2, 3, 7);
    let full = diagnostic_retention(3, 3, 7);
    let saturated = diagnostic_retention(3, 3, u64::MAX);
    assert(actual.0 == (pending < limit) && actual.1 >= untracked);
    assert(admitted == (true, 7) && full == (false, 8) && saturated == (false, u64::MAX)); // checks diagnostic_retention_rule as diagnostic-retention with check_diagnostic_retention in diagnostic_totals::diagnostic_sampling_and_retention_preserve_wrap_and_thresholds
}

pub fn check_diagnostic_detail() {
    let fast = diagnostic_detail(false, 1, 100, false);
    let sampled = diagnostic_detail(true, 1, 100, false);
    let slow = diagnostic_detail(false, 100, 100, false);
    let failed = diagnostic_detail(false, 1, 100, true);
    assert(fast == (false, false) && sampled == (true, false) && slow == (true, true) && failed == (true, true)); // checks diagnostic_detail_rule as diagnostic-detail with check_diagnostic_detail in diagnostic_totals::diagnostic_sampling_and_retention_preserve_wrap_and_thresholds
}


pub fn check_periodic_flush_interval() {
    let seconds = cma_kit_mongo::diagnostics::periodic_flush_seconds();
    assert(seconds == 10); // checks periodic_flush_interval_rule as diagnostics-periodic-interval with check_periodic_flush_interval in diagnostic_totals::periodic_diagnostics_skips_initial_and_missed_ticks
}

} // verus!
