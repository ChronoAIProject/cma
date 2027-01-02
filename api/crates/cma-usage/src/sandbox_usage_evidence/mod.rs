//! Immutable resource-time evidence, independent of prices and delivery.
mod measured;
mod measured_model;
#[doc(hidden)]
pub mod measured_rules;
mod measured_support;
pub(crate) mod quantize;
pub mod shadow;

pub use crate::allocated_evidence::{MinuteFact, Projection, MAX_FACTS};

use crate::sandbox_usage::{UsageError, UsageEvent};

/// Project the billable fields of an immutable usage event.
// formal: core — Pass the source interval, allocation, stored counters and cursor. | allocated_evidence::project_interval
pub fn project(event: &UsageEvent, cursor: u64) -> Result<Projection, UsageError> {
    crate::allocated_evidence::project_interval(
        event.started_at,
        event.ended_at,
        &event.allocation,
        &event.quantity,
        cursor,
    )
}
pub use measured::freeze_measured;
pub use measured_model::{
    ExpectedMinute, FrozenMeasuredMinute, MeasuredError, MeasuredMetric, MeasuredMinute,
    MeasuredQuality,
};
pub use measured_support::ObservedSupport;

#[cfg(test)]
mod measured_tests;
#[cfg(test)]
mod quantize_tests;
#[cfg(test)]
mod tests;
