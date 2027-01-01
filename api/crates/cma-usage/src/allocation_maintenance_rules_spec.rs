verus! {

pub open spec fn allocation_maintenance_schedule_rule(schedule: &MaintenanceSchedule) -> bool {
    &&& crate::allocation_bucket_schema_plan::allocation_bucket_lanes_rule(schedule.lanes@)
    &&& schedule.deadline_secs == 40
    &&& schedule.idle_secs == 2
}

pub open spec fn allocation_maintenance_event_rule(
    observed: Option<&Result<Maintenance>>,
    event: &MaintenanceEvent<'_>,
) -> bool {
    let published = observed matches Some(Ok(result)) && result.claimed;
    let idle = observed matches Some(Ok(result)) && !result.claimed;
    let failed = observed matches Some(Err(_));
    &&& event is Published <==> published
    &&& event is Idle <==> idle
    &&& event is Unavailable <==> failed
    &&& event is Deadline <==> observed.is_none()
    &&& event matches MaintenanceEvent::Published(record) ==>
        (observed matches Some(Ok(original)) && **record == *original)
}

pub open spec fn allocation_maintenance_warning_rule(event: &MaintenanceEvent<'_>, warning: bool) -> bool {
    warning <==> event is Unavailable || event is Deadline
}

}
