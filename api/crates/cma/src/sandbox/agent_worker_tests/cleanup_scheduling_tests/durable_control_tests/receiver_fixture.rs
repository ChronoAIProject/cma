use super::*;
use layer3_adapter::hosted::{HostedBackend, HostedMutation, HostedMutationReceipt};
use layer3_adapter::provider::ProviderSandboxRequest;
use layer3_adapter::wire::{RequestFrame, ResponseFrame};

// Exercise real transport negotiation and exact-token receiver revocation.
pub(super) struct Receiver {
    _transport: Arc<layer3_adapter::hosted::ProviderHostedControlTransport>,
    pub(super) calls: Arc<AtomicUsize>,
    pub(super) wrong_ack: Arc<AtomicBool>,
}
pub(super) async fn receiver(
    authority: &Arc<Authority>,
) -> (Arc<Receiver>, Arc<AtomicBool>, tokio::task::JoinHandle<()>) {
    use axum::response::IntoResponse;
    use layer3_adapter::hosted::{HostedControlTransport, ProviderHostedControlTransport};
    use layer3_adapter::provider::SandboxClient;
    use layer3_adapter::wire::RequestFrame;
    let ack = Arc::new(AtomicBool::new(false));
    let flag = ack.clone();
    let wrong_ack = Arc::new(AtomicBool::new(false));
    let wrong = wrong_ack.clone();
    let expected = TransportAuthority::owner(authority.as_ref());
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let endpoint = address.clone();
    let router = Router::new()
        .route(
            "/v1/sandboxes/{runtime}/endpoints/{port}",
            axum::routing::get(move || {
                let endpoint = endpoint.clone();
                async move { axum::Json(json!({"endpoint":endpoint})) }
            }),
        )
        .route(
            "/runtime/agents/{agent}/manager-ownership/{action}",
            axum::routing::post(
                move |axum::extract::Path((_agent, action)): axum::extract::Path<(
                    String,
                    String,
                )>,
                      axum::Json(mut owner): axum::Json<TransportOwner>| {
                    let flag = flag.clone();
                    let count = count.clone();
                    let wrong = wrong.clone();
                    let expected = expected.clone();
                    async move {
                        if action == "revoke" {
                            assert_eq!(
                                owner, expected,
                                "revocation must carry the exact cancelled token"
                            );
                            count.fetch_add(1, Ordering::SeqCst);
                        }
                        if action == "revoke" && flag.load(Ordering::SeqCst) {
                            if wrong.load(Ordering::SeqCst) {
                                owner.epoch += 1;
                            }
                            axum::Json(OwnerAcknowledgement {
                                protocol: OWNER_PROTOCOL_VERSION,
                                owner,
                            })
                            .into_response()
                        } else {
                            axum::http::StatusCode::NOT_FOUND.into_response()
                        }
                    }
                },
            ),
        );
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let transport = Arc::new(
        ProviderHostedControlTransport::for_retained_opensandbox(SandboxClient::new(
            &address,
            "local-fixture-only",
        ))
        .unwrap(),
    );
    let request = RequestFrame::ListAgentFiles(layer3_adapter::AgentFileListRequest {
        owner_access: true,
        protected_paths: Vec::new(),
        sandbox_id: "local-sandbox".into(),
        runtime_generation: 1,
        boot_id: "local-boot".into(),
        path: String::new(),
    });
    let result = authority
        .run(transport.exchange(&RuntimeHandle("local-runtime".into()), request))
        .await;
    assert!(result.is_err() || result.unwrap().is_err());
    assert!(
        authority.receiver_cancelled(),
        "real failed negotiation must cancel authority"
    );
    println!(
        "AM503_RECEIVER {}",
        json!({"initial_challenge_http":404,"receiver_cancelled":true,"adapter":"ProviderHostedControlTransport"})
    );
    (
        Arc::new(Receiver {
            _transport: transport,
            calls,
            wrong_ack,
        }),
        ack,
        server,
    )
}

pub(super) struct RetryStopBackend(pub(super) InMemoryHostedBackend);

#[async_trait::async_trait]
impl HostedBackend for RetryStopBackend {
    async fn provision(
        &self,
        request: ProviderSandboxRequest,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        self.0.provision(request).await
    }

    async fn adopt(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
    ) -> layer3_adapter::Result<Option<layer3_adapter::RuntimeObservation>> {
        self.0.adopt(handle, request).await
    }

    async fn exchange(
        &self,
        handle: &RuntimeHandle,
        request: RequestFrame,
    ) -> layer3_adapter::Result<ResponseFrame> {
        self.0.exchange(handle, request).await
    }

    async fn exchange_mutation(
        &self,
        handle: &RuntimeHandle,
        request: &HostedMutation,
    ) -> layer3_adapter::Result<HostedMutationReceipt> {
        if matches!(request, HostedMutation::Stop(_)) {
            return Err(AdapterError::Unavailable(
                "fixture Stop receiver refusal".into(),
            ));
        }
        self.0.exchange_mutation(handle, request).await
    }

