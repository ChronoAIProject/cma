//! Reopen output through Core Store on the caller's transaction.

use cma_core_store::conversation_reopen_fence::{ReopenFenceError, ReopenFencePort};
use layer2_core::sandbox::{
    store::{AgentReopenGuard, SandboxStoreError},
    Agent, Sandbox,
};
use mongodb::{
    bson::{Bson, Document},
    ClientSession,
};

use super::{ApplyError, MongoSandboxStore};

pub(in crate::store) async fn validate_and_fence(
    store: &MongoSandboxStore,
    agent: &Agent,
    guard: &AgentReopenGuard,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    store
        .core()
        .validate_and_fence_reopened_output(agent, guard, session, &ReopenSource)
        .await
        .map_err(|error| match error {
            ReopenFenceError::Domain(error) => ApplyError::Domain(error),
            ReopenFenceError::Driver(error) => ApplyError::Driver(error),
        })
}

struct ReopenSource;

impl ReopenFencePort for ReopenSource {
    fn decode_parent(&self, row: &Document) -> Result<Sandbox, SandboxStoreError> {
        super::super::sandboxes::read_sandbox(row)
    }

    fn restart_live_lease_expression(&self) -> Bson {
        crate::store::agent_control_transaction::restart_live_lease_expression().into()
    }

    fn parent_filter(&self, filter: Document) -> Document {
        crate::store::work_schema::query(
            crate::store::work_claim_authority::without_ledger_maintenance(filter),
        )
    }
}
