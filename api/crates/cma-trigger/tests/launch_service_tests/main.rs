include!("../../src/domain/internal_tests/support.rs");

#[path = "archive.rs"]
mod archive;
#[path = "credential_prerequisite.rs"]
mod credential_prerequisite;
#[path = "initiation.rs"]
mod initiation;
#[path = "input_protocol.rs"]
mod input_protocol;
#[path = "no_review_consent.rs"]
mod no_review_consent;
#[path = "prepared_reuse.rs"]
mod prepared_reuse;
#[path = "recording_ports.rs"]
mod recording_ports;
#[path = "request_validation.rs"]
mod request_validation;
#[path = "reused_connections.rs"]
mod reused_connections;
#[path = "trust.rs"]
mod trust;

#[tokio::test]
async fn resolution_matrix_covers_every_policy_and_existing_context() {
    let sandbox_policies = [
        SandboxReusePolicy::ReuseExisting,
        SandboxReusePolicy::AlwaysNew,
    ];
    let workspace_policies = [
        WorkspaceReusePolicy::ReuseExisting,
        WorkspaceReusePolicy::AlwaysNew,
    ];
    let agent_policies = [
        AgentReusePolicy::ResumeExisting,
        AgentReusePolicy::AlwaysNew,
        AgentReusePolicy::Ask,
    ];
    let contexts = [
        ExistingContext::Nothing,
        ExistingContext::SandboxPaused,
        ExistingContext::Workspace,
        ExistingContext::LiveAgent,
        ExistingContext::StoppedAgent,
    ];

    for sandbox_policy in sandbox_policies {
        for workspace_policy in workspace_policies {
            for agent_policy in agent_policies {
                let reuse = ReusePolicy {
                    sandbox: sandbox_policy,
                    workspace: workspace_policy,
                    agent: agent_policy,
                };
                let fixture = fixture(reuse, VISITOR, false, false, vec![]).await;
                for (index, existing) in contexts.into_iter().enumerate() {
                    fixture.set_context(existing);
                    let request = fixture.request(format!(
                        "matrix-{sandbox_policy:?}-{workspace_policy:?}-{agent_policy:?}-{index}"
                    ));
                    let result = fixture
                        .service
                        .create_or_resume(&fixture.caller, &fixture.public.public_id, request)
                        .await;
                    let live_agent = matches!(existing, ExistingContext::LiveAgent);
                    if agent_policy == AgentReusePolicy::Ask && live_agent {
                        assert!(matches!(
                            result,
                            Err(LaunchServiceError::RepeatChoiceRequired { .. })
                        ));
                        continue;
                    }
                    let launch = result.unwrap().launch;
                    let resumes_agent =
                        live_agent && agent_policy == AgentReusePolicy::ResumeExisting;
                    let has_sandbox = resumes_agent
                        || (sandbox_policy == SandboxReusePolicy::ReuseExisting
                            && !matches!(existing, ExistingContext::Nothing));
                    let has_workspace = resumes_agent
                        || (has_sandbox
                            && workspace_policy == WorkspaceReusePolicy::ReuseExisting
                            && matches!(
                                existing,
                                ExistingContext::Workspace
                                    | ExistingContext::LiveAgent
                                    | ExistingContext::StoppedAgent
                            ));
                    assert_eq!(launch.resolution.sandbox.is_pending(), !has_sandbox);
                    assert_eq!(launch.resolution.workspace.is_pending(), !has_workspace);
                    assert_eq!(launch.resolution.agent.is_pending(), !resumes_agent);
                    assert_eq!(launch.state, LaunchState::Draft);
                }
            }
        }
    }
}

#[tokio::test]
async fn authorization_disabled_and_trigger_availability_fail_before_launch_work() {
    let fixture = fixture(default_reuse(), VISITOR, false, false, vec![]).await;
    let denied = Caller::new(SubjectId::new(VISITOR), Authorization::none());
    let unknown = PublicTriggerId("pub_missing".into());
    assert_eq!(
        fixture
            .service
            .create_or_resume(&denied, &unknown, fixture.request("denied"))
            .await
            .unwrap_err(),
        LaunchServiceError::Forbidden
    );
    assert_eq!(fixture.contexts.reads(), (0, 0, 0));
    assert_eq!(fixture.broker.calls(), 0);

    let disabled = fixture.service_with_policy(LaunchPolicy {
        enabled: false,
        orchestration_paused: false,
        visitor_launches_per_day: 5,
    });
    assert_eq!(
        disabled
            .create_or_resume(
                &fixture.caller,
                &fixture.public.public_id,
                fixture.request("disabled"),
            )
            .await
            .unwrap_err(),
        LaunchServiceError::Disabled
    );
    assert_eq!(
        fixture
            .service
            .create_or_resume(&fixture.caller, &unknown, fixture.request("missing"))
            .await
            .unwrap_err(),
        LaunchServiceError::TriggerNotFound
    );
    fixture
        .definitions
        .retire_trigger(
            &fixture.public.trigger_id,
            &fixture.public.owner,
            "2026-09-05T00:03:00Z".into(),
        )
        .await
        .unwrap();
    assert_eq!(
        fixture
            .service
            .create_or_resume(
                &fixture.caller,
                &fixture.public.public_id,
                fixture.request("retired"),
            )
            .await
            .unwrap_err(),
        LaunchServiceError::TriggerRetired
    );
}

