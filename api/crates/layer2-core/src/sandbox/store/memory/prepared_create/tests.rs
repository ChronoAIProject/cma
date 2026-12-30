use super::*;
use crate::profiles::{AgentProfileRef, WorkspaceProfileRef};
use crate::resource_access::ResourceActor;
use crate::sandbox::{
    FirstMessagePurpose, FirstMessageRecord, WarmSandboxPlan, WarmWorkspacePlan, WorktreeStatus,
};

const AT: &str = "2026-09-06T00:00:01Z";

fn preparation() -> (SandboxAdmission, WarmSandbox, AgentAdmission) {
    let mut parent = crate::sandbox::runtime_update_test_support::native();
    let mut agent = super::super::agent_admission_tests::admission("prepared");
    let mut workspace = super::super::agent_admission_tests::workspace().profile;
    agent.profile.digest = content_digest(&agent.profile.content).unwrap();
    workspace.content.agent_profiles = vec![AgentProfileRef::new(
        agent.profile.id.clone(),
        agent.profile.revision,
    )];
    workspace.digest = content_digest(&workspace.content).unwrap();
    parent.profile.content.workspace_profiles = vec![WorkspaceProfileRef::new(
        workspace.id.clone(),
        workspace.revision,
    )];
    parent.profile.digest = content_digest(&parent.profile.content).unwrap();
    let runtime = parent.runtime.take().unwrap();
    let mut reservation = WarmSandbox::new(
        WarmSandboxPlan {
            profile: parent.profile.clone(),
            workspaces: vec![WarmWorkspacePlan {
                profile: workspace,
                agents: vec![agent.profile.clone()],
            }],
            reaches: vec![],
            runtime_version: runtime.runtime_version.clone(),
            execution: Default::default(),
        },
        AT.into(),
    )
    .unwrap();
    reservation.id = parent.id.clone();
    reservation.runtime = Some(runtime);
    reservation.home = parent.lifecycle.home.take();
    reservation.state = WarmSandboxState::Ready;
    reservation.installed_request_sha256 = Some("a".repeat(64));
    let workspace = &mut reservation.workspaces[0];
    workspace.resolved_commit = Some("b".repeat(40));
    workspace.setup_ready = true;
    let member = &mut workspace.agents[0];
    member.skills = Some(vec![]);
    member.conversation_id = Some("original-conversation".into());

    parent.lifecycle.runtime_generation_high_water = 0;
    parent.status = SandboxStatus::Provisioning;
    parent.origin = SandboxOrigin::Lifecycle {
        operation_id: "prepared-create".into(),
    };
    parent.credential.current = None;
    parent.credential.key_generation = 0;
    parent.credential.delivered = false;
    parent.revision = 1;
    let name = SandboxAdmissionName::Exact(parent.name.clone());
    let admission = SandboxAdmission::new(parent.clone(), name, 2, AT.into()).unwrap();
    agent.owner = parent.owner.clone();
    agent.workspace_id = workspace.id.clone();
    agent.agent_id = member.id.clone();
    agent.worktree_id = member.worktree_id.clone();
    agent.origin = AgentOrigin::Lifecycle {
        operation_id: "prepared-create".into(),
    };
    agent.creation_key = format!("lifecycle:{}", content_digest(&agent.origin).unwrap());
    agent.created_by = Some(ResourceActor::Human {
        subject: parent.owner,
    });
    agent.event_at = AT.into();
    let mut first =
        FirstMessageRecord::new(agent.creation_key.clone(), "Continue the work", AT).unwrap();
    first.purpose = Some(FirstMessagePurpose::Task);
    agent.first_message = Some(first);
    reservation.validate().unwrap();
    (admission, reservation, agent)
}

