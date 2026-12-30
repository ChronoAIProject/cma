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

// Rule — Acquire liveness before heartbeating and carry the worker's original identity into its guard.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_start_rule(worker, result)))]
pub fn worker_start_plan(worker: &'static str) -> ([GaugeEvent; 2], &'static str) {
    ([GaugeEvent::Start, GaugeEvent::Heartbeat], worker)
}

// Rule — Write queued first and active second with the corresponding counts.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_queue_rule(queued, active, result)))]
pub fn worker_queue_plan(queued: usize, active: usize) -> [GaugeEvent; 2] {
    [GaugeEvent::Queued(queued), GaugeEvent::Active(active)]
}

// Rule — Release liveness, then clear queued and active gauges while preserving the heartbeat.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_drop_rule(result)))]
pub fn worker_drop_plan() -> [GaugeEvent; 3] {
    [
        GaugeEvent::Stop,
        GaugeEvent::ClearQueued,
        GaugeEvent::ClearActive,
    ]
}