#[tokio::test]
async fn nested_resolution_queries_only_applicable_context_and_requirements() {
    let always_new = fixture(
        ReusePolicy {
            sandbox: SandboxReusePolicy::AlwaysNew,
            workspace: WorkspaceReusePolicy::ReuseExisting,
            agent: AgentReusePolicy::AlwaysNew,
        },
        VISITOR,
        false,
        false,
        vec![ServiceId::new("github")],
    )
    .await;
    always_new.broker.set(vec![requirement(
        "github",
        ServiceRequirementState::Satisfied,
    )]);
    always_new.set_context(ExistingContext::LiveAgent);
    always_new
        .service
        .create_or_resume(
            &always_new.caller,
            &always_new.public.public_id,
            always_new.request("always-new"),
        )
        .await
        .unwrap();
    assert_eq!(always_new.contexts.reads(), (0, 0, 0));
    assert_eq!(always_new.broker.calls(), 1);

    let reused = fixture(
        default_reuse(),
        VISITOR,
        true,
        false,
        vec![ServiceId::new("github")],
    )
    .await;
    reused.set_context(ExistingContext::SandboxPaused);
    let launch = reused
        .service
        .create_or_resume(
            &reused.caller,
            &reused.public.public_id,
            reused.request("reused"),
        )
        .await
        .unwrap()
        .launch;
    assert_eq!(
        launch.requirements.services,
        vec![
            requirement("github", ServiceRequirementState::Satisfied),
            requirement("chrono-llm-public", ServiceRequirementState::Satisfied)
        ]
    );
    assert_eq!(reused.contexts.reads(), (1, 1, 1));
    assert_eq!(reused.broker.calls(), 1);
}

#[tokio::test]
async fn immediate_start_and_command_replay_are_atomic_and_stable() {
    let fixture = fixture(default_reuse(), PUBLISHER, false, false, vec![]).await;
    let mut request = fixture.request("same-command");
    request.start_if_ready = true;
    let first = fixture
        .service
        .create_or_resume(&fixture.caller, &fixture.public.public_id, request.clone())
        .await
        .unwrap();
    assert!(first.created);
    assert!(first.accepted());
    assert_eq!(first.launch.state, LaunchState::Resolving);
    assert_eq!(
        first.launch.confirmations[0].surface,
        LaunchConsentSurface::Landing
    );
    assert_eq!(first.launch.work.step, LaunchWorkStep::ResolveSandbox);
    assert_eq!(
        fixture.stats().await,
        TriggerStats {
            launches_total: 1,
            agents_ready_total: 0,
        }
    );

    let replay = fixture
        .service
        .create_or_resume(&fixture.caller, &fixture.public.public_id, request.clone())
        .await
        .unwrap();
    assert!(!replay.created);
    assert_eq!(replay.launch, first.launch);
    assert_eq!(
        fixture.stats().await,
        TriggerStats {
            launches_total: 1,
            agents_ready_total: 0,
        }
    );
    request.start_if_ready = false;
    assert_eq!(
        fixture
            .service
            .create_or_resume(&fixture.caller, &fixture.public.public_id, request)
            .await
            .unwrap_err(),
        LaunchServiceError::IdempotencyKeyReused
    );

    let draft = fixture
        .service
        .create_or_resume(
            &fixture.caller,
            &fixture.public.public_id,
            fixture.request("draft-command"),
        )
        .await
        .unwrap();
    assert!(!draft.accepted());
    assert_eq!(draft.launch.state, LaunchState::Draft);
}

#[tokio::test]
async fn admission_freezes_authority_without_replay_escalation() {
    let fixture = fixture(default_reuse(), PUBLISHER, false, false, vec![]).await;
    let visitor = fixture
        .service
        .create_or_resume(
            &fixture.caller,
            &fixture.public.public_id,
            fixture.request("visitor-authority"),
        )
        .await
        .unwrap()
        .launch;
    assert_eq!(visitor.authority, LaunchAuthorityClass::Visitor);

    let creator = Caller::new(
        SubjectId::new(VISITOR),
        Authorization::new([Capability::CreateSandbox]),
    );
    let creator_launch = fixture
        .service
        .create_or_resume(
            &creator,
            &fixture.public.public_id,
            fixture.request("creator-authority"),
        )
        .await
        .unwrap()
        .launch;
    assert_eq!(
        creator_launch.authority,
        LaunchAuthorityClass::SandboxCreator
    );

    let expanded = Caller::new(
        SubjectId::new(VISITOR),
        Authorization::new([Capability::LaunchTriggers, Capability::CreateSandbox]),
    );
    let replay = fixture
        .service
        .create_or_resume(
            &expanded,
            &fixture.public.public_id,
            fixture.request("visitor-authority"),
        )
        .await
        .unwrap()
        .launch;
    assert_eq!(replay.id, visitor.id);
    assert_eq!(replay.authority, LaunchAuthorityClass::Visitor);
}

