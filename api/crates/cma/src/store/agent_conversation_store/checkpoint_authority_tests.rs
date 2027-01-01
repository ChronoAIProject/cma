use super::publication::{require_current_replay, ReplayAuthority};
use super::*;
use cma_core_store::checkpoint_replay_authority::require_checkpoint_replay;
use layer2_core::agent_ownership::{Member, OwnershipStore, PROTOCOL_VERSION};
use layer2_core::sandbox::{
    store::{AgentMessageCheckpoint, AgentStore},
    AgentMessageAssembly, AgentStatus,
};
use mongodb::bson::Document;

pub(super) async fn anchor_and_historical(
    store: &MongoSandboxStore,
    current: &Agent,
    checkpoint: &AgentMessageCheckpoint,
) {
    let mut lagging = checkpoint.clone();
    lagging.after_seq -= 1;
    lagging.assembly = mongodb::bson::deserialize_from_document(doc! {
        "message_id": "fixture-message", "content": "retained output", "prompt_evidence": false,
    })
    .unwrap();
    let repair = lagging.reanchored(current).unwrap();
    let filter = doc! {"_id": current.id.as_str()};
    store
        .agents
        .update_one(
            filter.clone(),
            doc! {"$set": {
                checkpoint::FIELD: crate::store::sandbox_mongo::record_bson(&lagging).unwrap(),
                "op_lease": {"op_fence": 7_i64},
            }},
        )
        .await
        .unwrap();
    assert_eq!(
        store
            .commit_agent_message_update(current.clone(), Some(lagging.clone()), repair, None)
            .await,
        Err(SandboxStoreError::Conflict),
    );
    assert_eq!(
        store.agent_message_checkpoint(&current.id).await.unwrap(),
        Some(lagging)
    );
    store.agents.update_one(filter, doc! {
        "$unset": {"op_lease": ""},
        "$set": {checkpoint::FIELD: crate::store::sandbox_mongo::record_bson(checkpoint).unwrap()},
    }).await.unwrap();

    let mut originating = current.clone();
    originating.hydrate_operation_fence(4);
    originating.work.next_fence = 8;
    let proof = |expected| ReplayAuthority {
        expected,
        capacity: false,
        repair_anchor: false,
    };
    for (fence, result) in [(4_i64, Ok(())), (7, Err(SandboxStoreError::Conflict))] {
        let row = doc! {"op_lease": {"op_fence": fence}};
        assert_eq!(
            require_checkpoint_replay(
                proof(&originating),
                &originating,
                &row,
                checkpoint,
                checkpoint
            ),
            result,
        );
    }
    let mut unknown = current.clone();
    unknown.work.next_fence = 8;
    assert_eq!(
        require_checkpoint_replay(
            proof(&unknown),
            &unknown,
            &doc! {"op_lease": {"op_fence": 7_i64}},
            checkpoint,
            checkpoint
        ),
        Err(SandboxStoreError::Conflict),
    );
}

pub(super) async fn capacity_and_owner(
    store: MongoSandboxStore,
    mut terminal: Agent,
    mut checkpoint: AgentMessageCheckpoint,
) {
    terminal.status = AgentStatus::Failed;
    checkpoint.assembly = AgentMessageAssembly::default();
    checkpoint.active_turn = None;
    checkpoint.after_seq = terminal.conversation.last_seq;
    checkpoint.outcome.turn_closed = true;
    let row_filter = doc! {"_id": terminal.id.as_str()};
    store.agents.update_one(row_filter.clone(), doc! {"$set": {
        "status": "failed", "record.status": "failed",
        checkpoint::FIELD: crate::store::sandbox_mongo::record_bson(&checkpoint).unwrap(),
        checkpoint::LEASE_FIELD: {"update_id": &checkpoint.update_id, "lease": mongodb::bson::Bson::Null},
    }}).await.unwrap();
    let authority = ReplayAuthority {
        expected: &terminal,
        capacity: true,
        repair_anchor: false,
    };
    assert!(fence_capacity_replay(&store, authority, &checkpoint)
        .await
        .is_ok());
    require_current_replay(&store, &terminal.id, Some(authority), None, &checkpoint)
        .await
        .unwrap();
    store
        .agents
        .update_one(
            row_filter.clone(),
            doc! {"$set": {"op_lease": {"op_fence": 7_i64}}},
        )
        .await
        .unwrap();
    assert!(matches!(
        fence_capacity_replay(&store, authority, &checkpoint).await,
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    ));
    assert_eq!(
        require_current_replay(&store, &terminal.id, Some(authority), None, &checkpoint).await,
        Err(SandboxStoreError::Conflict),
    );
    store
        .agents
        .update_one(row_filter.clone(), doc! {"$unset": {"op_lease": ""}})
        .await
        .unwrap();

    let store = store.enable_agent_ownership("first".into()).await.unwrap();
    let ownership = store.agent_ownership.as_ref().unwrap();
    ownership.register(member("first")).await.unwrap();
    let token = ownership
        .acquire(&terminal.id, "first")
        .await
        .unwrap()
        .unwrap()
        .token;
    require_current_replay(
        &store,
        &terminal.id,
        Some(authority),
        Some(&token),
        &checkpoint,
    )
    .await
    .unwrap();

    ownership.register(member("second")).await.unwrap();
    let owners = store
        .client
        .database(&store.agents.namespace().db)
        .collection::<Document>(crate::store::agent_ownership::OWNERS);
    assert_eq!(
        owners
            .update_one(
                row_filter,
                doc! {
                    "$set": {"instance_id": "second"}, "$inc": {"epoch": 1_i64},
                }
            )
            .await
            .unwrap()
            .matched_count,
        1
    );
    assert_eq!(
        require_current_replay(
            &store,
            &terminal.id,
            Some(authority),
            Some(&token),
            &checkpoint
        )
        .await,
        Err(SandboxStoreError::Conflict),
    );
    assert_eq!(
        store.get_agent(&terminal.id).await.unwrap().unwrap().status,
        AgentStatus::Failed
    );
    assert_eq!(
        store.agent_message_checkpoint(&terminal.id).await.unwrap(),
        Some(checkpoint)
    );
}

async fn fence_capacity_replay(
    store: &MongoSandboxStore,
    authority: ReplayAuthority<'_>,
    checkpoint: &AgentMessageCheckpoint,
) -> Result<(), ApplyError> {
    let mut session = store.client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    let result = scoped::read_and_fence_checkpoint(
        store,
        &authority.expected.id,
        Some(authority),
        checkpoint,
        &mut scope,
    )
    .await
    .map(|_| ());
    scope.release().abort_transaction().await.unwrap();
    result
}

fn member(instance_id: &str) -> Member {
    Member {
        instance_id: instance_id.into(),
        protocol: PROTOCOL_VERSION,
        relay_address: format!("http://{instance_id}.example"),
        expires_at_ms: 0,
        draining: false,
        owned_agents: 0,
        max_owned_agents: 4,
    }
}
