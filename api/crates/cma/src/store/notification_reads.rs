//! Read a notice's action from the same MongoDB snapshot as its inbox row.

use cma_core_store::conversation_pending_approvals::pending_approvals;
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

    // formal: no decision — Read the validated pending approvals from the borrowed session.
    pub(crate) async fn notification_approvals(
        &self,
        id: &AgentId,
        session: &mut ClientSession,
    ) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
        pending_approvals(self.logs(), id, self.bounded_approval_reads, session).await
    }
}
