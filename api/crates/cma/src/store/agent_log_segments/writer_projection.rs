//! Legacy entry point for the bounded publication projection plan.

pub(super) use cma_core_store::agent_log_storage::publication_projection::{
    plan_publication_projection as plan, ProjectionDelta,
};

#[cfg(test)]
#[path = "writer_projection_tests.rs"]
pub(super) mod tests;