    async fn teardown(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        self.0.teardown(handle).await
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn scoped_stop_claim_consumes_inspection_retry_with_new_fence() {
    use super::ScopedDeleteFixture;
    use crate::sandbox::agent_worker::ScheduleOutcome;
    use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};
    use layer2_core::sandbox::store::{AgentStopRequest, AgentWorkerStore as _};
    use mongodb::bson::{doc, serialize_to_document, Bson, DateTime, Document};

    let fixture = ScopedDeleteFixture::new().await;
    let harness = &fixture.harness;
    let store = harness
        .store
        .as_ref()
        .clone()
        .with_agent_inspection_parking(true);
    let agent = harness.admit("stop-inspection-claim", Vec::new()).await;
    let candidate = fixture.candidate(&agent.id).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let ready = harness.stored(&agent.id).await;
    store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&ready),
            reason: AgentStopReason::Owner,
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap();

    let authority = fixture
        .coordinator
        .owned()
        .await
        .into_iter()
        .find(|authority| authority.token.agent_id == agent.id)
        .unwrap();
    let buckets = [candidate.shard_id];
    let scope = WorkScope {
        member_instance_id: &authority.token.instance_id,
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: candidate.placement_revision,
    };
    let first = authority
        .run(store.claim_scoped_agent_control(&scope, &candidate, SystemTime::now()))
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let (_, parent, _, _, lease, _, epoch) = first;
    let binding = parent.runtime.unwrap();
    let binding_bson = serialize_to_document(&binding).unwrap();
    let agents = fixture.database.collection::<Document>("agents");
    let by_id = doc! {"_id": agent.id.as_str()};
    assert_eq!(
        agents
            .update_one(
                by_id.clone(),
                doc! {"$set": {"runtime_inspection_park_v1": {
                    "id": "fixture-park",
                    "version": 1_i64,
                    "generation": 1_i64,
                    "operation": &lease.op_id,
                    "fence": i64::try_from(lease.op_fence).unwrap(),
                    "originating_fence": i64::try_from(lease.originating_fence()).unwrap(),
                    "binding": binding_bson.clone(),
                    "probe_at": DateTime::from_millis(lease.deadline_at_ms),
                }}}
            )
            .await
            .unwrap()
            .matched_count,
        1
    );

    let background_holds = std::collections::BTreeSet::from([agent.id.clone()]);
    let due = store
        .due_scoped_agent_controls(&scope, SystemTime::now(), 8, &background_holds)
        .await
        .unwrap();
    assert!(due.iter().all(|item| item.id != agent.id));
    assert_eq!(
        agents
            .update_one(
                by_id.clone(),
                doc! {"$set": {"runtime_inspection_park_v1.retry": true}}
            )
            .await
            .unwrap()
            .matched_count,
        1
    );
    let due = store
        .due_scoped_agent_controls(&scope, SystemTime::now(), 8, &background_holds)
        .await
        .unwrap();
    assert!(due.iter().any(|item| item.id == agent.id));
    assert!(authority
        .run(store.claim_scoped_agent_control(&scope, &candidate, SystemTime::now()))
        .await
        .unwrap()
        .unwrap()
        .is_none());
    assert_eq!(fixture.lease(&agent.id).await, lease);

    assert_eq!(
        agents
            .update_one(
                by_id,
                doc! {"$set": {"op_lease.lease_until_ms": 0_i64, "agent_manager_work_epoch": 0_i64}}
            )
            .await
            .unwrap()
            .matched_count,
        1
    );
    let (claimed, _, _, _, successor, _, retry_epoch) = authority
        .run(store.claim_scoped_agent_control(&scope, &candidate, SystemTime::now()))
        .await
        .unwrap()
        .unwrap()
        .unwrap();

    assert_eq!(successor.op_id, lease.op_id);
    assert_eq!(successor.op_fence, lease.op_fence + 1);
    assert_eq!(successor.originating_fence(), lease.originating_fence());
    assert_eq!(retry_epoch, epoch);
    let row = fixture.row(&agent.id).await;
    assert_eq!(
        row.get_i64("agent_manager_work_epoch").unwrap(),
        i64::try_from(epoch).unwrap()
    );
    let marker = row.get_document("runtime_inspection_park_v1").unwrap();
    let proof = row.get_document("runtime_inspection_claim_v1").unwrap();
    assert_ne!(marker.get_str("id").unwrap(), "fixture-park");
    assert_eq!(marker.get("id"), proof.get("id"));
    assert_eq!(proof.get("binding"), Some(&Bson::Document(binding_bson)));
    assert_eq!(
        marker.get_i64("fence").unwrap(),
        i64::try_from(successor.op_fence).unwrap()
    );
    assert!(marker.get_bool("retry_claimed").unwrap());
    assert!(authority
        .run(store.confirm_agent_inspection(&claimed, &lease, &binding))
        .await
        .unwrap()
        .is_err());
    authority
        .run(store.confirm_agent_inspection(&claimed, &successor, &binding))
        .await
        .unwrap()
        .unwrap();
    assert!(fixture
        .row(&agent.id)
        .await
        .get_document("runtime_inspection_park_v1")
        .unwrap()
        .get_bool("inspection_confirmed")
        .unwrap());
    fixture.database.drop().await.unwrap();
}

