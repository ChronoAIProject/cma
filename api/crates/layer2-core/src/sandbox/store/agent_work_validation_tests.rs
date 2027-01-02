use super::{
    validate_agent_work_mutation, AgentWorkMutation, SandboxStoreError, VersionedWorktree,
};
use crate::ids::{AgentId, AgentProfileId, SandboxId, SubjectId, WorkspaceId, WorktreeId};
use crate::profiles::{AgentProfileContent, AgentProfileSnapshot, PermissionLevel, ThinkingEffort};
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use crate::sandbox::{
    Agent, AgentCleanupDebt, AgentLogKind, AgentOrigin, AgentStatus, AgentStopReason,
    AgentWorkState, ConversationState, FirstMessageRecord, SandboxEventKind, TypedFailure,
    Worktree, WorktreeStatus,
};

const NOW: &str = "2026-09-05T00:00:00Z";
const AT: &str = "2026-09-05T00:00:10Z";
const RETRY_AT: &str = "2026-09-05T00:00:20Z";

mod capacity_tests;
mod prepared_open_ready_tests;
mod process_cleanup_tests;
mod retired_runtime_tests;
mod sign_in_tests;
mod startup_failure_tests;
mod startup_hold_tests;

#[test]
fn legacy_skill_material_without_name_round_trips_and_new_names_are_validated() {
    let legacy = serde_json::json!({
        "source": "ornn",
        "id": "research",
        "version": "1.0",
        "archive_sha256": "a".repeat(64),
    });
    let mut material: crate::sandbox::ResolvedAgentSkill =
        serde_json::from_value(legacy.clone()).unwrap();
    assert_eq!(material.name, None);
    assert_eq!(serde_json::to_value(&material).unwrap(), legacy);
    assert!(material.validate().is_ok());
    for name in ["", " spaced", "control\n"] {
        material.name = Some(name.into());
        assert!(material.validate().is_err());
    }
}

#[test]
fn resolved_empty_is_distinct_from_unresolved_and_survives_roundtrip() {
    let (mut agent, _) = fixture_agent(AgentStatus::Starting, WorktreeStatus::Creating);
    let unresolved = serde_json::to_value(&agent).unwrap();
    assert!(unresolved["work"].get("resolved_skills").is_none());
    agent.work.resolved_skills = Some(vec![]);
    let resolved = serde_json::to_value(&agent).unwrap();
    assert_eq!(resolved["work"]["resolved_skills"], serde_json::json!([]));
    assert_eq!(serde_json::from_value::<Agent>(resolved).unwrap(), agent);
}

#[test]
fn immutable_skill_material_requires_the_exact_selected_skill() {
    use crate::profiles::{SkillRef, SkillSource};
    use crate::sandbox::ResolvedAgentSkill;
    let (mut current, _) = fixture_agent(AgentStatus::Starting, WorktreeStatus::Creating);
    current.profile.content.skills = vec![SkillRef {
        source: SkillSource::Ornn,
        id: crate::SkillId::new("research"),
        version: None,
    }];
    current.work.resolved_skills = Some(vec![ResolvedAgentSkill {
        source: SkillSource::Ornn,
        id: crate::SkillId::new("research"),
        name: Some("research".into()),
        version: "2.10".into(),
        archive_sha256: "a".repeat(64),
    }]);
    assert!(current
        .work
        .validate_resolved_skills(&current.profile.content.skills)
        .is_ok());
    for variant in ["identity", "version", "digest", "duplicate"] {
        let mut changed = current.clone();
        let material = changed.work.resolved_skills.as_mut().unwrap();
        match variant {
            "identity" => material[0].id = crate::SkillId::new("other"),
            "version" => material[0].version.clear(),
            "digest" => material[0].archive_sha256 = "A".repeat(64),
            "duplicate" => material.push(material[0].clone()),
            _ => unreachable!(),
        }
        assert!(
            changed
                .work
                .validate_resolved_skills(&changed.profile.content.skills)
                .is_err(),
            "{variant}"
        );
    }
}

