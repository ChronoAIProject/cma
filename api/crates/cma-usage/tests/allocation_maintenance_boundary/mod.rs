#![cfg(feature = "reporting")]

use cma_usage::{allocation_maintenance_rules::*, sandbox_metrics::MetricsError};

#[test]
fn live_precedes_backfill_and_each_lane_has_the_original_delays() {
    let schedule = allocation_maintenance_schedule();
    assert_eq!(
        schedule.lanes.map(|lane| lane.label()),
        ["live", "backfill"]
    );
    assert_eq!((schedule.deadline_secs, schedule.idle_secs), (40, 2));
}

#[test]
fn actual_maintenance_result_selects_event_root_and_original_counts() {
    let claimed = Ok(Maintenance {
        claimed: true,
        states: 4,
        source_rows: 17,
        reused: 2,
        written: 2,
        pass_complete: true,
    });
    let unclaimed = Ok(Maintenance::default());
    let unavailable = Err(MetricsError::Busy);
    let reported = allocation_maintenance_event(Some(&claimed));
    let idle = allocation_maintenance_event(Some(&unclaimed));
    let refused = allocation_maintenance_event(Some(&unavailable));
    let elapsed = allocation_maintenance_event(None);
    assert!(!allocation_maintenance_warning(&reported));
    assert!(!allocation_maintenance_warning(&idle));
    assert!(allocation_maintenance_warning(&refused));
    assert!(allocation_maintenance_warning(&elapsed));
    assert!(matches!(idle, MaintenanceEvent::Idle));
    assert!(matches!(refused, MaintenanceEvent::Unavailable));
    assert!(matches!(elapsed, MaintenanceEvent::Deadline));
    let MaintenanceEvent::Published(counts) = reported else {
        panic!("claimed maintenance had no published observation");
    };
    assert_eq!(
        (
            counts.states,
            counts.source_rows,
            counts.reused,
            counts.written,
            counts.pass_complete
        ),
        (4, 17, 2, 2, true)
    );
}
