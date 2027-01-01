use super::*;

#[tokio::test(start_paused = true)]
async fn bootstrap_wait_observes_real_readiness_then_startup_effects_run_once() {
    use super::super::super::startup_scheduling_tests::{
        memory_startup_receipt, try_claim_memory_startup,
    };
    use layer2_core::sandbox::store::AgentStartupPublication;

    let fixture = BootstrapHarness::new().await;
    let h = &fixture.harness;
    h.backend.record_receiver_observations();
    let agent = fixture.admit(None).await;
    let before = h.backend.requests().await.len();
    let original_lease = h
        .store
        .startup_lease_for_test(&agent.id)
        .expect("the admitted startup lease");
    let expected = h.stored(&agent.id).await;
    assert!(try_claim_memory_startup(h, &agent).await.is_none());
    let waiting = h.stored(&agent.id).await;
    assert_eq!(waiting, expected);
    assert_eq!(
        h.store.startup_lease_for_test(&agent.id),
        Some(original_lease)
    );
    assert!(waiting.has_no_runtime_effects());
    fixture.ready().await;
    let claim = try_claim_memory_startup(h, &agent).await.unwrap();
    assert_eq!(h.backend.requests().await.len(), before);
    assert_eq!(
        claim.worktree.base_commit,
        fixture.ready_workspace.resolved_commit.clone().unwrap()
    );
    let proof = memory_startup_receipt(h, &claim).await;
    assert_eq!(
        h.store
            .publish_startup_ready(&claim, &proof, &rfc3339_at(SystemTime::now()))
            .await
            .unwrap(),
        AgentStartupPublication::Committed
    );
    let ready = h.stored(&agent.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    let opens = h.backend.open_agent_complete_observations();
    assert_eq!(opens.len(), 1);
    assert_eq!(opens[0].request.request.rt_op_id, proof.effect_key);
    assert_eq!(
        ready.conversation.conversation_id.as_deref(),
        Some(proof.conversation_id.as_str())
    );
    assert!(ready.work.cleanup_debt.is_empty());
    let snapshot = h.backend.snapshot(&h.runtime).await.unwrap();
    assert_eq!(snapshot.worktrees.len(), 1);
    assert_eq!(snapshot.homes.len(), 1);
    assert!(try_claim_memory_startup(h, &ready).await.is_none());
    assert!(!h
        .store
        .agent_log(&agent.id, 0, 100)
        .await
        .unwrap()
        .iter()
        .any(|entry| entry.kind.initial_preparation_failure().is_some()
            || matches!(
                entry.kind,
                AgentLogKind::StatusChanged {
                    to: AgentStatus::Failed,
                    ..
                }
            )));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable local replica set"]
async fn bootstrap_stop_supersedes_wait_and_delete_finishes_without_runtime_effects() {
    use mongodb::event::{command::CommandEvent, EventHandler};
    use mongodb::options::ClientOptions;
    use std::sync::atomic::AtomicBool;
    use tokio::sync::Notify;

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    let mut options = ClientOptions::parse(uri).await.unwrap();
    let armed = Arc::new(AtomicBool::new(false));
    let waiting = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    options.command_event_handler = Some(EventHandler::callback({
        let (armed, waiting, release) = (armed.clone(), waiting.clone(), release.clone());
        move |event| {
            if matches!(event, CommandEvent::Started(ref event) if event.command_name == "abortTransaction")
                && armed.swap(false, Ordering::SeqCst)
            {
                // Keep the failed production startup observation in flight until Stop is durable.
                waiting.notify_one();
                tokio::task::block_in_place(|| {
                    tokio::runtime::Handle::current().block_on(async {
                        tokio::time::timeout(Duration::from_secs(10), release.notified())
                            .await
                            .expect("publish Stop before returning the missed startup claim");
                    });
                });
            }
        }
    }));
    let client = mongodb::Client::with_options(options).unwrap();
    let fixture = super::claims::ScopedBootstrap::with_client(client.clone()).await;
    let h = &fixture.bootstrap.harness;
    let agent = fixture.bootstrap.admit(None).await;
    let _owner = fixture.authority(&agent).await;
    let pending = h.stored(&agent.id).await;
    let before = h.backend.requests().await.len();
    armed.store(true, Ordering::SeqCst);
    let attempt = tokio::spawn({
        let worker = h.worker.clone();
        let id = agent.id.clone();
        async move { worker.run_one(&id, SystemTime::now()).await.unwrap() }
    });
    tokio::time::timeout(Duration::from_secs(10), waiting.notified())
        .await
        .expect("observe the unready parent in the routed startup attempt");
    assert_eq!(h.stored(&agent.id).await, pending);
    assert_eq!(h.backend.requests().await.len(), before);
    let stop_at = rfc3339_at(SystemTime::now());
    h.store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&pending),
            reason: AgentStopReason::Owner,
            requested_at: stop_at,
        })
        .await
        .unwrap();
    let closing = h.stored(&agent.id).await;
    assert_eq!(closing.status, AgentStatus::Stopping);
    assert!(closing.operation_fence() > pending.operation_fence());
    release.notify_one();
    tokio::time::timeout(Duration::from_secs(10), attempt)
        .await
        .expect("finish the preempted startup attempt")
        .unwrap();
    if h.stored(&agent.id).await.status == AgentStatus::Stopping {
        h.worker
            .run_one(&agent.id, SystemTime::now())
            .await
            .unwrap();
    }
    let stopped = h.stored(&agent.id).await;
    assert_eq!(stopped.status, AgentStatus::Stopped);
    assert_eq!(stopped.stop_reason, Some(AgentStopReason::Owner));
    assert!(stopped.has_no_runtime_effects());
    h.store
        .schedule_agent_delete(AgentDeleteRequest {
            target: AgentControlTarget::from(&stopped),
            requested_at: rfc3339_at(SystemTime::now()),
        })
        .await
        .unwrap();
    h.worker
        .run_one(&agent.id, SystemTime::now())
        .await
        .unwrap();
    let deleted = h.stored(&agent.id).await;
    assert_eq!(deleted.status, AgentStatus::Deleted);
    assert!(deleted.has_no_runtime_effects());
    assert_eq!(
        h.store
            .get_worktree(&agent.worktree_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorktreeStatus::Removed
    );
    assert_eq!(h.backend.requests().await.len(), before);
    fixture.database.drop().await.unwrap();
    client.shutdown().await;
}