#[test]
fn prepared_admission_keeps_the_original_hierarchy_and_first_command() {
    let store = InMemorySandboxStore::default();
    let (admission, reservation, agent) = preparation();
    store
        .register_ready_preparation(reservation.clone(), Some(7))
        .unwrap();
    let admit = || {
        store.admit_prepared_sandbox(
            admission.clone(),
            &reservation.id,
            reservation.revision,
            &reservation.plan.runtime_version,
            agent.clone(),
            "worker",
        )
    };
    let SandboxAdmissionResult::Created(parent) = admit().unwrap() else {
        panic!("expected a fresh Prepared admission");
    };
    assert_eq!(parent.id, reservation.id);
    let ctx = store.numbered_prepared_context(&parent.id).unwrap();
    assert_eq!(ctx.lease.op_fence, 8);
    assert_eq!(parent.operation_lease(), Some(&ctx.lease));
    {
        let state = store.lock();
        let workspace = &state.workspaces[&agent.workspace_id];
        let tree = &state.worktrees[&agent.worktree_id];
        let stored = &state.agents[&agent.agent_id];
        assert_eq!(workspace.status, WorkspaceStatus::Preparing);
        assert_eq!(workspace.operation_lease().unwrap().op_fence, 7);
        assert_eq!(workspace.resolved_commit, Some("b".repeat(40)));
        assert_eq!(workspace.next_worktree_number, 2);
        assert_eq!(tree.status, WorktreeStatus::Creating);
        assert_eq!(tree.base_commit, "b".repeat(40));
        assert_eq!(
            stored.work.warm_conversation_id.as_deref(),
            Some("original-conversation")
        );
        assert!(stored.conversation.conversation_id.is_none());
        let first = state.agent_startup[&agent.agent_id]
            .first_command
            .as_ref()
            .unwrap();
        let command = &state.agent_commands[&first.record.receipt.envelope.command_id];
        assert_eq!(command.receipt, first.record.receipt);
        assert!(super::super::startup_commands::pending_startup(
            &state, command
        ));
        assert_eq!(state.sandbox_events[&parent.id].len(), 1);
    }
    assert!(
        matches!(admit().unwrap(), SandboxAdmissionResult::Existing(existing) if existing == parent)
    );
    let mut changed = agent;
    changed.first_message = None;
    assert!(matches!(
        store.admit_prepared_sandbox(
            admission,
            &reservation.id,
            reservation.revision,
            &reservation.plan.runtime_version,
            changed,
            "worker",
        ),
        Err(SandboxStoreError::Conflict),
    ));
    assert_eq!(store.lock().agent_commands.len(), 1);
}

#[test]
fn wrong_prepared_child_or_revision_leaves_the_whole_candidate_unchanged() {
    let store = InMemorySandboxStore::default();
    let (admission, reservation, mut agent) = preparation();
    store
        .register_ready_preparation(reservation.clone(), Some(7))
        .unwrap();
    assert!(matches!(
        store.admit_prepared_sandbox(
            admission.clone(),
            &reservation.id,
            reservation.revision + 1,
            &reservation.plan.runtime_version,
            agent.clone(),
            "worker",
        ),
        Err(SandboxStoreError::Conflict),
    ));
    agent.worktree_id = WorktreeId::generate();
    assert!(matches!(
        store.admit_prepared_sandbox(
            admission,
            &reservation.id,
            reservation.revision,
            &reservation.plan.runtime_version,
            agent,
            "worker",
        ),
        Err(SandboxStoreError::Conflict),
    ));
    let state = store.lock();
    assert_eq!(
        state.prepared_creates[&reservation.id].reservation,
        reservation
    );
    assert!(state.sandboxes.is_empty());
    assert!(state.workspaces.is_empty());
    assert!(state.worktrees.is_empty());
    assert!(state.agents.is_empty());
    assert!(state.agent_commands.is_empty());
    assert!(state.sandbox_events.is_empty());
}

#[test]
fn prepared_admission_refuses_a_different_lifecycle_origin_and_stage_time() {
    let store = InMemorySandboxStore::default();
    let (admission, reservation, agent) = preparation();
    store
        .register_ready_preparation(reservation.clone(), Some(7))
        .unwrap();
    let admit = |agent| {
        store.admit_prepared_sandbox(
            admission.clone(),
            &reservation.id,
            reservation.revision,
            &reservation.plan.runtime_version,
            agent,
            "worker",
        )
    };
    let mut wrong_origin = agent.clone();
    wrong_origin.origin = AgentOrigin::Lifecycle {
        operation_id: "other-create".into(),
    };
    assert!(matches!(
        admit(wrong_origin),
        Err(SandboxStoreError::Conflict)
    ));
    let mut wrong_time = agent.clone();
    wrong_time.event_at = "2026-09-06T00:00:02Z".into();
    assert!(matches!(
        admit(wrong_time),
        Err(SandboxStoreError::Conflict)
    ));
    {
        let state = store.lock();
        assert_eq!(
            state.prepared_creates[&reservation.id].reservation,
            reservation
        );
        assert!(state.sandboxes.is_empty());
        assert!(state.agent_commands.is_empty());
    }
    assert!(matches!(
        admit(agent),
        Ok(SandboxAdmissionResult::Created(_))
    ));
}

