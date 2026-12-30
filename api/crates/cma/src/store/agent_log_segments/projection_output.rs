//! CMA re-exports for output evidence readers and writers.
pub(in crate::store::agent_log_segments) use cma_core_store::agent_log_segments::projection_output::{
    call_id, fold, tool_key,
};

#[cfg(test)]
#[path = "projection_output_tests.rs"]
mod tests;
