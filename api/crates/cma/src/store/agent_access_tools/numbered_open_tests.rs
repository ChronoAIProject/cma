use super::*;
use crate::store::agent_control_transaction::restart::plan::{
    PinnedRestartDispatch, PINNED_RESTART_DISPATCH, SETTLED_RESTART_DISPATCH,
};
use crate::store::agent_tool_open::{read_verified, OpenIdentity, OpenPublication};
use crate::store::transaction_terminal::GuardedTerminal as _;
use layer2_core::profiles::content_digest;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer3_adapter::wire::v4::{
    AgentProcessPlan, MutationProvenance, ReopenAgent, Reopened, RestartAgentPayload,
    RestartAgentReceipt, RuntimeIdentity,
};
use layer3_adapter::wire::FencedReceipt;
use layer3_adapter::ConversationId;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn tool_open_requires_dispatched_successor_or_completed_receipt() {
    let (client, database, store, mut state) = persisted().await;
    let lineage = &mut state.resource.lineage;
    let tree = lineage.worktree.as_mut().unwrap();
    tree.status = WorktreeStatus::Ready;
    let agent = lineage.agent.as_mut().unwrap();
    agent.status = AgentStatus::Restarting;
    agent.conversation.conversation_id = Some("original-native".into());
    agent.conversation.runtime_generation = Some(2);
    agent.work = AgentWorkState::new(AgentWorkStep::None, NOW.into());
    agent.revision += 1;

    let lease = ActiveOpLease::successor(
        None,
        "fixture-restart".into(),
        MajorOpKind::RestartAgent,
        "fixture-member".into(),
        mongodb::bson::DateTime::now().timestamp_millis(),
    )
    .unwrap();
    let effect = lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("restart_agent");
    let options = crate::sandbox::runtime_options(agent, &lineage.sandbox, tree);
    let conversation = agent.conversation.conversation_id.clone().unwrap();
    let payload = RestartAgentPayload {
        rt_op_id: effect.to_string(),
        agent: ReopenAgent {
            agent_id: options.slot.clone(),
            conversation_id: ConversationId::new(conversation.clone()),
            cwd: options.working_directory.clone(),
            home: options.home_directory.clone(),
            launch: AgentProcessPlan {
                program: "fixture-agent".into(),
                args: vec![],
                env: Default::default(),
            },
        },
    };
    let attachment = AgentOpenRequest::new(effect.to_string(), options, Some(conversation.clone()));
    let runtime = lineage.sandbox.runtime.as_ref().unwrap();
    let provenance = MutationProvenance {
        originating_fence: lease.originating_fence(),
        runtime: RuntimeIdentity {
            sandbox_id: lineage.sandbox.id.to_string(),
            generation: runtime.provision_generation.unwrap(),
            home_identity: lineage
                .sandbox
                .lifecycle
                .home
                .as_ref()
                .unwrap()
                .attachment()
                .unwrap()
                .identity()
                .unwrap(),
            boot_id: runtime.boot_id.clone().unwrap(),
        },
        workspace_id: Some(agent.workspace_id.to_string()),
    };
    let digest = content_digest(&payload).unwrap();
    let identity = OpenIdentity {
        effect_id: effect.as_str(),
        request_sha256: &digest,
        provenance: &provenance,
        conversation_id: Some(&conversation),
        write_fence: lease.op_fence,
    };
    let fence = i64::try_from(lease.op_fence).unwrap();
    let dispatch = PinnedRestartDispatch {
        operation_id: lease.op_id.clone(),
        write_fence: lease.op_fence,
        payload_sha256: digest.clone(),
        payload: payload.clone(),
        provenance: provenance.clone(),
        attachment,
        stream_id: None,
    };
    let filter = doc! {"_id": agent.id.as_str()};
    let retained_lease = record_bson(&lease).unwrap();
    let mut row = crate::store::agents::agent_document(agent).unwrap();
    row.insert("op_lease", retained_lease.clone());
    save_agent_row(&store, &filter, &row).await;
    assert_eq!(observe(&store, lineage, &identity).await, None);

    let dispatch = record_bson(&dispatch).unwrap();
    row.insert(PINNED_RESTART_DISPATCH, dispatch.clone());
    save_agent_row(&store, &filter, &row).await;
    assert_eq!(
        observe(&store, lineage, &identity).await,
        Some(OpenPublication::Pending)
    );
    check_changed_identity(&store, lineage, &identity).await;

    let mut ready = lineage.agent.clone().unwrap();
    ready.status = AgentStatus::Ready;
    ready.ready_at = Some(NOW.into());
    ready.revision += 1;
    lineage.agent = Some(ready.clone());
    let mut row = crate::store::agents::agent_document(&ready).unwrap();
    row.insert("op_lease", retained_lease);
    row.insert(SETTLED_RESTART_DISPATCH, dispatch);
    row.insert(
        "agent_settled_operation",
        doc! {
            "operation_id": &lease.op_id,
            "op_fence": fence,
            "observation_generation": i64::try_from(ready.revision).unwrap(),
        },
    );
    save_agent_row(&store, &filter, &row).await;
    assert_eq!(observe(&store, lineage, &identity).await, None);

    let response = FencedReceipt::new(
        lease.op_fence,
        RestartAgentReceipt {
            rt_op_id: effect.to_string(),
            reopened: Reopened {
                agent_id: payload.agent.agent_id,
                conversation_id: payload.agent.conversation_id,
            },
        },
    );
    row.insert(
        "agent_restart_finality",
        doc! {
            "operation": "restart",
            "provenance": record_bson(&provenance).unwrap(),
            "response": record_bson(&response).unwrap(),
        },
    );
    save_agent_row(&store, &filter, &row).await;
    assert_eq!(
        observe(&store, lineage, &identity).await,
        Some(OpenPublication::Published)
    );
    check_changed_identity(&store, lineage, &identity).await;

    lineage
        .sandbox
        .runtime
        .as_mut()
        .unwrap()
        .provision_generation = Some(2);
    assert_eq!(observe(&store, lineage, &identity).await, None);
    client.database(&database).drop().await.unwrap();
}

