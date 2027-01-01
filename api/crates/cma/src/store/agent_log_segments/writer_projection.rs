//! Name the shared projection planner for the tests of the existing publication.
pub(super) use cma_core_store::agent_log_segments::writer_projection::plan;

use super::{digest, projection, writer_plan::SourceFormat, Head};
use layer2_core::sandbox::{Agent, AgentLogEntry, AgentLogProjectionState};
use mongodb::bson;
use projection::Projection;

#[path = "writer_projection_tests.rs"]
pub(super) mod tests;
