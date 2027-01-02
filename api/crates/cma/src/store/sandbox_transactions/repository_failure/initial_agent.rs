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

// formal: blocked — Project the exact failed Agent and first-message evidence through repository_failed_message. | Shared FirstMessageRecord::validate | The Core Store rule requires the original operation, owner, Sandbox, Agent and an untouched failed first message. | store::sandbox_operator_mongo_integration_tests::initial_agent::failed_initial_agent_retires_only_its_exclusive_undispatched_home, store::sandbox_transactions::repository_failure::initial_agent::tests::failed_message_observation_uses_the_actual_validator_answer
fn failed_agent_observation<'a>(
    agent: &'a Agent,
    operation: &'a LifecycleRecord,
) -> (rules::FailedAgent<'a>, Option<rules::FailedMessage<'a>>) {
    let conversation = &agent.conversation;
    let failed = rules::FailedAgent {
        origin_operation: agent_operation(agent),
        operation_id: &operation.id,
        owner: agent.owner.as_str(),
        operation_owner: &operation.owner,
        sandbox_id: agent.sandbox_id.as_str(),
        recorded_sandbox: operation.sandbox_id.as_deref(),
        agent_id: agent.id.as_str(),
        recorded_agent: operation.agent_id.as_deref(),
        status: agent.status,
        has_failure: agent.failure.is_some(),
        was_ready: agent.ready_at.is_some(),
        has_generation: conversation.runtime_generation.is_some(),
        has_conversation: conversation.conversation_id.is_some(),
        has_turn: conversation.active_turn.is_some(),
        has_operation: conversation.operation.is_some(),
        has_queue: !conversation.queued_messages.is_empty(),
    };
    (
        failed,
        failed_message_observation(conversation.first_message.as_ref()),
    )
}

// formal: blocked — Read the original first-message fields and pass its actual validation result to repository_failed_message. | Shared FirstMessageRecord::validate | Missing message stays absent; an invalid format or shape preserves a refused validation answer. | store::sandbox_transactions::repository_failure::initial_agent::tests::failed_message_observation_uses_the_actual_validator_answer
fn failed_message_observation(
    message: Option<&layer2_core::sandbox::FirstMessageRecord>,
) -> Option<rules::FailedMessage<'_>> {
    rules::repository_failed_message(message.map(|message| {
        rules::FailedMessageObservation {
            state: message_state(message.state),
            attempt: message.attempt,
            validation: message.validate(),
            code: message
                .failure
                .as_ref()
                .map(|failure| failure.code.as_str()),
        }
    }))
}

type BootstrapRead<'a, T> = rules::ExclusiveBootstrapObservation<'a, T, ApplyError, fn() -> bool>;
use rules::ExclusiveBootstrapNext as Next;

