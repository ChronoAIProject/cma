//! One mixed-cohort Revive: one conversation cannot reopen while the other
//! two become Ready on the same history and keep the retained follow-up.

use super::effect_boxes::{
    dispatch_placed, placed, reopen_dispatch, retained_resume, revive_publication,
};
use super::*;
use futures_util::future::LocalBoxFuture;

/// The published Op 7 batch and the history it must preserve.
struct MixedReopenPublished {
    client: mongodb::Client,
    database: String,
    store: Arc<MongoSandboxStore>,
    reader: mongodb::Client,
    peer: MongoSandboxStore,
    reviving: Sandbox,
    followup_image: String,
    agents: [Agent; 3],
    failed_index: usize,
    original_logs: Vec<Vec<layer2_core::sandbox::AgentLogEntry>>,
    agent_rows: mongodb::Collection<mongodb::bson::Document>,
    stream_id: String,
    child_leases: std::collections::BTreeMap<layer2_core::AgentId, mongodb::bson::Document>,
    ctx: crate::sandbox::worker::fenced_timeout::OperationContext,
    batch_operation: String,
    batch_authority: i64,
    identity: (String, String),
}

/// Start one mixed-cohort attempt in this synchronous frame, so the calling
/// scenario keeps only the heap pointer.
pub(super) fn mixed_reopen(failed_index: usize) -> LocalBoxFuture<'static, ()> {
    Box::pin(verify_mixed_reopen(failed_index))
}

async fn verify_mixed_reopen(failed_index: usize) {
    let published = mixed_reopen_publication(failed_index).await;
    mixed_reopen_readback(published).await;
}

/// Setup, direct dispatch and publication return before terminal readback.
fn mixed_reopen_publication(failed_index: usize) -> LocalBoxFuture<'static, MixedReopenPublished> {
    Box::pin(publish_mixed_reopen(failed_index))
}

fn mixed_reopen_readback(published: MixedReopenPublished) -> LocalBoxFuture<'static, ()> {
    Box::pin(read_back_mixed_reopen(published))
}

