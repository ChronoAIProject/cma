use layer2_core::sandbox::agent_io::AgentCommandPolicy as _;
use super::*;

fn set_ready_conversation(agent: &mut Agent) {
    agent.status = AgentStatus::Ready;
    agent.ready_at = Some(NOW.into());
    agent.conversation.conversation_id = Some("retained-conversation".into());
    agent.conversation.runtime_generation = Some(3);
}

#[tokio::test]
async fn followups_wait_for_the_active_turn_and_keep_admission_order() {
    let (store, service, _, mut agent) = setup(Authority::new()).await;
    let revision = agent.revision;
    set_ready_conversation(&mut agent);
    agent.status = AgentStatus::Working;
    agent.conversation.active_turn = Some(1);
    agent.revision += 1;
    store.save_agent(revision, agent.clone()).await.unwrap();
    let mut admitted = Vec::new();
    for key in ["first", "second", "third"] {
        let receipt = service
            .admit(
                &context("owner"),
                "selected-credential",
                CommandSubmissionSource::Api,
                submission(key),
            )
            .await
            .unwrap()
            .receipt;
        admitted.push(
            store
                .get_command(&receipt.command_id)
                .await
                .unwrap()
                .unwrap(),
        );
    }
    let start = layer2_core::seconds_from_rfc3339(&admitted[0].receipt.admitted_at).unwrap();
    let at =
        |elapsed| layer2_core::rfc3339_at(SystemTime::UNIX_EPOCH + Duration::from_secs(start + elapsed));
    let claim = |elapsed, holder: &str| CommandClaimRequest {
        agent_id: agent.id.clone(),
        holder: holder.into(),
        now: at(elapsed),
        expires_at: at(elapsed + 30),
    };
    assert!(!admitted[0].queue_expired(&at(300)));
    assert!(store
        .claim_next_command(claim(300, "original"))
        .await
        .unwrap()
        .is_none());
    assert!(!admitted[0].queue_expired(&at(1799)));
    assert!(admitted[0].queue_expired(&at(1800)));
    let mut completed = agent.clone();
    completed.status = AgentStatus::Ready;
    completed.conversation.active_turn = None;
    completed.revision += 1;
    store.save_agent(agent.revision, completed).await.unwrap();
    for command in admitted {
        let claimed = store
            .claim_next_command(claim(780, "successor"))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(claimed.receipt, command.receipt);
        assert_eq!(claimed.queue_deadline, command.queue_deadline);
        assert!(!claimed.queue_expired(&at(780)));
        store
            .reject_command(
                &claimed.work.lease.unwrap().claim,
                CommandFailureCode::AuthorityRevoked,
                at(780),
            )
            .await
            .unwrap();
    }
    assert!(store
        .claim_next_command(claim(780, "successor"))
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn direct_and_authorized_admission_use_the_same_active_turn_deadline() {
    let (store, service, authority, agent) = setup(Authority::new()).await;
    let parent = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
    let caller = context("owner");
    let message = submission("cold-direct").command;
    let mut direct = DirectPersonalCommandRequest {
        caller: caller.caller,
        actor: caller.actor,
        source_kind: AgentSourceKind::Api,
        agent_id: agent.id.clone(),
        command_id: layer2_core::ids::AgentCommandId::generate(),
        response_id: Some(layer2_core::ids::AgentResponseId::generate()),
        request_fingerprint: message.fingerprint().unwrap(),
        command: message,
        authorization: authority.answer.lock().unwrap().clone().unwrap(),
        key_sha256: command_key_digest("cold-direct").unwrap(),
        admitted_at: "2026-01-01T00:00:00Z".into(),
        queue_deadline: "2026-01-01T00:05:00Z".into(),
        queue_capacity: MAX_COMMAND_QUEUE_CAPACITY,
        authority_deadline: None,
        claim: layer2_core::OperationClaim::new(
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
    let mut working = agent.clone();
    set_ready_conversation(&mut working);
    working.status = AgentStatus::Working;
    let active_deadline = |request: &DirectPersonalCommandRequest, agent: &Agent| {
        request
            .build_reservation(agent, &parent)
            .unwrap()
            .queue_deadline
    };
    assert_eq!(active_deadline(&direct, &working), direct.queue_deadline);
    working.conversation.active_turn = Some(1);
    let direct_default = active_deadline(&direct, &working);
    assert_eq!(direct_default, "2026-01-01T00:30:00Z");
    working.revision += 1;
    store
        .save_agent(agent.revision, working.clone())
        .await
        .unwrap();
    let authorized = service
        .admit(
            &context("owner"),
            "selected-credential",
            CommandSubmissionSource::Api,
            submission("working-authorized"),
        )
        .await
        .unwrap();
    assert_eq!(
        layer2_core::seconds_from_rfc3339(&direct_default).unwrap()
            - layer2_core::seconds_from_rfc3339(&direct.admitted_at).unwrap(),
        layer2_core::seconds_from_rfc3339(&authorized.queue_deadline).unwrap()
            - layer2_core::seconds_from_rfc3339(&authorized.receipt.admitted_at).unwrap()
    );
    direct.authorization.authority_id = format!("agent-startup:{}", "a".repeat(64));
    assert_eq!(active_deadline(&direct, &working), direct.queue_deadline);
    direct.authorization = authority.answer.lock().unwrap().clone().unwrap();
    direct.queue_deadline = "2026-01-01T00:00:15Z".into();
    assert_eq!(
        deadline(&direct, SandboxStatus::Paused),
        direct.queue_deadline
    );
    assert_eq!(active_deadline(&direct, &working), direct.queue_deadline);
    direct.queue_deadline = "2026-01-01T00:05:00Z".into();
    direct.command = AgentCommand::Interrupt;
    direct.request_fingerprint = direct.command.fingerprint().unwrap();
    direct.response_id = None;
    assert_eq!(
        deadline(&direct, SandboxStatus::Paused),
        direct.queue_deadline
    );
    assert_eq!(active_deadline(&direct, &working), direct.queue_deadline);
}

#[tokio::test]
async fn ordinary_api_and_user_interface_messages_keep_the_five_minute_queue_default() {
    for source in [
        CommandSubmissionSource::Api,
        CommandSubmissionSource::UserInterface,
    ] {
        let (store, service, _, mut agent) = setup(Authority::new()).await;
        let revision = agent.revision;
        set_ready_conversation(&mut agent);
        agent.revision += 1;
        store.save_agent(revision, agent).await.unwrap();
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
        let start = layer2_core::seconds_from_rfc3339(&command.receipt.admitted_at).unwrap();
        let at = |elapsed| {
            layer2_core::rfc3339_at(SystemTime::UNIX_EPOCH + Duration::from_secs(start + elapsed))
        };
        assert!(!command.queue_expired(&at(299)));
        assert!(command.queue_expired(&at(300)));
        assert!(command.work.dispatch.is_none());
    }
}
