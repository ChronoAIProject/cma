//! Continue the receiver's fences when prepared children become ordinary owned work.
use super::super::{create_corrupt, create_guarded_error};
use crate::store::sandbox_mongo::signed;
use crate::store::sandbox_mongo::MongoSandboxStore;
use crate::store::sandbox_transactions::ApplyError;
use cma_am_mongo_primitives::guarded::lifecycle_admission_filter;
use cma_operation_runner::fenced_timeout::prepared_store_postimage_rules::prepared_child_fence;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::{Agent, SandboxStoreError, Workspace};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

pub(super) fn workspace_fence(
    lease: &ActiveOpLease,
    initialization_fence: Option<u64>,
    workspace: &mut Workspace,
) -> Result<u64, ApplyError> {
    let plan = prepared_child_fence(
        lease.op_fence,
        initialization_fence.unwrap_or_default(),
        workspace.work.next_fence,
    )
    .ok_or_else(conflict)?;
    workspace.work.next_fence = plan.next;
    Ok(plan.receiver)
}

pub(super) fn agent_fence(
    lease: &ActiveOpLease,
    prepare_fence: u64,
    agent: &mut Agent,
) -> Result<u64, ApplyError> {
    let plan = prepared_child_fence(lease.op_fence, prepare_fence, agent.work.next_fence)
        .ok_or_else(conflict)?;
    agent.work.next_fence = plan.next;
    Ok(plan.receiver)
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