#[test]
fn restart_positions_require_prior_readiness_and_the_matching_stop_intent() {
    let (stopped, tree) = fixture_agent(AgentStatus::Stopped, WorktreeStatus::Ready);
    let restarted = stopped.admit_owner_restart(&tree, AT.into()).unwrap();
    assert_eq!(restarted.status, AgentStatus::Restarting);
    assert_eq!(restarted.conversation, stopped.conversation);
    assert_eq!(restarted.ready_at, stopped.ready_at);
    assert_eq!(restarted.stop_reason, None);

    for invalid in [
        "before first readiness",
        "unsettled Stop intent",
        "other Stop reason",
        "unready Worktree",
        "outside Stopped",
    ] {
        let mut agent = stopped.clone();
        let mut tree = tree.clone();
        match invalid {
            "before first readiness" => agent.ready_at = None,
            "unsettled Stop intent" => agent.requested_stop_reason = Some(AgentStopReason::Owner),
            "other Stop reason" => agent.stop_reason = Some(AgentStopReason::Operator),
            "unready Worktree" => tree.status = WorktreeStatus::Creating,
            "outside Stopped" => agent.status = AgentStatus::Ready,
            _ => unreachable!(),
        }
        assert!(
            agent.admit_owner_restart(&tree, AT.into()).is_err(),
            "{invalid}"
        );
    }

    let (stopping, tree, publication, response) = process_cleanup_tests::stopped_projection(None);
    let validate = |agent: &Agent, tree: &Worktree| {
        publication.validate_stopped(agent, tree, agent.conversation.last_seq, &response)
    };
    assert_eq!(validate(&stopping, &tree), Ok(()));
    let mut no_stop = stopping.clone();
    no_stop.requested_stop_reason = None;
    assert_eq!(validate(&no_stop, &tree), Err(SandboxStoreError::Conflict));
    let mut unready = tree.clone();
    unready.status = WorktreeStatus::Creating;
    assert_eq!(
        validate(&stopping, &unready),
        Err(SandboxStoreError::Conflict)
    );
    let mut ready = stopping;
    ready.status = AgentStatus::Ready;
    assert_eq!(validate(&ready, &tree), Err(SandboxStoreError::Conflict));
}

#[test]
fn restart_ready_requires_the_original_conversation_and_current_receiver_fence() {
    use layer3_adapter::wire::v4::{Reopened, RestartAgentReceipt, RestartAgentResponse};
    let (mut current, _) = claimed_operation(
        MajorOpKind::RestartAgent,
        AgentStatus::Ready,
        WorktreeStatus::Ready,
    );
    current.status = AgentStatus::Restarting;
    let lease = current.operation_lease().unwrap().clone();
    let response = RestartAgentResponse::new(
        lease.op_fence,
        RestartAgentReceipt {
            rt_op_id: lease
                .effect_keys(current.id.as_str())
                .supervisor_operation_key("restart_agent")
                .to_string(),
            reopened: Reopened {
                agent_id: layer3_adapter::AgentSlot::new(current.id.as_str()),
                conversation_id: layer3_adapter::ConversationId::new(
                    current.conversation.conversation_id.clone().unwrap(),
                ),
            },
        },
    );
    let ready = super::owner_restart_ready(&current, &lease, &response, AT.into()).unwrap();
    assert_eq!(ready.status, AgentStatus::Ready);
    assert_eq!(ready.conversation, current.conversation);
    assert_eq!(ready.operation_fence(), lease.op_fence);
    assert!(ready.operation_lease().is_none());
    for invalid in [
        "startup",
        "wrong reason",
        "active turn",
        "different conversation",
        "rollback",
        "stale proof",
    ] {
        let mut agent = current.clone();
        let mut claim = lease.clone();
        let mut reply = response.clone();
        match invalid {
            "startup" => agent.status = AgentStatus::Starting,
            "wrong reason" => agent.requested_stop_reason = Some(AgentStopReason::Owner),
            "active turn" => agent.conversation.active_turn = Some(2),
            "different conversation" => agent.conversation.conversation_id = Some("foreign".into()),
            "rollback" => {
                claim.phase = OpExecPhase::FencingRollback;
                agent.hydrate_operation_lease(Some(claim.clone()));
            }
            "stale proof" => reply.authority_fence -= 1,
            _ => unreachable!(),
        }
        assert_eq!(
            super::owner_restart_ready(&agent, &claim, &reply, AT.into()),
            Err(SandboxStoreError::Conflict),
            "{invalid}"
        );
    }
}

