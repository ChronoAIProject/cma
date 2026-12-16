use super::*;

#[tokio::test]
async fn direct_admission_changes_only_the_default_for_a_cold_interactive_message() {
    let (store, _, authority, agent) = setup(Authority::new()).await;
    let parent = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
    let caller = context("owner");
    let message = submission("cold-direct").command;
    let mut direct = DirectPersonalCommandRequest {
        caller: caller.caller,
        actor: caller.actor,
        source_kind: AgentSourceKind::Api,
        agent_id: agent.id.clone(),
        command_id: crate::ids::AgentCommandId::generate(),
        response_id: Some(crate::ids::AgentResponseId::generate()),
        request_fingerprint: message.fingerprint().unwrap(),
        command: message,
        authorization: authority.answer.lock().unwrap().clone().unwrap(),
        key_sha256: command_key_digest("cold-direct").unwrap(),
        admitted_at: "2026-01-01T00:00:00Z".into(),
        queue_deadline: "2026-01-01T00:05:00Z".into(),
        queue_capacity: MAX_COMMAND_QUEUE_CAPACITY,
        authority_deadline: None,
        claim: crate::OperationClaim::new(
            agent.owner.clone(),
            "message",
            "cold-direct",
            [1; 32],
            SystemTime::now(),
            Duration::from_secs(60),
        ),
        outcome: Vec::new(),
        confirm_authority: Mutex::new(None),
        authority_is_current: Box::new(|| true),
    };
    let deadline = |request: &DirectPersonalCommandRequest, status| {
        let mut sandbox = parent.clone();
        sandbox.status = status;
        request
            .build_reservation(&agent, &sandbox)
            .unwrap()
            .queue_deadline
    };
    for status in [
        SandboxStatus::Active,
        SandboxStatus::Pausing,
        SandboxStatus::Rotating,
    ] {
        assert_eq!(deadline(&direct, status), direct.queue_deadline);
    }
    for status in [SandboxStatus::Paused, SandboxStatus::Reviving] {
        assert_eq!(deadline(&direct, status), "2026-01-01T00:09:00Z");
    }
    direct.queue_deadline = "2026-01-01T00:00:15Z".into();
    assert_eq!(
        deadline(&direct, SandboxStatus::Paused),
        direct.queue_deadline
    );
    direct.queue_deadline = "2026-01-01T00:05:00Z".into();
    direct.command = AgentCommand::Interrupt;
    direct.request_fingerprint = direct.command.fingerprint().unwrap();
    direct.response_id = None;
    assert_eq!(
        deadline(&direct, SandboxStatus::Paused),
        direct.queue_deadline
    );
}

#[tokio::test]
async fn ordinary_api_and_user_interface_messages_keep_the_five_minute_queue_default() {
    for source in [
        CommandSubmissionSource::Api,
        CommandSubmissionSource::UserInterface,
    ] {
        let (store, service, _, _) = setup(Authority::new()).await;
        let admitted = service
            .admit(
                &context("owner"),
                "selected-credential",
                source,
                submission("default-queue"),
            )
            .await
            .unwrap();
        let command = store
            .get_command(&admitted.receipt.command_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            crate::seconds_from_rfc3339(&command.queue_deadline).unwrap()
                - crate::seconds_from_rfc3339(&command.receipt.admitted_at).unwrap(),
            300
        );
        assert!(command.work.dispatch.is_none());
    }
}
