#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("observation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum GaugeEvent {
    Start,
    Heartbeat,
    Queued(usize),
    Active(usize),
    Stop,
    ClearQueued,
    ClearActive,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum GaugeUpdate {
    Increment(usize),
    Decrement(usize),
    Set(usize),
    Timestamp,
}

// The recorder applies the update. Keep its clock read and numeric conversion
// at that boundary, after registration.
// Rule — Select the exact worker gauge and update for each event, preserving the worker label and queue counts.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_gauge_rule(event, worker, result)))]
pub fn worker_gauge_write(
    event: GaugeEvent,
    worker: &'static str,
) -> (&'static str, &'static str, &'static str, GaugeUpdate) {
    let (name, update) = match event {
        GaugeEvent::Start => ("cma_worker_alive", GaugeUpdate::Increment(1)),
        GaugeEvent::Heartbeat => (
            "cma_worker_heartbeat_timestamp_seconds",
            GaugeUpdate::Timestamp,
        ),
        GaugeEvent::Queued(count) => ("cma_worker_local_queued", GaugeUpdate::Set(count)),
        GaugeEvent::Active(count) => ("cma_worker_local_active", GaugeUpdate::Set(count)),
        GaugeEvent::Stop => ("cma_worker_alive", GaugeUpdate::Decrement(1)),
        GaugeEvent::ClearQueued => ("cma_worker_local_queued", GaugeUpdate::Set(0)),
        GaugeEvent::ClearActive => ("cma_worker_local_active", GaugeUpdate::Set(0)),
    };
    (name, "worker", worker, update)
}
