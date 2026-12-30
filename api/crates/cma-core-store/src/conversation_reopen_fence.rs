//! Write-fence reopened conversation output against the validated owner and parent.

use std::future::Future;

use cma_kit_mongo::{record_bson, signed};
use layer2_core::sandbox::{
    store::{AgentReopenGuard, SandboxStoreError},
    Agent, Sandbox,
};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession,
};

use crate::{CoreStore, DOCUMENT_SCHEMA_VERSION};

pub mod rules;

use rules::{reopen_plan, ReopenPlan};

pub enum ReopenWrite<R> {
    Agent(R),
    Sandbox,
}

// formal: core — Apply the verified reopen write order and retain the first failure. | conversation_reopen_fence::rules::reopen_plan
pub async fn apply<P, R, E, F>(
    port: P,
    plan: ReopenPlan<R>,
    stale: impl FnOnce() -> E,
    mut write: impl FnMut(P, ReopenWrite<R>) -> F,
) -> Result<(), E>
where
    F: Future<Output = Result<P, E>>,
{
    let port = match plan {
        ReopenPlan::Stale => return Err(stale()),
        ReopenPlan::AgentThenSandbox(restart) => write(port, ReopenWrite::Agent(restart)).await?,
        ReopenPlan::Sandbox => port,
    };
    write(port, ReopenWrite::Sandbox).await.map(|_| ())
}

pub struct RestartFilter<'a> {
    pub agent: &'a str,
    pub revision: i64,
    pub lease: Bson,
    pub owner: &'a str,
    pub restart_operation: &'a str,
    pub fence: i64,
    pub open_operation: &'a str,
    pub open_request_sha256: &'a str,
    pub live_lease: Bson,
}

// formal: open — Specify each value in the MongoDB restart filter.
pub fn restart_filter(input: RestartFilter<'_>) -> Document {
    doc! {
        "_id": input.agent,
        "revision": input.revision,
        "op_lease": input.lease,
        "status": "restarting",
        "owner": input.owner,
        "control_restart_active_v1.operation_id": input.restart_operation,
        "agent_restart_dispatch.operation_id": input.restart_operation,
        "agent_restart_dispatch.write_fence": input.fence,
        "agent_restart_dispatch.attachment.operation_id": input.open_operation,
        "agent_restart_dispatch.attachment.request_sha256": input.open_request_sha256,
        "$expr": input.live_lease,
    }
}

// formal: no decision — Construct the constant update for both MongoDB fence writes.
pub fn reopen_update() -> Document {
    doc! {"$inc": {"agent_conversation_reopen_fence": 1_i64}}
}

pub enum ReopenFenceError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
}

pub trait ReopenFencePort: Sync {
    fn decode_parent(&self, row: &Document) -> Result<Sandbox, SandboxStoreError>;
    fn restart_live_lease_expression(&self) -> Bson;
    fn parent_filter(&self, filter: Document) -> Document;
}

impl CoreStore {
    // formal: open — The domain AgentReopenGuard validation and exact matched count still need contracts.
    pub async fn validate_and_fence_reopened_output(
        &self,
        agent: &Agent,
        guard: &AgentReopenGuard,
        session: &mut ClientSession,
        port: &impl ReopenFencePort,
    ) -> Result<(), ReopenFenceError> {
        use ReopenFenceError::{Domain, Driver};

        let row = self
            .sandboxes()
            .find_one(doc! { "_id": agent.sandbox_id.as_str() })
            .session(&mut *session)
            .await
            .map_err(Driver)?
            .ok_or(Domain(SandboxStoreError::Conflict))?;
        let parent = port.decode_parent(&row).map_err(Domain)?;
        let valid = guard
            .validate(&parent, agent, &layer2_core::now_rfc3339())
            .is_ok();
        let plan = reopen_plan(valid, guard.owner_restart.as_ref());
        apply(
            session,
            plan,
            || {
                Domain(SandboxStoreError::InvalidTransaction(
                    "reopen output authority is stale",
                ))
            },
            |session, step| {
                let parent = &parent;
                async move {
                    let matched = match step {
                        ReopenWrite::Agent(restart) => {
                            let revision = signed(agent.revision, "restart output Agent revision")
                                .map_err(SandboxStoreError::Corrupt)
                                .map_err(Domain)?;
                            let fence = signed(restart.lease.op_fence, "restart output fence")
                                .map_err(SandboxStoreError::Corrupt)
                                .map_err(Domain)?;
                            let lease = record_bson(&restart.lease)
                                .map_err(SandboxStoreError::Corrupt)
                                .map_err(Domain)?;
                            let filter = restart_filter(RestartFilter {
                                agent: agent.id.as_str(),
                                revision,
                                lease,
                                owner: agent.owner.as_str(),
                                restart_operation: &restart.restart_operation,
                                fence,
                                open_operation: &restart.open_operation,
                                open_request_sha256: &restart.open_request_sha256,
                                live_lease: port.restart_live_lease_expression(),
                            });
                            self.agents()
                                .update_one(filter, reopen_update())
                                .session(&mut *session)
                                .await
                                .map_err(Driver)?
                        }
                        ReopenWrite::Sandbox => {
                            // Fence lifecycle replacement and lease takeover against this snapshot.
                            let filter = port.parent_filter(doc! {
                                "_id": parent.id.as_str(),
                                "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                                "revision": signed(parent.revision, "reopen parent revision")
                                    .map_err(|_| Domain(SandboxStoreError::Conflict))?,
                            });
                            self.sandboxes()
                                .update_one(filter, reopen_update())
                                .session(&mut *session)
                                .await
                                .map_err(Driver)?
                        }
                    };
                    if matched.matched_count != 1 {
                        return Err(Domain(SandboxStoreError::Conflict));
                    }
                    Ok(session)
                }
            },
        )
        .await
    }
}
