use super::*;
use crate::agent_manager::relay::tests::Instance;
use layer2_core::sandbox::{Agent, AgentStatus};

pub(super) fn workers_with_renewal(
    harness: &Harness,
    instances: &[Instance],
    renewable: bool,
) -> Vec<(Arc<SandboxWorker>, Arc<LiveAgentRegistry>)> {
    instances
        .iter()
        .enumerate()
        .map(|(index, instance)| {
            let registry = Arc::new(LiveAgentRegistry::default());
            registry.install_ownership(instance.coordinator.clone());
            let worker = SandboxWorker::new(
                SandboxWorkerDependencies {
                    store: harness.store.clone(),
                    adapter: harness.adapter.clone(),
                    credentials: harness.credentials.clone(),
                    workspaces: Arc::new(WorkspaceRecorder {
                        actions: harness.actions.clone(),
                    }),
                    registry: registry.clone(),
                    updates: DurableAgentUpdateRecorder::new(harness.store.clone()),
                    operations: AgentOperationService::new(harness.store.clone(), registry.clone()),
                },
                SandboxWorkerConfig::new(
                    format!("replica-{index}"),
                    "test",
                    runtime_image(),
                    harness.policy.clone(),
                )
                .with_replicas(renewable),
            );
            (worker, registry)
        })
        .collect()
}

#[tokio::test]
async fn unchanged_retained_dispatch_replays_and_only_acknowledges_its_original_tombstones() {
    let original = SandboxWorker::retained_reopen_agent_fixture().await;
    SandboxWorker::verify_retained_batch_retry_fixture(&original, false).await;
}

mod b3b_mongo_contracts {
    use super::super::checkpoint_maintenance_tests::verify_offline_export_in_mongo;
    use super::*;
    use crate::sandbox::worker::fenced_timeout::{
        Confirmed, OperationContext, OperationResource, QuiescenceTarget,
    };
    use crate::store::MongoSandboxStore;
    use layer2_core::sandbox::agent_io::{
        AdmittedAgentCommand, AgentCommand, AgentCommandStore, AgentCommandWorkerStore,
        AgentContent, CommandClaimRequest,
    };
    use layer2_core::sandbox::store::{AgentLogStore as _, AgentStore as _};
    use layer2_core::sandbox::AgentLogKind;
    use layer3_adapter::wire::v4::{RetainedDirectoryTombstone, RuntimeIdentity};
    use layer3_adapter::{
        ContentBlock, ConversationInput, ConversationInputSender, PromptIdentity,
    };
    use mongodb::bson::{doc, Bson, Document};
    use mongodb::Client;

