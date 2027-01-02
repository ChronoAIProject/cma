use cma_usage::fleet_display::*;
use vstd::prelude::*;

verus! {

fn check_fleet_display() {
    let evidence = FleetEvidence {
        running: true,
        disk: true,
        latest_present: true,
        timestamp_fresh: true,
        missing_latest_timestamp: false,
        incomplete_latest: false,
        unknown_mapping: false,
        coverage_incomplete: false,
        last_value_present: false,
        last_timestamp_present: false,
    };
    let current = fleet_display(&evidence);
    assert(current is LatestComplete); // checks fleet_display_rule as fleet_display with check_fleet_display in fleet_summary::fresh_complete_and_stale_states_use_actual_evidence
    let incomplete = fleet_display(&FleetEvidence { unknown_mapping: true, ..evidence });
    let missing = fleet_display(&FleetEvidence { missing_latest_timestamp: true, ..evidence });
    let stale = fleet_display(&FleetEvidence {
        timestamp_fresh: false, last_value_present: true, ..evidence
    });
    let unavailable = fleet_display(&FleetEvidence { timestamp_fresh: false, ..evidence });
    let unmounted = fleet_display(&FleetEvidence { running: false, ..evidence });
    let stopped = fleet_display(&FleetEvidence { running: false, disk: false, ..evidence });
    assert(incomplete is LatestPartial);
    assert(missing is Unavailable);
    assert(stale is Stale);
    assert(unavailable is Unavailable);
    assert(unmounted is Unmounted);
    assert(stopped is NotRunning);
}


fn check_fleet_incomplete() {
    let allocated = fleet_incomplete(FleetSampleStatus::Unmounted, true, true, false);
    let empty = fleet_incomplete(FleetSampleStatus::Unmounted, true, false, false);
    let compute = fleet_incomplete(FleetSampleStatus::Unmounted, false, true, false);
    let missing = fleet_incomplete(FleetSampleStatus::Complete, false, false, false);
    let stopped = fleet_incomplete(FleetSampleStatus::NotRunning, false, false, false);
    let stale = fleet_incomplete(FleetSampleStatus::Incomplete, false, false, false);
    assert(allocated); // checks fleet_incomplete_rule as fleet_incomplete with check_fleet_incomplete in fleet_summary::allocated_unmounted_disk_counts_as_incomplete
    assert(!empty);
    assert(!compute);
    assert(missing);
    assert(!stopped);
    assert(stale);
}

}
