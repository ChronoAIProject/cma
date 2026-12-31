//! The projection of a failed startup belongs to Core Store. This names it for the steps that stay here.
pub(super) use cma_core_store::agent_log_segments::startup_failure::projection::{
    classification::{invalid, ApplyError},
    FailedProjection, WITNESS,
};

#[cfg(test)]
mod tests;
