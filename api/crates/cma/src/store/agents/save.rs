//! Preserve legacy CAS, joining an owner fence for scoped transport effects.
use super::super::native_retirement_action;
use super::super::sandbox_mongo::{
    commit_transaction, is_duplicate_key, record_bson, signed, start_transaction, CommitOutcome,
    MongoSandboxStore, DOCUMENT_SCHEMA_VERSION, TRANSACTION_ATTEMPTS,
};
use super::{agent_replacement_fields, read_agent};
use crate::store::agent_ownership::admission::{store_deadline, AdmittedOpenError};
use crate::store::agent_ownership::FenceError;
use crate::store::agent_title_state::record_title_value;
use crate::store::transaction_terminal::{with_member_permit, GuardedTerminal as _};
use cma_core_store::sandbox_storage::agent_records::classify_agent_miss;
use cma_core_store::sandbox_storage::retirement_child_writes::adds_obligation;
use layer2_core::ids::{AgentId, SandboxId};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Agent;
use mongodb::bson::{doc, Bson, Document};

pub(super) async fn save(
    store: &MongoSandboxStore,
    expected_revision: u64,
    agent: Agent,
) -> Result<(), SandboxStoreError> {
    if agent.revision
        != expected_revision
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?
    {
        return Err(SandboxStoreError::Conflict);
    }
    let filter = doc! {
        "_id": agent.id.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "revision": signed(expected_revision, "expected agent revision")
            .map_err(|_| SandboxStoreError::Conflict)?,
        "last_seq": signed(agent.conversation.last_seq, "agent log sequence")
            .map_err(SandboxStoreError::Corrupt)?,
        "channel_reuse_cleanup_execution": { "$exists": false },
    "channel_history_seal": { "$exists": false },
        "record.title": record_title_value(&agent),
        "owner": agent.owner.as_str(),
        "record.owner": agent.owner.as_str(),
        "sandbox_id": agent.sandbox_id.as_str(),
        "record.sandbox_id": agent.sandbox_id.as_str(),
        "workspace_id": agent.workspace_id.as_str(),
        "record.workspace_id": agent.workspace_id.as_str(),
        "worktree_id": agent.worktree_id.as_str(),
        "record.worktree_id": agent.worktree_id.as_str(),
        "record.work.worktree_recoveries": if agent.work.worktree_recoveries.is_empty() {
            Bson::Null
        } else {
            record_bson(&agent.work.worktree_recoveries).map_err(SandboxStoreError::Corrupt)?
        },
        "record.profile": record_bson(&agent.profile)
            .map_err(SandboxStoreError::Corrupt)?,
        "record.conversation.settings": record_bson(&agent.conversation.settings)
            .map_err(SandboxStoreError::Corrupt)?,
        "record.work.resolved_skills": record_bson(&agent.work.resolved_skills)
            .map_err(SandboxStoreError::Corrupt)?,
        "record.work.live_skills": if agent.work.live_skills.is_empty() { Bson::Null } else {
            record_bson(&agent.work.live_skills).map_err(SandboxStoreError::Corrupt)?
        },
    };
    let current_row = store
        .agents
        .find_one(doc! { "_id": agent.id.as_str() })
        .await
        .map_err(driver)?
        .ok_or(SandboxStoreError::Conflict)?;
    let current = read_agent(&current_row)?;
    if current.conversation.turn_timeout != agent.conversation.turn_timeout {
        return Err(SandboxStoreError::Conflict);
    }
    let mut fields = agent_replacement_fields(&agent)?;
    super::super::agent_log_integrity::carry_integrity_for_revision(
        &current_row,
        &current,
        &agent,
        &mut fields,
    )?;
    let new_obligation = adds_obligation(&current, &agent).then_some(&current.sandbox_id);
    let result = update(store, &agent.id, filter, fields, new_obligation).await?;
    if result.matched_count == 1 {
        Ok(())
    } else {
        Err(classify_agent_miss(&store.agents, &agent.id).await?)
    }
}

async fn update(
    store: &MongoSandboxStore,
    id: &AgentId,
    filter: Document,
    fields: Document,
    new_obligation: Option<&SandboxId>,
) -> Result<mongodb::results::UpdateResult, SandboxStoreError> {
    let update = doc! {"$set": fields};
    let owner_scoped = store.agent_ownership.is_some()
        && layer2_core::agent_ownership::execution_owner().is_some();
    if new_obligation.is_none() && !owner_scoped {
        return store
            .agents
            .update_one(filter, update)
            .await
            .map_err(driver);
    }
    let member = store.admitted_owner_member(id);
    for _ in 0..TRANSACTION_ATTEMPTS {
        let (mut session, admission) = match store
            .open_admitted_session(member.as_deref(), store_deadline(), "agent_save")
            .await
        {
            Ok(opened) => opened,
            Err(AdmittedOpenError::Timeout) => {
                return Err(SandboxStoreError::Unavailable(
                    "member write admission deadline exceeded".into(),
                ))
            }
            Err(AdmittedOpenError::Driver(error))
                if native_retirement_action::retryable_body_error(&error) =>
            {
                continue
            }
            Err(AdmittedOpenError::Driver(error)) => return Err(driver(error)),
        };
        let outcome = with_member_permit(admission, async {
            if let Err(error) = start_transaction(&mut session).await {
                let _ = session.abort_guarded().await;
                if native_retirement_action::retryable_body_error(&error) {
                    return Ok(None);
                }
                return Err(driver(error));
            }
            if let Err(error) = store.fence_agent_effect_transaction(id, &mut session).await {
                let _ = session.abort_guarded().await;
                return match error {
                    FenceError::Driver(error)
                        if native_retirement_action::retryable_body_error(&error) =>
                    {
                        Ok(None)
                    }
                    FenceError::Driver(error) => Err(driver(error)),
                    FenceError::Domain(error) => Err(error),
                };
            }
            if let Some(sandbox) = new_obligation {
                match store
                    .core()
                    .fence_retirement_obligation(
                        sandbox.as_str(),
                        &mut session,
                        crate::store::work_schema::query,
                    )
                    .await
                {
                    Ok(true) => {}
                    Ok(false) => {
                        let _ = session.abort_guarded().await;
                        return Err(SandboxStoreError::Conflict);
                    }
                    Err(error) if native_retirement_action::retryable_body_error(&error) => {
                        let _ = session.abort_guarded().await;
                        return Ok(None);
                    }
                    Err(error) => return Err(driver(error)),
                }
            }
            let result = match store
                .agents
                .update_one(filter.clone(), update.clone())
                .session(&mut session)
                .await
            {
                Ok(result) => result,
                Err(error) if native_retirement_action::retryable_body_error(&error) => {
                    let _ = session.abort_guarded().await;
                    return Ok(None);
                }
                Err(error) => return Err(driver(error)),
            };
            match commit_transaction(&mut session).await {
                CommitOutcome::Committed => Ok(Some(result)),
                CommitOutcome::Retry(_) => Ok(None),
                CommitOutcome::Unknown(error) | CommitOutcome::Failed(error) => Err(driver(error)),
            }
        })
        .await?;
        if let Some(result) = outcome {
            return Ok(result);
        }
    }
    Err(SandboxStoreError::Conflict)
}

fn driver(error: mongodb::error::Error) -> SandboxStoreError {
    if is_duplicate_key(&error) {
        SandboxStoreError::Duplicate
    } else {
        SandboxStoreError::Unavailable(error.to_string())
    }
}
