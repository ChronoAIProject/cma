use crate::sandbox::AgentCreationProvenanceExt;
use super::agent_admission_tests::{admission, ready_store, NOW};
use super::*;
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use crate::sandbox::store::{
    AgentAdmissionStore, AgentControlStore, AgentControlStoreError, AgentCreation,
};
use crate::sandbox::{
    AgentCleanupDebt, AgentStatus, FirstMessageRecord, TypedFailure, WorktreeStatus,
};
use crate::{Authorization, Caller, Capability};

fn owner() -> Caller {
    Caller::new(
        SubjectId::new("owner"),
        Authorization::new([Capability::UseOwnSandboxes]),
    )
}

async fn failed_store(limit: u8) -> (InMemorySandboxStore, Agent) {
    let store = ready_store(limit).await;
    let mut request = admission("manual-recovery");
    request.first_message =
        Some(FirstMessageRecord::new("manual-recovery", "Keep this task", NOW).unwrap());
    let created = store.admit_agent(request).await.unwrap();
    let mut agent = created.creation().agent.clone();
    let mut worktree = created.creation().worktree.clone();
    agent.work.cleanup_debt.push(AgentCleanupDebt::worktree(
        "worktree:project:wt-1:add:v1".into(),
        "aa43ec7c1aac6ed3838019c655e6eb2142f754838d4fe56ee2fe4cfefc5feb2e".into(),
    ));
    agent.work.settle(NOW.into());
    agent
        .fail(
            TypedFailure {
                class: "agent_runtime_rejected".into(),
                detail: "runtime_mutation_outcome_unknown: partly created worktree after checkout deadline".into(),
            },
            NOW.into(),
        )
        .unwrap();
    worktree.transition(WorktreeStatus::Failed).unwrap();
    {
        let mut state = store.lock();
        state
            .domain
            .sandboxes
            .get_mut(&agent.sandbox_id)
            .unwrap()
            .credential
            .delivered = true;
        state.domain.worktrees.insert(worktree.id.clone(), worktree);
        state.domain.agents.insert(agent.id.clone(), agent.clone());
    }
    (store, agent)
}

async fn recover(
    store: &InMemorySandboxStore,
    agent: &Agent,
    key: &str,
) -> Result<Agent, AgentControlStoreError> {
    store
        .begin_agent_worktree_recovery(
            &agent.id,
            &owner(),
            key,
            &WorktreeId::generate(),
            NOW.into(),
        )
        .await
}

#[tokio::test]
async fn recovery_keeps_agent_history_provenance_and_failed_worktree_while_allocating_once() {
    let (store, original) = failed_store(2).await;
    let before = store.lock().clone();
    let (left, right) = tokio::join!(
        recover(&store, &original, "same"),
        recover(&store, &original, "same")
    );
    let next = left.unwrap();
    assert_eq!(next, right.unwrap());
    assert_eq!(next.id, original.id);
    assert_eq!(next.conversation, original.conversation);
    assert_eq!(next.profile, original.profile);
    assert_eq!(next.status, AgentStatus::Starting);
    let startup = next.operation_lease().unwrap();
    assert_eq!(startup.op_kind, MajorOpKind::StartAgent);
    assert_eq!(startup.phase, OpExecPhase::Executing);
    assert!(startup.op_fence > original.work.next_fence);
    assert_eq!(startup.op_fence, startup.originating_fence());
    assert!(next.work.cleanup_debt.is_empty());
    let retained = &next.work.worktree_recoveries[0];
    let mut stored = serde_json::to_value(retained).unwrap();
    let original_debt = &original.work.cleanup_debt[0];
    assert_eq!(
        stored["original_cleanup_debt"],
        serde_json::json!({
            "step": "add_worktree",
            "operation_id": original_debt.operation_id,
            "request_sha256": original_debt.request_sha256,
        })
    );
    assert_eq!(
        serde_json::from_value::<crate::sandbox::AgentWorktreeRecovery>(stored.clone()).unwrap(),
        *retained
    );
    stored["original_cleanup_debt"]["step"] = serde_json::json!("remove_worktree");
    assert!(serde_json::from_value::<crate::sandbox::AgentWorktreeRecovery>(stored).is_err());
    assert_eq!(
        next.work.worktree_recoveries[0].original_failure,
        original.failure.unwrap()
    );
    let state = store.lock();
    let old_tree = &state.domain.worktrees[&original.worktree_id];
    assert_eq!(
        old_tree.path,
        before.domain.worktrees[&original.worktree_id].path
    );
    assert_eq!(
        old_tree.branch,
        before.domain.worktrees[&original.worktree_id].branch
    );
    assert_eq!(
        old_tree.base_commit,
        before.domain.worktrees[&original.worktree_id].base_commit
    );
    assert_eq!(old_tree.status, WorktreeStatus::Failed);
    assert_eq!(old_tree.agent_id, None);
    assert_eq!(state.domain.worktrees.len(), 2);
    assert_eq!(
        state.domain.workspaces[&original.workspace_id].next_worktree_number,
        3
    );
    assert_eq!(state.domain.worktrees[&next.worktree_id].name, "wt-2");
    assert_eq!(
        state.domain.worktrees[&next.worktree_id].base_commit,
        old_tree.base_commit
    );
    assert_eq!(state.domain.agent_logs, before.domain.agent_logs);
    let creation = AgentCreation {
        agent: next.clone(),
        worktree: state.domain.worktrees[&next.worktree_id].clone(),
        initial_log: state.domain.agent_logs[&next.id][0].clone(),
    };
    creation.validate_replay().unwrap();
    crate::sandbox::agent_reads_fold::fold_agent_log(&next, &state.domain.agent_logs[&next.id])
        .unwrap();
    let parent = &state.domain.sandboxes[&next.sandbox_id];
    let provenance = crate::sandbox::AgentCreationProvenance::from_legacy(
        &next,
        parent,
        crate::resource_access::ResourceOwner::Person {
            subject: next.owner.clone(),
        },
        Some(&creation.initial_log),
    )
    .unwrap();
    assert_eq!(provenance.worktree_id, original.worktree_id);
}

