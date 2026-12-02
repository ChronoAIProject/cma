use super::*;
use crate::sandbox::store::{
    retired_sandbox_cleanup_is_absent, retiring_sandbox_process_is_absent,
    validate_retired_initial_worktree_cleanup, RetiredCleanupRefusal,
};
use crate::sandbox::{
    Sandbox, SandboxCheckpointConversation, SandboxCheckpointRef, SandboxStatus, SandboxWorkState,
};
use layer3_adapter::{
    CheckpointReceipt, ConversationSnapshot, HomeVolumePolicy, WorktreeRequest, WriterState,
};
use sha2::{Digest, Sha256};

#[test]
fn stopped_first_worktree_cleanup_requires_exact_retired_parent_evidence() {
    let (mut agent, worktree) = claimed_operation(
        MajorOpKind::DeleteAgent,
        AgentStatus::Starting,
        WorktreeStatus::Failed,
    );
    agent
        .transition(
            AgentStatus::Stopped,
            NOW.into(),
            Some(AgentStopReason::SandboxRetired),
        )
        .unwrap();
    agent
        .transition(AgentStatus::Deleting, AT.into(), None)
        .unwrap();
    let request = WorktreeRequest::new(
        "worktree:project:wt-1:add:v1",
        "project",
        worktree.name.clone(),
        worktree.base_commit.clone(),
    );
    agent.work.cleanup_debt.push(AgentCleanupDebt::worktree(
        request.operation_id,
        request.request_sha256,
    ));
    let (_, _, mut sandbox) = fixture();
    let mut home = crate::sandbox::SandboxHome::reserve(
        &sandbox.id,
        HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "fixture".into(),
            capacity_gib: 64,
            template_name: "fixture".into(),
            template_generation: "fixture".into(),
        },
    )
    .unwrap();
    home.released = true;
    sandbox.lifecycle.home = Some(Box::new(home));
    sandbox
        .transition(SandboxStatus::Retired, AT.into(), None)
        .unwrap();
    sandbox.work = SandboxWorkState::settled(AT.into());
    sandbox.hydrate_operation_lease(None);
    assert!(sandbox.validate().is_ok());
    assert_eq!(
        validate_retired_initial_worktree_cleanup(&agent, &worktree, &sandbox),
        Ok(())
    );

    for invalid in [
        "operation",
        "digest",
        "extra debt",
        "lineage",
        "home",
        "queued input",
        "prior startup",
        "parent",
        "worktree state",
    ] {
        let mut agent = agent.clone();
        let mut worktree = worktree.clone();
        let mut sandbox = sandbox.clone();
        let reason = match invalid {
            "operation" => {
                agent.work.cleanup_debt[0].operation_id = "worktree:project:wt-2:add:v1".into();
                RetiredCleanupRefusal::DebtMismatch
            }
            "digest" => {
                agent.work.cleanup_debt[0].request_sha256 = "b".repeat(64);
                RetiredCleanupRefusal::DebtMismatch
            }
            "extra debt" => {
                agent.work.cleanup_debt.push(AgentCleanupDebt::open(
                    "uncertain-open".into(),
                    "a".repeat(64),
                ));
                RetiredCleanupRefusal::DebtMismatch
            }
            "lineage" => {
                worktree.workspace_id = WorkspaceId("another-workspace".into());
                RetiredCleanupRefusal::LineageMismatch
            }
            "home" => {
                sandbox.lifecycle.home = None;
                RetiredCleanupRefusal::HomeNotReleased
            }
            "queued input" => {
                agent.conversation.queued_messages.push(
                    crate::sandbox::QueuedAgentMessage::new(1, "queued input".into(), NOW.into())
                        .unwrap(),
                );
                RetiredCleanupRefusal::QueuedInput
            }
            "prior startup" => {
                agent.ready_at = Some(NOW.into());
                RetiredCleanupRefusal::PriorStartup
            }
            "parent" => {
                sandbox.status = SandboxStatus::Retiring;
                RetiredCleanupRefusal::ParentNotFinal
            }
            "worktree state" => {
                worktree.status = WorktreeStatus::Creating;
                RetiredCleanupRefusal::WorktreeState
            }
            _ => unreachable!(),
        };
        assert_eq!(
            validate_retired_initial_worktree_cleanup(&agent, &worktree, &sandbox),
            Err(reason),
            "{invalid}"
        );
    }
}

