use super::*;
use crate::store::agent_conversation_store::checkpoint;
use crate::store::agent_ownership::MongoAgentOwnership;
use layer2_core::agent_ownership::{
    AgentPlacementTarget, Member, OwnershipCoordinator, PROTOCOL_VERSION,
};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::AgentMessageCheckpoint;
use layer2_core::sandbox::AgentUpdateOutcome;
use layer3_adapter::RuntimeOutputSource;
use uuid::Uuid;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn revived_attachment_uses_only_the_replacement_generation_output_checkpoint() {
    let f = Box::pin(Fixture::for_retained_setup()).await;
    let original = f
        .store
        .get_sandbox(&f.agent.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let predecessor_stream = Uuid::from_u128(1);
    let replacement_stream = Uuid::from_u128(2);
    persist_checkpoint(&f.store, &f.agent, predecessor_stream).await;

    let revived = Box::pin(f.store.pause_and_revive_setup_fixture(
        &f.client,
        &f.database,
        &original,
        &f.agent,
    ))
    .await;
    let boot = revived.runtime.as_ref().unwrap();
    assert_eq!(boot.provision_generation, Some(2));
    assert_ne!(boot.boot_id, original.runtime.as_ref().unwrap().boot_id);

    let ownership = Arc::new(
        MongoAgentOwnership::open(&f.client, &f.database)
            .await
            .unwrap(),
    );
    let successor = OwnershipCoordinator::register(
        ownership.clone(),
        Member {
            instance_id: "fixture-restarted-manager".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://successor.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 1,
        },
    )
    .await
    .unwrap();
    let mut fresh = MongoSandboxStore::open(&f.client, &f.database)
        .await
        .unwrap();
    fresh.agent_ownership = Some(ownership);
    let owner = successor
        .acquire_target(&AgentPlacementTarget {
            agent_id: f.agent.id.clone(),
            sandbox_id: revived.id.clone(),
        })
        .await
        .unwrap()
        .unwrap();
    let before = fresh
        .read_runtime_attachment(&owner.token, None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        Some(before.attachment.boot_id.as_str()),
        boot.boot_id.as_deref()
    );
    assert_eq!(before.attachment.provision_generation, 2);
    assert_eq!(before.attachment.conversation_generation, 2);
    assert_eq!(before.attachment.stream_id, None);

    persist_checkpoint(&fresh, &before.agent, replacement_stream).await;
    let corroborated = fresh
        .read_runtime_attachment(&owner.token, None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(corroborated.attachment.stream_id, Some(replacement_stream));
    assert_eq!(corroborated.attachment.boot_id, before.attachment.boot_id);
    assert_eq!(
        corroborated.attachment.conversation_id,
        before.attachment.conversation_id
    );

    // Restart Ready can advance the conversation incarnation on the same
    // Sandbox boot. Keep the provision generation fixed in this reader case.
    let next_conversation_generation = 3_i64;
    let filter = doc! {"_id": before.agent.id.as_str()};
    let mut restarted = before.agent;
    restarted.conversation.runtime_generation = Some(3);
    let row = fresh
        .agents
        .find_one(filter.clone())
        .await
        .unwrap()
        .unwrap();
    let last_lease: ActiveOpLease =
        mongodb::bson::deserialize_from_bson(row.get("op_lease").unwrap().clone()).unwrap();
    let restart = ActiveOpLease::successor(
        Some(&last_lease),
        "fixture-agent-restart".into(),
        MajorOpKind::RestartAgent,
        "fixture-restarted-manager".into(),
        fresh
            .sandbox_phases("active")
            .server_time_ms()
            .await
            .unwrap(),
    )
    .unwrap();
    let restart_key = restart
        .effect_keys(restarted.id.as_str())
        .supervisor_operation_key("restart_agent");
    assert_ne!(restart_key.as_str(), before.attachment.rt_op_id);
    let restart_fence = i64::try_from(restart.op_fence).unwrap();
    let result = fresh
        .agents
        .update_one(
            filter.clone(),
            doc! {"$set": {
                "runtime_generation": next_conversation_generation,
                "record.conversation.runtime_generation": next_conversation_generation,
                "runtime_attachment.conversation_generation": next_conversation_generation,
                "runtime_attachment.rt_op_id": restart_key.as_str(),
                "runtime_attachment.authority_fence": restart_fence,
            }},
        )
        .await
        .unwrap();
    assert_eq!(result.modified_count, 1);

    let restarted_stream = Uuid::from_u128(3);
    persist_checkpoint(&fresh, &restarted, restarted_stream).await;
    let witness = fresh
        .read_runtime_attachment(&owner.token, None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(witness.attachment.provision_generation, 2);
    assert_eq!(witness.attachment.boot_id, before.attachment.boot_id);
    assert_eq!(witness.attachment.conversation_generation, 3);
    assert_eq!(witness.attachment.rt_op_id, restart_key.as_str());
    assert_eq!(witness.attachment.authority_fence, restart.op_fence);
    assert_eq!(witness.attachment.stream_id, Some(restarted_stream));

    let result = fresh
        .agents
        .update_one(
            filter,
            doc! {"$set": {
                "runtime_attachment.stream_id": replacement_stream.to_string(),
            }},
        )
        .await
        .unwrap();
    assert_eq!(result.modified_count, 1);
    assert!(matches!(
        fresh.read_runtime_attachment(&owner.token, None).await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    f.close().await;
}

async fn persist_checkpoint(store: &MongoSandboxStore, agent: &Agent, stream: Uuid) {
    let conversation = &agent.conversation;
    let native_conversation_id = conversation.conversation_id.clone().unwrap();
    let checkpoint = AgentMessageCheckpoint {
        version: 1,
        update_id: Uuid::new_v4().to_string(),
        update_fingerprint: "a".repeat(64),
        native_conversation_id: native_conversation_id.clone(),
        runtime_generation: conversation.runtime_generation.unwrap(),
        active_turn: conversation.active_turn,
        after_seq: conversation.last_seq,
        assembly: AgentMessageAssembly::default(),
        outcome: AgentUpdateOutcome {
            appended: Vec::new(),
            turn_closed: false,
        },
        output: Some(RuntimeOutputSource {
            stream_id: stream.to_string(),
            cursor: 1,
            native_conversation_id,
            payload_sha256: "b".repeat(64),
        }),
    };
    assert!(checkpoint.matches(agent));
    let mut fields = doc! {};
    checkpoint::set_field(&mut fields, &checkpoint).unwrap();
    let response = store
        .agents
        .update_one(doc! {"_id": agent.id.as_str()}, doc! {"$set": fields})
        .await
        .unwrap();
    assert_eq!(response.modified_count, 1);
}
