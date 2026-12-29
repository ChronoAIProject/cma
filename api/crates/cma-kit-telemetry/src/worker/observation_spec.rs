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

pub open spec fn worker_start_rule(worker: &'static str, plan: ([GaugeEvent; 2], &'static str)) -> bool {
    &&& plan.1@ == worker@
    &&& plan.0@[0] == GaugeEvent::Start
    &&& plan.0@[1] == GaugeEvent::Heartbeat
}

pub open spec fn worker_queue_rule(queued: usize, active: usize, plan: [GaugeEvent; 2]) -> bool {
    &&& plan@[0] == GaugeEvent::Queued(queued)
    &&& plan@[1] == GaugeEvent::Active(active)
}

pub open spec fn worker_drop_rule(plan: [GaugeEvent; 3]) -> bool {
    &&& plan@[0] == GaugeEvent::Stop
    &&& plan@[1] == GaugeEvent::ClearQueued
    &&& plan@[2] == GaugeEvent::ClearActive
}
}
