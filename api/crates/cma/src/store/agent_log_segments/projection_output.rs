//! Domain output evidence shared by publication and invisible bootstrap.

pub(in crate::store::agent_log_segments) use cma_core_store::agent_log_storage::publication_output::{
    call_id, document, fold, tool_key, validate,
};

#[cfg(test)]
#[path = "projection_output_tests.rs"]
mod tests;
