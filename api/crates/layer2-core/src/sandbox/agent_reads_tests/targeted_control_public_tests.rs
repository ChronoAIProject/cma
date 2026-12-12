use super::*;

#[tokio::test]
async fn interruption_recovers_the_exact_pair_or_proves_refusal_after_authorization_races() {
    for accepted in [false, true] {
        for advance_at in [1, 2] {
            let (store, service, authority, target) = Box::pin(fixture()).await;
            let submission = InterruptingMessageSubmission {
                agent_id: target.agent_id.clone(),
                target: target.target,
                expected_agent_revision: target.expected_agent_revision,
                text: "Replacement".into(),
                idempotency_key: "paired-interruption".into(),
            };
            let caller = context("owner");
            let submit = |service: Arc<AgentCommandService>| {
                let submission = submission.clone();
                let caller = &caller;
                Box::pin(async move {
                    service
                        .interrupt_with_message(
                            caller,
                            "selected-credential",
                            CommandSubmissionSource::Api,
                            submission,
                        )
                        .await
                })
            };
            let original = if accepted {
                Some(submit(service).await.unwrap())
            } else {
                None
            };
            let access = Arc::new(ResourceAccessService::new(store.clone(), authority));
            let entered = Arc::new(Notify::new());
            let release = Arc::new(Notify::new());
            let gated = Arc::new(Authority {
                gate: Some((entered.clone(), release.clone())),
                ..Authority::new()
            });
            let mut pending = submit(AgentCommandService::new(store.clone(), access, gated));
            let mut calls = 0;
            let result = loop {
                tokio::select! {
                    result = &mut pending => break result,
                    _ = entered.notified() => {
                        calls += 1;
                        assert!(calls <= 4);
                        if calls == advance_at {
                            let mut agent = store.get_agent(&target.agent_id).await.unwrap().unwrap();
                            let previous = agent.revision;
                            agent.revision += 1;
                            store.save_agent(previous, agent).await.unwrap();
                        }
                        release.notify_one();
                    }
                }
            };
            assert!(calls >= advance_at);
            if let Some(original) = original {
                assert_eq!(result.unwrap(), original);
            } else {
                assert!(
                    matches!(result, Err(TargetedControlError::NotAdmitted)),
                    "{result:?}"
                );
            }
            assert_eq!(
                store
                    .command_work_page(&PageRequest::default())
                    .await
                    .unwrap()
                    .items
                    .len(),
                if accepted { 3 } else { 1 }
            );
        }
    }
}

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
