use super::*;
use crate::sandbox::agent_io::{AgentResponseStatus, CommandFailure, CommandFailureCode};

pub(super) fn is_due(state: &State, agent: &Agent) -> bool {
    let Some(startup) = state.agent_startup.get(&agent.id) else {
        return false;
    };
    startup.open.is_none()
        && startup.publication.is_none()
        && startup.lease.as_ref().is_some_and(|lease| {
            lease.op_kind == MajorOpKind::StartAgent
                && lease.phase == OpExecPhase::Executing
                && lease.op_fence > 0
                && !lease.op_id.is_empty()
                && lease.op_fence >= agent.operation_fence()
        })
        && agent.startup_has_no_runtime_effects()
        && super::parent_rows(state, agent, WorktreeStatus::Creating)
            .is_some_and(|(_, workspace, _)| workspace.owner != agent.owner)
}

pub(super) fn can_settle(state: &State, agent: &Agent, retry_revision: Option<u64>) -> bool {
    is_due(state, agent)
        && retry_revision.is_none_or(|_| {
            agent.has_no_runtime_effects()
                && state.worktrees[&agent.worktree_id].base_commit.is_empty()
        })
}

pub(super) fn settle(
    state: &mut State,
    id: &AgentId,
    receiver_epoch: Option<u64>,
    at: &str,
) -> Result<(), SandboxStoreError> {
    // Claim checked expiry, scope, and parent identity under the same mutex.
    let startup = &state.agent_startup[id];
    if startup.receiver_epoch > receiver_epoch {
        return Ok(());
    }
    let lease = startup.lease.as_ref().ok_or(SandboxStoreError::Conflict)?;
    let agent = &state.agents[id];
    let (next, logs) = agent.reject_startup_workspace(lease, at)?;
    let mut candidate = state.clone();
    if let Some(first) = &startup.first_command {
        let id = &first.record.receipt.envelope.command_id;
        let key = (first.record.scope(), first.record.key_sha256.clone());
        if first.release_fence.is_some()
            || first.interruption.is_some()
            || state.agent_command_keys.get(&key) != Some(id)
            || state.agent_commands.get(id) != Some(&first.record)
        {
            return Err(SandboxStoreError::Conflict);
        }
        let mut command = first.record.clone();
        command.revision = command
            .revision
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
        command.status = AgentResponseStatus::Failed;
        command.work.failure = Some(CommandFailure {
            code: CommandFailureCode::AgentUnavailable,
            at: at.to_owned(),
        });
        command.validate().map_err(corrupt)?;
        candidate.agent_commands.insert(id.clone(), command);
    }
    let log = candidate
        .agent_logs
        .get_mut(id)
        .ok_or(SandboxStoreError::SequenceConflict)?;
    if log.last().map_or(0, |entry| entry.seq) != agent.conversation.last_seq {
        return Err(SandboxStoreError::SequenceConflict);
    }
    log.extend(logs);
    append_sandbox_event(
        &mut candidate,
        &next.sandbox_id,
        at.to_owned(),
        SandboxEventKind::AgentStatusChanged {
            agent_id: id.clone(),
            from: AgentStatus::Starting,
            to: AgentStatus::Failed,
        },
    )?;
    let startup = candidate
        .agent_startup
        .get_mut(id)
        .ok_or(SandboxStoreError::Conflict)?;
    startup.lease = None;
    startup.receiver_epoch = None;
    candidate.agents.insert(id.clone(), next);
    *state = candidate;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resource_access::ResourceActor;
    use crate::sandbox::store::StartupWorkFilter;
    use crate::sandbox::{AgentOrigin, FirstMessageDelivery, FirstMessagePurpose};

    #[tokio::test]
    async fn foreign_workspace_settles_startup_without_a_runtime_claim() {
        assert_rejection(false).await;
        assert_rejection(true).await;
    }

    async fn assert_rejection(onboarding: bool) {
        use crate::sandbox::store::memory::{agent_admission_tests, startup_commands};

        let store = agent_admission_tests::ready_store(2).await;
        startup_commands::bind_fixture_runtime(store.lock().sandboxes.values_mut().next().unwrap());
        let mut input = agent_admission_tests::admission("foreign-workspace");
        input.event_at = crate::now_rfc3339();
        let actor = if onboarding {
            input.origin = AgentOrigin::Lifecycle {
                operation_id: "fixture-onboarding".into(),
            };
            let digest = crate::profiles::content_digest(&input.origin).unwrap();
            input.creation_key = format!("lifecycle:{digest}");
            ResourceActor::Human {
                subject: input.owner.clone(),
            }
        } else {
            input.origin = AgentOrigin::Trigger {
                trigger_id: "fixture-trigger".into(),
                launch_id: "fixture-launch".into(),
            };
            ResourceActor::Trigger {
                subject: input.owner.clone(),
                launch_id: crate::LaunchId("fixture-launch".into()),
            }
        };
        input.created_by = Some(actor);
        let mut first =
            FirstMessageRecord::new(&input.creation_key, "Inspect the project", &input.event_at)
                .unwrap();
        first.purpose = onboarding.then_some(FirstMessagePurpose::Task);
        input.first_message = Some(first);
        let result = store.admit_agent(input).await.unwrap();
        let now = SystemTime::now();
        let agent = &result.creation().agent;
        let (workspace, tree, sandbox, lease, command) = {
            let mut state = store.lock();
            let workspace = state.workspaces.get_mut(&agent.workspace_id).unwrap();
            workspace.owner = crate::SubjectId::new("foreign-workspace-owner");
            workspace.revision += 1;
            (
                workspace.clone(),
                state.worktrees[&agent.worktree_id].clone(),
                state.sandboxes[&agent.sandbox_id].clone(),
                state.agent_startup[&agent.id].lease.clone().unwrap(),
                state.agent_startup[&agent.id]
                    .first_command
                    .as_ref()
                    .unwrap()
                    .record
                    .clone(),
            )
        };
        let bucket = crate::sandbox_shard_id(agent.sandbox_id.as_str());
        let scope = WorkScope {
            member_instance_id: "fixture-member",
            protocol: PROTOCOL_VERSION,
            buckets: &[bucket],
            placement_revision: 2,
        };
        let empty = Default::default();
        let filter = AgentWorkDiscovery::new(&empty, StartupWorkFilter::All);
        let due = store.due_in(&scope, now, None, 1, filter).await.unwrap();
        let [candidate] = due.candidates.as_slice() else {
            panic!("expected exactly one startup candidate")
        };
        let wrong_scope = WorkScope {
            placement_revision: 3,
            ..scope
        };
        assert!(store
            .claim_in(&wrong_scope, candidate, now, None)
            .await
            .map_err(|error| error.store_error)
            .unwrap()
            .is_none());
        assert_eq!(
            store.lock().agent_startup[&agent.id].lease.as_ref(),
            Some(&lease)
        );

        let id = &command.receipt.envelope.command_id;
        let original_base = tree.base_commit.clone();
        let matching_base = workspace.resolved_commit.as_ref().unwrap();
        for (base, revision, discovered) in [
            ("invalid-fixture-base", None, false),
            (matching_base.as_str(), Some(agent.revision), true),
            ("", Some(agent.revision + 1), true),
        ] {
            store
                .lock()
                .worktrees
                .get_mut(&tree.id)
                .unwrap()
                .base_commit = base.into();
            assert_eq!(
                !store
                    .due_in(&scope, now, None, 1, filter)
                    .await
                    .unwrap()
                    .candidates
                    .is_empty(),
                discovered
            );
            assert!(store
                .claim_in(&scope, candidate, now, revision)
                .await
                .map_err(|error| error.store_error)
                .unwrap()
                .is_none());
            let state = store.lock();
            assert_eq!(state.agents[&agent.id], *agent);
            assert_eq!(state.agent_commands[id], command);
            assert_eq!(state.agent_startup[&agent.id].lease.as_ref(), Some(&lease));
        }
        let publication_base = if onboarding {
            ""
        } else {
            original_base.as_str()
        };
        store
            .lock()
            .worktrees
            .get_mut(&tree.id)
            .unwrap()
            .base_commit = publication_base.into();
        let revision = onboarding.then_some(agent.revision);
        for _ in 0..2 {
            assert!(store
                .claim_in(&scope, candidate, now, revision)
                .await
                .map_err(|error| error.store_error)
                .unwrap()
                .is_none());
        }
        assert!(store
            .due_in(&scope, now, None, 1, filter)
            .await
            .unwrap()
            .candidates
            .is_empty());
        let state = store.lock();
        let failed = &state.agents[&agent.id];
        assert_eq!(failed.status, AgentStatus::Failed);
        assert_eq!(
            failed.failure.as_ref().unwrap().class,
            "agent_lineage_invalid"
        );
        assert_eq!(failed.operation_fence(), lease.op_fence);
        assert!(failed.operation_lease().is_none());
        assert!(state.agent_startup[&agent.id].lease.is_none());
        assert!(failed.work.receipts.is_empty());
        assert_eq!(state.workspaces[&agent.workspace_id], workspace);
        let mut expected_tree = tree;
        expected_tree.base_commit = publication_base.into();
        assert_eq!(state.worktrees[&agent.worktree_id], expected_tree);
        assert_eq!(state.sandboxes[&agent.sandbox_id], sandbox);
        let terminal = &state.agent_commands[id];
        assert_eq!(terminal.status, AgentResponseStatus::Failed);
        assert_eq!(terminal.receipt, command.receipt);
        assert!(terminal.work.dispatch.is_none());
        let first = failed.conversation.first_message.as_ref().unwrap();
        assert_eq!(first.state, FirstMessageDelivery::Failed);
        assert_eq!(
            first.common_binding.as_ref().unwrap().is_onboarding(),
            onboarding
        );
        let count = state.sandbox_events[&agent.sandbox_id]
            .iter()
            .filter(|event| {
                matches!(&event.kind, SandboxEventKind::AgentStatusChanged {
                agent_id, from: AgentStatus::Starting, to: AgentStatus::Failed,
            } if *agent_id == agent.id)
            })
            .count();
        assert_eq!(count, 1);
        let log = &state.agent_logs[&agent.id];
        assert_eq!(
            failed.conversation.last_seq,
            agent.conversation.last_seq + 2
        );
        assert!(matches!(&log[log.len() - 2].kind,
            AgentLogKind::InitialPreparationFailed { failure, .. }
                if failure.class == "agent_lineage_invalid"));
        assert!(matches!(
            &log.last().unwrap().kind,
            AgentLogKind::FirstMessageChanged {
                state: FirstMessageDelivery::Failed,
                recovery_generation: 0,
            }
        ));
    }
}