#[test]
fn retired_sandbox_delete_proof_is_scoped_to_terminal_owner_and_delete_custody() {
    let (mut agent, _, mut sandbox) = fixture();
    agent.status = AgentStatus::Deleting;
    agent.requested_stop_reason = None;
    agent.hydrate_operation_lease(Some(retirement_lease(MajorOpKind::DeleteAgent)));
    sandbox
        .transition(SandboxStatus::Retired, AT.into(), None)
        .unwrap();
    sandbox.work = SandboxWorkState::settled(AT.into());
    sandbox.hydrate_operation_lease(None);
    assert!(retired_sandbox_cleanup_is_absent(&agent, &sandbox));
    agent.conversation.active_turn = Some(9);
    assert!(retired_sandbox_cleanup_is_absent(&agent, &sandbox));
    for variant in 0..8 {
        let mut agent = agent.clone();
        let mut sandbox = sandbox.clone();
        match variant {
            0 => agent.owner = SubjectId::new("other-owner"),
            1 => sandbox.id = SandboxId("other-sandbox".into()),
            2 => agent.status = AgentStatus::Ready,
            3 => agent.hydrate_operation_lease(Some(retirement_lease(MajorOpKind::StartAgent))),
            4 => sandbox.status = SandboxStatus::Paused,
            5 => sandbox.retired_at = None,
            6 => sandbox.runtime = crate::sandbox::lifecycle_test_support::sandbox().runtime,
            _ => agent.work.cleanup_debt.push(AgentCleanupDebt::worktree(
                "different-worktree".into(),
                "a".repeat(64),
            )),
        }
        assert!(
            !retired_sandbox_cleanup_is_absent(&agent, &sandbox),
            "variant {variant}"
        );
    }
}

fn fixture() -> (Agent, Worktree, Sandbox) {
    let (mut agent, worktree) = claimed_operation(
        MajorOpKind::StopAgent,
        AgentStatus::Paused,
        WorktreeStatus::Ready,
    );
    agent
        .transition(AgentStatus::Stopping, AT.into(), None)
        .unwrap();
    agent.requested_stop_reason = Some(AgentStopReason::SandboxRetired);
    let mut sandbox = crate::sandbox::lifecycle_test_support::sandbox();
    sandbox.id = agent.sandbox_id.clone();
    sandbox.owner = agent.owner.clone();
    sandbox.runtime = None;
    sandbox.lifecycle.runtime_generation_high_water = 1;
    let archive = b"retained conversation".to_vec();
    let conversation_id = agent.conversation.conversation_id.clone().unwrap();
    let conversation = SandboxCheckpointConversation::new(
        agent.id.clone(),
        conversation_id.clone(),
        ConversationSnapshot {
            conversation_id,
            archive_sha256: format!("{:x}", Sha256::digest(&archive)),
            archive,
        },
    )
    .unwrap();
    sandbox.lifecycle.checkpoints.latest = Some(
        SandboxCheckpointRef::seal(
            &CheckpointReceipt {
                epoch: 1,
                object_reference: "checkpoint/retired".into(),
                sha256: "a".repeat(64),
                writers: WriterState::Resumed,
            },
            &[conversation],
            NOW,
        )
        .unwrap(),
    );
    sandbox.status = SandboxStatus::Paused;
    sandbox
        .transition(SandboxStatus::Retiring, AT.into(), None)
        .unwrap();
    sandbox.work = SandboxWorkState::settled(AT.into());
    sandbox.hydrate_operation_lease(Some(retirement_lease(MajorOpKind::RetireSandbox)));
    assert!(sandbox.validate().is_ok());
    (agent, worktree, sandbox)
}

fn retirement_lease(kind: MajorOpKind) -> ActiveOpLease {
    ActiveOpLease::successor(
        None,
        "retirement-proof".into(),
        kind,
        "owner-worker".into(),
        0,
    )
    .unwrap()
}

#[test]
fn retired_runtime_close_uses_retirement_and_preserves_history() {
    let (agent, _, sandbox) = fixture();
    assert!(retiring_sandbox_process_is_absent(&agent, &sandbox));
    let mut stopped = agent.clone();
    let reason = stopped.requested_stop_reason.clone().unwrap();
    stopped.work.settle(AT.into());
    stopped
        .transition(AgentStatus::Stopped, AT.into(), Some(reason.clone()))
        .unwrap();
    assert_eq!(stopped.stop_reason, Some(reason));
    assert_eq!(stopped.conversation, agent.conversation);
    assert_eq!(stopped.work.original_open, agent.work.original_open);
    assert!(stopped.operation_lease().is_none());
    assert_eq!(stopped.operation_fence(), agent.operation_fence());
}

