//! Baseline for paired fixtures; production always validates shared metadata.
use super::{LogReadIntegrity, ReadHead};
use crate::store::sandbox_mongo::MongoSandboxStore;
use layer2_core::{sandbox::store::SandboxStoreError, AgentId};
use mongodb::ClientSession;

pub(in crate::store) struct LegacyIntegrity;

#[async_trait::async_trait]
impl LogReadIntegrity<MongoSandboxStore> for LegacyIntegrity {
    async fn read_head(
        &self,
        store: &MongoSandboxStore,
        agent_id: &AgentId,
        session: &mut ClientSession,
    ) -> Result<Option<ReadHead>, SandboxStoreError> {
        let row = store
            .agents
            .find_one(mongodb::bson::doc! { "_id": agent_id.as_str() })
            .read_concern(mongodb::options::ReadConcern::snapshot())
            .session(session)
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        row.as_ref()
            .map(|row| {
                crate::store::agents::read_agent(row)
                    .map(|agent| ReadHead::from_agent(&agent, false))
            })
            .transpose()
    }
}