#[tokio::test]
async fn recovery_authorization_operator_audit_and_deleted_replay_fail_closed() {
    let (store, original) = failed_store(2).await;
    for caller in [
        Caller::new(SubjectId::new("foreign"), owner().authorization),
        Caller::new(SubjectId::new("owner"), Authorization::new([])),
    ] {
        assert_eq!(
            store
                .begin_agent_worktree_recovery(
                    &original.id,
                    &caller,
                    "attempt",
                    &WorktreeId::generate(),
                    NOW.into()
                )
                .await
                .unwrap_err(),
            AgentControlStoreError::NotFound
        );
    }
    let admin = Caller::new(
        SubjectId::new("operator"),
        Authorization::new([Capability::ControlAnySandbox]),
    );
    let mut next = store
        .begin_agent_worktree_recovery(
            &original.id,
            &admin,
            "attempt",
            &WorktreeId::generate(),
            NOW.into(),
        )
        .await
        .unwrap();
    assert_eq!(next.work.worktree_recoveries[0].requested_by, admin.subject);
    assert_eq!(
        recover(&store, &next, "attempt").await.unwrap_err(),
        AgentControlStoreError::WorktreeRecoveryConflict
    );
    next.status = AgentStatus::Deleted;
    next.deleted_at = Some(NOW.into());
    next.work.settle(NOW.into());
    next.revision += 1;
    store.lock().domain.agents.insert(next.id.clone(), next.clone());
    assert_eq!(
        store
            .begin_agent_worktree_recovery(
                &next.id,
                &admin,
                "attempt",
                &WorktreeId::generate(),
                NOW.into()
            )
            .await
            .unwrap(),
        next
    );
    assert_eq!(
        recover(&store, &next, "new").await.unwrap_err(),
        AgentControlStoreError::WorktreeRecoveryConflict
    );
    assert_eq!(store.lock().domain.worktrees.len(), 2);
}

#[tokio::test]
async fn recovery_rejects_any_started_effect_or_altered_failure_without_mutation() {
    for case in 0..14 {
        let (store, mut original) = failed_store(2).await;
        match case {
            0 => original.ready_at = Some(NOW.into()),
            1 => original.conversation.conversation_id = Some("used".into()),
            2 => original.conversation.runtime_generation = Some(1),
            3 => original.work.warm_conversation_id = Some("used".into()),
            4 => original.work.resolved_skills = Some(vec![]),
            5 => {
                let debt = &mut original.work.cleanup_debt[0];
                *debt =
                    AgentCleanupDebt::open(debt.operation_id.clone(), debt.request_sha256.clone());
            }
            6 => original.work.cleanup_debt[0].request_sha256 = "wrong".into(),
            7 => original.work.cleanup_debt[0].operation_id = "different-operation".into(),
            8 => original.failure.as_mut().unwrap().class = "unknown".into(),
            9 => original.hydrate_operation_lease(ActiveOpLease::successor(
                None,
                "pending-delete".into(),
                MajorOpKind::DeleteAgent,
                "fixture-member".into(),
                1,
            )),
            10 => {
                original
                    .conversation
                    .first_message
                    .as_mut()
                    .unwrap()
                    .attempt = 1
            }
            11 => original.status = AgentStatus::Stopped,
            12 => original.deleted_at = Some(NOW.into()),
            13 => original.work.next_fence = u64::MAX,
            _ => unreachable!(),
        }
        store
            .lock()
            .domain
            .agents
            .insert(original.id.clone(), original.clone());
        assert!(
            recover(&store, &original, "attempt").await.is_err(),
            "case {case}"
        );
        let state = store.lock();
        assert_eq!(state.domain.agents[&original.id], original);
        assert_eq!(state.domain.worktrees.len(), 1);
        assert_eq!(
            state.domain.workspaces[&original.workspace_id].next_worktree_number,
            2
        );
    }
}

