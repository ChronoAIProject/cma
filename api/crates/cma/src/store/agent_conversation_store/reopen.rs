use layer2_core::sandbox::store::{AgentReopenGuard, SandboxStoreError};
use layer2_core::sandbox::Agent;
use mongodb::{bson::doc, ClientSession};

use super::{ApplyError, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION};

pub(in crate::store) async fn validate_and_fence(
    store: &MongoSandboxStore,
    agent: &Agent,
    guard: &AgentReopenGuard,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let row = store
        .sandboxes
        .find_one(doc! { "_id": agent.sandbox_id.as_str() })
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
        .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    let parent = super::super::sandboxes::read_sandbox(&row).map_err(ApplyError::Domain)?;
    guard
        .validate(&parent, agent, &layer2_core::now_rfc3339())
        .map_err(|_| {
            ApplyError::Domain(SandboxStoreError::InvalidTransaction(
                "reopen output authority is stale",
            ))
        })?;
    if let Some(restart) = &guard.owner_restart {
        let revision = super::signed(agent.revision, "restart output Agent revision")
            .map_err(SandboxStoreError::Corrupt)
            .map_err(ApplyError::Domain)?;
        let fence = super::signed(restart.lease.op_fence, "restart output fence")
            .map_err(SandboxStoreError::Corrupt)
            .map_err(ApplyError::Domain)?;
        let lease = crate::store::sandbox_mongo::record_bson(&restart.lease)
            .map_err(SandboxStoreError::Corrupt)
            .map_err(ApplyError::Domain)?;
        let locked = store.agents.update_one(
            doc! {
                "_id": agent.id.as_str(),
                "revision": revision,
                "op_lease": lease,
                "status": "restarting",
                "owner": agent.owner.as_str(),
                "control_restart_active_v1.operation_id": &restart.restart_operation,
                "agent_restart_dispatch.operation_id": &restart.restart_operation,
                "agent_restart_dispatch.write_fence": fence,
                "agent_restart_dispatch.attachment.operation_id": &restart.open_operation,
                "agent_restart_dispatch.attachment.request_sha256": &restart.open_request_sha256,
                "$expr": crate::store::agent_control_transaction::restart_live_lease_expression(),
            },
            doc! {"$inc": {"agent_conversation_reopen_fence": 1_i64}},
        ).session(&mut *session).await.map_err(ApplyError::Driver)?;
        if locked.matched_count != 1 {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
    }
    // A real write prevents lifecycle replacement/lease takeover from committing
    // concurrently with a receipt based on an obsolete transaction snapshot.
    let filter = crate::store::work_claim_authority::without_ledger_maintenance(doc! {
        "_id": parent.id.as_str(), "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "revision": super::signed(parent.revision, "reopen parent revision")
            .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?,
    });
    let locked = store
        .sandboxes
        .update_one(
            crate::store::work_schema::query(filter),
            doc! { "$inc": { "agent_conversation_reopen_fence": 1_i64 } },
        )
        .session(session)
        .await
        .map_err(ApplyError::Driver)?;
    if locked.matched_count != 1 {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    Ok(())
}
