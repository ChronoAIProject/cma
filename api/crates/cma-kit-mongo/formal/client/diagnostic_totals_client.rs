use cma_kit_mongo::{bounded_micros, diagnostics::Totals, group_limit_reached, record_sample, window_ready};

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

} // verus!