async fn publish_mixed_reopen(failed_index: usize) -> MixedReopenPublished {
    use crate::sandbox::worker::fenced_timeout::Confirmed;
    use crate::sandbox::worker::lifecycle::reopen_owned::{
        ReopenAttempt, ReopenAuthority, RetainedReopenBatch,
    };
    use layer2_core::sandbox::store::{AgentLogStore, AgentMessageCheckpoint};
    use layer2_core::sandbox::AgentUpdateOutcome;
    use layer3_adapter::wire::v4::{
        AgentProcessPlan, CredentialPlan, ReopenAgent, RuntimeIdentity,
    };
    use layer3_adapter::{
        AgentSlot, ConversationId, RuntimeCredential, RuntimeOutputSource, RuntimeStatus,
    };
    use mongodb::bson::{doc, Document};
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
    let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
    let database = format!("b3_reopen_slots_{}", uuid::Uuid::new_v4().simple());
    let store = Arc::new(MongoSandboxStore::open(&client, &database).await.unwrap());
    let reader = mongodb::Client::with_uri_str(&uri).await.unwrap();
    let peer = MongoSandboxStore::open(&reader, &database).await.unwrap();
    let at = layer2_core::now_rfc3339();
    let followup_image = format!("ghcr.io/fixture/runtime@sha256:{}", "c".repeat(64));
    let (reviving, agents) = store
        .admit_retained_reopen_slots(&at, &followup_image, None)
        .await;
    assert_eq!(
        reviving.pending_followup_update(),
        Some(followup_image.as_str())
    );
    let agent_rows = reader.database(&database).collection::<Document>("agents");
    let first = &agents[0];
    let stream_id = uuid::Uuid::new_v4().to_string();
    let conversation_id = first.conversation.conversation_id.clone().unwrap();
    let checkpoint = AgentMessageCheckpoint {
        version: 1,
        update_id: uuid::Uuid::new_v4().to_string(),
        update_fingerprint: "a".repeat(64),
        native_conversation_id: conversation_id.clone(),
        runtime_generation: reviving.lifecycle.runtime_generation_high_water,
        active_turn: first.conversation.active_turn,
        after_seq: first.conversation.last_seq,
        assembly: Default::default(),
        outcome: AgentUpdateOutcome {
            appended: Vec::new(),
            turn_closed: false,
        },
        output: Some(RuntimeOutputSource {
            stream_id: stream_id.clone(),
            cursor: 7,
            native_conversation_id: conversation_id,
            payload_sha256: "a".repeat(64),
        }),
    };
    checkpoint.validate().unwrap();
    let saved = agent_rows.update_one(
        doc! {"_id": first.id.as_str()},
        doc! {"$set": {"agent_message_checkpoint": mongodb::bson::serialize_to_document(&checkpoint).unwrap()}},
    ).await.unwrap();
    assert_eq!(saved.matched_count, 1);
    let mut child_leases = std::collections::BTreeMap::new();
    for agent in &agents {
        let row = agent_rows
            .find_one(doc! {"_id": agent.id.as_str()})
            .await
            .unwrap()
            .unwrap();
        child_leases.insert(
            agent.id.clone(),
            row.get_document("op_lease").unwrap().clone(),
        );
        let prior_attachment = doc! {
            "version": 1_i64,
            "runtime_id": &reviving.retained_runtime_binding().unwrap().runtime_id,
            "provision_generation": 1_i64,
            "boot_id": "a".repeat(32),
            "rt_op_id": "fixture-previous-reopen",
            "authority_fence": 1_i64,
            "conversation_id": agent.conversation.conversation_id.as_deref().unwrap(),
            "conversation_generation": 1_i64,
            "stream_id": mongodb::bson::Bson::Null,
        };
        assert_eq!(
            agent_rows
                .update_one(
                    doc! {"_id": agent.id.as_str()},
                    doc! {"$set": {"runtime_attachment": prior_attachment}},
                )
                .await
                .unwrap()
                .matched_count,
            1
        );
    }
    let bad = &agents[failed_index].id;
    let mut original_logs = Vec::with_capacity(agents.len());
    for agent in &agents {
        let log = peer.agent_log(&agent.id, 0, 10).await.unwrap();
        assert_eq!(log.len(), 2);
        original_logs.push(log);
    }
    let ctx = store
        .read_admitted_sandbox_operation(
            &reviving.id,
            layer2_core::sandbox_shard_id(reviving.id.as_str()),
        )
        .await
        .unwrap()
        .unwrap();
    let source = reviving.retained_runtime_binding().unwrap();
    assert_ne!(runtime_image(), source.runtime_version);
    let runtime = RuntimeIdentity {
        sandbox_id: reviving.id.to_string(),
        generation: ctx.runtime_generation,
        home_identity: reviving
            .retained_home_recovery()
            .unwrap()
            .home_identity
            .clone(),
        boot_id: "b".repeat(32),
    };
    let observed: RuntimeStatus = serde_json::from_value(serde_json::json!({
        "sandbox_id": runtime.sandbox_id,
        "generation": runtime.generation,
        "home_identity": runtime.home_identity,
        "boot_id": runtime.boot_id,
        "installation_ready": true,
        "credential_ready": true,
        "restore_pending": false,
        "agent_processes": 0,
    }))
    .unwrap();
    let slots = agents
        .iter()
        .map(|agent| {
            (
                agent,
                ReopenAgent {
                    agent_id: AgentSlot::new(agent.id.to_string()),
                    conversation_id: ConversationId::new(
                        agent.conversation.conversation_id.as_deref().unwrap(),
                    ),
                    cwd: format!("/home/test/work/{}", agent.id),
                    home: format!("/home/test/agent/{}", agent.id),
                    launch: AgentProcessPlan {
                        program: "fixture-agent".into(),
                        args: Vec::new(),
                        env: Default::default(),
                    },
                },
            )
        })
        .collect();
    let now_ms = store
        .sandbox_phases("reviving")
        .server_time_ms()
        .await
        .unwrap();
    let batch = RetainedReopenBatch::new(
        ReopenAuthority {
            lease: &ctx.lease,
            originating_fence: ctx.lease.originating_fence(),
            owner_epoch: ctx.owner_epoch,
            runtime,
            attempt: ReopenAttempt::Revive,
            now_ms,
        },
        CredentialPlan {
            github_public_only: false,
            value: RuntimeCredential::new(""),
            custody_generation: None,
            github_route: None,
        },
        Vec::new(),
        slots,
    )
    .unwrap();
    let batch_operation = batch.request().request.rt_op_id.clone();
    let batch_authority = i64::try_from(batch.request().authority_fence).unwrap();
    let adapter = Arc::new(RetainedRuntimeObservation {
        failed_reopen_slot: Some(bad.clone()),
        reopen_runtime: Some(observed.clone()),
        expected_resume_image: Some(source.runtime_version.clone()),
        ..Default::default()
    });
    let worker = retained_worker(store.clone(), adapter).await;
    let (handle, resumed) = placed(
        &store,
        &ctx,
        retained_resume(
            &worker,
            &store,
            &ctx,
            &reviving,
            &source.runtime_version,
            ctx.runtime_generation,
            None,
        ),
    )
    .await
    .unwrap();
    assert_eq!(resumed, observed);
    let receipt = dispatch_placed(
        &store,
        &ctx,
        reopen_dispatch(&worker, &store, &ctx, &reviving, &handle, &resumed, batch),
    )
    .await
    .unwrap();
    let identity = receipt.fixture_replay_identity().unwrap();
    let result = revive_publication(receipt, &store, &ctx, now_ms, &at)
        .await
        .unwrap();
    assert_eq!(result, Confirmed::Applied(()));
    MixedReopenPublished {
        client,
        database,
        store,
        reader,
        peer,
        reviving,
        followup_image,
        agents,
        failed_index,
        original_logs,
        agent_rows,
        stream_id,
        child_leases,
        ctx,
        batch_operation,
        batch_authority,
        identity,
    }
}