#[tokio::test]
async fn exact_replay_precedes_mutable_launch_dependencies() {
    let disabled = fixture(default_reuse(), VISITOR, false, false, vec![]).await;
    let request = disabled.request("replay-disabled");
    let admitted = disabled
        .service
        .create_or_resume(
            &disabled.caller,
            &disabled.public.public_id,
            request.clone(),
        )
        .await
        .unwrap()
        .launch;
    let disabled_service = disabled.service_with_policy(LaunchPolicy {
        enabled: false,
        orchestration_paused: false,
        visitor_launches_per_day: 5,
    });
    let replay = disabled_service
        .create_or_resume(
            &disabled.caller,
            &disabled.public.public_id,
            request.clone(),
        )
        .await
        .unwrap();
    assert!(!replay.created);
    assert_eq!(replay.launch, admitted);
    let mut changed = request;
    changed.start_if_ready = true;
    assert_eq!(
        disabled_service
            .create_or_resume(&disabled.caller, &disabled.public.public_id, changed)
            .await
            .unwrap_err(),
        LaunchServiceError::IdempotencyKeyReused
    );

    let retired = fixture(default_reuse(), VISITOR, false, false, vec![]).await;
    let request = retired.request("replay-retired");
    let admitted = retired
        .service
        .create_or_resume(&retired.caller, &retired.public.public_id, request.clone())
        .await
        .unwrap()
        .launch;
    retired
        .definitions
        .retire_trigger(
            &retired.public.trigger_id,
            &retired.public.owner,
            "2026-09-05T00:03:00Z".into(),
        )
        .await
        .unwrap();
    assert_eq!(
        retired
            .service
            .create_or_resume(&retired.caller, &retired.public.public_id, request)
            .await
            .unwrap()
            .launch,
        admitted
    );

    let ask = fixture(
        ReusePolicy {
            sandbox: SandboxReusePolicy::ReuseExisting,
            workspace: WorkspaceReusePolicy::ReuseExisting,
            agent: AgentReusePolicy::Ask,
        },
        VISITOR,
        false,
        false,
        vec![],
    )
    .await;
    let request = ask.request("replay-context-change");
    let admitted = ask
        .service
        .create_or_resume(&ask.caller, &ask.public.public_id, request.clone())
        .await
        .unwrap()
        .launch;
    ask.set_context(ExistingContext::LiveAgent);
    assert_eq!(
        ask.service
            .create_or_resume(&ask.caller, &ask.public.public_id, request)
            .await
            .unwrap()
            .launch,
        admitted
    );

    let unavailable = fixture(
        default_reuse(),
        VISITOR,
        false,
        false,
        vec![ServiceId::new("github")],
    )
    .await;
    let request = unavailable.request("replay-provider-failure");
    let admitted = unavailable
        .service
        .create_or_resume(
            &unavailable.caller,
            &unavailable.public.public_id,
            request.clone(),
        )
        .await
        .unwrap()
        .launch;
    unavailable.broker.set_unavailable(true);
    assert_eq!(
        unavailable
            .service
            .create_or_resume(&unavailable.caller, &unavailable.public.public_id, request,)
            .await
            .unwrap()
            .launch,
        admitted
    );
}

#[tokio::test]
async fn repeat_choice_returns_bounded_context_and_records_both_valid_branches() {
    let fixture = fixture(
        ReusePolicy {
            sandbox: SandboxReusePolicy::ReuseExisting,
            workspace: WorkspaceReusePolicy::ReuseExisting,
            agent: AgentReusePolicy::Ask,
        },
        VISITOR,
        false,
        false,
        vec![],
    )
    .await;
    fixture.set_context(ExistingContext::LiveAgent);
    let error = fixture
        .service
        .create_or_resume(
            &fixture.caller,
            &fixture.public.public_id,
            fixture.request("choice-required"),
        )
        .await
        .unwrap_err();
    let LaunchServiceError::RepeatChoiceRequired { existing } = error else {
        panic!("expected repeat choice");
    };
    assert_eq!(existing.first_message_excerpt.chars().count(), 140);
    assert_eq!(existing.title.as_deref(), Some("Existing Agent"));

    let mut new_request = fixture.request("choice-new");
    new_request.choice = Some(RepeatChoice::New);
    let new_launch = fixture
        .service
        .create_or_resume(&fixture.caller, &fixture.public.public_id, new_request)
        .await
        .unwrap()
        .launch;
    assert_eq!(new_launch.state, LaunchState::Draft);
    assert!(matches!(
        new_launch.resolution.sandbox,
        ResolvedResource::Reused(_)
    ));
    assert!(matches!(
        new_launch.resolution.workspace,
        ResolvedResource::Reused(_)
    ));
    assert!(new_launch.resolution.agent.is_pending());

    let mut resume_request = fixture.request("choice-resume");
    resume_request.choice = Some(RepeatChoice::Resume);
    resume_request.start_if_ready = true;
    let resumed = fixture
        .service
        .create_or_resume(
            &fixture.caller,
            &fixture.public.public_id,
            resume_request.clone(),
        )
        .await
        .unwrap()
        .launch;
    assert_eq!(resumed.state, LaunchState::Resolving);
    assert_eq!(resumed.first_message, FirstMessageDelivery::Completed);
    assert_eq!(resumed.confirmations.len(), 1);
    assert_eq!(
        resumed.confirmations[0].surface,
        LaunchConsentSurface::Landing
    );
    assert_eq!(resumed.work.step, LaunchWorkStep::ResolveSandbox);
    assert!(resumed.ready_at.is_none());
    assert!(resumed.review.needs.is_empty());
    assert_eq!(fixture.broker.calls(), 2);
    assert_eq!(
        fixture.stats().await,
        TriggerStats {
            launches_total: 2,
            agents_ready_total: 0,
        }
    );
    let replay = fixture
        .service
        .create_or_resume(&fixture.caller, &fixture.public.public_id, resume_request)
        .await
        .unwrap();
    assert!(!replay.created);
    assert_eq!(replay.launch, resumed);
    assert_eq!(
        fixture.stats().await,
        TriggerStats {
            launches_total: 2,
            agents_ready_total: 0,
        }
    );

    fixture.set_context(ExistingContext::Nothing);
    let mut stale_new = fixture.request("choice-new-after-stop");
    stale_new.choice = Some(RepeatChoice::New);
    let launch = fixture
        .service
        .create_or_resume(&fixture.caller, &fixture.public.public_id, stale_new)
        .await
        .unwrap()
        .launch;
    assert!(launch.resolution.agent.is_pending());

    let mut stale_resume = fixture.request("choice-resume-after-stop");
    stale_resume.choice = Some(RepeatChoice::Resume);
    assert!(matches!(
        fixture
            .service
            .create_or_resume(&fixture.caller, &fixture.public.public_id, stale_resume,)
            .await,
        Err(LaunchServiceError::InvalidRequest(detail)) if detail == "repeat choice is not applicable"
    ));
}

