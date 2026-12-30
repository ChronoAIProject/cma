verus! {
pub open spec fn worker_gauge_rule(
    event: GaugeEvent,
    worker: &'static str,
    write: (&'static str, &'static str, &'static str, GaugeUpdate),
) -> bool {
    let (name, label, value, update) = write;
    &&& label@ == "worker"@
    &&& value@ == worker@
    &&& match (event, update) {
        (GaugeEvent::Start, GaugeUpdate::Increment(amount)) => name@ == "cma_worker_alive"@ && amount == 1,
        (GaugeEvent::Heartbeat, GaugeUpdate::Timestamp) => name@ == "cma_worker_heartbeat_timestamp_seconds"@,
        (GaugeEvent::Queued(count), GaugeUpdate::Set(amount)) => name@ == "cma_worker_local_queued"@ && amount == count,
        (GaugeEvent::Active(count), GaugeUpdate::Set(amount)) => name@ == "cma_worker_local_active"@ && amount == count,
        (GaugeEvent::Stop, GaugeUpdate::Decrement(amount)) => name@ == "cma_worker_alive"@ && amount == 1,
        (GaugeEvent::ClearQueued, GaugeUpdate::Set(amount)) => name@ == "cma_worker_local_queued"@ && amount == 0,
        (GaugeEvent::ClearActive, GaugeUpdate::Set(amount)) => name@ == "cma_worker_local_active"@ && amount == 0,
        _ => false,
    }
}
}
