use super::*;
use crate::allocation_bucket_coverage::retained_event_scope;
use crate::allocation_bucket_publication::{
    plan_materialization_range, raw_event_intersects, validate_materialization_events,
    MaterializationRange,
};
use crate::sandbox_usage::UsageEvent;

/// Preserve event fold order, including floating point rounding and gap checks.
// formal: core — Check the original inputs before folding the selected events in order. | allocation_bucket_publication::validate_materialization_events
pub fn build_covered(
    state: &SandboxUsage,
    events: &[UsageEvent],
    range: Range,
    queried_to: u64,
) -> Result<DayBucket> {
    match plan_materialization_range(range, queried_to, events.len()) {
        MaterializationRange::Refuse => return Err(MetricsError::Unavailable),
        MaterializationRange::DayEndOverflow => {
            // Preserve the original arithmetic at the point where it is evaluated.
            let day_end = range.from + DAY;
            if queried_to > day_end {
                return Err(MetricsError::Unavailable);
            }
        }
        MaterializationRange::Accept => (),
    }
    validate_materialization_events(state, events)?;
    let foreign_scope = !retained_event_scope(state, events);
    let projection = |range: Range| {
        // The raw query excludes nonintersecting events before checking owner.
        // Preserve that distinction for corrupt foreign-scope input as well.
        let selected: Vec<_> = if foreign_scope {
            events
                .iter()
                .filter(|e| {
                    raw_event_intersects(
                        range,
                        Range {
                            from: e.started_at,
                            to: e.ended_at,
                        },
                    )
                })
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        Slice {
            range,
            projection: allocation::project(
                state,
                if foreign_scope { &selected } else { events },
                range,
            ),
        }
    };
    let bucket = DayBucket {
        version: 1,
        sandbox_id: state.sandbox_id.to_string(),
        owner: state.owner.to_string(),
        revision: state.revision,
        source_seq: state.source_seq,
        source_revision: state.source_revision,
        allocation: state.allocation.clone(),
        created_at: state.created_at,
        tracking_started_at: state.tracking_started_at,
        complete_lifecycle: state.complete_lifecycle,
        last_observed_at: state.last_observed_at,
        day: range.from,
        total: projection(range),
        hours: (range.from..range.to)
            .step_by(HOUR as usize)
            .map(|from| {
                projection(Range {
                    from,
                    to: from + HOUR,
                })
            })
            .collect(),
        boundary: Some(boundary::Boundary::new(
            state, events, range.from, queried_to,
        )),
    };
    bucket.validate()?;
    Ok(bucket)
}
