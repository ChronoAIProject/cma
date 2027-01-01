//! Read a notice's action from the same MongoDB snapshot as its inbox row.

use cma_core_store::conversation_pending_approvals::pending_approvals;
use layer2_core::{
    sandbox::{Agent, AgentLogEntry, Sandbox, SandboxStoreError},
    AgentId, SandboxId,
};
use mongodb::{
    bson::doc,
    options::{FindOneOptions, ReadConcern},
    ClientSession,
};

use super::MongoSandboxStore;

impl MongoSandboxStore {
    // formal: blocked — Read the exact retained Sandbox in the borrowed session. | MongoDB lookup and BSON decoding | Preserve the exact identifier, missing document and reader failure. | store::sandbox_mongo_integration_tests::agent_log_read_tests::bounded_window_tests::prepared::approvals::approval_suffix_stays_in_the_captured_snapshot_after_resolution
    pub(crate) async fn notification_sandbox(
        &self,
        id: &SandboxId,
        session: &mut ClientSession,
        standalone_snapshot: bool,
    ) -> Result<Option<Sandbox>, SandboxStoreError> {
        self.sandboxes
            .find_one(doc! { "_id": id.as_str() })
            .with_options(
                FindOneOptions::builder()
                    .read_concern(standalone_snapshot.then(ReadConcern::snapshot))
                    .build(),
            )
            .session(session)
            .await
            .map_err(super::mongo_request_unavailable)?
            .as_ref()
            .map(super::sandboxes::read_sandbox)
            .transpose()
    }

    // formal: blocked — Read the exact retained Agent in the borrowed session. | MongoDB lookup and BSON decoding | Preserve the exact identifier, missing document and reader failure. | store::sandbox_mongo_integration_tests::agent_log_read_tests::bounded_window_tests::prepared::approvals::approval_suffix_stays_in_the_captured_snapshot_after_resolution
    pub(crate) async fn notification_agent(
        &self,
        id: &AgentId,
        session: &mut ClientSession,
        standalone_snapshot: bool,
    ) -> Result<Option<Agent>, SandboxStoreError> {
        self.agents
            .find_one(doc! { "_id": id.as_str() })
            .with_options(
                FindOneOptions::builder()
                    .read_concern(standalone_snapshot.then(ReadConcern::snapshot))
                    .build(),
            )
            .session(session)
            .await
            .map_err(super::mongo_request_unavailable)?
            .as_ref()
            .map(super::agents::read_agent)
            .transpose()
    }

    // formal: blocked — Read the pending approvals for the supplied Agent in the borrowed session. | MongoDB conversation snapshot | Forward the identifier and session with the read concern of the already-open inbox transaction. | store::sandbox_mongo_integration_tests::agent_log_read_tests::bounded_window_tests::prepared::approvals::approval_suffix_stays_in_the_captured_snapshot_after_resolution
    pub(crate) async fn notification_approvals(
        &self,
        id: &AgentId,
        session: &mut ClientSession,
    ) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
        pending_approvals(self.logs(), id, self.bounded_approval_reads, session, false).await
    }
}
