//! Write-fence reopened conversation output against the validated owner and parent.

use std::future::Future;

use mongodb::bson::{doc, Bson, Document};

pub mod rules;

use rules::ReopenPlan;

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

// formal: blocked — mongodb::bson::doc! constructs the stored filter after the checked reopen plan.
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

// formal: blocked — mongodb::bson::doc! constructs the unchanged guarded update for both writes.
pub fn reopen_update() -> Document {
    doc! {"$inc": {"agent_conversation_reopen_fence": 1_i64}}
}