async fn read_back_mixed_reopen(published: MixedReopenPublished) {
    use layer2_core::sandbox::store::AgentLogStore;
    use layer2_core::sandbox::AgentLogKind;
    use mongodb::bson::doc;
    let MixedReopenPublished {
        client,
        database,
        store,
        reader,
        peer,
        reviving,
        followup_image,
        agents,
        failed_index,
        original_logs,
        agent_rows,
        stream_id,
        child_leases,
        ctx,
        batch_operation,
        batch_authority,
        identity,
    } = published;
    let first = &agents[0];
    let bad = &agents[failed_index].id;
    let source = reviving.retained_runtime_binding().unwrap();
    let active = peer.get_sandbox(&reviving.id).await.unwrap().unwrap();
    assert_eq!(active.status, SandboxStatus::Active);
    assert_eq!(
        active.pending_followup_update(),
        Some(followup_image.as_str())
    );
    assert!(active.runtime_update_request().is_none());
    let runtime = active.runtime.as_ref().unwrap();
    assert_eq!(runtime.runtime_version, source.runtime_version);
    assert_eq!(runtime.provision_generation, Some(ctx.runtime_generation));
    assert_eq!(active.lifecycle.home, reviving.lifecycle.home);
    for (original, original_log) in agents.iter().zip(&original_logs) {
        let published = peer.get_agent(&original.id).await.unwrap().unwrap();
        let authority = agent_rows
            .find_one(doc! {"_id": original.id.as_str()})
            .await
            .unwrap()
            .unwrap();
        let status = if &original.id == bad {
            assert!(!authority.contains_key("runtime_attachment"));
            assert_eq!(
                published.failure.as_ref().unwrap().class,
                "conversation_unavailable"
            );
            assert_eq!(
                published.conversation.runtime_generation,
                original.conversation.runtime_generation
            );
            AgentStatus::Failed
        } else {
            let generation = i64::try_from(ctx.runtime_generation).unwrap();
            assert_eq!(
                authority.get_document("runtime_attachment").unwrap(),
                &doc! {
                    "version": 1_i64,
                    "runtime_id": &runtime.runtime_id,
                    "provision_generation": generation,
                    "boot_id": runtime.boot_id.as_deref().unwrap(),
                    "rt_op_id": &batch_operation,
                    "authority_fence": batch_authority,
                    "conversation_id": original.conversation.conversation_id.as_deref().unwrap(),
                    "conversation_generation": generation,
                    "stream_id": (original.id == first.id).then_some(stream_id.as_str()),
                }
            );
            assert!(published.failure.is_none());
            assert_eq!(
                published.conversation.runtime_generation,
                Some(ctx.runtime_generation)
            );
            AgentStatus::Ready
        };
        super::ready_settlement_tests::assert_retained_child_settlement(
            &peer,
            &agent_rows,
            &published,
            &authority,
            &child_leases[&original.id],
        )
        .await;
        assert_eq!(published.status, status);
        assert_eq!(
            published.conversation.conversation_id,
            original.conversation.conversation_id
        );
        let logs = peer.agent_log(&original.id, 0, 10).await.unwrap();
        assert!(logs.starts_with(original_log));
        let appended = &logs[original_log.len()..];
        if status == AgentStatus::Ready {
            assert_eq!(appended.len(), 2);
            assert_eq!(appended[0].seq, original.conversation.last_seq + 1);
            assert_eq!(
                appended[0].kind,
                AgentLogKind::ConversationOpened {
                    conversation_id: original.conversation.conversation_id.clone().unwrap(),
                    runtime_generation: ctx.runtime_generation,
                }
            );
        } else {
            assert_eq!(appended.len(), 1);
        }
        let status_entry = appended.last().unwrap();
        assert_eq!(
            status_entry.kind,
            AgentLogKind::StatusChanged {
                from: AgentStatus::Paused,
                to: status
            }
        );
        assert_eq!(published.conversation.last_seq, status_entry.seq);
    }
    super::rule_d_replay_tests::assert_single_retained_publication(
        &store,
        &reader.database(&database),
        &ctx,
        &first.id,
        identity,
    )
    .await;
    client.database(&database).drop().await.unwrap();
}
