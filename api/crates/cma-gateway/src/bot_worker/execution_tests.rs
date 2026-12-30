use super::BotWorker;
use layer2_core::bots::{test_support as tests, *};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};
#[allow(
    dead_code,
    reason = "The public boundary tests use the rest of the shared fixture"
)]
mod fixture;
use fixture::Fixture;

#[tokio::test]
async fn interrupted_creator_uses_reserved_channel_identity_and_never_remints() {
    let f = Fixture::new().await;
    let mut bot = f
        .service
        .claim(&f.bot_id, "lost", SystemTime::now())
        .await
        .unwrap()
        .unwrap();
    let lost = BotWorker::new(f.service.clone(), f.provider.clone(), "lost".into());
    let secrets = lost.mint_pair(&mut bot, false).await.unwrap();
    // The remote create commits; its local response/checkpoint is lost.
    f.provider.create_channel(&bot, &secrets).await.unwrap();
    f.ready().await;
    f.worker.run(&f.bot_id).await.unwrap();
    let bot = f.bot().await;
    assert_eq!(
        bot.state,
        BotState::Failed {
            reason: "interrupted_creation".into()
        }
    );
    assert!(bot.work.is_none());
    assert!(f.provider.0.lock().unwrap().keys.is_empty());
}

#[tokio::test]
async fn failed_completion_cannot_abandon_recorded_resources() {
    let f = Fixture::new().await;
    let mut bot = f
        .service
        .claim(&f.bot_id, "worker", SystemTime::now())
        .await
        .unwrap()
        .unwrap();
    f.worker.mint_pair(&mut bot, false).await.unwrap();
    assert_eq!(
        f.service
            .complete(
                &mut bot,
                "worker",
                BotState::Failed {
                    reason: "failed".into()
                }
            )
            .await,
        Err(BotError::Conflict)
    );
    assert!(f.bot().await.work.is_some());
}

#[tokio::test]
async fn failed_bot_without_a_channel_refuses_actions_but_replays_creation() {
    use layer2_core::sandbox::agent_io::ApprovalOrigin;

    let f = Fixture::new().await;
    f.fail("verify", false);
    assert_eq!(f.worker.run(&f.bot_id).await, Err(BotError::Unavailable));
    f.ready().await;
    f.worker.run(&f.bot_id).await.unwrap();
    let failed = f.bot().await;
    assert!(matches!(failed.state, BotState::Failed { .. }));
    assert!(failed.resources.channel.is_none() && failed.work.is_none());
    let calls = f.provider.0.lock().unwrap().calls.clone();
    let owner = tests::caller("owner");
    let key = ApprovalOrigin::AgentKey {
        id: Some("decider".into()),
        sha256: Some("d".repeat(64)),
    };
    for origin in [ApprovalOrigin::Person, key] {
        origin
            .scope(async {
                for op in [BotOperation::Enable, BotOperation::Rotate] {
                    assert_eq!(
                        tests::request_operation(&f.service, &owner, &f.bot_id, op).await,
                        Err(BotError::Conflict)
                    );
                }
                let replay = f
                    .service
                    .create(&owner, "creation", failed.request.clone())
                    .await;
                assert_eq!(replay, Ok(failed.clone()));
            })
            .await;
    }
    let unidentified = ApprovalOrigin::AgentKey {
        id: None,
        sha256: Some("d".repeat(64)),
    };
    assert_eq!(
        unidentified
            .scope(tests::request_operation(
                &f.service,
                &owner,
                &f.bot_id,
                BotOperation::Enable
            ))
            .await,
        Err(BotError::Forbidden)
    );
    assert_eq!(f.bot().await, failed);
    assert_eq!(f.provider.0.lock().unwrap().calls, calls);
}

