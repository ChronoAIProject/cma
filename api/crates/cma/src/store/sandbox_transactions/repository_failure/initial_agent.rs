//! Settle a proven, never-dispatched Agent bootstrap and its exclusive allocation together.
use super::*;
use crate::sandbox::native_retire::RetireRequest;
use crate::store::agent_log_segments::transaction_scope::RetirementScope;
use crate::store::creation_outcomes::publication::{failure_update, transition_claimed_outcome};
use crate::store::transaction_terminal::GuardedTerminal;
use crate::store::LifecycleLease;
use cma_am_mongo_primitives::guarded::TransitionOutcome;
use layer1_public::rest::creation_outcomes::RefusalCode;
use layer2_core::{StoreError, SubjectId};

fn unavailable(error: impl std::fmt::Debug) -> StoreError {
    StoreError::Unavailable(format!("bootstrap retirement: {error:?}"))
}

fn failed_before_dispatch(agent: &Agent, operation: &LifecycleRecord) -> bool {
    agent.origin
        == (AgentOrigin::Lifecycle {
            operation_id: operation.id.clone(),
        })
        && agent.owner.as_str() == operation.owner
        && Some(agent.sandbox_id.as_str()) == operation.sandbox_id.as_deref()
        && Some(agent.id.as_str()) == operation.agent_id.as_deref()
        && agent.status == AgentStatus::Failed
        && agent.failure.is_some()
        && agent.ready_at.is_none()
        && agent.conversation.runtime_generation.is_none()
        && agent.conversation.conversation_id.is_none()
        && agent.conversation.active_turn.is_none()
        && agent.conversation.operation.is_none()
        && agent.conversation.queued_messages.is_empty()
        && agent
            .conversation
            .first_message
            .as_ref()
            .is_some_and(|first| {
                first.state == FirstMessageDelivery::Failed
                    && first.attempt == 0
                    && first.validate().is_ok()
                    && first
                        .failure
                        .as_ref()
                        .is_some_and(|f| f.code == "agent_startup_failed")
            })
}

pub(in crate::store) async fn exclusive_failed_bootstrap(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    lease: &LifecycleLease,
    owner: &SubjectId,
) -> Result<Option<(Sandbox, Option<String>)>, ApplyError> {
    let db = store.client.database(&store.sandboxes.namespace().db);
    let operation = db
        .collection::<LifecycleRecord>(COLLECTION)
        .find_one(lease.filter())
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
        .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    let (Some(sid), Some(aid)) = (&operation.sandbox_id, &operation.agent_id) else {
        return Ok(None);
    };
    if operation.owner != owner.as_str()
        || operation.input.request.sandbox_id.is_some()
        || operation.input.request.workspace_id.is_some()
    {
        return Ok(None);
    }
    let Some(row) = find(
        &store.agents,
        doc! {
            "_id":aid, "sandbox_id":sid, "status":"failed",
            "startup_failure_receipt.purge_proof.kind":"agent_slot",
            "startup_failure_receipt.purge_proof.slot":aid,
            "startup_failure_receipt.purge_proof.surviving_processes":0_i64,
            "startup_failure_receipt.sandbox_event.sandbox_id":sid,
            "op_lease.op_id":{"$exists":false}
        },
        session,
    )
    .await?
    else {
        return Ok(None);
    };
    let agent = read_agent(&row).map_err(ApplyError::Domain)?;
    if !failed_before_dispatch(&agent, &operation) {
        return Ok(None);
    }
    let detail = row
        .get_document("startup_failure_receipt")
        .ok()
        .and_then(|w| w.get("agent_log"))
        .and_then(|entry| mongodb::bson::deserialize_from_bson(entry.clone()).ok())
        .and_then(|entry| {
            crate::agent_lifecycle::preparation_diagnostic(
                &agent,
                &entry,
                DateTime::now().timestamp_millis(),
            )
        });
    let Some(row) = find(
        &store.sandboxes,
        doc! {"_id":sid, "owner":owner.as_str(), "status":"active"},
        session,
    )
    .await?
    else {
        return Ok(None);
    };
    let sandbox = read_sandbox(&row).map_err(ApplyError::Domain)?;
    if sandbox.origin
        != (SandboxOrigin::Lifecycle {
            operation_id: operation.id.clone(),
        })
        || sandbox.in_flight_operation().is_some()
        || sandbox.lifecycle.runtime_provision.is_some()
        || sandbox.profile.content.workspace_profiles.len() != 1
    {
        return Ok(None);
    }
    let Some(row) = find(
        &store.workspaces,
        doc! {"_id":agent.workspace_id.as_str(),"sandbox_id":sid},
        session,
    )
    .await?
    else {
        return Ok(None);
    };
    let workspace = read_workspace(&row).map_err(ApplyError::Domain)?;
    if workspace.owner != sandbox.owner
        || workspace.origin != (WorkspaceOrigin::SandboxProfile { index: 0 })
        || !workspace.origin_matches_sandbox_profile(&sandbox)
        || has_other_authority(store, &workspace, session).await?
        || find(
            &store.agents,
            doc! {"sandbox_id":sid,"_id":{"$ne":aid}},
            session,
        )
        .await?
        .is_some()
        || find(
            &store.worktrees,
            doc! {"sandbox_id":sid,"_id":{"$ne":agent.worktree_id.as_str()}},
            session,
        )
        .await?
        .is_some()
    {
        return Ok(None);
    }
    let Some(row) = find(
        &store.worktrees,
        doc! {"_id":agent.worktree_id.as_str()},
        session,
    )
    .await?
    else {
        return Ok(None);
    };
    let tree = read_worktree(&row).map_err(ApplyError::Domain)?;
    Ok((tree.owner == agent.owner
        && tree.sandbox_id == sandbox.id
        && tree.workspace_id == workspace.id
        && tree.agent_id.as_ref() == Some(&agent.id)
        && tree.status == WorktreeStatus::Removed)
        .then_some((sandbox, detail)))
}

