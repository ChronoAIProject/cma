//! Read a notice's action from the same MongoDB snapshot as its inbox row.

use layer2_core::{
    sandbox::{Agent, AgentLogEntry, Sandbox, SandboxStoreError},
    AgentId, SandboxId,
};
use mongodb::{bson::doc, ClientSession};

use super::MongoSandboxStore;

impl MongoSandboxStore {
    // formal: core — Decode the Sandbox selected by the exact retained ID in the borrowed session. | super::sandboxes::read_sandbox
    pub(crate) async fn notification_sandbox(
        &self,
        id: &SandboxId,
        session: &mut ClientSession,
    ) -> Result<Option<Sandbox>, SandboxStoreError> {
        self.sandboxes
            .find_one(doc! { "_id": id.as_str() })
            .session(session)
            .await
            .map_err(super::mongo_request_unavailable)?
            .as_ref()
            .map(super::sandboxes::read_sandbox)
            .transpose()
    }

    // formal: core — Decode the Agent selected by the exact retained ID in the borrowed session. | super::agents::read_agent
    pub(crate) async fn notification_agent(
        &self,
        id: &AgentId,
        session: &mut ClientSession,
    ) -> Result<Option<Agent>, SandboxStoreError> {
        self.agents
            .find_one(doc! { "_id": id.as_str() })
            .session(session)
            .await
            .map_err(super::mongo_request_unavailable)?
            .as_ref()
            .map(super::agents::read_agent)
            .transpose()
    }

    // formal: core — Read the validated pending approvals from the borrowed session. | super::agent_conversation_store::reads::pending_approvals_snapshot
    pub(crate) async fn notification_approvals(
        &self,
        id: &AgentId,
        session: &mut ClientSession,
    ) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
        super::agent_conversation_store::reads::pending_approvals_snapshot(self, id, session).await
    }
}