#[tokio::test]
async fn ask_new_without_an_agent_applies_each_parent_policy() {
    for sandbox_policy in [
        SandboxReusePolicy::ReuseExisting,
        SandboxReusePolicy::AlwaysNew,
    ] {
        for workspace_policy in [
            WorkspaceReusePolicy::ReuseExisting,
            WorkspaceReusePolicy::AlwaysNew,
        ] {
            let fixture = fixture(
                ReusePolicy {
                    sandbox: sandbox_policy,
                    workspace: workspace_policy,
                    agent: AgentReusePolicy::Ask,
                },
                VISITOR,
                false,
                false,
                vec![],
            )
            .await;
            fixture.set_context(ExistingContext::Workspace);
            let mut request =
                fixture.request(format!("ask-new-{sandbox_policy:?}-{workspace_policy:?}"));
            request.choice = Some(RepeatChoice::New);
            let launch = fixture
                .service
                .create_or_resume(&fixture.caller, &fixture.public.public_id, request)
                .await
                .unwrap()
                .launch;
            assert_eq!(
                launch.resolution.sandbox.is_pending(),
                sandbox_policy == SandboxReusePolicy::AlwaysNew
            );
            assert_eq!(
                launch.resolution.workspace.is_pending(),
                sandbox_policy == SandboxReusePolicy::AlwaysNew
                    || workspace_policy == WorkspaceReusePolicy::AlwaysNew
            );
            assert!(launch.resolution.agent.is_pending());
        }
    }
}

#[tokio::test]
async fn context_corruption_and_inapplicable_choices_fail_closed() {
    let fixture = fixture(default_reuse(), VISITOR, false, false, vec![]).await;
    let mut bad_sandbox = sandbox(&fixture.resolved_profiles, SandboxStatus::Active);
    bad_sandbox.owner = SubjectId::new("other");
    fixture.contexts.replace(Some(bad_sandbox), None, None);
    assert!(matches!(
        fixture
            .service
            .create_or_resume(
                &fixture.caller,
                &fixture.public.public_id,
                fixture.request("bad-sandbox"),
            )
            .await,
        Err(LaunchServiceError::Corrupt(_))
    ));

    let good_sandbox = sandbox(&fixture.resolved_profiles, SandboxStatus::Active);
    let mut bad_workspace = workspace(&fixture.resolved_profiles);
    bad_workspace.profile.id = layer2_core::WorkspaceProfileId("wkp_other".into());
    fixture
        .contexts
        .replace(Some(good_sandbox.clone()), Some(bad_workspace), None);
    assert!(matches!(
        fixture
            .service
            .create_or_resume(
                &fixture.caller,
                &fixture.public.public_id,
                fixture.request("bad-workspace"),
            )
            .await,
        Err(LaunchServiceError::Corrupt(_))
    ));

    let good_workspace = workspace(&fixture.resolved_profiles);
    let mut bad_agent = agent(
        &fixture.resolved_profiles,
        &fixture.public.trigger_id,
        AgentStatus::Stopped,
    );
    bad_agent.workspace_id = good_workspace.id.clone();
    fixture
        .contexts
        .replace(Some(good_sandbox), Some(good_workspace), Some(bad_agent));
    assert!(matches!(
        fixture
            .service
            .create_or_resume(
                &fixture.caller,
                &fixture.public.public_id,
                fixture.request("bad-agent"),
            )
            .await,
        Err(LaunchServiceError::Corrupt(_))
    ));

    let mut choice = fixture.request("invalid-choice");
    choice.choice = Some(RepeatChoice::New);
    fixture.set_context(ExistingContext::Nothing);
    assert!(matches!(
        fixture
            .service
            .create_or_resume(&fixture.caller, &fixture.public.public_id, choice)
            .await,
        Err(LaunchServiceError::InvalidRequest(detail)) if detail == "repeat choice is not applicable"
    ));
}

#[tokio::test]
async fn reuse_matches_parent_profile_ids_and_global_trigger_origin_across_revisions() {
    let parent_fixture = fixture(
        ReusePolicy {
            sandbox: SandboxReusePolicy::ReuseExisting,
            workspace: WorkspaceReusePolicy::ReuseExisting,
            agent: AgentReusePolicy::AlwaysNew,
        },
        VISITOR,
        false,
        false,
        vec![],
    )
    .await;
    let mut old_sandbox = sandbox(&parent_fixture.resolved_profiles, SandboxStatus::Failed);
    old_sandbox.profile.revision = 99;
    old_sandbox.failure = Some(TypedFailure {
        class: "service_not_granted".into(),
        detail: "github".into(),
    });
    let mut old_workspace = workspace(&parent_fixture.resolved_profiles);
    old_workspace.profile.revision = 88;
    old_workspace.status = WorkspaceStatus::Failed;
    old_workspace.failed = Some(TypedFailure {
        class: "terminal_validation".into(),
        detail: "setup failed".into(),
    });
    parent_fixture
        .contexts
        .replace(Some(old_sandbox), Some(old_workspace), None);
    let reused = parent_fixture
        .service
        .create_or_resume(
            &parent_fixture.caller,
            &parent_fixture.public.public_id,
            parent_fixture.request("old-parent-revisions"),
        )
        .await
        .unwrap()
        .launch;
    assert!(matches!(
        reused.resolution.sandbox,
        ResolvedResource::Reused(_)
    ));
    assert!(matches!(
        reused.resolution.workspace,
        ResolvedResource::Reused(_)
    ));

    let agent_fixture = fixture(
        ReusePolicy {
            sandbox: SandboxReusePolicy::AlwaysNew,
            workspace: WorkspaceReusePolicy::AlwaysNew,
            agent: AgentReusePolicy::ResumeExisting,
        },
        VISITOR,
        false,
        false,
        vec![],
    )
    .await;
    let mut old_agent = agent(
        &agent_fixture.resolved_profiles,
        &agent_fixture.public.trigger_id,
        AgentStatus::Ready,
    );
    old_agent.profile.id = layer2_core::AgentProfileId("agp_previous_target".into());
    old_agent.profile.revision = 41;
    old_agent.sandbox_id = SandboxId("sbx_previous_launch".into());
    old_agent.workspace_id = WorkspaceId("wks_previous_launch".into());
    let mut old_parent = sandbox(&agent_fixture.resolved_profiles, SandboxStatus::Active);
    old_parent.id = old_agent.sandbox_id.clone();
    agent_fixture
        .contexts
        .replace(Some(old_parent), None, Some(old_agent));
    let mut request = agent_fixture.request("global-agent");
    request.start_if_ready = true;
    let resumed = agent_fixture
        .service
        .create_or_resume(
            &agent_fixture.caller,
            &agent_fixture.public.public_id,
            request,
        )
        .await
        .unwrap()
        .launch;
    assert_eq!(resumed.state, LaunchState::Resolving);
    assert_eq!(
        resumed.resolution.sandbox.id().unwrap().as_str(),
        "sbx_previous_launch"
    );
    assert_eq!(
        resumed.resolution.workspace.id().unwrap().as_str(),
        "wks_previous_launch"
    );
    assert_eq!(agent_fixture.contexts.reads(), (0, 0, 1));
}

