//! Publication projection planner used by the existing transaction.
pub(super) use cma_core_store::agent_log_segments::writer_projection::{plan, ProjectionDelta};

#[cfg(test)]
use super::{digest, projection, writer_plan::SourceFormat, Head};
#[cfg(test)]
use layer2_core::sandbox::{Agent, AgentLogEntry, AgentLogProjectionState};
#[cfg(test)]
use mongodb::bson;
#[cfg(test)]
use projection::Projection;

#[cfg(test)]
#[path = "writer_projection_tests.rs"]
pub(super) mod tests;
