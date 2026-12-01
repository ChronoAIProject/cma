use super::super::agent_work_identity::{first_message_matches, validate_agent_delta};
use super::super::agent_work_transition_validation::PublicationKind;
use super::*;
use crate::sandbox::event::AgentPreparationStage;

#[test]
fn failed_open_requires_exact_atomic_settlement_of_the_undispatched_message() {
    let (mut current, worktree) = claimed_operation(
        MajorOpKind::StartAgent,
        AgentStatus::Starting,
        WorktreeStatus::Creating,
    );
    let lease = current.operation_lease().unwrap();
    current.work.cleanup_debt.push(AgentCleanupDebt::open(
        lease
            .effect_keys(current.id.as_str())
            .supervisor_operation_key("open_agent_complete")
            .to_string(),
        "a".repeat(64),
    ));
    current.conversation.first_message =
        Some(FirstMessageRecord::new("first", "Wait for input", NOW).unwrap());
    let mut next = current.clone();
    next.conversation
        .first_message
        .as_mut()
        .unwrap()
        .fail_startup(AT.into())
        .unwrap();
    next.work.settle(AT.into());
    let failure = typed("agent_runtime_unsupported");
    next.fail(failure.clone(), AT.into()).unwrap();
    let mut failed_worktree = worktree.clone();
    failed_worktree.transition(WorktreeStatus::Failed).unwrap();
    let failed = publication(
        &current,
        next,
        vec![AgentLogKind::InitialPreparationFailed {
            stage: AgentPreparationStage::OpenConversation,
            failure,
        }],
        Some(SandboxEventKind::AgentStatusChanged {
            agent_id: current.id.clone(),
            from: AgentStatus::Starting,
            to: AgentStatus::Failed,
        }),
        Some(versioned(&worktree, failed_worktree)),
    );
    assert_eq!(failed.agent.work.cleanup_debt, current.work.cleanup_debt);
    assert_eq!(
        validate_agent_delta(
            &current,
            &failed.agent,
            &failed,
            PublicationKind::StartupFailure
        ),
        Ok(())
    );
    for variant in ["queued", "removed", "timestamp", "turn", "input"] {
        let mut invalid = failed.clone();
        let first = &mut invalid.agent.conversation.first_message;
        match variant {
            "queued" => *first = current.conversation.first_message.clone(),
            "removed" => *first = None,
            "timestamp" => first.as_mut().unwrap().failed_at = Some(RETRY_AT.into()),
            "turn" => first.as_mut().unwrap().turn_sequence = Some(1),
            "input" => first.as_mut().unwrap().text = "Changed input".into(),
            _ => unreachable!(),
        }
        assert_eq!(
            validate_agent_delta(
                &current,
                &invalid.agent,
                &invalid,
                PublicationKind::StartupFailure
            ),
            Err(SandboxStoreError::Conflict),
            "{variant}",
        );
    }
    let mut without_open_evidence = current.clone();
    without_open_evidence.work.cleanup_debt.clear();
    assert_eq!(
        first_message_matches(
            &without_open_evidence,
            &failed.agent,
            &failed,
            PublicationKind::StartupFailure
        ),
        Ok(false)
    );
}

#[test]
fn startup_failure_cannot_relabel_an_attempted_first_message_as_undispatched() {
    let mut first = FirstMessageRecord::new("first", "Wait for input", NOW).unwrap();
    first.fence_dispatch(7, 2, AT.into()).unwrap();
    let original = first.clone();
    assert!(first.fail_startup(RETRY_AT.into()).is_err());
    assert_eq!(first, original);
    first.retry_after_pre_write_failure().unwrap();
    let original = first.clone();
    assert!(first.fail_startup(RETRY_AT.into()).is_err());
    assert_eq!(first, original);
}

#[test]
fn startup_failure_preserves_an_already_settled_creation_command() {
    let mut first = FirstMessageRecord::new("first", "Wait for input", NOW).unwrap();
    first.state = crate::sandbox::FirstMessageDelivery::Failed;
    first.failed_at = Some(AT.into());
    first.failure = Some(
        crate::sandbox::FirstMessageFailure::new(
            "trigger_command_refused_before_dispatch",
            "the accepted creation command ended before dispatch",
            false,
            AT,
        )
        .unwrap(),
    );
    first.validate().unwrap();
    let settled = first.clone();
    first.fail_startup(RETRY_AT.into()).unwrap();
    assert_eq!(first, settled);
}