#[tokio::test]
async fn existing_agent_still_requires_start_consent_and_owner_review() {
    for always_review in [false, true] {
        let fixture = fixture(default_reuse(), VISITOR, false, always_review, vec![]).await;
        fixture.set_context(ExistingContext::LiveAgent);
        let mut request = fixture.request(format!("existing-review-{always_review}"));
        request.start_if_ready = always_review;
        let draft = fixture
            .service
            .create_or_resume(&fixture.caller, &fixture.public.public_id, request)
            .await
            .unwrap()
            .launch;
        assert_eq!(draft.state, LaunchState::Draft);
        assert_eq!(draft.first_message, FirstMessageDelivery::Completed);
        assert_eq!(
            draft.review.needs,
            always_review
                .then_some(ReviewNeed::OwnerRequiresReview)
                .into_iter()
                .collect::<Vec<_>>()
        );
        let ready = fixture
            .service
            .start(
                &fixture.caller,
                &draft.id,
                StartLaunch {
                    trust_confirmed_digest: None,
                    acknowledgements: vec![],
                },
            )
            .await
            .unwrap();
        assert_eq!(ready.state, LaunchState::Resolving);
        assert_eq!(ready.confirmations[0].surface, LaunchConsentSurface::Review);
        assert_eq!(ready.work.step, LaunchWorkStep::ResolveSandbox);
        assert_eq!(
            fixture.stats().await,
            TriggerStats {
                launches_total: 1,
                agents_ready_total: 0,
            }
        );
    }
}

#[tokio::test]
async fn admitted_drafts_start_from_their_frozen_revision_after_retirement() {
    let pending = fixture(default_reuse(), VISITOR, false, false, vec![]).await;
    let draft = pending
        .service
        .create_or_resume(
            &pending.caller,
            &pending.public.public_id,
            pending.request("retired-start-pending"),
        )
        .await
        .unwrap()
        .launch;
    pending
        .definitions
        .retire_trigger(
            &pending.public.trigger_id,
            &pending.public.owner,
            "2026-09-05T00:03:00Z".into(),
        )
        .await
        .unwrap();
    let started = pending
        .service
        .start(
            &pending.caller,
            &draft.id,
            StartLaunch {
                trust_confirmed_digest: None,
                acknowledgements: vec![],
            },
        )
        .await
        .unwrap();
    assert_eq!(started.state, LaunchState::Resolving);
    assert_eq!(started.revision_digest, draft.revision_digest);
    assert_eq!(
        pending
            .service
            .create_or_resume(
                &pending.caller,
                &pending.public.public_id,
                pending.request("new-after-retirement"),
            )
            .await
            .unwrap_err(),
        LaunchServiceError::TriggerRetired
    );

    let existing = fixture(default_reuse(), VISITOR, false, false, vec![]).await;
    existing.set_context(ExistingContext::LiveAgent);
    let draft = existing
        .service
        .create_or_resume(
            &existing.caller,
            &existing.public.public_id,
            existing.request("retired-start-existing"),
        )
        .await
        .unwrap()
        .launch;
    existing
        .definitions
        .retire_trigger(
            &existing.public.trigger_id,
            &existing.public.owner,
            "2026-09-05T00:03:00Z".into(),
        )
        .await
        .unwrap();
    let ready = existing
        .service
        .start(
            &existing.caller,
            &draft.id,
            StartLaunch {
                trust_confirmed_digest: None,
                acknowledgements: vec![],
            },
        )
        .await
        .unwrap();
    assert_eq!(ready.state, LaunchState::Resolving);
    assert_eq!(ready.revision_digest, draft.revision_digest);
}