#[test]
fn prepared_takeover_retains_the_original_target_deadline_and_rollback_cause() {
    use cma_operation_runner::fenced_timeout::Confirmed;

    let store = InMemorySandboxStore::default();
    let (admission, reservation, agent) = preparation();
    let id = reservation.id.clone();
    store
        .register_ready_preparation(reservation.clone(), Some(7))
        .unwrap();
    store
        .admit_prepared_sandbox(
            admission,
            &id,
            reservation.revision,
            &reservation.plan.runtime_version,
            agent,
            "old",
        )
        .unwrap();
    let original = store.numbered_prepared_context(&id).unwrap();
    assert_eq!(
        store.claim_expired_prepared(&original, "new").unwrap(),
        Confirmed::Superseded
    );
    assert_eq!(
        store
            .mark_prepared_fencing_rollback(&original, Some(RollbackCause::Deadline))
            .unwrap(),
        Confirmed::Superseded,
    );
    assert_eq!(
        store
            .mark_prepared_fencing_rollback(&original, Some(RollbackCause::EffectRefused))
            .unwrap(),
        Confirmed::Applied(RollbackCause::EffectRefused),
    );
    assert_eq!(
        store
            .mark_prepared_fencing_rollback(&original, Some(RollbackCause::CreateCredentialExpiry))
            .unwrap(),
        Confirmed::Replayed(RollbackCause::EffectRefused),
    );
    let expired = expire_prepared_claim(&store, &id);
    let Confirmed::Applied(successor) = store.claim_expired_prepared(&expired, "new").unwrap()
    else {
        panic!("expected replacement custody");
    };
    assert_eq!(successor.owner_epoch, original.owner_epoch + 1);
    assert_eq!(successor.lease.op_fence, original.lease.op_fence + 1);
    assert_eq!(
        successor.lease.originating_fence(),
        original.lease.originating_fence()
    );
    assert_eq!(
        successor.lease.deadline_at_ms,
        original.lease.deadline_at_ms
    );
    assert_eq!(successor.lease.phase, OpExecPhase::FencingRollback);
    assert_eq!(successor.quiescence_target, original.quiescence_target);
    assert_eq!(
        store.numbered_prepared_context(&id),
        Some(successor.clone())
    );
    assert_eq!(
        store
            .mark_prepared_fencing_rollback(&original, Some(RollbackCause::Deadline))
            .unwrap(),
        Confirmed::StaleFence,
    );
    assert_eq!(
        store
            .mark_prepared_fencing_rollback(&successor, None)
            .unwrap(),
        Confirmed::Replayed(RollbackCause::EffectRefused),
    );
    assert_eq!(store.lock().sandbox_events[&id].len(), 1);
}

// Expire the held fixture without moving the absolute operation deadline.
fn expire_prepared_claim(store: &InMemorySandboxStore, id: &SandboxId) -> OperationContext {
    let mut expired = store.numbered_prepared_context(id).unwrap();
    expired.lease.lease_until_ms = super::super::transactions::store_clock_ms().unwrap() - 1;
    {
        let mut state = store.lock();
        state
            .sandboxes
            .get_mut(id)
            .unwrap()
            .hydrate_operation_lease(Some(expired.lease.clone()));
        state
            .prepared_creates
            .get_mut(id)
            .unwrap()
            .lineage
            .as_mut()
            .unwrap()
            .context = expired.clone();
    }
    expired
}

fn admitted_prepared() -> (InMemorySandboxStore, OperationContext, AgentAdmission) {
    let store = InMemorySandboxStore::default();
    let (admission, reservation, agent) = preparation();
    store
        .register_ready_preparation(reservation.clone(), Some(7))
        .unwrap();
    store
        .admit_prepared_sandbox(
            admission,
            &reservation.id,
            reservation.revision,
            &reservation.plan.runtime_version,
            agent.clone(),
            "worker",
        )
        .unwrap();
    let ctx = store.numbered_prepared_context(&reservation.id).unwrap();
    (store, ctx, agent)
}

