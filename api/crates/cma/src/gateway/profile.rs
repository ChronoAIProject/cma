//! Project immutable CMA configuration into the Event Gateway wire contract.
use layer2_core::{
    bots::{Bot, BotError},
    event_workers::projection::{self, WorkerProjection},
    ServiceId,
};
use serde_json::Value;

mod to_cma_sandbox_ops;
use to_cma_sandbox_ops::projection;
pub(super) use to_cma_sandbox_ops::snapshot;

pub(super) fn services(bot: &Bot) -> Result<Vec<ServiceId>, BotError> {
    projection::services(&projection(bot))
}