#[tokio::test]
async fn admitted_draft_refreshes_review_from_its_frozen_revision_after_republish() {
    let fixture = fixture(default_reuse(), PUBLISHER, true, false, vec![]).await;
    let draft = fixture
        .service
        .create_or_resume(
            &fixture.caller,
            &fixture.public.public_id,
            fixture.request("republished-start"),
        )
        .await
        .unwrap()
        .launch;
    assert_eq!(draft.review.needs.len(), 1);
    assert!(matches!(
        draft.review.needs[0],
        ReviewNeed::TrustConfirmation { .. }
    ));

    let mut changed = fixture.public.revision.content.clone();
    changed.consent.always_review = true;
    fixture
        .definitions
        .save_draft(
            &fixture.public.trigger_id,
            &fixture.public.owner,
            1,
            changed,
            "2026-09-05T00:02:00Z".into(),
        )
        .await
        .unwrap();
    let republished = fixture
        .definitions
        .publish_trigger(
            &fixture.public.trigger_id,
            &fixture.public.owner,
            2,
            "2026-09-05T00:03:00Z".into(),
        )
        .await
        .unwrap();
    assert_ne!(draft.revision_digest, republished.revision.digest);

    assert_eq!(
        fixture
            .service
            .start(
                &fixture.caller,
                &draft.id,
                StartLaunch {
                    trust_confirmed_digest: Some("b".repeat(64)),
                    acknowledgements: vec![],
                },
            )
            .await
            .unwrap_err(),
        LaunchServiceError::TrustConfirmationMismatch
    );
    let refreshed = fixture
        .service
        .read(&fixture.caller, &draft.id)
        .await
        .unwrap();
    assert_eq!(refreshed.revision_digest, draft.revision_digest);
    assert_eq!(refreshed.review.needs, draft.review.needs);
}

#[tokio::test]
async fn start_rechecks_requirements_and_requires_the_exact_trust_digest() {
    let fixture = fixture(
        default_reuse(),
        PUBLISHER,
        true,
        false,
        vec![
            ServiceId::new("github"),
            ServiceId::new("slack"),
            ServiceId::new("docs"),
        ],
    )
    .await;
    fixture.broker.set(vec![
        requirement("github", ServiceRequirementState::Missing),
        requirement("slack", ServiceRequirementState::Inactive),
        requirement("docs", ServiceRequirementState::Satisfied),
    ]);
    let draft = fixture
        .service
        .create_or_resume(
            &fixture.caller,
            &fixture.public.public_id,
            fixture.request("start-later"),
        )
        .await
        .unwrap()
        .launch;
    fixture.broker.set(vec![
        requirement("github", ServiceRequirementState::Satisfied),
        requirement("slack", ServiceRequirementState::Satisfied),
        requirement("docs", ServiceRequirementState::Satisfied),
    ]);
    assert_eq!(
        fixture
            .service
            .start(
                &fixture.caller,
                &draft.id,
                StartLaunch {
                    trust_confirmed_digest: Some("b".repeat(64)),
                    acknowledgements: vec![],
                },
            )
            .await
            .unwrap_err(),
        LaunchServiceError::TrustConfirmationMismatch
    );
    let refreshed = fixture
        .service
        .read(&fixture.caller, &draft.id)
        .await
        .unwrap();
    assert!(refreshed
        .requirements
        .services
        .iter()
        .all(|requirement| requirement.state == ServiceRequirementState::Satisfied));
    assert_eq!(refreshed.state, LaunchState::Draft);
    let started = fixture
        .service
        .start(
            &fixture.caller,
            &draft.id,
            StartLaunch {
                trust_confirmed_digest: Some(fixture.resolved_profiles.sandbox.digest.clone()),
                acknowledgements: vec!["reviewed".into()],
            },
        )
        .await
        .unwrap();
    assert_eq!(started.state, LaunchState::Resolving);
    assert_eq!(
        started.requirements.services[0].state,
        ServiceRequirementState::Satisfied
    );
    assert_eq!(
        started.confirmations[0].surface,
        LaunchConsentSurface::Review
    );
    assert_eq!(fixture.broker.calls(), 3);
    assert_eq!(
        fixture
            .service
            .events(&fixture.caller, &draft.id, draft.event_head, None)
            .await
            .unwrap()
            .into_iter()
            .map(|event| event.kind)
            .collect::<Vec<_>>(),
        vec![
            LaunchEventKind::RequirementChanged {
                service: ServiceId::new("github"),
                state: ServiceRequirementState::Satisfied,
            },
            LaunchEventKind::RequirementChanged {
                service: ServiceId::new("slack"),
                state: ServiceRequirementState::Satisfied,
            },
            LaunchEventKind::StepChanged {
                step: started
                    .steps
                    .iter()
                    .find(|step| step.key == LaunchStepKey::CheckingRequirements)
                    .unwrap()
                    .clone(),
            },
            LaunchEventKind::ConfirmationRecorded,
            LaunchEventKind::StateChanged {
                from: LaunchState::Draft,
                to: LaunchState::Resolving,
            },
        ]
    );
}

#[tokio::test]
async fn partial_requirement_refresh_is_durable_before_start_is_refused() {
    let fixture = fixture(
        default_reuse(),
        VISITOR,
        false,
        false,
        vec![ServiceId::new("github"), ServiceId::new("slack")],
    )
    .await;
    fixture.broker.set(vec![
        requirement("github", ServiceRequirementState::Missing),
        requirement("slack", ServiceRequirementState::Missing),
    ]);
    let draft = fixture
        .service
        .create_or_resume(
            &fixture.caller,
            &fixture.public.public_id,
            fixture.request("partial-requirements"),
        )
        .await
        .unwrap()
        .launch;
    fixture.broker.set(vec![
        requirement("github", ServiceRequirementState::Satisfied),
        requirement("slack", ServiceRequirementState::Missing),
    ]);
    assert_eq!(
        fixture
            .service
            .start(
                &fixture.caller,
                &draft.id,
                StartLaunch {
                    trust_confirmed_digest: None,
                    acknowledgements: vec![],
                },
            )
            .await
            .unwrap_err(),
        LaunchServiceError::RequirementsNotMet {
            services: vec![ServiceId::new("slack")],
        }
    );
    let refreshed = fixture
        .service
        .read(&fixture.caller, &draft.id)
        .await
        .unwrap();
    assert_eq!(
        refreshed.requirements.services[0].state,
        ServiceRequirementState::Satisfied
    );
    assert_eq!(
        refreshed.review.needs,
        vec![ReviewNeed::Connection {
            service: ServiceId::new("slack"),
        }]
    );
    assert_eq!(
        fixture
            .service
            .events(&fixture.caller, &draft.id, draft.event_head, None)
            .await
            .unwrap()
            .into_iter()
            .map(|event| event.kind)
            .collect::<Vec<_>>(),
        vec![LaunchEventKind::RequirementChanged {
            service: ServiceId::new("github"),
            state: ServiceRequirementState::Satisfied,
        }]
    );
}