#[tokio::test]
async fn prepared_memory_forward_reconciles_the_exact_result_and_releases_the_same_command() {
    use super::super::super::{prepared_worktree_branch, WorkspaceWorkerStore};
    use crate::sandbox::{AgentStatus, SandboxCredentialAuthority};
    use cma_operation_runner::fenced_timeout::Confirmed;
    use layer3_adapter::wire::v4::{
        PrepareAgentResourcesReceipt, PrepareAgentResourcesResponse, PreparedAgentResources,
    };

    let (store, ctx, agent) = admitted_prepared();
    let initial_command = {
        let state = store.lock();
        state.agent_startup[&agent.agent_id]
            .first_command
            .as_ref()
            .unwrap()
            .record
            .clone()
    };
    assert!(store
        .claim_workspace_work(
            &agent.workspace_id,
            "other",
            AT.into(),
            "2026-09-06T00:01:00Z".into(),
        )
        .await
        .unwrap()
        .is_none());
    let credential: SandboxCredentialAuthority = crate::sandbox::lifecycle_test_support::sandbox()
        .credential
        .current
        .unwrap();
    let resources = PrepareAgentResourcesResponse {
        authority_fence: ctx.lease.op_fence,
        receipt: PrepareAgentResourcesReceipt {
            rt_op_id: ctx
                .keys()
                .supervisor_operation_key("prepare_agent_resources")
                .to_string(),
            resources: PreparedAgentResources {
                agent_id: layer3_adapter::AgentSlot::new(agent.agent_id.as_str()),
                worktree_path: "/home/cma/project/.worktrees/wt-1".into(),
                branch: prepared_worktree_branch(ctx.sandbox_id.as_str()),
                base_commit: "b".repeat(40),
                home: format!("/home/cma/.cma/agents/{}/home", agent.agent_id),
            },
            conversation_id: layer3_adapter::ConversationId::new("original-conversation"),
            output_stream_id: uuid::Uuid::from_u128(1),
        },
        runtime_status: None,
    };
    let mut wrong = resources.clone();
    wrong.receipt.resources.base_commit = "c".repeat(40);
    assert!(matches!(
        store.commit_prepared_create(&ctx, &credential, &wrong, AT),
        Err(SandboxStoreError::Conflict)
    ));
    assert_eq!(store.lock().sandbox_events[&ctx.sandbox_id].len(), 1);
    let expired = expire_prepared_claim(&store, &ctx.sandbox_id);
    let Confirmed::Applied(successor) =
        store.claim_expired_prepared(&expired, "successor").unwrap()
    else {
        panic!("expected a successor");
    };
    assert_eq!(
        store
            .commit_prepared_create(&ctx, &credential, &resources, AT)
            .unwrap(),
        Confirmed::StaleFence,
    );
    let ctx = successor;
    let mut resources = resources;
    resources.authority_fence = ctx.lease.op_fence;
    let mut wrong = resources.clone();
    wrong.receipt.resources.base_commit = "c".repeat(40);

    let id = &initial_command.receipt.envelope.command_id;
    let key = (initial_command.scope(), initial_command.key_sha256.clone());
    let foreign = crate::ids::AgentCommandId::generate();
    assert_eq!(
        store
            .lock()
            .agent_command_keys
            .insert(key.clone(), foreign.clone()),
        Some(id.clone())
    );
    assert!(matches!(
        store.commit_prepared_create(&ctx, &credential, &resources, AT),
        Err(SandboxStoreError::Conflict),
    ));
    {
        let mut state = store.lock();
        assert_eq!(&state.agent_commands[id], &initial_command);
        assert_eq!(
            state.sandboxes[&ctx.sandbox_id].status,
            SandboxStatus::Provisioning
        );
        assert_eq!(state.agents[&agent.agent_id].status, AgentStatus::Starting);
        assert_eq!(
            state.agent_command_keys.insert(key, id.clone()),
            Some(foreign)
        );
    }

    assert_eq!(
        store
            .commit_prepared_create(&ctx, &credential, &resources, AT)
            .unwrap(),
        Confirmed::Applied(()),
    );
    assert_eq!(
        store
            .commit_prepared_create(&ctx, &credential, &resources, "2026-09-06T00:30:00Z")
            .unwrap(),
        Confirmed::Replayed(()),
    );
    assert_eq!(
        store
            .commit_prepared_create(&ctx, &credential, &wrong, AT)
            .unwrap(),
        Confirmed::Superseded,
    );
    let state = store.lock();
    assert_eq!(
        state.sandboxes[&ctx.sandbox_id].status,
        SandboxStatus::Active
    );
    assert_eq!(
        state.workspaces[&agent.workspace_id].status,
        WorkspaceStatus::Ready
    );
    assert_eq!(
        state.worktrees[&agent.worktree_id].status,
        WorktreeStatus::Ready
    );
    assert_eq!(state.agents[&agent.agent_id].status, AgentStatus::Ready);
    assert_eq!(
        state.agents[&agent.agent_id]
            .conversation
            .conversation_id
            .as_deref(),
        Some("original-conversation")
    );
    let command = &state.agent_commands[&initial_command.receipt.envelope.command_id];
    assert_eq!(command.receipt, initial_command.receipt);
    assert_eq!(command.revision, initial_command.revision + 1);
    assert!(!super::super::startup_commands::pending_startup(
        &state, command
    ));
    assert_eq!(state.sandbox_events[&ctx.sandbox_id].len(), 4);
    assert_eq!(state.agent_logs[&agent.agent_id].len(), 3);
    drop(state);
    store
        .lock()
        .sandboxes
        .get_mut(&ctx.sandbox_id)
        .unwrap()
        .status = SandboxStatus::Paused;
    assert_eq!(
        store
            .commit_prepared_create(&ctx, &credential, &resources, AT)
            .unwrap(),
        Confirmed::Superseded,
    );
}

