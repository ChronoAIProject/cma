//! Decide which evidence can appear as the latest value in a fleet report.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("fleet_display_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct FleetEvidence {
    pub running: bool,
    pub disk: bool,
    pub latest_present: bool,
    pub timestamp_fresh: bool,
    pub missing_latest_timestamp: bool,
    pub incomplete_latest: bool,
    pub unknown_mapping: bool,
    pub coverage_incomplete: bool,
    pub last_value_present: bool,
    pub last_timestamp_present: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum FleetDisplay {
    LatestComplete,
    LatestPartial,
    Stale,
    Unavailable,
    Unmounted,
    NotRunning,
}

#[cfg_attr(verus_keep_ghost, verus_spec(display => ensures fleet_display_rule(evidence, display)))]
pub fn fleet_display(evidence: &FleetEvidence) -> FleetDisplay {
    if !evidence.running {
        return if evidence.disk {
            FleetDisplay::Unmounted
        } else {
            FleetDisplay::NotRunning
        };
    }
    if evidence.latest_present && evidence.timestamp_fresh && !evidence.missing_latest_timestamp {
        if evidence.incomplete_latest || evidence.unknown_mapping || evidence.coverage_incomplete {
            FleetDisplay::LatestPartial
        } else {
            FleetDisplay::LatestComplete
        }
    } else if evidence.last_value_present || evidence.last_timestamp_present {
        FleetDisplay::Stale
    } else {
        FleetDisplay::Unavailable
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum FleetSampleStatus {
    NotRunning,
    Unmounted,
    Complete,
    Incomplete,
}

#[cfg_attr(verus_keep_ghost, verus_spec(incomplete => ensures fleet_incomplete_rule(status, disk, allocated_disk, latest, incomplete)))]
pub fn fleet_incomplete(
    status: FleetSampleStatus,
    disk: bool,
    allocated_disk: bool,
    latest: bool,
) -> bool {
    match status {
        FleetSampleStatus::NotRunning => false,
        FleetSampleStatus::Unmounted => disk && allocated_disk,
        FleetSampleStatus::Complete => !latest,
        FleetSampleStatus::Incomplete => true,
    }
}