#[test]
fn retired_runtime_close_requires_exact_quiet_retirement_and_checkpoint_provenance() {
    for variant in 0..18 {
        let (mut agent, _, mut sandbox) = fixture();
        match variant {
            0 => sandbox.status = SandboxStatus::Active,
            1 => sandbox.status = SandboxStatus::Rotating,
            2 => sandbox.status = SandboxStatus::Paused,
            3 => sandbox.runtime = crate::sandbox::lifecycle_test_support::sandbox().runtime,
            4 => sandbox.lifecycle.checkpoints.latest = None,
            5 => sandbox.owner = SubjectId::new("another-owner"),
            6 => agent.status = AgentStatus::Ready,
            7 => agent.requested_stop_reason = None,
            8 => agent.conversation.runtime_generation = Some(3),
            9 => agent.conversation.conversation_id = Some("another-conversation".into()),
            10 => sandbox.hydrate_operation_lease(None),
            11 => agent.work.cleanup_debt.push(AgentCleanupDebt::open(
                "uncertain-open".into(),
                "a".repeat(64),
            )),
            12 => {
                sandbox
                    .lifecycle
                    .checkpoints
                    .latest
                    .as_mut()
                    .unwrap()
                    .manifest_sha256 = "b".repeat(64)
            }
            13 => agent.conversation.active_turn = Some(1),
            14 => agent.conversation.queued_messages.push(
                crate::sandbox::QueuedAgentMessage::new(1, "pending message".into(), NOW.into())
                    .unwrap(),
            ),
            15 => {
                sandbox.lifecycle.runtime_provision =
                    Some(crate::sandbox::SandboxRuntimeProvisionReservation {
                        operation_id: "provision-pending".into(),
                        generation: 2,
                    })
            }
            16 => {
                sandbox.hydrate_operation_lease(Some(retirement_lease(MajorOpKind::PauseSandbox)));
            }
            _ => {
                let mut capturing = crate::sandbox::lifecycle_test_support::sandbox();
                capturing.runtime.as_mut().unwrap().provision_generation = Some(1);
                capturing.lifecycle.runtime_generation_high_water = 1;
                crate::sandbox::checkpoint_capture::seed_historical_capture(&mut capturing, AT);
                sandbox.lifecycle.checkpoint_capture = capturing.lifecycle.checkpoint_capture;
            }
        }
        assert!(
            !retiring_sandbox_process_is_absent(&agent, &sandbox),
            "variant {variant}"
        );
    }
}

#[test]
fn pending_owner_stop_uses_parent_retirement_proof_without_changing_attribution() {
    let (mut agent, _, sandbox) = fixture();
    for reason in [AgentStopReason::Owner, AgentStopReason::BindingRetired] {
        agent.requested_stop_reason = Some(reason.clone());
        assert!(retiring_sandbox_process_is_absent(&agent, &sandbox));
        let mut stopped = agent.clone();
        stopped.work.settle(AT.into());
        stopped
            .transition(AgentStatus::Stopped, AT.into(), Some(reason.clone()))
            .unwrap();
        assert_eq!(stopped.stop_reason, Some(reason));
        assert_eq!(stopped.conversation, agent.conversation);
        let mut unretired = sandbox.clone();
        unretired.status = SandboxStatus::Paused;
        assert!(!retiring_sandbox_process_is_absent(&agent, &unretired));
    }
}

#[test]
fn retired_runtime_close_accepts_the_parked_fence_after_generation_three() {
    let (mut agent, _, mut sandbox) = fixture();
    sandbox.lifecycle.runtime_generation_high_water = 3;
    agent.conversation.runtime_generation = Some(4);
    assert!(retiring_sandbox_process_is_absent(&agent, &sandbox));
    agent.conversation.runtime_generation = Some(5);
    assert!(!retiring_sandbox_process_is_absent(&agent, &sandbox));
    agent.conversation.runtime_generation = Some(1);
    sandbox.lifecycle.runtime_generation_high_water = 0;
    assert!(!retiring_sandbox_process_is_absent(&agent, &sandbox));
    sandbox.lifecycle.runtime_generation_high_water = u64::MAX;
    assert!(!retiring_sandbox_process_is_absent(&agent, &sandbox));
}
