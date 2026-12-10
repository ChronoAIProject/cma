//! The Event Gateway authority: records the owner still holds in CMAEG, and
//! the provider bindings and binding conversations AM keeps for it.
use super::*;
use futures_util::TryStreamExt as _;
use mongodb::bson::{doc, Bson, Document};

#[async_trait::async_trait]
pub(crate) trait GatewayResidue: Send + Sync {
    /// The owner's connection and channel records in the Event Gateway in any
    /// state, from the Gateway's complete owner census, or why it failed.
    async fn owner_records(&self, owner: &SubjectId) -> Result<u64, String>;
}

#[async_trait::async_trait]
impl GatewayResidue for crate::gateway::GatewayBots {
    async fn owner_records(&self, owner: &SubjectId) -> Result<u64, String> {
        let (connections, channels) = self
            .owner_record_census(owner)
            .await
            .map_err(|error| error.to_string())?;
        connections
            .checked_add(channels)
            .ok_or_else(|| "Gateway census overflow".to_owned())
    }
}

/// The residue class a surviving Gateway record reports.
pub(super) const CONNECTIONS: &str = "event_gateway_connections";

/// The owner's Gateway records. Without a configured Gateway authority
/// nothing proves them absent, so the receipt stays pending.
pub(super) async fn remaining(
    executor: &ErasureExecutor,
    subject: &SubjectId,
) -> Result<u64, ErasureFailure> {
    executor
        .gateway
        .as_ref()
        .ok_or_else(unavailable)?
        .owner_records(subject)
        .await
        .map_err(|_| unavailable())
}

/// Provider bindings the owner still holds, with every binding conversation
/// of those bindings. The catalog keeps bindings in custody rather than
/// erasing them, so both are counted here directly.
pub(super) async fn owner_bindings(
    executor: &ErasureExecutor,
    subject: &SubjectId,
) -> Result<u64, ErasureFailure> {
    let bindings: Vec<Bson> = executor
        .db
        .collection::<Document>("provider_bindings")
        .find(doc! {"record.owner": subject.as_str()})
        .projection(doc! {"_id": 1})
        .await
        .map_err(|_| unavailable())?
        .try_collect::<Vec<_>>()
        .await
        .map_err(|_| unavailable())?
        .into_iter()
        .map(|row| row.get("_id").cloned().ok_or_else(unavailable))
        .collect::<Result<_, _>>()?;
    if bindings.is_empty() {
        return Ok(0);
    }
    let conversations = executor
        .db
        .collection::<Document>("binding_conversations")
        .count_documents(doc! {"binding_id": {"$in": &bindings}})
        .await
        .map_err(|_| unavailable())?;
    Ok(bindings.len() as u64 + conversations)
}