use crate::sandbox::agent_worker_tests::first_message_contention_tests::scoped_startup::Fixture as StartupFixture;
use cma_core_store::agent_command_store::AgentCommandStore;
use layer2_core::ids::AgentCommandId;
use layer2_core::sandbox::store::{AgentControlStore, AgentControlTarget};
use layer3_adapter::{
    ContentBlock, ContentChunk, MessageId, PromptResponse, SessionUpdate, TurnStopReason,
};

const FIRST_PROMPT: &str = "Run the original SDK startup task";

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI and the pinned official Node SDK"]
async fn c3c_sdk_startup_replays_one_real_open_after_reply_loss() {
    let fixture = scoped_fixture().await;
    let harness = &fixture.harness;
    let agent = harness
        .admit_with_first_message("sdk-open-reply", Vec::new(), Some(FIRST_PROMPT))
        .await;
    let original = fixture.command(&agent).await.unwrap();
    let command_id = AgentCommandId(original.get_str("_id").unwrap().to_owned());
    let lease = fixture.admitted_lease(&agent.id).await;
    let keys = lease.effect_keys(agent.id.as_str());
    let effect = keys.supervisor_operation_key("open_agent_complete");
    harness
        .backend
        .lose_next_lifecycle_response(&harness.runtime, effect.as_str());
    fixture.run_startup(&agent.id).await;
    assert_eq!(
        harness.stored(&agent.id).await.status,
        AgentStatus::Starting
    );
    assert_eq!(fixture.command(&agent).await.unwrap(), original);
    assert!(fixture.wake.is_empty());
    let retry = fixture.admitted_lease(&agent.id).await;
    assert_eq!(retry.effect_keys(agent.id.as_str()), keys);
    assert_eq!(retry.deadline_at_ms, lease.deadline_at_ms);
    let settled = harness.backend.snapshot(&harness.runtime).await.unwrap();
    assert_eq!(settled.agents.len(), 1);
    assert_eq!(settled.worktrees.len(), 1);
    assert_eq!(settled.homes.len(), 1);

    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            fixture.coordinator.maintain().await.unwrap();
            fixture.run_startup_if_due(&agent.id).await;
            if harness.stored(&agent.id).await.status == AgentStatus::Ready {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the admitted Open must recover its saved receipt");
    let ready = harness.stored(&agent.id).await;
    assert_eq!(
        (ready.id.clone(), ready.worktree_id.clone()),
        (agent.id.clone(), agent.worktree_id.clone())
    );
    assert_eq!(
        harness.backend.snapshot(&harness.runtime).await.unwrap(),
        settled
    );
    let slot = layer3_adapter::AgentSlot::new(agent.id.as_str());
    let conversation = settled.agents[&slot].to_string();
    let opens = harness.backend.open_agent_complete_observations();
    assert!(opens.len() >= 2);
    assert!(opens.iter().all(|call| {
        call.handle == harness.runtime
            && call.request.request.rt_op_id == effect.as_str()
            && call.request.request.resources.agent_id == slot
    }));
    assert_eq!(
        ready.conversation.conversation_id.as_deref(),
        Some(conversation.as_str())
    );
    let published = fixture.command(&agent).await.unwrap();
    assert_eq!(published.get("_id"), original.get("_id"));
    assert_eq!(published.get_str("status").unwrap(), "queued");
    assert_eq!(
        harness
            .store
            .agent_log(&agent.id, 0, 100)
            .await
            .unwrap()
            .iter()
            .filter(|entry| matches!(entry.kind, AgentLogKind::ConversationOpened { .. }))
            .count(),
        1
    );

    let (router, _) = conversation_router_with_probe(harness, None, "sdk-startup-route").await;
    let commands = command_worker_for_startup(harness, "sdk-startup-command").await;
    let authority = fixture.authority(&agent).await;
    authority
        .run(commands.run_one(&command_id))
        .await
        .unwrap()
        .unwrap();
    authority
        .run(commands.run_one(&command_id))
        .await
        .unwrap()
        .unwrap();
    let inputs = harness.backend.prompt_acceptances();
    let [prompt] = inputs.as_slice() else {
        panic!("expected exactly one accepted startup prompt")
    };
    assert_eq!(prompt.conversation_id.0.as_ref(), conversation.as_str());
    assert_eq!(prompt.slot, slot);
    assert!(
        matches!(prompt.content.as_slice(), [ContentBlock::Text(text)] if text.text == FIRST_PROMPT)
    );
    let bound = harness
        .store
        .get_command(&command_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(bound.receipt.envelope.command_id, command_id);
    let dispatch = bound.work.dispatch.unwrap();
    assert_eq!(
        prompt.prompt_id,
        layer3_adapter::PromptIdentity::new(
            &conversation,
            dispatch.runtime_generation,
            dispatch.turn_sequence
        )
    );
    for update in [
        ConversationUpdate::Said(SessionUpdate::AgentMessageChunk(
            ContentChunk::new(ContentBlock::from("Original startup answer"))
                .message_id(MessageId::new("startup-answer")),
        )),
        ConversationUpdate::TurnEnded(PromptResponse::new(TurnStopReason::EndTurn)),
    ] {
        harness
            .backend
            .send_agent_update(&harness.runtime, &slot, update)
            .await
            .unwrap();
    }
    sdk_read(router, &ready, true).await;
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI and the pinned official Node SDK"]
async fn c3c_sdk_stale_open_cannot_publish_after_stop() {
    let fixture = scoped_fixture().await;
    let harness = &fixture.harness;
    let agent = harness
        .admit_with_first_message("sdk-stop-during-open", Vec::new(), Some(FIRST_PROMPT))
        .await;
    let lease = fixture.admitted_lease(&agent.id).await;
    let effect = lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("open_agent_complete");
    let (settled, release) = harness
        .backend
        .pause_open_agent_complete_reply(&harness.runtime, effect.as_str());
    let original = fixture.command(&agent).await.unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        let open = fixture.run_startup(&agent.id);
        tokio::pin!(open);
        tokio::select! {
            settled = settled => settled.expect("receiver has retained the first Open"),
            finished = &mut open => panic!("startup finished before Stop: {finished:?}"),
        }
        let starting = harness.stored(&agent.id).await;
        harness
            .store
            .schedule_agent_stop(AgentStopRequest {
                target: AgentControlTarget::from(&starting),
                reason: AgentStopReason::Owner,
                requested_at: rfc3339_at(SystemTime::now()),
            })
            .await
            .unwrap();
        let stop = fixture.admitted_lease(&agent.id).await;
        assert!(stop.op_fence > lease.op_fence);
        assert_ne!(stop.op_id, lease.op_id);
        release.send(()).unwrap();
        open.await;
    })
    .await
    .expect("Stop must fence the delayed Open");
    let current = harness.stored(&agent.id).await;
    assert_ne!(current.status, AgentStatus::Ready);
    assert!(current.conversation.conversation_id.is_none());
    let command = fixture.command(&agent).await.unwrap();
    assert_eq!(command.get("_id"), original.get("_id"));
    assert_eq!(command.get_str("status").unwrap(), "interrupted");
    assert!(!command.contains_key("startup_release_fence"));
    assert!(fixture.wake.is_empty());
    let (router, _) = conversation_router_with_probe(harness, None, "sdk-stopped-route").await;
    let commands = command_worker_for_startup(harness, "sdk-stopped-command").await;
    let id = AgentCommandId(command.get_str("_id").unwrap().to_owned());
    fixture
        .authority(&agent)
        .await
        .run(commands.run_one(&id))
        .await
        .unwrap()
        .unwrap();
    assert!(harness.backend.prompt_acceptances().is_empty());
    sdk_read(router, &current, false).await;
    fixture.database.drop().await.unwrap();
}

async fn scoped_fixture() -> StartupFixture {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    StartupFixture::new(mongodb::Client::with_uri_str(uri).await.unwrap()).await
}

async fn sdk_read(router: Router, agent: &Agent, delivered: bool) {
    let router = router.layer(middleware::from_fn_with_state(
        agent.owner.clone(),
        authenticate,
    ));
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let base_url = format!("http://{}/api/v2", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let entry = std::env::var_os("CMA_NODE_SDK_ENTRY").expect("pinned official SDK entry");
    let mut sdk = tokio::process::Command::new("node");
    sdk.kill_on_drop(true)
        .env("CMA_NODE_SDK_ENTRY", entry)
        .args([
            "--input-type=module",
            "-e",
            r#"
        import assert from "node:assert/strict";
        import { readFile } from "node:fs/promises";
        import { pathToFileURL } from "node:url";
        const [baseURL, id, sandbox, workspace, prompt, delivered] = process.argv.slice(1);
        const entry = pathToFileURL(process.env.CMA_NODE_SDK_ENTRY);
        const manifest = JSON.parse(await readFile(new URL("./package.json", entry)));
        assert.equal(manifest.version, "7.10.0");
        const { default: OpenAI } = await import(entry.href);
        const options = { apiKey: "local-sdk-conformance", maxRetries: 0 };
        const legacy = new OpenAI({ ...options, baseURL: baseURL.replace(/v2$/, "v1") });
        const sdk = new OpenAI({ ...options, baseURL });
        const original = await legacy.conversations.retrieve(id);
        assert.equal(original.id, id);
        assert.equal(original.metadata.sandbox, sandbox);
        assert.equal(original.metadata.workspace, workspace);
        assert.equal((await sdk.conversations.retrieve(id)).id, id);
        for (let attempt = 0; attempt < 30; attempt++) {
            const items = [];
            for await (const item of sdk.conversations.items.list(id)) items.push(item);
            const user = items.filter(item => item.role === "user");
            if (delivered === "false") {
                assert.equal(user.length, 0);
                break;
            }
            if (items.some(item => item.role === "assistant")) {
                assert.equal(user.length, 1);
                assert.ok(JSON.stringify(user[0]).includes(prompt));
                break;
            }
            assert.notEqual(attempt, 29, "the original startup output was not readable");
            await new Promise(resolve => setTimeout(resolve, 50));
        }
    "#,
        ])
        .arg(base_url)
        .arg(agent.id.as_str())
        .arg(agent.sandbox_id.as_str())
        .arg(agent.workspace_id.as_str())
        .arg(FIRST_PROMPT)
        .arg(delivered.to_string());
    let result = tokio::time::timeout(Duration::from_secs(15), sdk.output()).await;
    server.abort();
    let _ = server.await;
    let output = result
        .expect("bounded official SDK run")
        .expect("Node SDK fixture must run");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