    async fn database(case: &str) -> (Client, String) {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI")
            .expect("CHRONO_TEST_MONGODB_URI must name a disposable replica set");
        let client = Client::with_uri_str(uri)
            .await
            .expect("parse Mongo fixture URI");
        let database = format!("b3b_{case}_{}", mongodb::bson::oid::ObjectId::new());
        (client, database)
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn b3b_batch_reopen_replays_lost_receipt_without_a_second_input() {
        verify_batch_publication_in_mongo(false).await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn b3b_batch_publication_refuses_replaced_owner_and_preserves_history() {
        verify_batch_publication_in_mongo(true).await;
    }

    async fn verify_batch_publication_in_mongo(replace_owner: bool) {
        let (client, name) = database("batch_reopen").await;
        let peer = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
            .await
            .unwrap();
        let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
        let readback = Arc::new(MongoSandboxStore::open(&peer, &name).await.unwrap());
        let at = layer2_core::now_rfc3339();
        let (reviving, lease, original, parked, requested) = store.admit_reopen_fixture(&at).await;
        let original_log = readback.agent_log(&original.id, 0, 10).await.unwrap();
        assert_eq!(original_log.len() as u64, original.conversation.last_seq);
        let command_id = &parked.receipt.envelope.command_id;
        let retained = reviving.retained_runtime_binding().unwrap();
        let handle = RuntimeHandle::new(retained.runtime_id.clone());
        let runtime = RuntimeIdentity {
            sandbox_id: reviving.id.to_string(),
            generation: reviving.lifecycle.runtime_generation_high_water,
            home_identity: reviving
                .retained_home_recovery()
                .unwrap()
                .home_identity
                .clone(),
            boot_id: "b".repeat(32),
        };
        let ctx = OperationContext {
            sandbox_id: reviving.id.clone(),
            resource: OperationResource::Sandbox,
            lease,
            owner_epoch: 1,
            runtime_generation: runtime.generation,
            attempt: 0,
            quiescence_target: QuiescenceTarget::Allocation {
                allocation_id: handle.0.clone(),
                claim: None,
                controller: None,
            },
        };
        let tombstone = requested.first().unwrap();
        let later = RetainedDirectoryTombstone {
            incarnation_id: "wkt_later".into(),
            ..tombstone.clone()
        };
        let original_entry = mongodb::bson::serialize_to_document(tombstone).unwrap();
        let later_entry = mongodb::bson::serialize_to_document(&later).unwrap();
        let filter = doc! { "_id": reviving.id.as_str() };

        let adapter = Arc::new(SandboxWorker::retained_reopen_fixture_runtime(
            runtime.clone(),
            !replace_owner,
        ));
        let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
        let registry = Arc::new(LiveAgentRegistry::default());
        let worker = SandboxWorker::new(
            SandboxWorkerDependencies {
                store: store.clone(),
                adapter: adapter.clone(),
                credentials: harness.credentials,
                workspaces: Arc::new(WorkspaceRecorder {
                    actions: harness.actions.clone(),
                }),
                registry: registry.clone(),
                updates: DurableAgentUpdateRecorder::new(store.clone()),
                operations: AgentOperationService::new(store.clone(), registry),
            },
            SandboxWorkerConfig::new("fixture-member", "test", runtime_image(), harness.policy),
        );
        let now_ms = layer2_core::sandbox::store::runtime_migration_now_ms().unwrap();
        let observed = adapter.status().unwrap();
        let batch = |agent: &Agent| {
            SandboxWorker::retained_reopen_fixture_batch(
                &ctx.lease,
                runtime.clone(),
                agent,
                requested.clone(),
                now_ms,
            )
        };
        let dispatch = worker.dispatch_retained_reopen(
            &store,
            &ctx,
            &reviving,
            &handle,
            &observed,
            batch(&original),
        );
        let (first, successor) = if replace_owner {
            let (first, successor) = tokio::time::timeout(Duration::from_secs(15), async {
                tokio::join!(
                    dispatch,
                    adapter.before_releasing_reply(
                        readback.replace_reopen_fixture_owner(&reviving, &ctx.lease),
                    )
                )
            })
            .await
            .expect("replace the owner while the old receipt is in flight");
            (first, Some(successor))
        } else {
            (dispatch.await, None)
        };

        let peer_sandboxes = peer.database(&name).collection::<Document>("sandboxes");
        assert_eq!(
            peer_sandboxes
                .update_one(
                    filter.clone(),
                    doc! {
                        "$push": { "pending_dir_tombstones": &later_entry },
                    }
                )
                .await
                .unwrap()
                .matched_count,
            1
        );

        if let Some(successor) = successor {
            let outstanding = first.unwrap();
            assert!(matches!(
                outstanding
                    .publish(&store, &ctx, now_ms, &at)
                    .await
                    .unwrap(),
                Confirmed::StaleFence
            ));
            assert_eq!(
                readback.get_agent(&original.id).await.unwrap(),
                Some(original.clone())
            );
            assert_eq!(
                readback.agent_log(&original.id, 0, 10).await.unwrap(),
                original_log
            );
            assert_eq!(
                readback.get_command(command_id).await.unwrap(),
                Some(parked)
            );
            assert_eq!(
                readback
                    .get_sandbox(&reviving.id)
                    .await
                    .unwrap()
                    .unwrap()
                    .status,
                SandboxStatus::Reviving
            );
            let row = peer_sandboxes.find_one(filter).await.unwrap().unwrap();
            assert_eq!(row.get_i64("owner_epoch").unwrap(), 2);
            assert_eq!(
                row.get_document("op_lease").unwrap(),
                &mongodb::bson::serialize_to_document(&successor).unwrap()
            );
            assert_eq!(
                row.get_array("pending_dir_tombstones").unwrap(),
                &vec![Bson::Document(original_entry), Bson::Document(later_entry)]
            );
        } else {
            assert!(matches!(
                first,
                Err(layer3_adapter::AdapterError::Unavailable(_))
            ));
            assert_eq!(
                readback.get_command(command_id).await.unwrap().as_ref(),
                Some(&parked)
            );
            let original_position = readback.get_agent(&original.id).await.unwrap().unwrap();
            assert_eq!(original_position, original);
            assert_eq!(
                readback.agent_log(&original.id, 0, 10).await.unwrap(),
                original_log
            );
            let retry = worker
                .dispatch_retained_reopen(
                    &readback,
                    &ctx,
                    &reviving,
                    &handle,
                    &observed,
                    batch(&original_position),
                )
                .await
                .unwrap();
            let duplicate = worker
                .dispatch_retained_reopen(
                    &readback,
                    &ctx,
                    &reviving,
                    &handle,
                    &observed,
                    batch(&original_position),
                )
                .await
                .unwrap();
            assert!(matches!(
                retry.publish(&readback, &ctx, now_ms, &at).await.unwrap(),
                Confirmed::Applied(())
            ));
            assert!(matches!(
                duplicate.publish(&store, &ctx, now_ms, &at).await.unwrap(),
                Confirmed::Replayed(())
            ));
            let parent = store.get_sandbox(&reviving.id).await.unwrap().unwrap();
            assert_eq!(parent.status, SandboxStatus::Active);
            assert_eq!(parent.runtime.unwrap().boot_id, Some(runtime.boot_id));
            let agent = store.get_agent(&original.id).await.unwrap().unwrap();
            assert_eq!(
                agent.conversation.conversation_id,
                original.conversation.conversation_id
            );
            assert_eq!(
                agent.conversation.last_seq,
                original.conversation.last_seq + 2
            );
            assert_eq!(
                agent.conversation.runtime_generation,
                Some(runtime.generation)
            );
            let published_log = store.agent_log(&agent.id, 0, 10).await.unwrap();
            let (retained, appended) = published_log.split_at(original_log.len());
            assert_eq!(retained, original_log.as_slice());
            assert!(matches!(
                appended,
                [opened, changed] if matches!(
                    &opened.kind,
                    AgentLogKind::ConversationOpened { conversation_id, runtime_generation }
                        if Some(conversation_id) == original.conversation.conversation_id.as_ref()
                            && *runtime_generation == runtime.generation
                ) && matches!(
                    &changed.kind,
                    AgentLogKind::StatusChanged { from: AgentStatus::Paused, to: AgentStatus::Ready }
                )
            ));
            let events = store.sandbox_events(&reviving.id, 0, 25).await.unwrap();
            assert_eq!(
                events
                    .iter()
                    .filter(|event| matches!(event.kind, SandboxEventKind::Revived))
                    .count(),
                1
            );
            let runnable = store.get_command(command_id).await.unwrap().unwrap();
            assert_eq!(runnable.receipt, parked.receipt);
            assert_eq!(runnable.revision, parked.revision + 1);
            let row = peer_sandboxes.find_one(filter).await.unwrap().unwrap();
            assert_eq!(
                row.get_array("pending_dir_tombstones").unwrap(),
                &vec![Bson::Document(later_entry)]
            );
            deliver_reopened_command_once(&store, &readback, &agent, &runnable).await;
        }
        assert_eq!(adapter.executions(), 1);
        client.database(&name).drop().await.unwrap();
    }

    async fn deliver_reopened_command_once(
        store: &Arc<MongoSandboxStore>,
        peer: &Arc<MongoSandboxStore>,
        agent: &Agent,
        command: &AdmittedAgentCommand,
    ) {
        let id = &command.receipt.envelope.command_id;
        let claim = |holder: &str| CommandClaimRequest {
            agent_id: agent.id.clone(),
            holder: holder.to_owned(),
            now: layer2_core::now_rfc3339(),
            expires_at: rfc3339_at(SystemTime::now() + Duration::from_secs(30)),
        };
        let claimed = store
            .claim_observed_command(claim("first-delivery"), id, command.revision)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(claimed.receipt, command.receipt);
        assert!(peer
            .claim_observed_command(claim("duplicate-delivery"), id, command.revision)
            .await
            .unwrap()
            .is_none());

        let inputs = Arc::new(Mutex::new(Vec::new()));
        let receiver = inputs.clone();
        let input = ConversationInputSender::spawn(4, move |input| {
            receiver.lock().unwrap().push(input);
            async { Ok(()) }
        });
        let (_updates, updates) = tokio::sync::mpsc::channel(4);
        let registry = Arc::new(LiveAgentRegistry::default());
        let attachment = registry
            .attach(
                agent.id.clone(),
                agent.conversation.conversation_id.clone().unwrap(),
                agent.conversation.runtime_generation.unwrap(),
                agent.work.next_fence,
                agent.capabilities.clone(),
                input,
                updates,
                DurableAgentUpdateRecorder::new(store.clone()),
            )
            .unwrap();
        registry.publish_and_activate(&attachment).unwrap();
        let service = AgentOperationService::new(store.clone(), registry);
        let owner = caller(agent.owner.as_str(), [Capability::UseOwnSandboxes]);
        service
            .execute_claimed_command(&owner, &claimed)
            .await
            .unwrap();
        let _ = service.execute_claimed_command(&owner, &claimed).await;
        let delivered = peer.get_command(id).await.unwrap().unwrap();
        assert_eq!(delivered.receipt, command.receipt);
        let dispatch = delivered.work.dispatch.as_ref().unwrap();
        assert_eq!(dispatch.claim.command_id, *id);
        let expected_id = PromptIdentity::new(
            agent.conversation.conversation_id.as_deref().unwrap(),
            dispatch.runtime_generation,
            dispatch.turn_sequence,
        );
        let AgentCommand::Message { input, .. } = &command.receipt.envelope.command else {
            panic!("the parked command must be a message");
        };
        let [AgentContent::Text {
            text: expected_text,
        }] = input.content.as_slice()
        else {
            panic!("the original command must contain one text input");
        };
        let sent = inputs.lock().unwrap();
        let [ConversationInput::RecoverablePrompt { content, prompt_id }] = sent.as_slice() else {
            panic!("expected exactly one recoverable prompt");
        };
        assert_eq!(*prompt_id, expected_id);
        let [ContentBlock::Text(text)] = content.as_slice() else {
            panic!("the retained input must contain its original text");
        };
        assert_eq!(&text.text, expected_text);
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn b3b_offline_snapshot_export_keeps_receipt_and_deletion_proof() {
        let (client, database) = database("export").await;
        verify_offline_export_in_mongo(&client, &database).await;
        client.database(&database).drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn b3b_snapshot_archive_retries_and_preserves_read_only_history() {
        let (client, database) = database("archive_retry").await;
        let store = crate::store::MongoCheckpointObjectStore::open(&client, &database)
            .await
            .unwrap();
        store.verify_export_retry_fixture().await;
        client.database(&database).drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn b3b_snapshot_export_reuses_one_archive_with_a_receipt_per_claim() {
        let (client, database) = database("archive_reuse").await;
        let store = crate::store::MongoCheckpointObjectStore::open(&client, &database)
            .await
            .unwrap();
        store.verify_shared_archive_receipts().await;
        client.database(&database).drop().await.unwrap();
    }
}

impl SandboxWorker {
    pub(in crate::sandbox) async fn retained_reopen_agent_fixture() -> Agent {
        let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
        let sandbox = harness.create().await;
        let mut agent = lifecycle_queue_tests::ready_agent(&sandbox, start_time(&sandbox));
        agent.status = AgentStatus::Paused;
        agent.conversation.last_seq = 33;
        agent
    }
}
