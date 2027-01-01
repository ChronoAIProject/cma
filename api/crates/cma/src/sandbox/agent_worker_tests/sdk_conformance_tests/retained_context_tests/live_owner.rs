use crate::sandbox::live_agents::AttachVerifiedRuntime;
use super::super::v2_tests::{context, Authority as CommandAuthority};
use super::*;
use crate::store::agent_access_requests::{
    AgentAccessDecision, AgentAccessPhase, AgentAccessRecord,
};
use layer2_core::resource_access::ResourceAccessService;
use layer2_core::sandbox::agent_access_tool::{AgentAccessProposal, AgentAccessRequester};
use layer2_core::sandbox::agent_io::{
    AgentAuthorizationRevision, AgentCommandService, CommandSubmission, CommandSubmissionSource,
};
use layer2_core::sandbox::store::AgentProvenanceStore;
use layer2_core::sandbox::{AgentCreationProvenance, AgentRuntimeConnection, AgentRuntimeError};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retained_context_live_owner_dispatches_the_keyed_access_notification_once() {
    live_owner_context_recovery(false).await;
    live_owner_context_recovery(true).await;
}

async fn live_owner_context_recovery(target_only: bool) {
    let mut fixture = Fixture::with_segment_adoption(
        Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
            .await
            .unwrap(),
        true,
    )
    .await;
    super::super::settings_replay_tests::install_mongo_worker(&mut fixture);
    let admitted = fixture.admit("live-owner-context", None).await;
    assert_eq!(
        fixture.run_startup(&admitted.id).await,
        ScheduleOutcome::Completed
    );
    let ready = fixture.stored(&admitted.id).await;
    let owner = fixture.authority(&ready).await;
    let ready = prepare_context_log(&fixture, &ready, &owner).await;
    let target = Harness::target(&ready);
    let store = fixture.harness.store.clone();
    let registry = fixture.harness.registry.clone();
    let native = Arc::new(NativeContext::default());
    let (recorder_feed, receive) = mpsc::channel(4);
    let writer = ConversationInputSender::spawn(1, {
        let native = native.clone();
        let recorder_feed = recorder_feed.clone();
        move |input| {
            assert!(
                !recorder_feed.is_closed(),
                "the recorder has not lost its stream"
            );
            native.apply(input);
            async { Err(AdapterError::Unavailable("refresh reply was lost".into())) }
        }
    })
    .with_settings_support(Arc::new(ContextSupport));
    let operations = if target_only {
        AgentOperationService::new(
            store.clone(),
            Arc::new(TargetOnlyReconnect(registry.clone())),
        )
    } else {
        AgentOperationService::new(store.clone(), registry.clone())
    };
    let previous = owner
        .run(async {
            let witness = store
                .read_runtime_attachment(&owner.token, None)
                .await
                .unwrap()
                .unwrap();
            let previous = registry
                .attach_verified_runtime(
                    &witness,
                    writer.clone(),
                    receive,
                    fixture.harness.updates.clone(),
                )
                .unwrap();
            assert!(matches!(
                operations
                    .refresh_managed_context(&ready.id, 1, GUIDANCE, &[])
                    .await,
                Err(layer2_core::sandbox::AgentOperationError::DeliveryAmbiguous { .. })
            ));
            previous
        })
        .await
        .unwrap();
    // Leave the original recorder feed alive until the reconnect request removes
    // the route. This makes the lost reply exercise the explicit reconnect.
    tokio::time::timeout(Duration::from_secs(5), async {
        while registry.published_attachment(&target).is_some() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the ambiguous write retires the original writer");
    drop(recorder_feed);
    let pending = fixture.stored(&ready.id).await;
    let operation = pending.conversation.operation.as_ref().unwrap();
    assert_eq!(operation.state, AgentOperationDelivery::RecoveryRequired);
    assert_eq!(native.effects.load(Ordering::SeqCst), 1);

    let sandbox = store.get_sandbox(&ready.sandbox_id).await.unwrap().unwrap();
    let creation = store
        .agent_provenance_snapshot(&ready.id)
        .await
        .unwrap()
        .creation_provenance(&ready.id)
        .unwrap();
    let notification = approved_notification(&pending, &sandbox, creation);
    let submission = CommandSubmission {
        agent_id: ready.id.clone(),
        command: notification.notification_command().unwrap(),
        idempotency_key: notification.notification_key(),
        expected_agent_revision: Some(pending.revision),
        requested_model: None,
    };
    let caller = context(&ready.owner);
    let authorizer = Arc::new(CommandAuthority(ready.owner.clone()));
    let commands = AgentCommandService::new(
        store.clone(),
        Arc::new(ResourceAccessService::new(
            store.clone(),
            authorizer.clone(),
        )),
        authorizer,
    );
    let admit = || {
        commands.admit(
            &caller,
            "local-sdk-conformance",
            CommandSubmissionSource::Api,
            submission.clone(),
        )
    };
    let receipt = admit().await.unwrap().receipt;
    let id = &receipt.command_id;
    let command_worker = command_worker_for_retained_startup(
        store.clone(),
        registry.clone(),
        &sandbox,
        &fixture.harness.workspace,
        &ready,
        &fixture.coordinator.instance_id,
    )
    .with_ownership(Some(fixture.coordinator.clone()));
    assert_eq!(
        store.get_command(id).await.unwrap().unwrap().status,
        AgentResponseStatus::Queued
    );
    command_worker.run_scheduled(id).await.unwrap();
    assert_eq!(
        store.get_command(id).await.unwrap().unwrap().status,
        AgentResponseStatus::Queued
    );

    let harness = &mut fixture.harness;
    harness.worker = AgentWorker::new(
        AgentWorkerDependencies {
            store: store.clone(),
            adapter: Arc::new(ContextReconnect {
                inner: harness.adapter.clone(),
                native: native.clone(),
                transient: false,
                revoke_on_receipt: None,
                choice_restore: RetainedChoiceRestore::NotAttempted,
                reload_refused: false,
                store: store.clone(),
                registry: registry.clone(),
                target: target.clone(),
                sequence: operation.sequence,
            }),
            skills: Arc::new(EmptyAgentSkillResolver),
            updates: harness.updates.clone(),
            operations: operations.clone(),
            registry: registry.clone(),
        },
        AgentWorkerConfig::new(fixture.coordinator.instance_id.clone(), DEPLOYMENT_ID)
            .with_ownership(Some(fixture.coordinator.clone()))
            .with_lazy_idle_attachments(Arc::new(OnDemandAttachments::new(Arc::default()))),
    );
    harness
        .worker
        .install_scoped_operations(
            ScopedAgentOperations {
                controls: harness.worker.mongo_controls(store.clone()),
                connections: harness.worker.scoped_connections(store.clone()),
            },
            store.scoped_agent_startup_writes().unwrap(),
            layer3_adapter::codex::CodexConfig::default(),
        )
        .unwrap();
    let installed = fixture.reconcile_connections().await;
    let recovered = fixture.stored(&ready.id).await;
    let settled = recovered.conversation.operation.unwrap();
    assert_eq!(settled.sequence, operation.sequence);
    assert_eq!(settled.state, AgentOperationDelivery::ExecutionObserved);
    assert_eq!(native.effects.load(Ordering::SeqCst), 1);
    if target_only {
        assert_eq!(
            installed, 0,
            "the previous target-only policy prevents publication"
        );
        assert!(registry.published_attachment(&target).is_none());
        command_worker.run_scheduled(id).await.unwrap();
        assert_eq!(native.prompts.load(Ordering::SeqCst), 0);
        assert_eq!(
            store.get_command(id).await.unwrap().unwrap().status,
            AgentResponseStatus::Queued
        );
    } else {
        assert_eq!(installed, 1, "the existing owner republishes the writer");
        let published = registry.published_attachment(&target).unwrap();
        assert_eq!(
            published.identity().authority_fence,
            previous.identity().authority_fence
        );
        assert_ne!(published.identity().nonce, previous.identity().nonce);
        let runtime = AgentRuntimeTarget {
            agent_id: target.agent_id.clone(),
            conversation_id: target.conversation_id.clone(),
            runtime_generation: target.runtime_generation,
        };
        assert!(matches!(
            owner
                .run(registry.reconnect_settings_writer(&runtime, &writer))
                .await
                .unwrap(),
            Err(AgentRuntimeError::StaleGeneration)
        ));
        assert_eq!(
            registry.published_attachment(&target).unwrap().identity(),
            published.identity()
        );
        assert_eq!(admit().await.unwrap().receipt, receipt);
        command_worker.run_scheduled(id).await.unwrap();
        command_worker.run_scheduled(id).await.unwrap();
        let sent = store.get_command(id).await.unwrap().unwrap();
        let turn = sent
            .work
            .dispatch
            .expect("the notification reached the writer")
            .turn_sequence;
        let logs = store
            .agent_log(&ready.id, pending.conversation.last_seq, 64)
            .await
            .unwrap();
        assert_eq!(
            logs.iter()
                .filter(|entry| matches!(&entry.kind,
                    AgentLogKind::TurnStarted { turn_sequence, .. } if *turn_sequence == turn
                ))
                .count(),
            1
        );
        assert_eq!(native.prompts.load(Ordering::SeqCst), 1);
        assert_eq!(native.effects.load(Ordering::SeqCst), 1);
    }
    assert_eq!(fixture.authority(&ready).await.token, owner.token);
    assert!(fixture.command(&ready).await.is_some());
    fixture.database.drop().await.unwrap();
}

// The default writer-reconnect port delegates to the target-only request.
// Exercise the former retirement policy with the same production sweep.
struct TargetOnlyReconnect(Arc<LiveAgentRegistry>);

#[async_trait::async_trait]
impl AgentRuntimeRegistry for TargetOnlyReconnect {
    async fn resolve(
        &self,
        target: &AgentRuntimeTarget,
    ) -> Result<AgentRuntimeConnection, AgentRuntimeError> {
        AgentRuntimeRegistry::resolve(self.0.as_ref(), target).await
    }

    async fn request_reconnect(
        &self,
        target: &AgentRuntimeTarget,
    ) -> Result<(), AgentRuntimeError> {
        self.0.request_reconnect(target).await
    }

    async fn fence(&self, agent: &AgentId, fence: u64) -> Result<(), AgentRuntimeError> {
        AgentRuntimeRegistry::fence(self.0.as_ref(), agent, fence).await
    }
}

fn approved_notification(
    agent: &Agent,
    sandbox: &Sandbox,
    creation: AgentCreationProvenance,
) -> AgentAccessRecord {
    let service = "example-service";
    let at = layer2_core::now_rfc3339();
    AgentAccessRecord {
        scope_mode: Default::default(),
        expected_scope_revision: None,
        catalog_bindings: None,
        conversation_sequence: None,
        id: format!("aar_{}", "a".repeat(64)),
        requester: AgentAccessRequester {
            agent_id: agent.id.clone(),
            owner: agent.owner.clone(),
            sandbox_id: sandbox.id.clone(),
            conversation: agent.conversation.conversation_id.clone().unwrap(),
            runtime: sandbox.runtime.clone().unwrap(),
            creation,
        },
        proposal: AgentAccessProposal {
            retry_of: None,
            request_key: "context-notification".into(),
            services: vec![service.into()],
            reason: "Use the approved test service".into(),
        },
        body_sha256: "b".repeat(64),
        phase: AgentAccessPhase::Notifying,
        decision: Some(AgentAccessDecision::Approved {
            command_key_hash: "c".repeat(64),
            services: vec![layer2_core::ServiceId::new(service)],
            connection: None,
            connection_binding: None,
            authorization: AgentAuthorizationRevision {
                replay_principal: None,
                authority_id: "personal:owner".into(),
                policy_revision: 1,
                grant_revision: None,
            },
        }),
        lease: None,
        progress: Default::default(),
        approved_at: Some(at.clone()),
        retry_at: 0,
        created_at: at.clone(),
        updated_at: at,
        revision: 1,
        error: None,
    }
}