impl MongoSandboxStore {
    pub(crate) async fn retire_failed_bootstrap(
        &self,
        owner: &SubjectId,
        lease: &LifecycleLease,
        error: &str,
    ) -> Result<bool, StoreError> {
        let mut tx = self.client.start_session().await.map_err(unavailable)?;
        let scope = TransactionScope::start(&mut tx)
            .await
            .map_err(unavailable)?;
        let result = Box::pin(self.stage_failed_bootstrap(scope, owner, lease, error)).await;
        let sandbox_id = match result {
            Ok(Some(sid)) => sid,
            Ok(None) => {
                tx.abort_guarded().await.map_err(unavailable)?;
                return Ok(false);
            }
            Err(error) => {
                let _ = tx.abort_guarded().await;
                return Err(error);
            }
        };
        match commit_transaction(&mut tx).await {
            CommitOutcome::Committed => {
                self.notify_sandbox_admitted(&sandbox_id);
                Ok(true)
            }
            CommitOutcome::Failed(error)
            | CommitOutcome::Retry(error)
            | CommitOutcome::Unknown(error) => Err(unavailable(error)),
        }
    }

    async fn stage_failed_bootstrap(
        &self,
        mut scope: TransactionScope<'_>,
        owner: &SubjectId,
        lease: &LifecycleLease,
        error: &str,
    ) -> Result<Option<layer2_core::SandboxId>, StoreError> {
        let Some((sandbox, detail)) = scope
            .exclusive_failed_bootstrap(self, lease, owner)
            .await
            .map_err(unavailable)?
        else {
            return Ok(None);
        };
        let id = format!("bootstrap-retire:{}", lease.id);
        let outcome = Box::pin(super::super::atomic_retire::seal_in_transaction(
            self,
            &mut scope,
            &RetireRequest {
                sandbox_id: &sandbox.id,
                owner,
                op_id: &id,
                member: self
                    .agent_manager_instance
                    .as_deref()
                    .unwrap_or("bootstrap-failure"),
                now_ms: DateTime::now().timestamp_millis(),
            },
        ))
        .await
        .map_err(unavailable)?;
        if !matches!(outcome, RetirementOutcome::Sealed(_)) {
            return Err(StoreError::RevisionConflict {
                expected: 0,
                actual: 1,
            });
        }
        let operations = self
            .client
            .database(&self.sandboxes.namespace().db)
            .collection::<Document>(COLLECTION);
        let diagnostic = detail
            .map(|s| layer1_public::rest::AgentLifecycleProvisioningError::Conflict(s).to_string());
        let update = failure_update(
            &lease.id,
            diagnostic.as_deref().unwrap_or(error),
            None,
            RefusalCode::CreationFailed,
        )?;
        let outcome = transition_claimed_outcome(
            &operations,
            scope.release(),
            &lease.id,
            &lease.token,
            doc! {"owner":owner.as_str(),"sandbox_id":sandbox.id.as_str()},
            update,
        )
        .await
        .map_err(unavailable)?;
        if outcome != TransitionOutcome::Applied {
            return Err(StoreError::RevisionConflict {
                expected: 0,
                actual: 1,
            });
        }
        Ok(Some(sandbox.id))
    }
}
