//! Run the allocation history worker under its retained deadline and pacing.
use crate::{
    allocation_bucket_schema_plan::Lane,
    allocation_maintenance_rules::{
        allocation_maintenance_event, allocation_maintenance_schedule,
        allocation_maintenance_warning, Maintenance, MaintenanceEvent, MaintenanceSchedule,
    },
    sandbox_metrics::Result,
};
use std::{
    future::Future,
    time::{Duration, Instant},
};

// The application's existing trace target is part of its logging filter.
const TARGET: &str = "cma::sandbox_metrics::allocation_maintenance";

// formal: core — Use the proved lane order and timing for each Tokio maintenance cycle. | allocation_maintenance_rules::allocation_maintenance_schedule
pub async fn maintain_allocation_history<F>(maintain: impl Fn(Lane) -> F)
where
    F: Future<Output = Result<Maintenance>>,
{
    let schedule = allocation_maintenance_schedule();
    loop {
        maintain_cycle(&schedule, &maintain).await;
    }
}

// formal: core — Observe the original Tokio timeout and driver result, record its proved disposition, then idle for the full interval. | allocation_maintenance_rules::allocation_maintenance_event
async fn maintain_cycle<F>(schedule: &MaintenanceSchedule, maintain: &impl Fn(Lane) -> F)
where
    F: Future<Output = Result<Maintenance>>,
{
    for lane in schedule.lanes {
        let started = Instant::now();
        let result =
            tokio::time::timeout(Duration::from_secs(schedule.deadline_secs), maintain(lane)).await;
        let event = allocation_maintenance_event(result.as_ref().ok());
        record_event(lane, event, started);
        // Pause after every observation, including failure and unclaimed work.
        tokio::time::sleep(Duration::from_secs(schedule.idle_secs)).await;
    }
}

// formal: core — Record the proven severity and only the selected event with the original synchronous tracing guard. | allocation_maintenance_rules::allocation_maintenance_warning
fn record_event(lane: Lane, event: MaintenanceEvent<'_>, started: Instant) {
    let root = if allocation_maintenance_warning(&event) {
        tracing::warn_span!(target: TARGET, parent:None, "usage_allocation_maintenance")
    } else {
        tracing::info_span!(target: TARGET, parent:None, "usage_allocation_maintenance")
    };
    if root.is_disabled() {
        return;
    }
    let _entered = root.enter();
    match event {
        MaintenanceEvent::Published(done) => tracing::info!(target: TARGET, parent:&root,
            lane=lane.label(), states=done.states, source_rows=done.source_rows,
            reused=done.reused, written=done.written, pass_complete=done.pass_complete,
            elapsed_ms=started.elapsed().as_millis() as u64,
            outcome="published", "Usage allocation maintenance completed"),
        MaintenanceEvent::Idle => {}
        MaintenanceEvent::Unavailable => {
            tracing::warn!(target: TARGET, parent:&root, lane=lane.label(),
            elapsed_ms=started.elapsed().as_millis() as u64,
            outcome="unavailable", "Usage allocation maintenance incomplete")
        }
        MaintenanceEvent::Deadline => {
            tracing::warn!(target: TARGET, parent:&root, lane=lane.label(),
            elapsed_ms=started.elapsed().as_millis() as u64,
            outcome="deadline", "Usage allocation maintenance incomplete")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[tokio::test(start_paused = true)]
    async fn deadline_and_success_each_leave_a_full_idle_interval() {
        let zero = tokio::time::Instant::now();
        let starts = RefCell::new(Vec::new());
        maintain_cycle(&allocation_maintenance_schedule(), &|lane| {
            starts
                .borrow_mut()
                .push((lane.label(), zero.elapsed().as_secs()));
            async move {
                let duration = match lane {
                    Lane::Live => Duration::from_secs(41),
                    Lane::Backfill => Duration::from_secs(1),
                };
                tokio::time::sleep(duration).await;
                Ok(Maintenance::default())
            }
        })
        .await;
        assert_eq!(starts.into_inner(), [("live", 0), ("backfill", 42)]);
        assert_eq!(zero.elapsed(), Duration::from_secs(45));
    }
}
