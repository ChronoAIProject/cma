use super::*;
use crate::store::agent_access_fixtures::{admission, sandbox, workspace};
use layer3_adapter::wire::v4::{MutationProvenance, RuntimeIdentity, StopAgentReceipt};
use layer3_adapter::wire::FencedReceipt;
use layer3_adapter::AgentSlot;
use mongodb::bson::serialize_to_bson;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at an isolated local replica set"]
async fn persisted_restart_rollback_qualifies_a_subsequent_restart() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let database = client.database(&format!(
        "cma_restart_rollback_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let store = MongoSandboxStore::open(&client, database.name())
        .await
        .unwrap();
    let sandbox = sandbox("rollback-restart");
    let workspace = workspace(&sandbox, "rollback-restart");
    let mut agent = admission(&workspace, "rollback-restart")
        .materialize(&workspace)
        .unwrap()
        .agent;
    let completed_at = "2026-09-05T00:00:45Z";
    let conversation = "retained-conversation";
    agent.status = AgentStatus::Stopped;
    agent.stop_reason = Some(AgentStopReason::Owner);
    agent.stopped_at = Some(completed_at.into());
    agent.conversation.conversation_id = Some(conversation.into());
    agent.revision += 1;
    let completed_at_ms =
        i64::try_from(layer2_core::seconds_from_rfc3339(completed_at).unwrap() * 1000).unwrap();

    let mut lease = ActiveOpLease::successor(
        None,
        "first-restart".into(),
        MajorOpKind::RestartAgent,
        "first-member".into(),
        completed_at_ms - 46_000,
    )
    .unwrap()
    .take_over("rollback-member".into(), completed_at_ms - 500)
    .unwrap();
    lease.phase = OpExecPhase::FencingRollback;
    let write_fence = i64::try_from(lease.op_fence).unwrap();
    let origin = lease.originating_fence();
    let authority = lease.op_fence + 1;
    lease.op_fence = authority;
    agent.hydrate_operation_fence(authority);
    let action = lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("restart_rollback_stop");
    let runtime = RuntimeIdentity {
        sandbox_id: agent.sandbox_id.to_string(),
        generation: 4,
        boot_id: "retained-boot".into(),
        home_identity: "retained-home".into(),
    };
    let receipt = DurableAgentControlReceipt::Stop {
        provenance: MutationProvenance {
            originating_fence: origin,
            runtime: runtime.clone(),
            workspace_id: Some(agent.workspace_id.to_string()),
        },
        response: FencedReceipt::new(
            authority,
            StopAgentReceipt {
                rt_op_id: action.to_string(),
                slot: AgentSlot::new(agent.id.as_str()),
                live_processes: 0,
            },
        ),
    };
    let revision = i64::try_from(agent.revision).unwrap();
    let target = doc! {"_id": agent.id.as_str()};
    let mut row = target.clone();
    row.extend(doc! {
        "owner": agent.owner.as_str(), "revision": revision, "status": "stopped",
        "op_lease": serialize_to_bson(&lease).unwrap(),
        "record": serialize_to_bson(&agent).unwrap(),
        "agent_settled_operation": {
            "operation_id": &lease.op_id, "op_fence": i64::try_from(authority).unwrap(),
            "observation_generation": revision,
        },
        "agent_restart_rollback_finality": {
            "reservation": {
                "operation_id": &lease.op_id, "originating_fence": i64::try_from(origin).unwrap(),
                "write_fence": write_fence, "authority_fence": i64::try_from(authority).unwrap(),
                "action_key": action.as_str(),
            },
            "receipt": serialize_to_bson(&receipt).unwrap(),
            "conversation_id": conversation, "completed_at": completed_at,
        },
    });
    let mut missing = row.clone();
    missing.remove("agent_restart_rollback_finality");
    let mut wrong_fence = row.clone();
    wrong_fence
        .get_document_mut("agent_settled_operation")
        .unwrap()
        .insert("op_fence", write_fence);
    let mut malformed = row.clone();
    malformed.insert("agent_restart_rollback_finality", "malformed");
    store.agents.insert_one(missing.clone()).await.unwrap();
    assert!(store
        .read_owner_stop_acknowledgement(&agent)
        .await
        .unwrap()
        .is_none());
    assert!(read_rollback_stop_evidence(&missing, &agent)
        .unwrap()
        .is_none());
    store
        .agents
        .replace_one(target.clone(), wrong_fence.clone())
        .await
        .unwrap();
    assert!(matches!(
        store.read_owner_stop_acknowledgement(&agent).await,
        Err(SandboxStoreError::Conflict),
    ));
    assert!(matches!(
        read_rollback_stop_evidence(&wrong_fence, &agent),
        Err(SandboxStoreError::Conflict),
    ));
    store
        .agents
        .replace_one(target.clone(), malformed.clone())
        .await
        .unwrap();
    assert!(matches!(
        store.read_owner_stop_acknowledgement(&agent).await,
        Err(SandboxStoreError::Corrupt(_)),
    ));
    assert!(matches!(
        read_rollback_stop_evidence(&malformed, &agent),
        Err(SandboxStoreError::Corrupt(_)),
    ));
    store.agents.replace_one(target.clone(), row).await.unwrap();
    let stored = store.agents.find_one(target).await.unwrap().unwrap();
    let preflight = store.read_owner_stop_acknowledgement(&agent).await.unwrap();
    let admission = read_rollback_stop_evidence(&stored, &agent).unwrap();
    database.drop().await.unwrap();

    assert!(
        preflight.is_some() && admission.is_some(),
        "Restart qualification discarded persisted rollback finality (preflight: {}, admission: {})",
        preflight.is_some(),
        admission.is_some(),
    );
    let read = preflight.unwrap();
    assert!(admission == Some((read.stop.clone(), read.receipt.clone())));
    assert_eq!(read.stop.operation_id, lease.op_id);
    assert_eq!(read.stop.originating_fence, origin);
    assert_eq!(read.stop.completed_at, completed_at);
    assert_eq!(read.stop.agent_id, agent.id);
    assert_eq!(read.stop.workspace_id, agent.workspace_id);
    assert_eq!(read.stop.runtime.sandbox_id, agent.sandbox_id);
    assert_eq!(read.stop.runtime.generation, runtime.generation);
    assert_eq!(read.stop.runtime.boot_id, runtime.boot_id);
    assert_eq!(read.stop.runtime.home_identity, runtime.home_identity);
    assert_eq!(read.worktree_id, agent.worktree_id);
    assert_eq!(read.conversation_id, conversation);
}
