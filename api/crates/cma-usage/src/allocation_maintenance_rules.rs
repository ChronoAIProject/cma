//! Scheduling and trace decisions for retained allocation maintenance.
use crate::{
    allocation_bucket_schema_plan::{allocation_bucket_lanes, Lane},
    sandbox_metrics::Result,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("allocation_maintenance_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Default)]
pub struct Maintenance {
    pub claimed: bool,
    pub states: usize,
    pub source_rows: usize,
    pub reused: usize,
    pub written: usize,
    pub pass_complete: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MaintenanceSchedule {
    pub lanes: [Lane; 2],
    pub deadline_secs: u64,
    pub idle_secs: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(schedule => ensures allocation_maintenance_schedule_rule(&schedule)))]
pub fn allocation_maintenance_schedule() -> MaintenanceSchedule {
    MaintenanceSchedule {
        lanes: allocation_bucket_lanes(),
        deadline_secs: 40,
        idle_secs: 2,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MaintenanceEvent<'a> {
    Published(&'a Maintenance),
    Idle,
    Unavailable,
    Deadline,
}

#[cfg_attr(verus_keep_ghost, verus_spec(event => ensures allocation_maintenance_event_rule(observed, &event)))]
pub fn allocation_maintenance_event(
    observed: Option<&Result<Maintenance>>,
) -> MaintenanceEvent<'_> {
    match observed {
        Some(Ok(done)) if done.claimed => MaintenanceEvent::Published(done),
        Some(Ok(_)) => MaintenanceEvent::Idle,
        Some(Err(_)) => MaintenanceEvent::Unavailable,
        None => MaintenanceEvent::Deadline,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(warning => ensures allocation_maintenance_warning_rule(event, warning)))]
pub fn allocation_maintenance_warning(event: &MaintenanceEvent<'_>) -> bool {
    matches!(
        event,
        MaintenanceEvent::Unavailable | MaintenanceEvent::Deadline
    )
}