#[tokio::test]
async fn owner_operations_need_ownership_not_current_launch_authority() {
    let fixture = fixture(default_reuse(), VISITOR, false, false, vec![]).await;
    let launch = fixture
        .service
        .create_or_resume(
            &fixture.caller,
            &fixture.public.public_id,
            fixture.request("cancel"),
        )
        .await
        .unwrap()
        .launch;
    let owner = Caller::new(SubjectId::new(VISITOR), Authorization::none());
    assert_eq!(
        fixture.service.read(&owner, &launch.id).await.unwrap(),
        launch
    );
    assert_eq!(
        fixture
            .service
            .requirements(&owner, &launch.id)
            .await
            .unwrap(),
        launch.requirements
    );
    let foreign = Caller::new(SubjectId::new("other"), Authorization::none());
    assert_eq!(
        fixture
            .service
            .read(&foreign, &launch.id)
            .await
            .unwrap_err(),
        LaunchServiceError::NotFound
    );
    assert_eq!(
        fixture
            .service
            .read(&owner, &LaunchId("lch_missing".into()))
            .await
            .unwrap_err(),
        LaunchServiceError::NotFound
    );
    assert_eq!(
        fixture
            .service
            .start(
                &foreign,
                &launch.id,
                StartLaunch {
                    trust_confirmed_digest: None,
                    acknowledgements: Vec::new(),
                },
            )
            .await
            .unwrap_err(),
        LaunchServiceError::NotFound
    );
    assert_eq!(
        fixture
            .service
            .cancel(&foreign, &launch.id)
            .await
            .unwrap_err(),
        LaunchServiceError::NotFound
    );
    assert_eq!(
        fixture
            .service
            .events(&foreign, &launch.id, 0, None)
            .await
            .unwrap_err(),
        LaunchServiceError::NotFound
    );
    assert_eq!(
        fixture
            .service
            .events(&owner, &launch.id, launch.event_head + 1, None)
            .await
            .unwrap_err(),
        LaunchServiceError::InvalidCursor
    );
    for limit in [0, MAX_LAUNCH_EVENT_LIMIT + 1] {
        assert_eq!(
            fixture
                .service
                .events(&owner, &launch.id, 0, Some(limit))
                .await
                .unwrap_err(),
            LaunchServiceError::InvalidCursor
        );
    }
    let started = fixture
        .service
        .start(
            &owner,
            &launch.id,
            StartLaunch {
                trust_confirmed_digest: None,
                acknowledgements: Vec::new(),
            },
        )
        .await
        .unwrap();
    assert_eq!(started.state, LaunchState::Resolving);
    let cancelled = fixture.service.cancel(&owner, &launch.id).await.unwrap();
    assert_eq!(cancelled.state, LaunchState::Cancelled);
    assert_eq!(
        fixture
            .service
            .cancel(&owner, &launch.id)
            .await
            .unwrap_err(),
        LaunchServiceError::NotStartable
    );
}

#[tokio::test]
async fn visitor_allowance_refuses_and_replays_through_public_service() {
    let fixture = fixture(default_reuse(), VISITOR, false, false, vec![]).await;
    let service = fixture
        .service_with_policy(LaunchPolicy {
            enabled: true,
            orchestration_paused: false,
            visitor_launches_per_day: 1,
        })
        .with_admission_policy(LaunchAdmissionPolicy::VisitorAllowance);
    let request = fixture.request("first-visitor-command");
    let first = service
        .create_or_resume(&fixture.caller, &fixture.public.public_id, request.clone())
        .await
        .unwrap();
    fixture.broker.set_unavailable(true);
    let replay = service
        .create_or_resume(&fixture.caller, &fixture.public.public_id, request)
        .await
        .unwrap();
    assert!(!replay.created);
    assert_eq!(replay.launch, first.launch);
    let (_, reset_at) =
        visitor_launch_day(layer2_core::seconds_from_rfc3339(&first.launch.created_at).unwrap());
    assert_eq!(
        service
            .create_or_resume(
                &fixture.caller,
                &fixture.public.public_id,
                fixture.request("new-visitor-command")
            )
            .await,
        Err(LaunchServiceError::VisitorQuota { limit: 1, reset_at })
    );
    assert_eq!(fixture.broker.calls(), 1);
    assert_eq!(fixture.stats().await.launches_total, 1);
    fixture.broker.set_unavailable(false);
    let creator = Caller::new(
        fixture.caller.subject.clone(),
        Authorization::new([Capability::CreateSandbox]),
    );
    let admitted = service
        .create_or_resume(
            &creator,
            &fixture.public.public_id,
            fixture.request("creator-after-allowance"),
        )
        .await
        .unwrap();
    assert!(admitted.created);
    assert_eq!(
        admitted.launch.authority,
        LaunchAuthorityClass::SandboxCreator
    );
    assert_eq!(fixture.broker.calls(), 2);
    assert_eq!(fixture.stats().await.launches_total, 2);
}

struct ObservedAdmissions {
    results: Mutex<std::collections::VecDeque<Result<Option<Agent>, LaunchResolutionError>>>,
    keys: Mutex<Vec<String>>,
}

