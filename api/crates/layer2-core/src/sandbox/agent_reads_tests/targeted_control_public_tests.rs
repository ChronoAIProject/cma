use super::*;
use crate::sandbox::financial_admission::{
    test_support::{restricted, ScriptedStanding},
    FinancialAdmissionError, SpendingAction,
};

#[tokio::test]
async fn public_control_capability_refusal_is_distinct_and_replay_precedes_it() {
    let (store, service, _, mut request) = fixture().await;
    let accepted = service
        .admit_response_control(
            &context("owner"),
            "selected-credential",
            CommandSubmissionSource::Api,
            request.clone(),
        )
        .await
        .unwrap();
    let mut agent = store.get_agent(&request.agent_id).await.unwrap().unwrap();
    let previous = agent.revision;
    agent.capabilities = RuntimeCapabilities::new([RuntimeCapability::Conversation]);
    agent.revision += 1;
    store.save_agent(previous, agent.clone()).await.unwrap();
    assert_eq!(
        service
            .admit_response_control(
                &context("owner"),
                "selected-credential",
                CommandSubmissionSource::Api,
                request.clone()
            )
            .await
            .unwrap(),
        accepted
    );
    request.idempotency_key = "new-unsupported".into();
    request.expected_agent_revision = agent.revision;
    assert!(matches!(
        service
            .admit_response_control(
                &context("owner"),
                "selected-credential",
                CommandSubmissionSource::Api,
                request.clone()
            )
            .await,
        Err(TargetedControlError::CapabilityUnsupported)
    ));
    request.target.turn_sequence += 1;
    assert!(matches!(
        service
            .admit_response_control(
                &context("owner"),
                "selected-credential",
                CommandSubmissionSource::Api,
                request
            )
            .await,
        Err(TargetedControlError::Admission(
            CommandAdmissionError::Ledger(CommandLedgerError::NotAdmissible)
        ))
    ));
}

#[tokio::test]
async fn public_paid_control_requires_current_owner_standing_before_reservation() {
    let (_store, service, _, mut request) = fixture().await;
    request.command = AgentCommand::Steer {
        input: AgentInput::text("synthetic steer"),
    };
    request.idempotency_key = "synthetic-standing-control".into();
    let refusal = restricted();
    let standing = Arc::new(ScriptedStanding::new([Err(refusal.clone()), Ok(())]));
    let service = service.with_financial_admission(Some(standing.clone()));
    let owner = context("owner");
    let source = CommandSubmissionSource::Api;
    assert!(matches!(
        service.admit_response_control(&owner, "selected-credential", source, request.clone()).await,
        Err(TargetedControlError::Admission(CommandAdmissionError::Input(
            crate::sandbox::AgentOperationError::Financial(error)
        ))) if error == refusal
    ));
    assert!(service
        .lookup_targeted_control(&owner, "selected-credential", source, request.clone())
        .await
        .unwrap()
        .is_none());
    let accepted = service
        .admit_response_control(&owner, "selected-credential", source, request.clone())
        .await
        .unwrap();
    let replay = service
        .admit_response_control(&owner, "selected-credential", source, request)
        .await
        .unwrap();
    assert_eq!(replay, accepted);
    standing.assert_calls(&[
        (SubjectId::new("owner"), SpendingAction::ContinueCompute),
        (SubjectId::new("owner"), SpendingAction::ContinueCompute),
    ]);
}

#[tokio::test]
async fn targeted_allow_requires_standing_while_deny_and_cancel_do_not() {
    for command in [
        AgentCommand::AnswerApproval {
            approval_id: "synthetic-approval".into(),
            decision: AgentApprovalDecision::Allow,
        },
        AgentCommand::AnswerApproval {
            approval_id: "synthetic-approval".into(),
            decision: AgentApprovalDecision::Deny,
        },
        AgentCommand::Interrupt,
    ] {
        let (store, service, _, mut request) = fixture().await;
        let approval = matches!(&command, AgentCommand::AnswerApproval { .. });
        let paid = matches!(
            &command,
            AgentCommand::AnswerApproval {
                decision: AgentApprovalDecision::Allow,
                ..
            }
        );
        if approval {
            let row = store
                .append_agent_log(
                    &request.agent_id,
                    NOW.into(),
                    AgentLogKind::ApprovalRequested {
                        approval_id: "synthetic-approval".into(),
                        action: None,
                        detail: None,
                        runtime_locator: None,
                    },
                )
                .await
                .unwrap();
            let mut agent = store.get_agent(&request.agent_id).await.unwrap().unwrap();
            let previous = agent.revision;
            agent.conversation.last_seq = row.seq;
            agent.revision += 1;
            store.save_agent(previous, agent.clone()).await.unwrap();
            request.expected_agent_revision = agent.revision;
        }
        request.command = command;
        let failures = [restricted(), FinancialAdmissionError::Unavailable];
        let decisions = if paid {
            failures.iter().cloned().map(Err).chain([Ok(())]).collect()
        } else {
            Vec::new()
        };
        let standing = Arc::new(ScriptedStanding::new(decisions));
        let service = service.with_financial_admission(Some(standing.clone()));
        let owner = context("owner");
        let source = CommandSubmissionSource::Api;
        let admit = || {
            service.admit_targeted_control(&owner, "selected-credential", source, request.clone())
        };
        if paid {
            for failure in failures {
                assert!(matches!(
                    admit().await,
                    Err(CommandAdmissionError::Input(
                        crate::sandbox::AgentOperationError::Financial(error)
                    )) if error == failure
                ));
                assert!(service
                    .lookup_targeted_control(&owner, "selected-credential", source, request.clone())
                    .await
                    .unwrap()
                    .is_none());
            }
            let accepted = admit().await.unwrap();
            assert_eq!(admit().await.unwrap(), accepted);
            let expected = (SubjectId::new("owner"), SpendingAction::ContinueCompute);
            standing.assert_calls(&[expected.clone(), expected.clone(), expected]);
        } else {
            admit().await.unwrap();
            standing.assert_calls(&[]);
        }
    }
}