async fn save_agent_row(store: &MongoSandboxStore, filter: &Document, row: &Document) {
    let result = store.agents.replace_one(filter.clone(), row).await.unwrap();
    assert_eq!(result.matched_count, 1);
}

async fn observe(
    store: &MongoSandboxStore,
    lineage: &ResourceLineage,
    identity: &OpenIdentity<'_>,
) -> Option<OpenPublication> {
    let mut session = store.client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    let publication = read_verified(store, &mut session, lineage, identity)
        .await
        .unwrap();
    session.abort_guarded().await.unwrap();
    publication
}

async fn check_changed_identity(
    store: &MongoSandboxStore,
    lineage: &ResourceLineage,
    identity: &OpenIdentity<'_>,
) {
    let mut changed_boot = identity.provenance.clone();
    changed_boot.runtime.boot_id = "c".repeat(32);
    let mut changed_home = identity.provenance.clone();
    changed_home.runtime.home_identity = "d".repeat(64);
    let changed_digest = "e".repeat(64);
    for (provenance, conversation_id, write_fence, request_sha256) in [
        (
            &changed_boot,
            identity.conversation_id,
            identity.write_fence,
            identity.request_sha256,
        ),
        (
            &changed_home,
            identity.conversation_id,
            identity.write_fence,
            identity.request_sha256,
        ),
        (
            identity.provenance,
            Some("another-native"),
            identity.write_fence,
            identity.request_sha256,
        ),
        (
            identity.provenance,
            identity.conversation_id,
            identity.write_fence + 1,
            identity.request_sha256,
        ),
        (
            identity.provenance,
            identity.conversation_id,
            identity.write_fence,
            changed_digest.as_str(),
        ),
    ] {
        let changed = OpenIdentity {
            effect_id: identity.effect_id,
            request_sha256,
            provenance,
            conversation_id,
            write_fence,
        };
        assert_eq!(observe(store, lineage, &changed).await, None);
    }
}