impl ObservedAdmissions {
    fn new(
        results: impl IntoIterator<Item = Result<Option<Agent>, LaunchResolutionError>>,
    ) -> Self {
        Self {
            results: Mutex::new(results.into_iter().collect()),
            keys: Mutex::new(Vec::new()),
        }
    }
}

#[async_trait]
impl cma_trigger::discovery::AdmissionKeyReader for ObservedAdmissions {
    async fn read_admission_key(
        &self,
        launch: &Launch,
        origin: &AgentOrigin,
        key: &str,
    ) -> Result<Option<Agent>, LaunchResolutionError> {
        assert_eq!(
            origin,
            &AgentOrigin::Trigger {
                trigger_id: launch.trigger_id.to_string(),
                launch_id: launch.id.to_string()
            }
        );
        self.keys.lock().unwrap().push(key.into());
        self.results
            .lock()
            .unwrap()
            .pop_front()
            .expect("observed admission lookup")
    }
}

#[tokio::test]
async fn committed_agent_discovery_preserves_admission_key_order_and_exact_candidate() {
    use cma_trigger::discovery::LaunchContextDiscovery;
    use layer2_core::sandbox::store::InMemorySandboxStore;
    let fixture = fixture(default_reuse(), VISITOR, false, false, vec![]).await;
    let launch = fixture
        .service
        .create_or_resume(
            &fixture.caller,
            &fixture.public.public_id,
            fixture.request("admitted-agent"),
        )
        .await
        .unwrap()
        .launch;
    let inventory = InMemorySandboxStore::default();
    let original = agent(
        &fixture.resolved_profiles,
        &fixture.public.trigger_id,
        AgentStatus::Ready,
    );
    let mut later = original.clone();
    later.title = Some("Current durable Agent".into());
    let admissions = ObservedAdmissions::new([Ok(Some(original.clone())), Ok(Some(later.clone()))]);
    let discovery = LaunchContextDiscovery::new(&inventory, &admissions);
    assert_eq!(
        discovery.admitted_trigger_agent(&launch).await.unwrap(),
        Some(later.clone())
    );
    let digest = layer2_core::profiles::content_digest(&AgentOrigin::Trigger {
        trigger_id: launch.trigger_id.to_string(),
        launch_id: launch.id.to_string(),
    })
    .unwrap();
    assert_eq!(
        admissions.keys.lock().unwrap().as_slice(),
        [
            format!("trigger:{digest}"),
            format!("trigger-profile:{digest}")
        ]
    );
    later.id = AgentId("agt_different".into());
    let admissions = ObservedAdmissions::new([Ok(Some(original.clone())), Ok(Some(later))]);
    let discovery = LaunchContextDiscovery::new(&inventory, &admissions);
    assert_eq!(
        discovery.admitted_trigger_agent(&launch).await,
        Err(LaunchResolutionError::Corrupt(
            "Launch admission keys identify different Agents".into()
        ))
    );
    let admissions = ObservedAdmissions::new([Err(LaunchResolutionError::Unavailable(
        "lookup unavailable".into(),
    ))]);
    let discovery = LaunchContextDiscovery::new(&inventory, &admissions);
    assert_eq!(
        discovery.admitted_trigger_agent(&launch).await,
        Err(LaunchResolutionError::Unavailable(
            "lookup unavailable".into()
        ))
    );
    assert_eq!(admissions.keys.lock().unwrap().len(), 1);
    let admissions = ObservedAdmissions::new([Ok(Some(original.clone())), Ok(None)]);
    let discovery = LaunchContextDiscovery::new(&inventory, &admissions);
    assert_eq!(
        discovery.admitted_trigger_agent(&launch).await.unwrap(),
        Some(original)
    );
}

struct PublisherStandingStub {
    owner: SubjectId,
    unavailable: bool,
}

#[async_trait]
impl layer2_core::account_deletion::AccountStanding for PublisherStandingStub {
    async fn erasing(
        &self,
        subject: &SubjectId,
    ) -> Result<bool, layer2_core::account_deletion::AccountDeletionError> {
        assert_eq!(subject, &self.owner);
        if self.unavailable {
            Err(layer2_core::account_deletion::AccountDeletionError::Store(
                "private provider detail".into(),
            ))
        } else {
            Ok(true)
        }
    }
}

#[tokio::test]
async fn publisher_standing_denies_new_work_with_exact_refusal_and_preserves_replay() {
    let fixture = fixture(default_reuse(), VISITOR, false, false, vec![]).await;
    let request = fixture.request("committed-before-standing-change");
    let admitted = fixture
        .service
        .create_or_resume(&fixture.caller, &fixture.public.public_id, request.clone())
        .await
        .unwrap();
    let broker_calls = fixture.broker.calls();

    for (unavailable, expected) in [
        (false, "publisher is unavailable"),
        (true, "publisher standing is unavailable"),
    ] {
        let service = fixture
            .service_with_policy(LaunchPolicy {
                enabled: true,
                orchestration_paused: false,
                visitor_launches_per_day: 5,
            })
            .with_account_standing(Arc::new(PublisherStandingStub {
                owner: fixture.public.owner.clone(),
                unavailable,
            }));
        let replay = service
            .create_or_resume(&fixture.caller, &fixture.public.public_id, request.clone())
            .await
            .unwrap();
        assert!(!replay.created);
        assert_eq!(replay.launch, admitted.launch);
        assert_eq!(
            service
                .create_or_resume(
                    &fixture.caller,
                    &fixture.public.public_id,
                    fixture.request("new-after-standing-change")
                )
                .await,
            Err(LaunchServiceError::Unavailable(expected.into()))
        );
    }
    assert_eq!(fixture.broker.calls(), broker_calls);
    assert_eq!(fixture.stats().await.launches_total, 1);
}
