use cma_usage::report_projection_rules::*;
use vstd::prelude::*;

verus! {

fn check_live_projection() {
    let same_owner = use_live_projection(true, true, true);
    let other_owner = use_live_projection(false, true, true);
    let equal_timestamp = use_live_projection(true, false, true);
    let after_cutoff = use_live_projection(true, true, false);
    assert(!other_owner); // checks live_projection_rule as use_live_projection with check_live_projection in report_projection::live_samples_need_owner_newness_and_cutoff
    assert(same_owner && !equal_timestamp && !after_cutoff);
}

fn check_fleet_row_count() {
    let count = fleet_row_count(&FleetRowFacts {
        stopped: false, cpu: false, memory: true, disk: false,
        cpu_incomplete: false, memory_incomplete: false, disk_incomplete: true,
    });
    assert(count.excluded == 1); // checks fleet_row_count_rule as fleet_row_count with check_fleet_row_count in report_projection::all_three_metrics_contribute_to_exclusion
    assert(count.running == 1 && !count.covered_cpu && count.covered_memory && !count.covered_disk);
}

fn check_keep_report_bucket() {
    let empty = keep_report_bucket(true, true);
    let measured_only = keep_report_bucket(false, true);
    let expected_only = keep_report_bucket(true, false);
    assert(expected_only); // checks keep_report_bucket_rule as keep_report_bucket with check_keep_report_bucket in report_projection::report_buckets_keep_measured_or_expected_duration
    assert(!empty && measured_only);
}

}
