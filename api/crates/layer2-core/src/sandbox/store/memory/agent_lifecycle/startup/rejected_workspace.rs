use super::*;
use crate::sandbox::agent_io::{AgentResponseStatus, CommandFailure, CommandFailureCode};
use crate::sandbox::{AgentPreparationStage, TypedFailure};

pub(super) fn is_due(state: &State, agent: &Agent) -> bool {
    let Some(startup) = state.agent_startup.get(&agent.id) else {
        return false;
    };
    startup.open.is_none()
        && startup.publication.is_none()
        && startup.lease.as_ref().is_some_and(|lease| {
            lease.op_kind == MajorOpKind::StartAgent
                && lease.phase == OpExecPhase::Executing
                && lease.op_fence >= agent.operation_fence()
        })
        && agent.work.receipts.is_empty()
        && agent.work.cleanup_debt.is_empty()
        && agent.work.original_open.is_none()
        && agent.work.warm_conversation_id.is_none()
        && agent.conversation.conversation_id.is_none()
        && agent.conversation.runtime_generation.is_none()
        && super::parent_rows(state, agent, WorktreeStatus::Creating)
            .is_some_and(|(_, workspace, _)| workspace.owner != agent.owner)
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
    let mut next = state.agents[id].clone();
    let failure = TypedFailure {
        class: "agent_lineage_invalid".into(),
        detail: "agent parent records do not describe the same runtime resources".into(),
    };
    next.fail(failure.clone(), at.to_owned()).map_err(corrupt)?;
    next.work.settle(at.to_owned());
    next.hydrate_operation_fence(lease.op_fence);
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
        if let Some(message) = next.conversation.first_message.as_mut() {
            if message.common_binding.is_some() {
                message
                    .fail_common_before_dispatch(at.to_owned())
                    .map_err(corrupt)?;
            }
        }
    }
    let log = candidate
        .agent_logs
        .get_mut(id)
        .ok_or(SandboxStoreError::SequenceConflict)?;
    if log.last().map_or(0, |entry| entry.seq) != next.conversation.last_seq {
        return Err(SandboxStoreError::SequenceConflict);
    }
    let seq = next
        .conversation
        .last_seq
        .checked_add(1)
        .ok_or(SandboxStoreError::SequenceConflict)?;
    next.conversation.last_seq = seq;
    log.push(AgentLogEntry {
        agent_id: id.clone(),
        seq,
        appended_at: at.to_owned(),
        kind: AgentLogKind::InitialPreparationFailed {
            stage: AgentPreparationStage::WaitForWorkspace,
            failure,
        },
    });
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
    use crate::sandbox::store::StartupWorkFilter;

    #[tokio::test]
    async fn foreign_workspace_settles_startup_without_a_runtime_claim() {
        use crate::sandbox::store::memory::{agent_admission_tests, startup_commands};

        let store = agent_admission_tests::ready_store(2).await;
        startup_commands::bind_fixture_runtime(store.lock().sandboxes.values_mut().next().unwrap());
        let now = SystemTime::now();
        let mut input = agent_admission_tests::admission("foreign-workspace");
        input.event_at = crate::rfc3339_at(now);
        let result = store.admit_agent(input).await.unwrap();
        let agent = &result.creation().agent;
        let (workspace, tree, sandbox, lease) = {
            let mut state = store.lock();
            let workspace = state.workspaces.get_mut(&agent.workspace_id).unwrap();
            workspace.owner = crate::SubjectId::new("foreign-workspace-owner");
            workspace.revision += 1;
            (
                workspace.clone(),
                state.worktrees[&agent.worktree_id].clone(),
                state.sandboxes[&agent.sandbox_id].clone(),
                state.agent_startup[&agent.id].lease.clone().unwrap(),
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
        for _ in 0..2 {
            assert!(store
                .claim_in(&scope, candidate, now, None)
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
        assert_eq!(state.worktrees[&agent.worktree_id], tree);
        assert_eq!(state.sandboxes[&agent.sandbox_id], sandbox);
        let log = &state.agent_logs[&agent.id];
        assert_eq!(
            failed.conversation.last_seq,
            agent.conversation.last_seq + 1
        );
        assert!(matches!(&log.last().unwrap().kind,
            AgentLogKind::InitialPreparationFailed { failure, .. }
                if failure.class == "agent_lineage_invalid"));
    }
}
