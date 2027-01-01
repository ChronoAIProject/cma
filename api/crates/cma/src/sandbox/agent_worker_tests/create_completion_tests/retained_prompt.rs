use super::*;

pub(in crate::sandbox::agent_worker_tests) async fn admit_prompt_free_trigger(
    h: &Harness<crate::store::MongoSandboxStore>,
) -> (Agent, AgentAdmission) {
    use layer2_core::profiles::content_digest;

    let workspace = &h.workspace;
    let mut profile = agent_profile(Vec::new());
    profile.digest = content_digest(&profile.content).unwrap();
    let origin = AgentOrigin::Trigger {
        trigger_id: "trg_late_prompt_fixture".into(),
        launch_id: "lch_late_prompt_fixture".into(),
    };
    let original_admission = AgentAdmission {
        binding: None,
        created_by: None,
        owner: workspace.owner.clone(),
        workspace_id: workspace.id.clone(),
        agent_id: AgentId::generate(),
        worktree_id: WorktreeId::generate(),
        profile,
        capabilities: RuntimeCapabilities::new([
            RuntimeCapability::Conversation,
            RuntimeCapability::Interrupt,
            RuntimeCapability::Usage,
        ]),
        title: None,
        first_message: None,
        creation_key: format!("trigger-profile:{}", content_digest(&origin).unwrap()),
        origin,
        event_at: rfc3339_at(SystemTime::now()),
    };
    let agent = h
        .store
        .admit_agent(original_admission.clone())
        .await
        .unwrap()
        .creation()
        .agent
        .clone();
    (agent, original_admission)
}

pub(in crate::sandbox::agent_worker_tests) async fn admit_trigger_first_prompt(
    h: &Harness<crate::store::MongoSandboxStore>,
    original_admission: AgentAdmission,
    agent: &Agent,
    launch: layer2_core::trigger_domain::Launch,
    prompt: &str,
) -> AgentAdmissionResult {
    use layer2_core::profiles::content_digest;
    use layer2_core::resource_access::ResourceActor;

    let mut admission = original_admission;
    admission.origin = AgentOrigin::Trigger {
        trigger_id: launch.trigger_id.to_string(),
        launch_id: launch.id.to_string(),
    };
    admission.creation_key = format!("trigger:{}", content_digest(&admission.origin).unwrap());
    admission.created_by = Some(ResourceActor::Trigger {
        subject: agent.owner.clone(),
        launch_id: launch.id,
    });
    admission.event_at = rfc3339_at(SystemTime::now());
    admission.first_message = Some(
        FirstMessageRecord::new(&admission.creation_key, prompt, &admission.event_at).unwrap(),
    );
    h.store
        .admit_agent_reusing_profile(admission)
        .await
        .unwrap()
}