// formal: blocked — Read and qualify the failed bootstrap on the original transaction session. | MongoDB, BSON decoders and the legacy Agent/Workspace profile aggregate | Only the exact failed operation and purged, undispatched Agent, idle parent, own Workspace, all other authority absences, both sibling absences and exact removed Worktree permit retirement. | store::sandbox_operator_mongo_integration_tests::initial_agent::failed_initial_agent_retires_only_its_exclusive_undispatched_home, store::sandbox_operator_mongo_integration_tests::initial_agent::failed_initial_agent_keeps_the_original_error_when_log_validation_aborts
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
        .map_err(ApplyError::Driver);
    let operation = match rules::exclusive_bootstrap_next(BootstrapRead::OperationRead(operation)) {
        Next::CheckOperation(operation) => operation,
        Next::MissingOperation => return Err(ApplyError::Domain(SandboxStoreError::Conflict)),
        Next::Failed(error) => return Err(error),
        _ => unreachable!("an operation read only yields its row, conflict or original error"),
    };
    let (sid, aid) = match rules::exclusive_bootstrap_next(BootstrapRead::<()>::Children(
        rules::FailedBootstrap {
            owner: owner.as_str(),
            operation_owner: &operation.owner,
            names_sandbox: operation.input.request.sandbox_id.is_some(),
            names_workspace: operation.input.request.workspace_id.is_some(),
            sandbox_id: operation.sandbox_id.as_deref(),
            agent_id: operation.agent_id.as_deref(),
        },
    )) {
        Next::ReadPurgedAgent { sandbox, agent } => (sandbox, agent),
        Next::Refuse => return Ok(None),
        _ => unreachable!("the original task only selects its own children or refuses"),
    };
    let row = find(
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
    .await;
    let row = match rules::exclusive_bootstrap_next(BootstrapRead::AgentRead(row)) {
        Next::CheckAgent(row) => row,
        Next::Refuse => return Ok(None),
        Next::Failed(error) => return Err(error),
        _ => unreachable!("the purged Agent read only returns its row, absence or error"),
    };
    let agent = read_agent(&row).map_err(ApplyError::Domain)?;
    let (failed, first) = failed_agent_observation(&agent, &operation);
    match rules::exclusive_bootstrap_next(BootstrapRead::<()>::Agent {
        agent: failed,
        first,
    }) {
        Next::ReadParent => {}
        Next::Refuse => return Ok(None),
        _ => unreachable!("the failed Agent only admits the parent read or refuses"),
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
    let row = find(
        &store.sandboxes,
        doc! {"_id":sid, "owner":owner.as_str(), "status":"active"},
        session,
    )
    .await;
    let row = match rules::exclusive_bootstrap_next(BootstrapRead::ParentRead(row)) {
        Next::CheckParent(row) => row,
        Next::Refuse => return Ok(None),
        Next::Failed(error) => return Err(error),
        _ => unreachable!("the parent read only returns its row, absence or error"),
    };
    let sandbox = read_sandbox(&row).map_err(ApplyError::Domain)?;
    match rules::exclusive_bootstrap_next(BootstrapRead::<()>::Parent(rules::BootstrapParent {
        origin_operation: sandbox_operation(&sandbox),
        operation_id: &operation.id,
        has_operation: sandbox.in_flight_operation().is_some(),
        provision_reserved: sandbox.lifecycle.runtime_provision.is_some(),
        workspace_profiles: sandbox.profile.content.workspace_profiles.len(),
    })) {
        Next::ReadWorkspace => {}
        Next::Refuse => return Ok(None),
        _ => unreachable!("the idle parent only admits the workspace read or refuses"),
    }
    let row = find(
        &store.workspaces,
        doc! {"_id":agent.workspace_id.as_str(),"sandbox_id":sid},
        session,
    )
    .await;
    let row = match rules::exclusive_bootstrap_next(BootstrapRead::WorkspaceRead(row)) {
        Next::CheckWorkspace(row) => row,
        Next::Refuse => return Ok(None),
        Next::Failed(error) => return Err(error),
        _ => unreachable!("the workspace read only returns its row, absence or error"),
    };
    let workspace = read_workspace(&row).map_err(ApplyError::Domain)?;
    match rules::exclusive_bootstrap_next::<(), ApplyError, _>(
        rules::ExclusiveBootstrapObservation::Workspace {
            owner: workspace.owner.as_str(),
            sandbox_owner: sandbox.owner.as_str(),
            profile_slot: workspace.bootstrap_profile_slot(),
            own_profile: || workspace.origin_matches_sandbox_profile(&sandbox),
        },
    ) {
        Next::ReadOtherAuthority => {}
        Next::Refuse => return Ok(None),
        _ => unreachable!("the workspace admits only the other-authority read or refuses"),
    }
    let other = has_other_authority(store, &workspace, session).await;
    match rules::exclusive_bootstrap_next(BootstrapRead::<()>::OtherAuthority(other)) {
        Next::ReadSiblingAgent => {}
        Next::Refuse => return Ok(None),
        Next::Failed(error) => return Err(error),
        _ => unreachable!("other authority can refuse or authorize the first sibling read"),
    }
    let other = find(
        &store.agents,
        doc! {"sandbox_id":sid,"_id":{"$ne":aid}},
        session,
    )
    .await;
    match rules::exclusive_bootstrap_next(BootstrapRead::SiblingAgent(other)) {
        Next::ReadSiblingWorktree => {}
        Next::Refuse => return Ok(None),
        Next::Failed(error) => return Err(error),
        _ => unreachable!("agent absence can authorize the worktree sibling read"),
    }
    let other = find(
        &store.worktrees,
        doc! {"sandbox_id":sid,"_id":{"$ne":agent.worktree_id.as_str()}},
        session,
    )
    .await;
    match rules::exclusive_bootstrap_next(BootstrapRead::SiblingWorktree(other)) {
        Next::ReadWorktree => {}
        Next::Refuse => return Ok(None),
        Next::Failed(error) => return Err(error),
        _ => unreachable!("worktree sibling absence can authorize the named worktree read"),
    }
    let row = find(
        &store.worktrees,
        doc! {"_id":agent.worktree_id.as_str()},
        session,
    )
    .await;
    let row = match rules::exclusive_bootstrap_next(BootstrapRead::WorktreeRead(row)) {
        Next::CheckWorktree(row) => row,
        Next::Refuse => return Ok(None),
        Next::Failed(error) => return Err(error),
        _ => unreachable!("the exact worktree read only returns its row, absence or error"),
    };
    let tree = read_worktree(&row).map_err(ApplyError::Domain)?;
    match rules::exclusive_bootstrap_next(BootstrapRead::<()>::Worktree(child_worktree(
        &tree,
        &agent,
        (
            agent.owner.as_str(),
            sandbox.id.as_str(),
            workspace.id.as_str(),
        ),
    ))) {
        Next::Retire => Ok(Some((sandbox, detail))),
        Next::Refuse => Ok(None),
        _ => unreachable!("only the exact removed worktree can authorize retirement"),
    }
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
        if !rules::seal_is_new(seal_answer(&outcome)) {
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
        let answer = match outcome {
            TransitionOutcome::Applied => rules::RepositoryPublicationOutcome::Applied,
            TransitionOutcome::Superseded => rules::RepositoryPublicationOutcome::Superseded,
            TransitionOutcome::StaleFence => rules::RepositoryPublicationOutcome::StaleFence,
        };
        if !rules::failure_is_published(answer) {
            return Err(StoreError::RevisionConflict {
                expected: 0,
                actual: 1,
            });
        }
        Ok(Some(sandbox.id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer2_core::sandbox::{FirstMessageRecord, SandboxModelError};

    #[test]
    fn failed_message_observation_uses_the_actual_validator_answer() {
        let at = "2026-01-01T00:00:00Z";
        assert!(failed_message_observation(None).is_none());
        let mut message = FirstMessageRecord::new("fixture-start", "fixture task", at).unwrap();
        let queued = failed_message_observation(Some(&message)).unwrap();
        assert!(queued.is_valid);
        assert_eq!(queued.state, rules::FirstMessageDelivery::Queued);
        assert_eq!(queued.attempt, 0);
        assert_eq!(queued.code, None);

        message.fail_startup(at.into()).unwrap();
        let valid = failed_message_observation(Some(&message)).unwrap();
        assert!(valid.is_valid);
        assert_eq!(valid.state, rules::FirstMessageDelivery::Failed);
        assert_eq!(valid.attempt, 0);
        assert_eq!(valid.code, Some("agent_startup_failed"));

        let mut bad_digest = message.clone();
        bad_digest.payload_sha256 = "invalid-digest".into();
        let mut bad_shape = message;
        bad_shape.failed_at = None;
        let mut both = bad_shape.clone();
        both.payload_sha256 = bad_digest.payload_sha256.clone();
        for (message, field) in [
            (&bad_digest, "agent.conversation.first_message"),
            (&bad_shape, "agent.conversation.first_message.state"),
            (&both, "agent.conversation.first_message"),
        ] {
            assert_eq!(message.validate(), Err(SandboxModelError::invalid_value(field)));
            let observed = failed_message_observation(Some(message)).unwrap();
            assert!(!observed.is_valid);
            assert_eq!(observed.state, rules::FirstMessageDelivery::Failed);
            assert_eq!(observed.attempt, 0);
            assert_eq!(observed.code, Some("agent_startup_failed"));
        }
    }
}