pub(super) async fn exercise_c5_stop_first_prompt_restart_without_conflict() {
    use crate::sandbox::agent_process_proof::RestartObservation;
    use layer2_core::sandbox::{AgentRestartControl, AgentRestartService};
    use layer2_core::{Authorization, Caller, Capability};

    let fixture = ScopedDeleteFixture::new().await;
    let harness = &fixture.harness;
    let admitted = fixture.admit_with_funded_prompt("stop-first-prompt").await;
    let candidate = fixture.candidate(&admitted.id).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let ready = harness.stored(&admitted.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    let native_id = ready.conversation.conversation_id.as_deref().unwrap();
    let commands = fixture.database.collection::<Document>("agent_commands");
    let command_filter = doc! {"agent_id": ready.id.as_str()};
    let first = commands
        .find_one(command_filter.clone())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        first.get_str("status"),
        Ok("pending_startup" | "queued" | "running")
    ));
    harness
        .store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&ready),
            reason: AgentStopReason::Owner,
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap();
    let stop = fixture.lease(&ready.id).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let stopped = harness.stored(&ready.id).await;
    assert_eq!(stopped.status, AgentStatus::Stopped);
    let ack = harness
        .store
        .read_owner_stop_acknowledgement(&stopped)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ack.conversation_id, native_id);
    assert_eq!(ack.stop.operation_id, stop.op_id);
    assert!(harness
        .backend
        .snapshot(&harness.runtime)
        .await
        .unwrap()
        .agents
        .is_empty());
    let settled = commands
        .find_one(command_filter.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(settled.get("_id"), first.get("_id"));
    assert_eq!(settled.get_str("status").ok(), Some("interrupted"));
    assert_eq!(
        settled
            .get_document("interruption")
            .unwrap()
            .get_str("op_id")
            .ok(),
        Some(stop.op_id.as_str())
    );

    let caller = Caller {
        subject: ready.owner.clone(),
        authorization: Authorization::new([Capability::UseOwnSandboxes]),
    };
    let service = AgentRestartService::new(
        harness.store.clone(),
        Arc::new(RestartObservation {
            store: harness.store.clone(),
        }),
    );
    let accepted = service
        .restart(&caller, &ready.id, "restart-first-prompt")
        .await
        .unwrap();
    let row = fixture.row(&ready.id).await;
    let predecessor = row.get_document("control_restart_predecessor_v1").unwrap();
    let stop_evidence = predecessor.get_document("stop_evidence").unwrap();
    let stored_stop = mongodb::bson::deserialize_from_document::<
        layer2_core::sandbox::store::AgentStopReceipt,
    >(stop_evidence.clone())
    .unwrap();
    assert_eq!(stored_stop, ack.stop);
    assert_eq!(predecessor.get_str("conversation_id").unwrap(), native_id);
    let restarting = harness.stored(&ready.id).await;
    let lease = fixture.lease(&ready.id).await;
    let receiver_requests = harness.backend.requests().await.len();
    assert_eq!(restarting.status, AgentStatus::Restarting);
    assert_eq!(
        service
            .restart(&caller, &ready.id, "restart-first-prompt")
            .await
            .unwrap(),
        accepted
    );
    assert_eq!(fixture.lease(&ready.id).await, lease);
    assert_eq!(harness.stored(&ready.id).await, restarting);
    assert_eq!(harness.backend.requests().await.len(), receiver_requests);
    let agents = fixture.database.collection::<Document>("agents");
    let filter = doc! {"_id": ready.id.as_str(), "op_lease.op_id": &lease.op_id};
    assert_eq!(
        agents
            .update_one(
                filter.clone(),
                doc! {"$unset": {"control_restart_predecessor_v1": ""}},
            )
            .await
            .unwrap()
            .modified_count,
        1
    );
    assert!(matches!(
        harness
            .store
            .scoped_restart_source(&restarting, &lease)
            .await,
        Err(SandboxStoreError::Conflict)
    ));
    assert_eq!(
        agents
            .update_one(
                filter,
                doc! {"$set": {"control_restart_predecessor_v1": predecessor}},
            )
            .await
            .unwrap()
            .modified_count,
        1
    );
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let restarted = harness.stored(&ready.id).await;
    assert_eq!(restarted.status, AgentStatus::Ready);
    assert_eq!(
        restarted.conversation.conversation_id.as_deref(),
        Some(native_id)
    );
    assert_eq!(
        restarted.conversation.runtime_generation,
        Some(accepted.next_incarnation)
    );
    assert_eq!(
        service
            .restart(&caller, &ready.id, "restart-first-prompt")
            .await
            .unwrap(),
        accepted
    );
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Idle);
    assert_eq!(harness.stored(&ready.id).await, restarted);
    assert_eq!(
        commands
            .count_documents(command_filter.clone())
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        commands.find_one(command_filter).await.unwrap(),
        Some(settled)
    );
    fixture.database.drop().await.unwrap();
}