#[tokio::test]
async fn bound_bot_refuses_its_own_sandbox_key_for_grants_and_creation_replay() {
    use layer2_core::sandbox::{
        agent_io::ApprovalOrigin,
        binding::{BindingEnvironmentPlan, BindingProfilePlan, BindingStore, ProviderBinding},
        InMemorySandboxStore,
    };

    let f = Fixture::new().await;
    f.worker.run(&f.bot_id).await.unwrap();
    f.request_operation(BotOperation::Disable).await;
    f.worker.run(&f.bot_id).await.unwrap();
    let bot = f.bot().await;
    let channel = bot.resources.channel.as_ref().unwrap();
    let credentials = &bot.resources.credentials;
    let binding = ProviderBinding::new(
        channel.binding_id.clone(),
        layer2_core::SubjectId::new("manager"),
        BindingProfilePlan {
            owner: bot.owner.clone(),
            organization_owned: false,
            name: bot.request.name.clone(),
            profile_digest: format!("sha256:{}", bot.profiles.agent.digest),
            configuration_digest: None,
            queue_lifetime_seconds: None,
            session_affinity: Default::default(),
            environment: Some(BindingEnvironmentPlan {
                always_keep_alive: false,
                sandbox: bot.profiles.sandbox.content.clone(),
                workspace: bot.profiles.workspace.content.clone(),
            }),
            agent: bot.profiles.agent.content.clone(),
            honoured: vec![],
            refused: vec![],
        },
        credentials.agent_key_hash.clone().unwrap(),
        layer2_core::now_rfc3339(),
    )
    .unwrap();
    let origin = ApprovalOrigin::AgentKey {
        id: Some(credentials.agent_key_id.clone().unwrap()),
        sha256: Some(binding.key_sha256.clone()),
    };
    assert_eq!(binding.resource_owner(), bot.resource_owner());
    let bindings = Arc::new(InMemorySandboxStore::default());
    bindings.save_binding(None, binding).await.unwrap();
    let service = BotService::new(
        f.store.clone(),
        Arc::new(tests::Profiles),
        "registered".into(),
    )
    .with_bindings(bindings);
    let owner = tests::caller("owner");
    let replay = || service.create(&owner, "creation", bot.request.clone());
    assert_eq!(replay().await, Ok(bot.clone()));
    origin
        .scope(async {
            for op in [BotOperation::Enable, BotOperation::Rotate] {
                assert_eq!(
                    tests::request_operation(&service, &owner, &f.bot_id, op).await,
                    Err(BotError::Forbidden)
                );
            }
            assert_eq!(replay().await, Err(BotError::Forbidden));
        })
        .await;
    assert_eq!(f.bot().await, bot);
}

#[tokio::test]
async fn management_creation_survives_the_key_and_a_bound_bot_needs_origin_evidence() {
    use layer2_core::sandbox::agent_io::ApprovalOrigin;
    let origin = ApprovalOrigin::AgentKey {
        id: Some("decider".into()),
        sha256: Some("d".repeat(64)),
    };
    struct BaselineOnly;
    #[async_trait::async_trait]
    impl BotScopeAuthority for BaselineOnly {
        async fn check_bot_scope(
            &self,
            _: &layer2_core::SubjectId,
            _: &str,
            id: &str,
            services: &[layer2_core::ServiceId],
            requested: &[String],
        ) -> Result<(), BotError> {
            assert_eq!(id, "decider");
            assert_eq!(
                services,
                &[layer2_core::ServiceId::new("chrono-llm-public")]
            );
            if requested.is_empty() {
                Ok(())
            } else {
                Err(BotError::Forbidden)
            }
        }
    }
    let request = tests::input();
    let owner = tests::caller("owner");
    let store = Arc::new(InMemoryBotStore::default());
    let create = |baseline| {
        BotService::new(
            store.clone(),
            Arc::new(tests::Profiles),
            "registered".into(),
        )
        .with_creation_scope(Arc::new(BaselineOnly), baseline)
    };
    let login = uuid::Uuid::new_v4().to_string();
    let attempt = |service: Arc<BotService>| {
        let login = &login;
        let request = request.clone();
        let caller = &owner;
        origin.clone().scope(async move {
            service
                .create_with_credential(caller, Some(login), "creation", request)
                .await
        })
    };
    assert_eq!(attempt(create(vec![])).await, Err(BotError::Forbidden));
    assert!(store.pending(None, 10).await.unwrap().is_empty());
    let service = create(vec![layer2_core::ServiceId::new("chrono-llm-public")]);
    let created = attempt(service.clone()).await.unwrap();
    let provider = Arc::new(fixture::External::default());
    let worker = BotWorker::new(service.clone(), provider.clone(), "worker".into());
    let f = Fixture {
        store,
        service,
        provider,
        worker,
        bot_id: created.bot_id.clone(),
    };
    assert_eq!(created.ownership, None);
    assert!(!serde_json::to_string(&created).unwrap().contains("decider"));
    assert!(ApprovalOrigin::current().is_none());
    f.worker.run_due(&f.bot_id).await.unwrap();
    f.renewal_due().await;
    f.worker.run_due(&f.bot_id).await.unwrap();
    let active = f.bot().await;
    assert_eq!(active.state, BotState::Active);
    assert!(active.generation > created.generation);

    // A bound Bot cannot be granted work when its binding store is absent.
    origin
        .scope(async {
            let result = f.service.create(&owner, "creation", request).await;
            assert_eq!(result, Err(BotError::Unavailable));
            for op in [BotOperation::Enable, BotOperation::Rotate] {
                assert_eq!(
                    tests::request_operation(&f.service, &owner, &f.bot_id, op).await,
                    Err(BotError::Unavailable)
                );
            }
            assert_eq!(f.bot().await, active);
            f.request_operation(BotOperation::Disable).await;
        })
        .await;
    f.worker.run_due(&f.bot_id).await.unwrap();
    assert_eq!(f.bot().await.state, BotState::Disabled);
}