#[tokio::test]
async fn recovery_requires_idle_parents_preserves_quota_and_rejects_overlapping_attempts() {
    for case in 0..5 {
        let (store, original) = failed_store(1).await;
        {
            let mut state = store.lock();
            match case {
                0 => {
                    state
                        .domain
                        .sandboxes
                        .get_mut(&original.sandbox_id)
                        .unwrap()
                        .status = SandboxStatus::Rotating
                }
                1 => {
                    state
                        .domain
                        .sandboxes
                        .get_mut(&original.sandbox_id)
                        .unwrap()
                        .credential
                        .delivered = false
                }
                2 => {
                    state
                        .domain.workspaces
                        .get_mut(&original.workspace_id)
                        .unwrap()
                        .status = crate::sandbox::WorkspaceStatus::Failed
                }
                3 => {
                    state
                        .domain.workspaces
                        .get_mut(&original.workspace_id)
                        .unwrap()
                        .next_worktree_number = 1
                }
                4 => {
                    let mut live = original.clone();
                    live.id = AgentId::generate();
                    live.status = AgentStatus::Ready;
                    state.domain.agents.insert(live.id.clone(), live);
                }
                _ => unreachable!(),
            }
        }
        assert!(
            recover(&store, &original, "attempt").await.is_err(),
            "case {case}"
        );
        assert_eq!(store.lock().domain.worktrees.len(), 1);
    }
    let (store, original) = failed_store(2).await;
    let (left, right) = tokio::join!(
        recover(&store, &original, "left"),
        recover(&store, &original, "right")
    );
    assert_eq!(
        [left, right].iter().filter(|result| result.is_ok()).count(),
        1
    );
    assert_eq!(store.lock().domain.worktrees.len(), 2);
}

#[tokio::test]
async fn recovery_chain_retains_all_failures_and_old_replay_never_allocates_again() {
    let (store, original) = failed_store(2).await;
    let mut next = recover(&store, &original, "first").await.unwrap();
    {
        let mut state = store.lock();
        let tree = state.domain.worktrees.get_mut(&next.worktree_id).unwrap();
        tree.transition(WorktreeStatus::Failed).unwrap();
        next.work.cleanup_debt = vec![AgentCleanupDebt::worktree(
            "worktree:project:wt-2:add:v1".into(),
            "9c0e9e9c1306496ec98d0c549fe5291fdd93618448dfac9c1abf615599b7e86d".into(),
        )];
        next.work.settle(NOW.into());
        next.fail(
            TypedFailure {
                class: "agent_runtime_rejected".into(),
                detail: "runtime_mutation_outcome_unknown: second incomplete checkout".into(),
            },
            NOW.into(),
        )
        .unwrap();
        state.domain.agents.insert(next.id.clone(), next.clone());
    }
    assert_eq!(recover(&store, &next, "first").await.unwrap(), next);
    let latest = recover(&store, &next, "second").await.unwrap();
    assert_eq!(latest.work.worktree_recoveries.len(), 2);
    assert_eq!(latest.creation_worktree_id(), &original.worktree_id);
    assert_eq!(recover(&store, &latest, "first").await.unwrap(), latest);
    let mut corrupt = latest.clone();
    corrupt.work.worktree_recoveries[0].successor_worktree_id = WorktreeId::generate();
    assert!(corrupt.validate_worktree_recoveries().is_err());
    assert_eq!(store.lock().domain.worktrees.len(), 3);
}

#[tokio::test]
async fn ordinary_agent_save_cannot_rebind_or_modify_recovery_archive() {
    use crate::sandbox::store::AgentStore;
    let (store, original) = failed_store(2).await;
    let recovered = recover(&store, &original, "first").await.unwrap();
    for case in 0..3 {
        let mut changed = recovered.clone();
        changed.revision += 1;
        match case {
            0 => changed.worktree_id = original.worktree_id.clone(),
            1 => changed.work.worktree_recoveries.clear(),
            2 => changed.work.worktree_recoveries[0].original_failure.detail = "rewritten".into(),
            _ => unreachable!(),
        }
        assert_eq!(
            store
                .save_agent(recovered.revision, changed)
                .await
                .unwrap_err(),
            SandboxStoreError::Conflict
        );
    }
    assert_eq!(
        store.get_agent(&recovered.id).await.unwrap().unwrap(),
        recovered
    );
}