#[tokio::test]
async fn interrupting_message_requires_standing_before_the_cancel_is_reserved() {
    let (_store, service, _, request) = fixture().await;
    let refusals = [restricted(), FinancialAdmissionError::Unavailable];
    let standing = Arc::new(ScriptedStanding::new(
        refusals.iter().cloned().map(Err).chain([Ok(())]),
    ));
    let service = service.with_financial_admission(Some(standing.clone()));
    let owner = context("owner");
    let source = CommandSubmissionSource::Api;
    let pair = InterruptingMessageSubmission {
        agent_id: request.agent_id.clone(),
        target: request.target.clone(),
        expected_agent_revision: request.expected_agent_revision,
        text: "synthetic input".into(),
        idempotency_key: request.idempotency_key.clone(),
    };
    for refusal in refusals {
        let result = service
            .interrupt_with_message(&owner, "selected-credential", source, pair.clone())
            .await;
        assert!(matches!(
            result,
            Err(TargetedControlError::Admission(CommandAdmissionError::Input(
                crate::sandbox::AgentOperationError::Financial(error)
            ))) if error == refusal
        ));
        assert!(service
            .lookup_targeted_control(&owner, "selected-credential", source, request.clone())
            .await
            .unwrap()
            .is_none());
    }
    let accepted = service
        .interrupt_with_message(&owner, "selected-credential", source, pair.clone())
        .await
        .unwrap();
    let replay = service
        .interrupt_with_message(&owner, "selected-credential", source, pair)
        .await
        .unwrap();
    assert_eq!(accepted, replay);
    standing.assert_calls(&[
        (SubjectId::new("owner"), SpendingAction::ContinueCompute),
        (SubjectId::new("owner"), SpendingAction::ContinueCompute),
        (SubjectId::new("owner"), SpendingAction::ContinueCompute),
    ]);
}

#[tokio::test]
async fn control_observation_is_safe_current_history_and_not_operation_authority() {
    let (store, service, authority, request) = fixture().await;
    share(&store, None).await;
    let observed = service
        .observe_response_controls(
            &context("reader"),
            Some("selected-credential"),
            &request.agent_id,
            &request.target.response_id,
        )
        .await
        .unwrap();
    assert_eq!(observed.target.as_ref(), Some(&request.target));
    assert!(observed.target_active && observed.runtime_support.cancel);
    assert!(service
        .admit_response_control(
            &context("reader"),
            "selected-credential",
            CommandSubmissionSource::Api,
            request.clone()
        )
        .await
        .is_err());
    // This fixture authority grants its configured role to every queried
    // subject. Revoke that membership before asserting a nonmember read fails.
    *authority.membership.lock().unwrap() = Err(MembershipError::NotMember);
    for (caller, agent) in [
        (context("unrelated"), request.agent_id.clone()),
        (context("owner"), AgentId("wrong-agent".into())),
    ] {
        assert!(service
            .observe_response_controls(
                &caller,
                Some("selected-credential"),
                &agent,
                &request.target.response_id
            )
            .await
            .is_err());
    }
    let mut agent = store.get_agent(&request.agent_id).await.unwrap().unwrap();
    let previous = agent.revision;
    agent.created_at = "2099-09-05T00:00:00Z".into();
    agent.revision += 1;
    store.save_agent(previous, agent).await.unwrap();
    assert!(matches!(
        service
            .observe_response_controls(
                &context("owner"),
                Some("selected-credential"),
                &request.agent_id,
                &request.target.response_id
            )
            .await,
        Err(CommandAdmissionError::Ledger(CommandLedgerError::NotFound))
    ));
}