#[test]
fn prepared_memory_rollback_requires_the_original_checkpoint_and_retains_one_home_release() {
    use crate::sandbox::agent_io::{AgentResponseStatus, CommandFailureCode};
    use crate::sandbox::AgentStatus;
    use cma_operation_runner::fenced_timeout::{
        Confirmed, QuiescenceAuthority, QuiescenceEvidence, QuiescenceProof,
    };
    use layer3_adapter::agent_sandbox::{NativePoolCleanup, NativePoolMember};

    let (store, original, agent) = admitted_prepared();
    let cause = RollbackCause::EffectRefused;
    assert_eq!(
        store
            .mark_prepared_fencing_rollback(&original, Some(cause))
            .unwrap(),
        Confirmed::Applied(cause)
    );
    let ctx = store
        .numbered_prepared_context(&original.sandbox_id)
        .unwrap();
    let proof_for = |ctx: &OperationContext| {
        QuiescenceProof::confirm(
            ctx,
            QuiescenceEvidence::Allocation {
                authority: QuiescenceAuthority {
                    action_key: ctx.quiescence_key().to_string(),
                    runtime_generation: ctx.runtime_generation,
                    owner_member: ctx.lease.owner_member.clone(),
                    owner_epoch: ctx.owner_epoch,
                },
                target: ctx.quiescence_target.clone(),
                late_requests_fenced: true,
                inventory_complete: true,
                surviving_pods: 0,
            },
        )
        .unwrap()
    };
    let proof = proof_for(&ctx);
    let (cleanup, release, command) = {
        let state = store.lock();
        let parent = &state.sandboxes[&ctx.sandbox_id];
        let home = parent.lifecycle.home.as_deref().unwrap();
        let claim = home.retained_native_claim().unwrap();
        let origin = home
            .receipt
            .as_ref()
            .unwrap()
            .native_authority
            .as_deref()
            .unwrap();
        let cleanup = NativePoolCleanup {
            request: claim.request.clone(),
            claim: Some(claim.clone()),
            members: vec![NativePoolMember::new(
                claim.sandbox_name.clone().unwrap(),
                origin.sandbox_uid.clone(),
                Some(origin.pvc_uid.clone()),
            )],
        };
        let command = state.agent_startup[&agent.agent_id]
            .first_command
            .as_ref()
            .unwrap()
            .record
            .clone();
        (cleanup, home.attachment().unwrap(), command)
    };
    assert_eq!(
        store
            .commit_prepared_create_rollback(&ctx, &proof, cause, &cleanup, AT)
            .unwrap(),
        Confirmed::Superseded,
    );
    let mut wrong = cleanup.clone();
    wrong.members[0].pvc_uid = Some("different-pvc".into());
    wrong.members.push(NativePoolMember::new(
        "other-sandbox".into(),
        cleanup.members[0].uid.clone(),
        cleanup.members[0].pvc_uid.clone(),
    ));
    assert!(matches!(
        store.checkpoint_prepared_cleanup(&ctx, &proof, &wrong),
        Err(SandboxStoreError::Conflict),
    ));
    assert_eq!(
        store
            .checkpoint_prepared_cleanup(&ctx, &proof, &cleanup)
            .unwrap(),
        Confirmed::Applied(())
    );
    assert_eq!(
        store
            .checkpoint_prepared_cleanup(&ctx, &proof, &cleanup)
            .unwrap(),
        Confirmed::Replayed(())
    );
    let expired = expire_prepared_claim(&store, &ctx.sandbox_id);
    let Confirmed::Applied(successor) =
        store.claim_expired_prepared(&expired, "successor").unwrap()
    else {
        panic!("expected rollback takeover");
    };
    assert_eq!(
        store
            .commit_prepared_create_rollback(&ctx, &proof, cause, &cleanup, AT)
            .unwrap(),
        Confirmed::StaleFence,
    );
    let ctx = successor;
    let proof = proof_for(&ctx);
    assert_eq!(
        store
            .checkpoint_prepared_cleanup(&ctx, &proof, &cleanup)
            .unwrap(),
        Confirmed::Replayed(())
    );

    let id = &command.receipt.envelope.command_id;
    let key = (command.scope(), command.key_sha256.clone());
    assert_eq!(
        store.lock().agent_command_keys.remove(&key),
        Some(id.clone())
    );
    assert!(matches!(
        store.commit_prepared_create_rollback(&ctx, &proof, cause, &cleanup, AT),
        Err(SandboxStoreError::Conflict),
    ));
    assert!(store.prepared_home_release(&ctx.sandbox_id).is_none());
    {
        let mut state = store.lock();
        assert_eq!(&state.agent_commands[id], &command);
        assert_eq!(
            state.sandboxes[&ctx.sandbox_id].status,
            SandboxStatus::Provisioning
        );
        assert_eq!(state.agent_command_keys.insert(key, id.clone()), None);
    }

    assert_eq!(
        store
            .commit_prepared_create_rollback(&ctx, &proof, cause, &cleanup, AT)
            .unwrap(),
        Confirmed::Applied(()),
    );
    assert_eq!(
        store
            .commit_prepared_create_rollback(&ctx, &proof, cause, &cleanup, "2026-09-06T00:30:00Z")
            .unwrap(),
        Confirmed::Replayed(()),
    );
    assert_eq!(
        store.prepared_home_release(&ctx.sandbox_id),
        Some((original.lease.originating_fence(), release)),
    );
    let state = store.lock();
    assert_eq!(
        state.sandboxes[&ctx.sandbox_id].status,
        SandboxStatus::Failed
    );
    assert_eq!(
        state.workspaces[&agent.workspace_id].status,
        WorkspaceStatus::Failed
    );
    assert_eq!(
        state.worktrees[&agent.worktree_id].status,
        WorktreeStatus::Failed
    );
    assert_eq!(state.agents[&agent.agent_id].status, AgentStatus::Failed);
    let failed = &state.agent_commands[&command.receipt.envelope.command_id];
    assert_eq!(failed.receipt, command.receipt);
    assert_eq!(failed.revision, command.revision + 1);
    assert_eq!(failed.status, AgentResponseStatus::Failed);
    assert_eq!(
        failed.work.failure.as_ref().unwrap().code,
        CommandFailureCode::RuntimeUnavailable
    );
    assert_eq!(state.sandbox_events[&ctx.sandbox_id].len(), 3);
    assert_eq!(state.agent_logs[&agent.agent_id].len(), 2);
}
