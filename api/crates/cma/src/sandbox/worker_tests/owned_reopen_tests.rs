use super::*;
use crate::agent_manager::relay::tests::Instance;
use crate::sandbox::worker_tests::lifecycle_queue_tests::retained_provider_fixture::retained_dispatch_fixture_scope;
use layer2_core::sandbox::{Agent, AgentStatus};

#[tokio::test]
async fn lifecycle_worker_future_stays_within_the_stack_budget() {
    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let created = harness.create().await;
    let future = harness.worker.run_one(&created.id, start_time(&created));
    let bytes = std::mem::size_of_val(&future);
    assert!(bytes <= 64 * 1024, "worker future occupies {bytes} bytes");
}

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
    use super::*;
    use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
    use crate::sandbox::worker::lifecycle::native_pause_revive::RetainedReviveBatch;
    use crate::sandbox::worker::lifecycle::reopen_owned::RetainedReopenBatch;
    use crate::store::MongoSandboxStore;
    use futures_util::future::LocalBoxFuture;
    use layer2_core::sandbox::agent_io::{
        AdmittedAgentCommand, AgentCommand, AgentCommandStore, AgentCommandWorkerStore,
        AgentContent, CommandClaimRequest,
    };
    use layer2_core::sandbox::store::{AgentLogStore as _, AgentStore as _};
    use layer2_core::sandbox::{AgentLogEntry, AgentLogKind};
    use layer3_adapter::wire::v4::{RetainedDirectoryTombstone, RuntimeIdentity};
    use layer3_adapter::{
        ContentBlock, ConversationInput, ConversationInputSender, PromptIdentity, RuntimeStatus,
    };
    use mongodb::bson::{doc, Bson, Document};
    use mongodb::Client;

    /// A placed batch dispatch's result, whose receipt is published later.
    type Dispatched = layer3_adapter::Result<RetainedReviveBatch>;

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
        let (client, name, executions, store, readback, agent, runnable) =
            batch_reopen_replay_phase().await;
        let claimed = claim_reopened_command_phase(&store, &readback, &agent, &runnable).await;
        let inputs = deliver_claimed_command_phase(&store, &agent, &claimed).await;
        verify_delivered_command_phase(&readback, &agent, &runnable, inputs).await;
        assert_eq!(executions(), 1);
        drop_database_phase(client, name).await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn b3b_batch_publication_refuses_replaced_owner_and_preserves_history() {
        Box::pin(verify_batch_publication_refuses_replaced_owner()).await;
    }

    /// The admitted Revive records shared by both batch publication scenarios.
    struct BatchFixture {
        peer: Client,
        store: Arc<MongoSandboxStore>,
        readback: Arc<MongoSandboxStore>,
        at: String,
        reviving: Sandbox,
        original: Agent,
        parked: AdmittedAgentCommand,
        requested: Vec<RetainedDirectoryTombstone>,
        handle: RuntimeHandle,
        runtime: RuntimeIdentity,
        ctx: OperationContext,
        original_entry: Document,
        later_entry: Document,
        filter: Document,
    }

    /// Build the shared Mongo fixture in this synchronous frame, so each
    /// scenario's poll frame keeps only the heap pointer.
    fn batch_publication_fixture() -> LocalBoxFuture<'static, (Client, String, BatchFixture)> {
        Box::pin(admit_batch_publication_fixture())
    }

    async fn admit_batch_publication_fixture() -> (Client, String, BatchFixture) {
        let (client, name) = database("batch_reopen").await;
        let peer = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
            .await
            .unwrap();
        let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
        let readback = Arc::new(MongoSandboxStore::open(&peer, &name).await.unwrap());
        let at = layer2_core::now_rfc3339();
        let (reviving, lease, mut original, parked, requested) =
            store.admit_reopen_fixture(&at).await;
        original.hydrate_operation_lease(Some(lease.clone()));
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
        let ctx = store
            .read_admitted_sandbox_operation(
                &reviving.id,
                layer2_core::sandbox_shard_id(reviving.id.as_str()),
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(ctx.lease, lease);
        let tombstone = requested.first().unwrap();
        let later = RetainedDirectoryTombstone {
            incarnation_id: "wkt_later".into(),
            ..tombstone.clone()
        };
        let original_entry = mongodb::bson::serialize_to_document(tombstone).unwrap();
        let later_entry = mongodb::bson::serialize_to_document(&later).unwrap();
        let filter = doc! { "_id": reviving.id.as_str() };
        (
            client,
            name,
            BatchFixture {
                peer,
                store,
                readback,
                at,
                reviving,
                original,
                parked,
                requested,
                handle,
                runtime,
                ctx,
                original_entry,
                later_entry,
                filter,
            },
        )
    }

    /// Build the worker dependency harness outside the scenario's poll frame.
    fn batch_harness() -> LocalBoxFuture<'static, Harness> {
        Box::pin(Harness::new(Vec::new(), 0, Duration::from_secs(60)))
    }

    fn reopen_dispatch<'a>(
        worker: &'a SandboxWorker,
        store: &'a MongoSandboxStore,
        ctx: &'a OperationContext,
        sandbox: &'a Sandbox,
        handle: &'a RuntimeHandle,
        observed: &'a RuntimeStatus,
        batch: RetainedReopenBatch,
    ) -> LocalBoxFuture<'a, Dispatched> {
        Box::pin(worker.dispatch_retained_reopen(store, ctx, sandbox, handle, observed, batch))
    }

    /// Build the placed batch dispatch in this synchronous frame, so the
    /// scenario's poll frame keeps only the heap pointer.
    fn placed_dispatch<'a>(
        store: &'a MongoSandboxStore,
        ctx: &'a OperationContext,
        worker: &'a SandboxWorker,
        sandbox: &'a Sandbox,
        handle: &'a RuntimeHandle,
        observed: &'a RuntimeStatus,
        batch: RetainedReopenBatch,
    ) -> LocalBoxFuture<'a, Dispatched> {
        let effect = reopen_dispatch(worker, store, ctx, sandbox, handle, observed, batch);
        Box::pin(retained_dispatch_fixture_scope(store, ctx, effect))
    }

    /// Build the receipt publication in this synchronous frame, so the
    /// caller's poll frame keeps only the heap pointer.
    fn publication<'a>(
        receipt: RetainedReviveBatch,
        store: &'a MongoSandboxStore,
        ctx: &'a OperationContext,
        now_ms: i64,
        at: &'a str,
    ) -> LocalBoxFuture<'a, Result<Confirmed<()>, SandboxStoreError>> {
        Box::pin(receipt.publish(store, ctx, now_ms, at))
    }

    /// Build the owner-replacement race in this synchronous frame. Both
    /// operands are already heap pinned, so the race keeps only pointers.
    fn replacement_race<'a>(
        dispatch: LocalBoxFuture<'a, Dispatched>,
        replacement: LocalBoxFuture<'a, ActiveOpLease>,
    ) -> LocalBoxFuture<'a, Result<(Dispatched, ActiveOpLease), tokio::time::error::Elapsed>> {
        Box::pin(tokio::time::timeout(Duration::from_secs(15), async move {
            tokio::join!(dispatch, replacement)
        }))
    }

    /// Build the replay phase in this synchronous frame so its setup and worker
    /// locals leave the stack before reopened command delivery starts.
    fn batch_reopen_replay_phase() -> LocalBoxFuture<
        'static,
        (
            Client,
            String,
            Box<dyn Fn() -> usize>,
            Arc<MongoSandboxStore>,
            Arc<MongoSandboxStore>,
            Agent,
            AdmittedAgentCommand,
        ),
    > {
        Box::pin(verify_batch_reopen_replays_lost_receipt())
    }

    fn claim_reopened_command_phase<'a>(
        store: &'a Arc<MongoSandboxStore>,
        peer: &'a Arc<MongoSandboxStore>,
        agent: &'a Agent,
        command: &'a AdmittedAgentCommand,
    ) -> LocalBoxFuture<'a, AdmittedAgentCommand> {
        Box::pin(claim_reopened_command_once(store, peer, agent, command))
    }

    fn deliver_claimed_command_phase<'a>(
        store: &'a Arc<MongoSandboxStore>,
        agent: &'a Agent,
        claimed: &'a AdmittedAgentCommand,
    ) -> LocalBoxFuture<'a, Arc<Mutex<Vec<ConversationInput>>>> {
        Box::pin(deliver_claimed_command_once(store, agent, claimed))
    }

    fn verify_delivered_command_phase<'a>(
        peer: &'a Arc<MongoSandboxStore>,
        agent: &'a Agent,
        command: &'a AdmittedAgentCommand,
        inputs: Arc<Mutex<Vec<ConversationInput>>>,
    ) -> LocalBoxFuture<'a, ()> {
        Box::pin(verify_delivered_command_once(peer, agent, command, inputs))
    }

    fn drop_database_phase(client: Client, name: String) -> LocalBoxFuture<'static, ()> {
        Box::pin(async move {
            client.database(&name).drop().await.unwrap();
        })
    }

    async fn verify_batch_publication_refuses_replaced_owner() {
        let (client, name, fixture) = batch_publication_fixture().await;
        let adapter = Arc::new(SandboxWorker::retained_reopen_fixture_runtime(
            fixture.runtime.clone(),
            false,
        ));
        let harness = batch_harness().await;
        let registry = Arc::new(LiveAgentRegistry::default());
        let worker = SandboxWorker::new(
            SandboxWorkerDependencies {
                store: fixture.store.clone(),
                adapter: adapter.clone(),
                credentials: harness.credentials,
                workspaces: Arc::new(WorkspaceRecorder {
                    actions: harness.actions.clone(),
                }),
                registry: registry.clone(),
            },
            SandboxWorkerConfig::new("fixture-member", "test", runtime_image(), harness.policy),
        );
        let now_ms = layer2_core::sandbox::store::runtime_migration_now_ms().unwrap();
        let observed = adapter.status().unwrap();
        let dispatch = placed_dispatch(
            &fixture.store,
            &fixture.ctx,
            &worker,
            &fixture.reviving,
            &fixture.handle,
            &observed,
            SandboxWorker::retained_reopen_fixture_batch(
                &fixture.ctx.lease,
                fixture.runtime.clone(),
                &fixture.original,
                fixture.requested.clone(),
                now_ms,
            ),
        );
        // The receiver fixture's type is private to its module, so this
        // closure is the synchronous frame that builds and pins the held
        // owner replacement.
        let hold_replacement = || {
            Box::pin(
                adapter.before_releasing_reply(
                    fixture
                        .readback
                        .replace_reopen_fixture_owner(&fixture.reviving, &fixture.ctx.lease),
                ),
            )
        };
        let (first, successor) = replacement_race(dispatch, hold_replacement())
            .await
            .expect("replace the owner while the old receipt is in flight");
        stale_receipt_refusal(fixture, &name, first, successor, now_ms).await;
        assert_eq!(adapter.executions(), 1);
        client.database(&name).drop().await.unwrap();
    }

    /// Start the stale receipt refusal and history readback from this
    /// synchronous frame, after the race has left the stack.
    fn stale_receipt_refusal(
        fixture: BatchFixture,
        name: &str,
        first: Dispatched,
        successor: ActiveOpLease,
        now_ms: i64,
    ) -> LocalBoxFuture<'_, ()> {
        Box::pin(verify_stale_receipt_refusal(
            fixture, name, first, successor, now_ms,
        ))
    }

    async fn verify_stale_receipt_refusal(
        fixture: BatchFixture,
        name: &str,
        first: Dispatched,
        successor: ActiveOpLease,
        now_ms: i64,
    ) {
        let BatchFixture {
            peer,
            store,
            readback,
            at,
            reviving,
            original,
            parked,
            ctx,
            original_entry,
            later_entry,
            filter,
            ..
        } = fixture;
        let command_id = &parked.receipt.envelope.command_id;
        let peer_sandboxes = peer.database(name).collection::<Document>("sandboxes");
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

        let outstanding = first.unwrap();
        assert!(matches!(
            publication(outstanding, &store, &ctx, now_ms, &at)
                .await
                .unwrap(),
            Confirmed::StaleFence
        ));
        assert_eq!(
            readback.get_agent(&original.id).await.unwrap(),
            Some(original)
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
    }

    async fn verify_batch_reopen_replays_lost_receipt() -> (
        Client,
        String,
        Box<dyn Fn() -> usize>,
        Arc<MongoSandboxStore>,
        Arc<MongoSandboxStore>,
        Agent,
        AdmittedAgentCommand,
    ) {
        let (client, name, fixture) = batch_publication_fixture().await;
        let adapter = Arc::new(SandboxWorker::retained_reopen_fixture_runtime(
            fixture.runtime.clone(),
            true,
        ));
        let harness = batch_harness().await;
        let registry = Arc::new(LiveAgentRegistry::default());
        let worker = SandboxWorker::new(
            SandboxWorkerDependencies {
                store: fixture.store.clone(),
                adapter: adapter.clone(),
                credentials: harness.credentials,
                workspaces: Arc::new(WorkspaceRecorder {
                    actions: harness.actions.clone(),
                }),
                registry: registry.clone(),
            },
            SandboxWorkerConfig::new("fixture-member", "test", runtime_image(), harness.policy),
        );
        let now_ms = layer2_core::sandbox::store::runtime_migration_now_ms().unwrap();
        let observed = adapter.status().unwrap();
        let first = placed_dispatch(
            &fixture.store,
            &fixture.ctx,
            &worker,
            &fixture.reviving,
            &fixture.handle,
            &observed,
            SandboxWorker::retained_reopen_fixture_batch(
                &fixture.ctx.lease,
                fixture.runtime.clone(),
                &fixture.original,
                fixture.requested.clone(),
                now_ms,
            ),
        )
        .await;
        let (store, readback, agent, runnable) =
            lost_receipt_replay(fixture, &name, &worker, &observed, first, now_ms).await;
        let executions: Box<dyn Fn() -> usize> = Box::new(move || adapter.executions());
        (client, name, executions, store, readback, agent, runnable)
    }

    /// Start the replay and duplicate receipt phase from this synchronous frame,
    /// after the lost first dispatch has left the stack, and return the delivery
    /// inputs so command delivery runs as a sibling frame.
    fn lost_receipt_replay<'a>(
        fixture: BatchFixture,
        name: &'a str,
        worker: &'a SandboxWorker,
        observed: &'a RuntimeStatus,
        first: Dispatched,
        now_ms: i64,
    ) -> LocalBoxFuture<
        'a,
        (
            Arc<MongoSandboxStore>,
            Arc<MongoSandboxStore>,
            Agent,
            AdmittedAgentCommand,
        ),
    > {
        Box::pin(verify_lost_receipt_replay(
            fixture, name, worker, observed, first, now_ms,
        ))
    }

    async fn verify_lost_receipt_replay(
        fixture: BatchFixture,
        name: &str,
        worker: &SandboxWorker,
        observed: &RuntimeStatus,
        first: Dispatched,
        now_ms: i64,
    ) -> (
        Arc<MongoSandboxStore>,
        Arc<MongoSandboxStore>,
        Agent,
        AdmittedAgentCommand,
    ) {
        let BatchFixture {
            peer,
            store,
            readback,
            at,
            reviving,
            original,
            parked,
            requested,
            handle,
            runtime,
            ctx,
            later_entry,
            filter,
            ..
        } = fixture;
        let command_id = &parked.receipt.envelope.command_id;
        let batch = |agent: &Agent| {
            SandboxWorker::retained_reopen_fixture_batch(
                &ctx.lease,
                runtime.clone(),
                agent,
                requested.clone(),
                now_ms,
            )
        };
        let peer_sandboxes = peer.database(name).collection::<Document>("sandboxes");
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
        let retry = placed_dispatch(
            &readback,
            &ctx,
            worker,
            &reviving,
            &handle,
            observed,
            batch(&original_position),
        )
        .await
        .unwrap();
        let duplicate = placed_dispatch(
            &readback,
            &ctx,
            worker,
            &reviving,
            &handle,
            observed,
            batch(&original_position),
        )
        .await
        .unwrap();
        let original_log = readback.agent_log(&original.id, 0, 100).await.unwrap();
        // The fixture seeds cursor 1, so the reopened pair lands at 2 and 3.
        assert_eq!(original.conversation.last_seq, 1);
        assert_eq!(
            original_log.last().map(|entry| entry.seq),
            Some(original.conversation.last_seq)
        );
        assert!(matches!(
            publication(retry, &readback, &ctx, now_ms, &at)
                .await
                .unwrap(),
            Confirmed::Applied(())
        ));
        // The reopened slot appends its original conversation at the
        // successor generation, then Paused -> Ready, in one publication.
        let applied = readback.get_agent(&original.id).await.unwrap().unwrap();
        assert_eq!(
            applied.conversation.last_seq,
            original.conversation.last_seq + 2
        );
        let applied_log = readback.agent_log(&original.id, 0, 100).await.unwrap();
        assert_eq!(applied_log.len(), original_log.len() + 2);
        let (prefix, suffix) = applied_log.split_at(original_log.len());
        assert_eq!(prefix, original_log.as_slice());
        let reopened_suffix = [
            AgentLogEntry {
                agent_id: original.id.clone(),
                seq: original.conversation.last_seq + 1,
                appended_at: at.clone(),
                kind: AgentLogKind::ConversationOpened {
                    conversation_id: original.conversation.conversation_id.clone().unwrap(),
                    runtime_generation: runtime.generation,
                },
            },
            AgentLogEntry {
                agent_id: original.id.clone(),
                seq: original.conversation.last_seq + 2,
                appended_at: at.clone(),
                kind: AgentLogKind::StatusChanged {
                    from: AgentStatus::Paused,
                    to: AgentStatus::Ready,
                },
            },
        ];
        assert_eq!(suffix, reopened_suffix.as_slice());
        assert!(matches!(
            publication(duplicate, &store, &ctx, now_ms, &at)
                .await
                .unwrap(),
            Confirmed::Replayed(())
        ));
        let parent = store.get_sandbox(&reviving.id).await.unwrap().unwrap();
        assert_eq!(parent.status, SandboxStatus::Active);
        assert_eq!(parent.runtime.unwrap().boot_id, Some(runtime.boot_id));
        let agent = store.get_agent(&original.id).await.unwrap().unwrap();
        assert_eq!(agent, applied);
        assert_eq!(
            store.agent_log(&original.id, 0, 100).await.unwrap(),
            applied_log
        );
        assert_eq!(
            agent.conversation.conversation_id,
            original.conversation.conversation_id
        );
        assert_eq!(
            agent.conversation.runtime_generation,
            Some(runtime.generation)
        );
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
        (store, readback, agent, runnable)
    }

    fn execute_claimed<'a>(
        service: &'a AgentOperationService,
        owner: &'a layer2_core::Caller,
        claimed: &'a AdmittedAgentCommand,
    ) -> LocalBoxFuture<
        'a,
        Result<
            layer2_core::sandbox::AgentMessageOutcome,
            layer2_core::sandbox::AgentOperationError,
        >,
    > {
        Box::pin(service.execute_claimed_command(owner, claimed))
    }

    async fn claim_reopened_command_once(
        store: &Arc<MongoSandboxStore>,
        peer: &Arc<MongoSandboxStore>,
        agent: &Agent,
        command: &AdmittedAgentCommand,
    ) -> AdmittedAgentCommand {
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
        claimed
    }

    async fn deliver_claimed_command_once(
        store: &Arc<MongoSandboxStore>,
        agent: &Agent,
        claimed: &AdmittedAgentCommand,
    ) -> Arc<Mutex<Vec<ConversationInput>>> {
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
        execute_claimed(&service, &owner, claimed).await.unwrap();
        let _ = execute_claimed(&service, &owner, claimed).await;
        inputs
    }

    async fn verify_delivered_command_once(
        peer: &Arc<MongoSandboxStore>,
        agent: &Agent,
        command: &AdmittedAgentCommand,
        inputs: Arc<Mutex<Vec<ConversationInput>>>,
    ) {
        let id = &command.receipt.envelope.command_id;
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