#[test]
fn owner_stop_settlement_interrupts_only_the_captured_turn() {
    let (mut current, tree) = claimed_operation(
        MajorOpKind::StopAgent,
        AgentStatus::Working,
        WorktreeStatus::Ready,
    );
    current.status = AgentStatus::Stopping;
    current.requested_stop_reason = Some(AgentStopReason::Owner);
    current.conversation.active_turn = Some(2);
    let (current, tree, proposal, response) = process_cleanup_tests::stop_projection(current, tree);
    let validate = |agent: &Agent, mutation: &AgentWorkMutation| {
        mutation.validate_stopped(agent, &tree, agent.conversation.last_seq, &response)
    };
    assert_eq!(
        proposal.agent_logs[0],
        AgentLogKind::TurnInterrupted { turn_sequence: 2 }
    );
    assert!(proposal.agent.conversation.active_turn.is_none());
    let mut already_settled = proposal.agent.clone();
    assert_eq!(already_settled.settle_owner_stop_turn(), None);
    assert_eq!(validate(&current, &proposal), Ok(()));
    let mut forged = proposal.clone();
    forged.agent_logs[0] = AgentLogKind::TurnInterrupted { turn_sequence: 3 };
    assert_eq!(
        validate(&current, &forged),
        Err(SandboxStoreError::Conflict)
    );
    let mut stale = current;
    stale.conversation.active_turn = None;
    assert_eq!(
        validate(&stale, &proposal),
        Err(SandboxStoreError::Conflict)
    );
}

#[test]
fn terminal_projection_preserves_identity_and_history_and_fences_log_high_water() {
    let (current, tree, proposal, response) = process_cleanup_tests::stopped_projection(None);
    assert_eq!(
        proposal.validate_stopped(&current, &tree, current.conversation.last_seq, &response),
        Ok(())
    );
    assert_eq!(
        proposal.validate_stopped(
            &current,
            &tree,
            current.conversation.last_seq + 1,
            &response
        ),
        Err(SandboxStoreError::SequenceConflict)
    );
    for field in [
        "title",
        "generation",
        "fence",
        "missing event",
        "extra log",
        "worktree",
    ] {
        let mut forged = proposal.clone();
        match field {
            "title" => forged.agent.title = Some("replacement".into()),
            "generation" => forged.agent.conversation.runtime_generation = Some(99),
            "fence" => forged
                .agent
                .hydrate_operation_fence(current.operation_fence() + 1),
            "missing event" => forged.sandbox_event = None,
            "extra log" => forged.agent_logs.push(AgentLogKind::Deleted),
            "worktree" => forged.worktree = Some(versioned(&tree, tree.clone())),
            _ => unreachable!(),
        }
        assert_eq!(
            forged.validate_stopped(&current, &tree, current.conversation.last_seq, &response),
            Err(SandboxStoreError::Conflict),
            "{field}",
        );
    }
}

