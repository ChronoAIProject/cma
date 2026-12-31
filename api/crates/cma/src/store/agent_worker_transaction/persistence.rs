//! Aggregate CAS and the fence of a retiring Sandbox inside the publication transaction.
use super::*;
use cma_core_store::lifecycle_transaction::integrity_write::classify_aggregate_write;

pub(super) async fn advance_agent(
    store: &MongoSandboxStore,
    current_row: &Document,
    current: &Agent,
    next: &Agent,
    mutation: &AgentWorkMutation,
    integrity: mongodb::bson::Document,
    session: &mut mongodb::ClientSession,
) -> Result<(), ApplyError> {
    let lease = current
        .work
        .lease
        .as_ref()
        .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    let mut fields = agent_replacement_fields(next).map_err(ApplyError::Domain)?;
    crate::store::agent_conversation_store::carry_checkpoint_fields(
        current_row,
        current,
        next,
        &mut fields,
    )
    .map_err(ApplyError::Domain)?;
    fields.insert("agent_log_integrity_v1", integrity);
    fields.insert(
        "last_seq",
        signed(next.conversation.last_seq, "agent log sequence")
            .map_err(SandboxStoreError::Corrupt)
            .map_err(ApplyError::Domain)?,
    );
    let mut filter = doc! {
        "_id": current.id.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "revision": signed(mutation.expected_agent_revision, "agent revision")
            .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?,
        "last_seq": signed(current.conversation.last_seq, "agent log sequence")
            .map_err(SandboxStoreError::Corrupt)
            .map_err(ApplyError::Domain)?,
        "channel_reuse_cleanup_execution": { "$exists": false },
        "channel_history_seal": { "$exists": false },
        "work_lease_holder": &mutation.holder,
        "work_lease_fence": signed(mutation.fence, "agent work lease fence")
            .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?,
        "work_lease_expires_at": &lease.expires_at,
        "work_next_fence": signed(current.work.next_fence, "agent work next fence")
            .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?,
    };
    owner_stop::fence_live_lease(&mut filter, mutation);
    restart_ready::fence_live_lease(&mut filter, current);
    fence_publication_only_work_lease(&mut filter, current, mutation);
    let advanced = store
        .agents
        .update_one(filter, doc! { "$set": fields })
        .session(session)
        .await
        .map_err(|error| ApplyError::from(classify_aggregate_write(error)))?;
    if advanced.matched_count == 1 {
        Ok(())
    } else {
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    }
}

#[inline(never)]
pub(super) fn fence_retired_sandbox<'a>(
    store: &'a MongoSandboxStore,
    current: &'a Agent,
    current_worktree: &'a Worktree,
    entry_count: u64,
    mutation: &'a AgentWorkMutation,
    session: &'a mut mongodb::ClientSession,
) -> impl std::future::Future<Output = Result<(), ApplyError>> + Send + 'a {
    Box::pin(async move {
        let sandbox = store
            .sandboxes
            .find_one(doc! { "_id": current.sandbox_id.as_str() })
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
            .as_ref()
            .map(crate::store::sandboxes::read_sandbox)
            .transpose()
            .map_err(ApplyError::Domain)?
            .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
        let no_runtime_proof =
            layer2_core::sandbox::store::retiring_sandbox_process_is_absent(current, &sandbox);
        if publishes_stop(current, mutation)
            && !no_runtime_proof
            && layer2_core::sandbox::store::missing_runtime_stop_is_eligible(current, &sandbox)
            && !store.missing_runtime_stop_enabled
        {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
        validate_agent_work_mutation_with_sandbox(
            current,
            current_worktree,
            entry_count,
            mutation,
            &sandbox,
        )
        .map_err(|error| contention::validation_error(current, mutation, error))?;
        // Serialize the no-runtime proof with any concurrent parent publication.
        let written = store
            .sandboxes
            .update_one(
                crate::store::work_schema::query(doc! {
                    "_id": sandbox.id.as_str(),
                    "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                    "revision": signed(sandbox.revision, "retiring sandbox revision")
                        .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?,
                }),
                doc! { "$inc": { "runtime_writer_claim_fence": 1_i64 } },
            )
            .session(&mut *session)
            .await
            .map_err(|error| {
                contention::phase(mutation, "retired_sandbox_fence", ApplyError::Driver(error))
            })?;
        if written.matched_count != 1 {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
        Ok(())
    })
}
