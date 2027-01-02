use cma_usage::{
    allocation_maintenance_rules::*,
    sandbox_metrics::MetricsError,
};
use vstd::prelude::*;

verus! {

pub fn maintenance_keeps_live_first_and_paces_every_call() {
    let schedule = allocation_maintenance_schedule();
    assert(schedule.lanes[0] is Live && schedule.lanes[1] is Backfill // checks allocation_maintenance_schedule_rule as allocation_maintenance_schedule with allocation_maintenance_client::maintenance_keeps_live_first_and_paces_every_call in allocation_maintenance_boundary::live_precedes_backfill_and_each_lane_has_the_original_delays
        && schedule.deadline_secs == 40 && schedule.idle_secs == 2);
}

pub fn maintenance_logs_only_the_actual_observed_outcome() {
    let complete = Ok(Maintenance {
        claimed: true, states: 4, source_rows: 17, reused: 2, written: 2, pass_complete: true,
    });
    let empty = Ok(Maintenance {
        claimed: false, states: 0, source_rows: 0, reused: 0, written: 0, pass_complete: false,
    });
    let refused = Err(MetricsError::Busy);
    let published = allocation_maintenance_event(Some(&complete));
    let idle = allocation_maintenance_event(Some(&empty));
    let unavailable = allocation_maintenance_event(Some(&refused));
    let deadline = allocation_maintenance_event(None);
    assert(idle is Idle && unavailable is Unavailable && deadline is Deadline // checks allocation_maintenance_event_rule as allocation_maintenance_event with allocation_maintenance_client::maintenance_logs_only_the_actual_observed_outcome in allocation_maintenance_boundary::actual_maintenance_result_selects_event_root_and_original_counts
        && (published matches MaintenanceEvent::Published(record)
            && record.states == 4 && record.source_rows == 17 && record.reused == 2
            && record.written == 2 && record.pass_complete));
}

pub fn maintenance_warning_is_reserved_for_refusal_or_timeout() {
    let completed = Maintenance {
        claimed: true, states: 4, source_rows: 17, reused: 2, written: 2, pass_complete: true,
    };
    let success = allocation_maintenance_warning(&MaintenanceEvent::Published(&completed));
    let idle = allocation_maintenance_warning(&MaintenanceEvent::Idle);
    let unavailable = allocation_maintenance_warning(&MaintenanceEvent::Unavailable);
    let deadline = allocation_maintenance_warning(&MaintenanceEvent::Deadline);
    assert(!success && !idle && unavailable && deadline); // checks allocation_maintenance_warning_rule as allocation_maintenance_warning with allocation_maintenance_client::maintenance_warning_is_reserved_for_refusal_or_timeout in allocation_maintenance_boundary::actual_maintenance_result_selects_event_root_and_original_counts
}

}