#[test]
fn claimed_owner_stop_orders_interruption_before_matching_first_message() {
    let (mut agent, _) = claimed_operation(
        MajorOpKind::StopAgent,
        AgentStatus::Stopping,
        WorktreeStatus::Ready,
    );
    agent.requested_stop_reason = Some(AgentStopReason::Owner);
    agent.conversation.active_turn = Some(2);
    let mut first = FirstMessageRecord::new("creation-key", "Start here", NOW).unwrap();
    first
        .fence_dispatch_for(2, 1, operation_fence(&agent), NOW.into())
        .unwrap();
    first.mark_write_confirmed(NOW.into()).unwrap();
    agent.conversation.first_message = Some(first.clone());

    let mut other_turn = agent.clone();
    other_turn.conversation.active_turn = Some(3);
    assert_eq!(
        other_turn.settle_owner_stop(AT).unwrap(),
        vec![AgentLogKind::TurnInterrupted { turn_sequence: 3 }],
    );
    assert_eq!(other_turn.conversation.first_message.as_ref(), Some(&first));

    let logs = agent.settle_owner_stop(AT).unwrap();
    let settled = agent.conversation.first_message.as_ref().unwrap();
    assert_eq!(settled.failure.as_ref().unwrap().code, "owner_stopped");
    assert_eq!(
        logs,
        vec![
            AgentLogKind::TurnInterrupted { turn_sequence: 2 },
            AgentLogKind::FirstMessageChanged {
                state: settled.state,
                recovery_generation: settled.recovery_generation,
            },
        ],
    );
    assert!(agent.settle_owner_stop(AT).unwrap().is_empty());
}

#[test]
fn first_message_interruption_is_bound_to_the_dispatched_turn() {
    let (mut current, _) = claimed_operation(
        MajorOpKind::Turn,
        AgentStatus::Working,
        WorktreeStatus::Ready,
    );
    let mut first = FirstMessageRecord::new("creation-key", "Start here", NOW).unwrap();
    first
        .fence_dispatch_for(2, 1, operation_fence(&current), NOW.into())
        .unwrap();
    first.mark_write_confirmed(NOW.into()).unwrap();
    current.conversation.first_message = Some(first.clone());
    current.conversation.active_turn = Some(2);
    assert_eq!(
        current.settle_interrupted_first_message(3, AT).unwrap(),
        None
    );
    assert_eq!(current.conversation.first_message, Some(first.clone()));
    assert!(current
        .settle_interrupted_first_message(2, AT)
        .unwrap()
        .is_some());
    let settled = current.conversation.first_message.as_ref().unwrap();
    assert_eq!(settled.text, first.text);
    assert_eq!(settled.turn_sequence, Some(2));
    assert_eq!(settled.failure.as_ref().unwrap().code, "owner_stopped");
}

fn claimed_operation(
    kind: MajorOpKind,
    status: AgentStatus,
    worktree_status: WorktreeStatus,
) -> (Agent, Worktree) {
    let (mut agent, worktree) = fixture_agent(status, worktree_status);
    let admitted_at = fixture_millis(AT) - 1_000;
    let lease = ActiveOpLease::successor(
        None,
        "fixture-operation".into(),
        kind,
        "worker".into(),
        admitted_at,
    )
    .unwrap();
    agent.hydrate_operation_lease(Some(lease));
    (agent, worktree)
}