pub(in crate::sandbox::agent_worker_tests) async fn first_prompt_during_ready_reattachment() {
    use cma_core_store::agent_command_store::AgentCommandStore;
    use layer2_core::agent_ownership::AgentPlacementTarget;
    use layer2_core::sandbox::agent_io::AgentResponseStatus;
    use layer2_core::{Authorization, Caller, Capability};
    use mongodb::bson::{doc, Document};

    use super::super::connection_recovery_cases::RetainedConnectionFixture;
    use super::super::ledger_hold_tests::{scoped_receiver, ReceiverEffect};

    const PROMPT: &str = "Inspect the retained workspace";
    const TITLE: &str = "Owner title during reattachment";
    let (scope, receiver) = scoped_receiver().await;
    let fixture = RetainedConnectionFixture::from_scope(scope);
    let h = &fixture.scope.harness;
    h.backend.record_receiver_observations();
    let (agent, admission) = admit_prompt_free_trigger(h).await;
    let candidate = fixture.scope.candidate(&agent.id).await;
    assert_eq!(
        fixture.scope.run(&candidate).await,
        crate::sandbox::agent_worker::ScheduleOutcome::Completed
    );
    let ready = h.stored(&agent.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    let target = Harness::target(&ready);
    assert_eq!(receiver.count(ReceiverEffect::Open), 1);
    assert_eq!(receiver.count(ReceiverEffect::Attach), 0);
    assert!(h.registry.resolve(&target).is_none());

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
    let launch = super::super::startup_cases::retained_launch_for_first_prompt(
        client,
        fixture.scope.database.name(),
        h,
        &agent,
        PROMPT,
    )
    .await;
    let commands = fixture
        .scope
        .database
        .collection::<Document>("agent_commands");
    let filter = doc! {"agent_id": agent.id.as_str()};
    assert!(commands.find_one(filter.clone()).await.unwrap().is_none());

    let (entered, release) = receiver.pause_attach();
    let receipt = tokio::time::timeout(Duration::from_secs(10), async {
        let recovering = fixture.reconcile();
        tokio::pin!(recovering);
        tokio::select! {
            _ = entered.notified() => {},
            outcome = &mut recovering => panic!("recovery finished before Attach: {outcome:?}"),
        }
        let reused = admit_trigger_first_prompt(h, admission, &ready, launch, PROMPT).await;
        assert!(matches!(&reused, AgentAdmissionResult::Existing(_)));
        assert_eq!(reused.creation().agent.id, ready.id);
        assert_eq!(reused.creation().worktree.id, ready.worktree_id);
        let authority = fixture
            .scope
            .coordinator
            .acquire_target(&AgentPlacementTarget {
                agent_id: ready.id.clone(),
                sandbox_id: ready.sandbox_id.clone(),
            })
            .await
            .unwrap()
            .unwrap();
        let operations = AgentOperationService::new(h.store.clone(), h.registry.clone());
        let caller = Caller::new(
            ready.owner.clone(),
            Authorization::new([Capability::UseOwnSandboxes]),
        );
        let updated = authority
            .run(operations.update_preferences(
                &caller,
                &ready.id,
                layer2_core::sandbox::AgentPreferencesUpdate::Title {
                    expected_revision: reused.creation().agent.conversation.preferences.revision,
                    title: TITLE.into(),
                },
            ))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(Harness::target(&updated), target);
        assert_eq!(
            updated.conversation.preferences.title.as_deref(),
            Some(TITLE)
        );
        assert_eq!(h.stored(&agent.id).await, updated);
        assert!(h.registry.resolve(&target).is_none());
        let command = commands.find_one(filter.clone()).await.unwrap().unwrap();
        let id = layer2_core::ids::AgentCommandId(command.get_str("_id").unwrap().into());
        let queued = h.store.get_command(&id).await.unwrap().unwrap();
        assert_eq!(queued.status, AgentResponseStatus::Queued);
        assert!(queued.work.dispatch.is_none());
        assert!(h.backend.prompt_acceptances().is_empty());
        release.notify_one();
        assert_eq!(recovering.await.unwrap(), 1);
        queued.receipt
    })
    .await
    .expect("bounded admission during retained Attach");

    let authority = fixture
        .scope
        .coordinator
        .acquire_target(&AgentPlacementTarget {
            agent_id: ready.id.clone(),
            sandbox_id: ready.sandbox_id.clone(),
        })
        .await
        .unwrap()
        .unwrap();
    assert!(h.registry.target_is_attached(&target));
    for holder in ["reattached-first-command", "reattached-replacement-command"] {
        let worker =
            super::super::sdk_conformance_tests::command_worker_for_startup(h, holder).await;
        authority
            .run(worker.run_scheduled(&receipt.envelope.command_id))
            .await
            .unwrap()
            .unwrap();
    }
    let command = h
        .store
        .get_command(&receipt.envelope.command_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(command.receipt, receipt);
    let turn = command.work.dispatch.unwrap();
    let prompts = h.backend.prompt_acceptances();
    let [prompt] = prompts.as_slice() else {
        panic!("expected one native prompt, observed {}", prompts.len());
    };
    assert_eq!(prompt.slot, AgentSlot::new(ready.id.as_str()));
    assert_eq!(
        prompt.prompt_id,
        layer3_adapter::PromptIdentity::new(
            &target.conversation_id,
            target.runtime_generation,
            turn.turn_sequence,
        )
    );
    assert!(matches!(prompt.content.as_slice(),
        [layer3_adapter::ContentBlock::Text(text)] if text.text == PROMPT));
    let current = h.stored(&agent.id).await;
    assert_eq!(Harness::target(&current), target);
    assert_eq!(
        current.conversation.preferences.title.as_deref(),
        Some(TITLE)
    );
    assert_eq!(current.title, ready.title);
    let runtime = h.backend.snapshot(&h.runtime).await.unwrap();
    assert_eq!(runtime.agents.len(), 1);
    assert_eq!(runtime.worktrees.len(), 1);
    assert_eq!(runtime.homes.len(), 1);
    assert_eq!(receiver.count(ReceiverEffect::Open), 1);
    assert_eq!(receiver.count(ReceiverEffect::Attach), 1);
    assert_eq!(commands.count_documents(filter).await.unwrap(), 1);
    let logs = h.store.agent_log(&agent.id, 0, 100).await.unwrap();
    assert_eq!(
        logs.iter()
            .filter(|entry| matches!(
                &entry.kind,
                AgentLogKind::TitleSet { title, source }
                    if title == TITLE && source == "owner_override"
            ))
            .count(),
        1
    );
    let messages: Vec<_> = logs
        .iter()
        .filter_map(|entry| match &entry.kind {
            AgentLogKind::OwnerMessage { content } => Some(content.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(messages, [PROMPT]);
    fixture.scope.database.drop().await.unwrap();
}
