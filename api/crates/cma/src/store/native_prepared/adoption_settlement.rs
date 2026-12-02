//! Continue the receiver's fences when prepared children become ordinary owned work.
use super::{
    create_corrupt, create_guarded_error, MongoSandboxStore, OperationContext,
    PreparedCreateReceipt,
};
use crate::store::sandbox_mongo::signed;
use crate::store::sandbox_transactions::ApplyError;
use cma_am_mongo_primitives::guarded::lifecycle_admission_filter;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::{Agent, SandboxStoreError, Workspace};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

pub(super) fn receiver_fence(
    ctx: &OperationContext,
    completed: &PreparedCreateReceipt,
    workspace_lease: &ActiveOpLease,
    agent_lease: &ActiveOpLease,
    workspace: &mut Workspace,
    agent: &mut Agent,
) -> Result<u64, ApplyError> {
    if let Some(warm_fence) = completed.lineage.warm_receiver_fence {
        let workspace_floor = ctx.lease.originating_fence();
        if warm_fence.checked_add(1) != Some(workspace_floor)
            || workspace_lease.op_fence != warm_fence
        {
            return Err(conflict());
        }
        workspace.work.next_fence = workspace.work.next_fence.max(workspace_floor);
    }
    // Historical claimed rows can also complete on a later parent fence.
    let agent_floor = completed
        .resources
        .authority_fence
        .max(agent_lease.op_fence);
    let next_agent = agent_floor
        .checked_add(1)
        .filter(|fence| *fence <= i64::MAX as u64)
        .ok_or_else(conflict)?;
    agent.work.next_fence = agent.work.next_fence.max(next_agent);
    Ok(agent_floor)
}

pub(super) async fn settle_agent(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    agent: &Agent,
    agent_row: &Document,
    lease: &ActiveOpLease,
    receiver_fence: u64,
) -> Result<(), ApplyError> {
    // Release uses the original StartAgent custody. Subsequent slot mutations
    // advance from the accepted Prepare fence on the retained receiver.
    let fence = signed(receiver_fence, "Prepared Agent receiver fence").map_err(create_corrupt)?;
    let revision = signed(agent.revision, "Prepared Agent revision").map_err(create_corrupt)?;
    let filter = lifecycle_admission_filter(
        agent.id.as_str(), Some(lease.op_fence), "ready",
        doc! {"revision": revision, "op_lease": agent_row.get_document("op_lease").map_err(create_corrupt)?},
    ).map_err(create_guarded_error)?;
    let finished = store.agents.update_one(filter, doc! {"$set": {
            "op_lease.op_fence": fence,
            (crate::store::agent_failure_pacing::ownership::SETTLED_OPERATION): {
                "operation_id": &lease.op_id, "op_fence": fence, "observation_generation": revision,
            }},
            "$unset": {"op_lease.op_id": "", "op_lease.op_kind": "",
                "op_lease.owner_member": "", "op_lease.lease_until_ms": "",
                "op_lease.deadline_at_ms": "", "op_lease.phase": "", "op_lease.admitted_fence": "",
                "startup_receiver_epoch": "", "startup_open_payload": "", "startup_open_provenance": ""}},
    ).session(&mut *session)
    .await
    .map_err(ApplyError::Driver)?;
    if finished.matched_count != 1 {
        return Err(conflict());
    }
    Ok(())
}

fn conflict() -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Conflict)
}
