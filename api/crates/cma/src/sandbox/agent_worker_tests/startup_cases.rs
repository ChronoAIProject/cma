use super::*;

pub(super) async fn retained_launch_for_first_prompt(
    client: mongodb::Client,
    database: &str,
    harness: &Harness<crate::store::MongoSandboxStore>,
    agent: &Agent,
    prompt: &str,
) -> layer2_core::trigger_domain::Launch {
    use layer2_core::profiles::content_digest;
    use layer2_core::trigger_domain::{
        AgentReusePolicy, ButtonLabel, Launch, LaunchAdmission, LaunchAuthorityClass,
        LaunchConfirmation, LaunchConsentSurface, LaunchEventKind, LaunchResolution, LaunchSeed,
        LaunchState, LaunchStore, LaunchTrustManifest, Presentation, RequirementsSnapshot,
        ResolvedResource, ReusePolicy, ReviewRequirements, SandboxReusePolicy, Theme, Trigger,
        TriggerConsent, TriggerContent, TriggerId, TriggerStore, WorkspaceReusePolicy,
    };

    let config = crate::config::configured_fixture(&[]).unwrap();
    let stores = crate::store::MongoStores::open(
        client,
        database,
        &config.deployment_id,
        &config.auth_encryption_key,
        config.activity_retention,
        Arc::new(crate::store::RetiredCheckpointStorage),
        (&config.runtime.sandbox_image, None),
    )
    .await
    .unwrap();
    let publisher = SubjectId::new("fixture-publisher");
    let at = layer2_core::now_rfc3339();
    let parent = harness
        .store
        .get_sandbox(&agent.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let target =
        publish_startup_profiles(&stores, &publisher, &parent, &harness.workspace, agent, &at)
            .await;
    let id = TriggerId::generate();
    let trigger = Trigger::new(
        id.clone(),
        publisher.clone(),
        TriggerContent {
            presentation: Presentation {
                title: "Startup replay fixture".into(),
                description: "Open a prepared workspace".into(),
                button_label: ButtonLabel::RunWithCma,
                theme: Theme::Auto,
                signup_hint: None,
            },
            target,
            reuse: ReusePolicy {
                sandbox: SandboxReusePolicy::ReuseExisting,
                workspace: WorkspaceReusePolicy::ReuseExisting,
                agent: AgentReusePolicy::ResumeExisting,
            },
            first_message: prompt.into(),
            quick_messages: Vec::new(),
            consent: TriggerConsent {
                always_review: false,
            },
        },
        at.clone(),
    )
    .unwrap();
    let triggers = &stores.trigger_definitions;
    triggers.create_trigger(trigger).await.unwrap();
    let trigger = triggers
        .publish_trigger(&id, &publisher, 1, at.clone())
        .await
        .unwrap();
    let requirements = RequirementsSnapshot {
        services: Vec::new(),
        checked_at: at.clone(),
    };
    let review = ReviewRequirements::build(&requirements, None, false, false).unwrap();
    // A retained Launch has no input-protocol sidecar and uses explicit profile reuse.
    let mut launch = Launch::new(LaunchSeed {
        trigger_id: trigger.trigger_id.clone(),
        revision_digest: trigger.revision.digest.clone(),
        public_id: trigger.public_id.clone(),
        owner: agent.owner.clone(),
        authority: LaunchAuthorityClass::SandboxCreator,
        placement_id: None,
        referrer_origin: None,
        requirements,
        review,
        trust: LaunchTrustManifest::none(),
        resolution: LaunchResolution {
            sandbox: ResolvedResource::Reused(agent.sandbox_id.clone()),
            workspace: ResolvedResource::Reused(agent.workspace_id.clone()),
            agent: ResolvedResource::Reused(agent.id.clone()),
            choice_required: false,
        },
        has_first_message: true,
        command_key_hash: content_digest(&"held-open-launch").unwrap(),
        command_fingerprint: content_digest(&agent.id).unwrap(),
        created_at: at.clone(),
    })
    .unwrap();
    launch
        .start_existing(LaunchConfirmation {
            surface: LaunchConsentSurface::Landing,
            trust_confirmed_digest: None,
            acknowledgements: Vec::new(),
            confirmed_at: at,
        })
        .unwrap();
    triggers
        .admit_launch(LaunchAdmission {
            launch,
            trigger,
            events: vec![
                LaunchEventKind::Created,
                LaunchEventKind::ConfirmationRecorded,
                LaunchEventKind::StateChanged {
                    from: LaunchState::Draft,
                    to: LaunchState::Resolving,
                },
            ],
        })
        .await
        .unwrap()
        .launch()
        .clone()
}

async fn publish_startup_profiles(
    stores: &crate::store::MongoStores,
    publisher: &SubjectId,
    parent: &Sandbox,
    workspace: &Workspace,
    agent: &Agent,
    at: &str,
) -> layer2_core::trigger_domain::TriggerTarget {
    use layer2_core::profiles::{
        AgentProfile, AgentProfileRef, AgentProfileStore, ProfileCapacityBounds, ProfileVisibility,
        SandboxProfile, SandboxProfileRef, SandboxProfileStore, WorkspaceProfile,
        WorkspaceProfileRef, WorkspaceProfileStore,
    };
    use layer2_core::trigger_domain::TriggerTarget;

    let profiles = &stores.sandbox_profiles;
    let agent_profile = AgentProfileRef::new(agent.profile.id.clone(), agent.profile.revision);
    let workspace_profile =
        WorkspaceProfileRef::new(workspace.profile.id.clone(), workspace.profile.revision);
    let sandbox_profile =
        SandboxProfileRef::new(parent.profile.id.clone(), parent.profile.revision);
    profiles
        .create_agent_profile(AgentProfile {
            internal: false,
            id: agent_profile.id.clone(),
            owner: publisher.clone(),
            name: "Startup fixture Agent".into(),
            description: String::new(),
            visibility: ProfileVisibility::Public,
            forked_from: None,
            uses_count: 0,
            draft: agent.profile.content.clone(),
            draft_version: 1,
            created_at: at.into(),
            updated_at: at.into(),
            retired_at: None,
        })
        .await
        .unwrap();
    let published_agent = profiles
        .publish_agent_profile(&agent_profile.id, 1, at.into())
        .await
        .unwrap();
    assert_eq!(AgentProfileSnapshot::from(&published_agent), agent.profile);

    let mut workspace_draft = workspace.profile.content.clone();
    workspace_draft.agent_profiles = vec![agent_profile.clone()];
    profiles
        .create_workspace_profile(WorkspaceProfile {
            internal: false,
            id: workspace_profile.id.clone(),
            owner: publisher.clone(),
            name: "Startup fixture Workspace".into(),
            description: String::new(),
            visibility: ProfileVisibility::Public,
            forked_from: None,
            uses_count: 0,
            draft: workspace_draft,
            draft_version: 1,
            created_at: at.into(),
            updated_at: at.into(),
            retired_at: None,
        })
        .await
        .unwrap();
    profiles
        .publish_workspace_profile(&workspace_profile.id, 1, at.into())
        .await
        .unwrap();

    let mut sandbox_draft = parent.profile.content.clone();
    sandbox_draft.workspace_profiles = vec![workspace_profile.clone()];
    profiles
        .create_sandbox_profile(SandboxProfile {
            internal: false,
            availability: Default::default(),
            id: sandbox_profile.id.clone(),
            owner: publisher.clone(),
            name: "Startup fixture Sandbox".into(),
            description: String::new(),
            visibility: ProfileVisibility::Public,
            forked_from: None,
            uses_count: 0,
            draft: sandbox_draft,
            draft_version: 1,
            created_at: at.into(),
            updated_at: at.into(),
            retired_at: None,
        })
        .await
        .unwrap();
    profiles
        .publish_sandbox_profile(
            &sandbox_profile.id,
            1,
            at.into(),
            ProfileCapacityBounds {
                min_cpu_millis: 100,
                max_cpu_millis: 8_000,
                min_memory_mib: 128,
                max_memory_mib: 16_384,
            },
            &[],
        )
        .await
        .unwrap();

    TriggerTarget {
        sandbox_profile,
        workspace_profile,
        agent_profile,
        inline: None,
    }
}

pub(super) async fn startup_is_isolated_receipted_published_and_records_runtime_updates() {
    use mongodb::bson::{doc, Document};

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    let fixture = super::first_message_contention_tests::scoped_startup::Fixture::new(
        mongodb::Client::with_uri_str(&uri).await.unwrap(),
    )
    .await;
    let harness = &fixture.harness;
    let first = harness.admit("first", Vec::new()).await;
    let second = harness.admit("second", Vec::new()).await;
    let first_lease = fixture.admitted_lease(&first.id).await;
    let second_lease = fixture.admitted_lease(&second.id).await;
    let first_key = first_lease
        .effect_keys(first.id.as_str())
        .supervisor_operation_key("open_agent_complete");
    let second_key = second_lease
        .effect_keys(second.id.as_str())
        .supervisor_operation_key("open_agent_complete");
    assert_ne!(first_key, second_key);
    for agent in [&first, &second] {
        assert!(matches!(
            fixture.run_startup(&agent.id).await,
            super::super::agent_worker::ScheduleOutcome::Completed
        ));
    }
    let first = harness.stored(&first.id).await;
    let second = harness.stored(&second.id).await;
    let first_worktree = harness
        .store
        .get_worktree(&first.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let second_worktree = harness
        .store
        .get_worktree(&second.worktree_id)
        .await
        .unwrap()
        .unwrap();

    assert_ne!(first.id, second.id);
    assert_ne!(first_worktree.name, second_worktree.name);
    assert_ne!(first_worktree.branch, second_worktree.branch);
    assert_ne!(first_worktree.path, second_worktree.path);
    assert_ne!(
        first.conversation.conversation_id,
        second.conversation.conversation_id
    );
    assert_eq!(first_worktree.status, WorktreeStatus::Ready);
    assert_eq!(second_worktree.status, WorktreeStatus::Ready);
    for (agent, worktree, key) in [
        (&first, &first_worktree, &first_key),
        (&second, &second_worktree, &second_key),
    ] {
        let row = fixture
            .database
            .collection::<Document>("agents")
            .find_one(doc! {"_id": agent.id.as_str()})
            .await
            .unwrap()
            .unwrap();
        let ready = row.get_document("startup_ready_receipt").unwrap();
        let proof = ready.get_document("proof").unwrap();
        assert_eq!(proof.get_str("effect_key").unwrap(), key.as_str());
        assert_eq!(proof.get_str("worktree_branch").unwrap(), worktree.branch);
        assert_eq!(proof.get_str("worktree_path").unwrap(), worktree.path);
        assert_eq!(
            proof.get_str("worktree_base_commit").unwrap(),
            worktree.base_commit
        );
        assert_eq!(
            proof.get_str("conversation_id").unwrap(),
            agent.conversation.conversation_id.as_deref().unwrap()
        );
        assert_eq!(proof.get_str("open_request_sha256").unwrap().len(), 64);
    }
    let opens = harness.backend.open_agent_complete_observations();
    assert_eq!(opens.len(), 2);
    assert_eq!(opens[0].request.request.rt_op_id, first_key.as_str());
    assert_eq!(opens[1].request.request.rt_op_id, second_key.as_str());

    let snapshot = harness.backend.snapshot(&harness.runtime).await.unwrap();
    assert_eq!(snapshot.worktrees.len(), 2);
    assert_eq!(snapshot.homes.len(), 2);
    assert_eq!(snapshot.agents.len(), 2);
    assert!(snapshot
        .homes
        .contains_key(&AgentSlot::new(first.id.to_string())));
    assert!(snapshot
        .homes
        .contains_key(&AgentSlot::new(second.id.to_string())));

    let logs = harness.store.agent_log(&first.id, 0, 20).await.unwrap();
    assert_eq!(
        logs.iter()
            .filter(|entry| matches!(
                &entry.kind,
                AgentLogKind::ConversationOpened { conversation_id, runtime_generation }
                    if Some(conversation_id) == first.conversation.conversation_id.as_ref()
                        && Some(*runtime_generation) == first.conversation.runtime_generation
            ))
            .count(),
        1
    );
    assert_eq!(
        logs.iter()
            .filter(|entry| matches!(
                entry.kind,
                AgentLogKind::StatusChanged {
                    from: AgentStatus::Starting,
                    to: AgentStatus::Ready
                }
            ))
            .count(),
        1
    );
    let events = harness
        .store
        .sandbox_events(&first.sandbox_id, 0, 40)
        .await
        .unwrap();
    assert!(events.iter().any(|event| matches!(
        &event.kind,
        layer2_core::sandbox::SandboxEventKind::AgentStatusChanged {
            agent_id,
            from: AgentStatus::Starting,
            to: AgentStatus::Ready,
        } if agent_id == &first.id
    )));

    let target = Harness::target(&first);
    let connection = harness.registry.resolve(&target).expect("published agent");
    assert_eq!(connection.capabilities, first.capabilities);
    assert!(harness
        .registry
        .resolve(&LiveAgentTarget {
            runtime_generation: 2,
            ..target.clone()
        })
        .is_none());
    assert!(harness
        .registry
        .resolve(&LiveAgentTarget {
            conversation_id: "another-conversation".into(),
            ..target
        })
        .is_none());

    harness
        .backend
        .send_agent_update(
            &harness.runtime,
            &AgentSlot::new(first.id.to_string()),
            ConversationUpdate::Lost { frames: 2 },
        )
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            let logs = harness.store.agent_log(&first.id, 0, 20).await.unwrap();
            if logs
                .iter()
                .any(|entry| matches!(entry.kind, AgentLogKind::ConversationGap { frames: 2 }))
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("runtime update persisted");
    fixture.database.drop().await.unwrap();
}

// These first-message fixtures reuse one wall-clock instant for startup steps.
// Freeze elapsed time too, so a step cannot publish the next second while the
// following claim still uses the previous one. Retry deadlines remain explicit.
