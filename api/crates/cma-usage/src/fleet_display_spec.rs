verus! {

pub open spec fn fleet_display_rule(evidence: &FleetEvidence, display: FleetDisplay) -> bool {
    match display {
        FleetDisplay::NotRunning => !evidence.running && !evidence.disk,
        FleetDisplay::Unmounted => !evidence.running && evidence.disk,
        FleetDisplay::LatestComplete => {
            &&& evidence.running && evidence.latest_present && evidence.timestamp_fresh && !evidence.missing_latest_timestamp
            &&& !evidence.incomplete_latest && !evidence.unknown_mapping && !evidence.coverage_incomplete
        },
        FleetDisplay::LatestPartial => {
            &&& evidence.running && evidence.latest_present && evidence.timestamp_fresh && !evidence.missing_latest_timestamp
            &&& evidence.incomplete_latest || evidence.unknown_mapping || evidence.coverage_incomplete
        },
        FleetDisplay::Stale => {
            &&& evidence.running && !(evidence.latest_present && evidence.timestamp_fresh && !evidence.missing_latest_timestamp)
            &&& evidence.last_value_present || evidence.last_timestamp_present
        },
        FleetDisplay::Unavailable => {
            &&& evidence.running && !(evidence.latest_present && evidence.timestamp_fresh && !evidence.missing_latest_timestamp)
            &&& !evidence.last_value_present && !evidence.last_timestamp_present
        },
    }
}


pub open spec fn fleet_incomplete_rule(
    status: FleetSampleStatus, disk: bool, allocated_disk: bool, latest: bool, incomplete: bool,
) -> bool {
    incomplete == match status {
        FleetSampleStatus::NotRunning => false,
        FleetSampleStatus::Unmounted => disk && allocated_disk,
        FleetSampleStatus::Complete => !latest,
        FleetSampleStatus::Incomplete => true,
    }
}

}
