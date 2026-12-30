use cma_core_store::command_reservation_fence::rules::write_matched;
use cma_core_store::conversation_reopen_fence::{
    apply, reopen_update, restart_filter, rules::reopen_plan, ReopenWrite, RestartFilter,
};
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
    let current = guard
        .validate(&parent, agent, &layer2_core::now_rfc3339())
        .is_ok();
    apply(
        session,
        reopen_plan(current, guard.owner_restart.as_ref()),
        || ApplyError::Domain(SandboxStoreError::InvalidTransaction("reopen output authority is stale")),
        |session, step| {
            let parent = &parent;
            async move {
            let matched = match step {
                ReopenWrite::Agent(restart) => {
                    let revision = super::signed(agent.revision, "restart output Agent revision")
                        .map_err(SandboxStoreError::Corrupt)
                        .map_err(ApplyError::Domain)?;
                    let fence = super::signed(restart.lease.op_fence, "restart output fence")
                        .map_err(SandboxStoreError::Corrupt)
                        .map_err(ApplyError::Domain)?;
                    let lease = crate::store::sandbox_mongo::record_bson(&restart.lease)
                        .map_err(SandboxStoreError::Corrupt)
                        .map_err(ApplyError::Domain)?;
                    let filter = restart_filter(RestartFilter {
                        agent: agent.id.as_str(),
                        revision,
                        lease,
                        owner: agent.owner.as_str(),
                        restart_operation: &restart.restart_operation,
                        fence,
                        open_operation: &restart.open_operation,
                        open_request_sha256: &restart.open_request_sha256,
                        live_lease: crate::store::agent_control_transaction::restart_live_lease_expression().into(),
                    });
                    store.agents.update_one(filter, reopen_update())
                        .session(&mut *session).await.map_err(ApplyError::Driver)?
                }
                ReopenWrite::Sandbox => {
                    // Fence lifecycle replacement and lease takeover against this snapshot.
                    let filter = crate::store::work_claim_authority::without_ledger_maintenance(doc! {
                        "_id": parent.id.as_str(), "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                        "revision": super::signed(parent.revision, "reopen parent revision")
                            .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?,
                    });
                    store.sandboxes.update_one(crate::store::work_schema::query(filter), reopen_update())
                        .session(&mut *session).await.map_err(ApplyError::Driver)?
                }
            };
            if !write_matched(matched.matched_count) {
                return Err(ApplyError::Domain(SandboxStoreError::Conflict));
            }
            Ok(session)
            }
        },
    ).await
}