fn fixture_agent(status: AgentStatus, worktree_status: WorktreeStatus) -> (Agent, Worktree) {
    let id = AgentId("agt_validator".into());
    let worktree_id = WorktreeId("wkt_validator".into());
    let mut agent = Agent {
        id: id.clone(),
        worktree_id: worktree_id.clone(),
        workspace_id: WorkspaceId("wks_validator".into()),
        sandbox_id: SandboxId("sbx_validator".into()),
        owner: SubjectId::new("owner"),
        creation_key: "create-validator".into(),
        creation_fingerprint: "c".repeat(64),
        profile: AgentProfileSnapshot {
            id: AgentProfileId("agp_validator".into()),
            revision: 1,
            digest: "d".repeat(64),
            content: AgentProfileContent {
                isolated_agent: false,
                model: Some("gpt-test".into()),
                thinking_effort: ThinkingEffort::High,
                permission_level: PermissionLevel::Guarded,
                skills: vec![],
                system_prompt: "Be exact.".into(),
            },
        },
        capabilities: crate::RuntimeCapabilities::new([crate::RuntimeCapability::Conversation]),
        status,
        conversation: ConversationState {
            turn_timeout: None,
            preferences: Default::default(),
            managed_guidance_revision: 0,
            observations: Default::default(),
            settings: None,
            conversation_id: None,
            runtime_generation: None,
            last_seq: 3,
            first_message: None,
            active_turn: None,
            operation: None,
            queued_messages: vec![],
        },
        work: AgentWorkState::settled(NOW.into()),
        failure: None,
        title: None,
        created_at: NOW.into(),
        updated_at: NOW.into(),
        ready_at: None,
        stopped_at: None,
        requested_stop_reason: None,
        stop_reason: None,
        deleted_at: None,
        origin: AgentOrigin::Manual,
        revision: 7,
    };
    match status {
        AgentStatus::Ready
        | AgentStatus::Working
        | AgentStatus::WaitingApproval
        | AgentStatus::Paused => {
            agent.conversation.conversation_id = Some("conversation-1".into());
            agent.conversation.runtime_generation = Some(1);
            agent.ready_at = Some(NOW.into());
        }
        AgentStatus::Stopped => {
            agent.conversation.conversation_id = Some("conversation-1".into());
            agent.conversation.runtime_generation = Some(1);
            agent.ready_at = Some(NOW.into());
            agent.stopped_at = Some(NOW.into());
            agent.stop_reason = Some(AgentStopReason::Owner);
        }
        AgentStatus::Failed => agent.failure = Some(typed("startup_failed")),
        _ => {}
    }
    let worktree = Worktree {
        id: worktree_id,
        workspace_id: agent.workspace_id.clone(),
        sandbox_id: agent.sandbox_id.clone(),
        owner: agent.owner.clone(),
        name: "wt-1".into(),
        path: "/home/cma/project/.worktrees/wt-1".into(),
        branch: "cma/wt-1".into(),
        base_commit: "a".repeat(40),
        status: worktree_status,
        agent_id: Some(id),
        revision: 2,
    };
    (agent, worktree)
}

fn publication(
    current: &Agent,
    mut next: Agent,
    logs: Vec<AgentLogKind>,
    sandbox_event: Option<SandboxEventKind>,
    worktree: Option<VersionedWorktree>,
) -> AgentWorkMutation {
    let lease = current.operation_lease().unwrap();
    next.updated_at = AT.into();
    next.revision = current.revision + 1;
    next.conversation.last_seq = current.conversation.last_seq + logs.len() as u64;
    AgentWorkMutation {
        expected_agent_revision: current.revision,
        holder: lease.owner_member.clone(),
        fence: lease.op_fence,
        agent: next,
        worktree,
        appended_at: AT.into(),
        sandbox_event,
        agent_logs: logs,
    }
}

fn versioned(current: &Worktree, next: Worktree) -> VersionedWorktree {
    VersionedWorktree {
        expected_revision: current.revision,
        worktree: next,
    }
}

fn typed(class: &str) -> TypedFailure {
    TypedFailure {
        class: class.into(),
        detail: "temporary refusal".into(),
    }
}

fn assert_valid(current: &Agent, worktree: &Worktree, mutation: &AgentWorkMutation) {
    assert_eq!(
        validate_agent_work_mutation(current, worktree, current.conversation.last_seq, mutation),
        Ok(())
    );
}

fn assert_conflict(current: &Agent, worktree: &Worktree, mutation: &AgentWorkMutation) {
    assert_eq!(
        validate_agent_work_mutation(current, worktree, current.conversation.last_seq, mutation),
        Err(SandboxStoreError::Conflict)
    );
}

fn fixture_millis(at: &str) -> i64 {
    i64::try_from(crate::seconds_from_rfc3339(at).unwrap()).unwrap() * 1_000
}

fn operation_fence(agent: &Agent) -> u64 {
    agent.operation_lease().unwrap().op_fence
}

fn retain_original_open(agent: &mut Agent) {
    use crate::sandbox::agent_work::OriginalOpenReceipt;
    agent.work.original_open = Some(OriginalOpenReceipt::new(
        format!("agent:{}:open:v1", agent.id),
        "a".repeat(64),
        NOW.into(),
    ));
}
