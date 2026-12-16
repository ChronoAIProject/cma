//! Actual gated adoption must not hide an Agent from restart discovery.
use super::retained_assessment::{adopt, fixture, ready_source};
use super::*;

use layer2_core::agent_ownership::{
    Member, OwnershipCoordinator, ScopedCandidate, WorkScope, PROTOCOL_VERSION,
};
use layer2_core::sandbox::store::{
    AgentStartupPublication, AgentStartupReady, AgentWorkDiscovery, StartupWorkFilter,
};
use layer3_adapter::wire::v4::{
    AgentProcessPlan, AgentResourcePlan, OpenAgentCompletePayload, WorktreeTarget,
};

const STARTUP_MEMBER: &str = "fixture-adopted-startup";

async fn due_startup_candidate(
    store: &MongoSandboxStore,
    scope: &WorkScope<'_>,
    agent: &Agent,
) -> Option<ScopedCandidate<AgentId>> {
    let holds = Default::default();
    let page = store
        .due_in(
            scope,
            std::time::SystemTime::now(),
            None,
            20,
            AgentWorkDiscovery::new(&holds, StartupWorkFilter::All),
        )
        .await
        .unwrap();
    page.candidates
        .into_iter()
        .find(|candidate| candidate.id == agent.id)
}

pub(super) async fn publish_adopted_startup(store: &MongoSandboxStore, agent: &Agent) -> Agent {
    let store = Arc::new(
        store
            .clone()
            .enable_agent_ownership(STARTUP_MEMBER.into())
            .await
            .unwrap(),
    );
    let buckets = [layer2_core::sandbox_shard_id(agent.sandbox_id.as_str())];
    let scope = WorkScope {
        member_instance_id: STARTUP_MEMBER,
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    let candidate = due_startup_candidate(&store, &scope, agent)
        .await
        .expect("the adopted Starting Agent remains discoverable");
    assert_eq!(candidate.sandbox_id, agent.sandbox_id);
    let ownership = OwnershipCoordinator::register(
        store.agent_ownership.as_ref().unwrap().clone(),
        Member {
            instance_id: STARTUP_MEMBER.into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://fixture.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 1,
        },
    )
    .await
    .unwrap();
    let authority = ownership.acquire(&agent.id).await.unwrap().unwrap();
    authority
        .run(async {
            let now = std::time::SystemTime::now();
            let claim = store
                .claim_in(&scope, &candidate, now, None)
                .await
                .map_err(|error| error.store_error)
                .unwrap()
                .unwrap();
            assert_eq!(claim.agent.id, agent.id);
            assert_eq!(
                claim.agent.conversation.last_seq,
                agent.conversation.last_seq
            );
            let effect_key = claim
                .lease
                .effect_keys(agent.id.as_str())
                .supervisor_operation_key("open_agent_complete");
            let base = claim.workspace.resolved_commit.clone().unwrap();
            let payload = OpenAgentCompletePayload {
                rt_op_id: effect_key.to_string(),
                resources: AgentResourcePlan {
                    agent_id: layer3_adapter::AgentSlot(agent.id.to_string()),
                    worktree: WorktreeTarget {
                        workspace: claim.workspace.name.clone(),
                        name: claim.worktree.name.clone(),
                    },
                    base: base.clone(),
                    files: vec![],
                    symlinks: vec![],
                    skills: vec![],
                },
                launch: AgentProcessPlan {
                    program: "fixture-agent".into(),
                    args: vec![],
                    env: Default::default(),
                },
            };
            store
                .scoped_agent_startup_writes()
                .unwrap()
                .pin_fixture_startup_open(&claim, &payload)
                .await
                .unwrap();
            let proof = AgentStartupReady {
                agent_id: agent.id.clone(),
                effect_key: effect_key.to_string(),
                open_request_sha256: layer2_core::profiles::content_digest(&payload).unwrap(),
                authority_fence: claim.lease.op_fence,
                runtime_generation: claim
                    .agent
                    .conversation
                    .runtime_generation
                    .unwrap_or_default()
                    .checked_add(1)
                    .unwrap(),
                conversation_id: format!("retained-conversation-{}", agent.id),
                worktree_path: claim.worktree.path.clone(),
                worktree_branch: format!("cma/{}-{effect_key}", claim.worktree.name),
                worktree_base_commit: base,
            };
            assert_eq!(
                store
                    .publish_startup_ready(&claim, &proof, &layer2_core::rfc3339_at(now))
                    .await
                    .unwrap(),
                AgentStartupPublication::Committed,
            );
        })
        .await
        .unwrap();
    assert!(due_startup_candidate(&store, &scope, agent).await.is_none());
    store.get_agent(&agent.id).await.unwrap().unwrap()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn live_discovery_pages_legacy_and_adopted_agents_without_rewriting_them() {
    let (client, name) = database("discovery_adopted").await;
    segments::schema::migrate(&client.database(&name))
        .await
        .unwrap();
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let legacy = ready_source(&store, "discovery_legacy").await;
    let claim = claim_startup_fixture(&store, "discovery_adopted").await;
    let lease = claim.lease.clone();
    let ready = publish_ready_fixture(&store, claim, "discovery_adopted").await;
    let adopted = adopt(&store, &ready, AgentLogKind::ConversationGap { frames: 1 }).await;
    // Reproduce a retained open with its original startup still executing.
    let result = store
        .agents
        .update_one(
            doc! {"_id": adopted.id.as_str(), "agent_settled_operation.operation_id": &lease.op_id},
            doc! {
                "$set": {"agent_command_admission_fence": 17_i64,
                    "op_lease": crate::store::sandbox_mongo::record_bson(&lease).unwrap()},
                "$unset": {"agent_settled_operation": "", "startup_ready_receipt": ""},
            },
        )
        .await
        .unwrap();
    assert_eq!(result.modified_count, 1);
    let adopted = store.get_agent(&adopted.id).await.unwrap().unwrap();
    assert_eq!(adopted.operation_lease(), Some(&lease));
    let original = store
        .agents
        .find_one(doc! {"_id": adopted.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        store
            .agent_command_admission_generation(&adopted.id)
            .await
            .unwrap(),
        Some(17)
    );
    assert_eq!(
        store
            .agent_command_admission_generation(&legacy.id)
            .await
            .unwrap(),
        Some(0)
    );
    assert_eq!(
        store
            .agent_command_admission_generation(&AgentId("absent-discovery-agent".into()))
            .await
            .unwrap(),
        None
    );
    let legacy_original = store
        .agents
        .find_one(doc! {"_id": legacy.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let mut cursor = None;
    let mut seen = Vec::new();
    loop {
        let page = store
            .live_agent_connections(&PageRequest::new(1, cursor).unwrap())
            .await
            .unwrap();
        assert_eq!(page.items.len(), 1);
        let candidate = &page.items[0];
        // Storage format must not grant recovery while ordinary connection
        // publication is still pending. A completed legacy connection is idle.
        if candidate.agent_id == adopted.id {
            assert!(!candidate.recovery_eligible);
            assert_eq!(candidate.revision, adopted.revision);
            assert_eq!(candidate.sandbox_id, adopted.sandbox_id);
        } else {
            assert_eq!(candidate.agent_id, legacy.id);
            assert!(candidate.recovery_eligible);
            assert_eq!(candidate.revision, legacy.revision);
            assert_eq!(candidate.sandbox_id, legacy.sandbox_id);
        }
        assert_eq!(candidate.runtime_generation, 1);
        seen.push(candidate.agent_id.clone());
        assert!(seen.len() <= 2, "discovery must advance its cursor");
        let Some(next) = page.next else { break };
        cursor = Some(next);
    }
    let mut expected = vec![adopted.id.clone(), legacy.id.clone()];
    expected.sort();
    assert_eq!(seen, expected);
    assert_eq!(
        store
            .agents
            .find_one(doc! {"_id": adopted.id.as_str()})
            .await
            .unwrap()
            .unwrap(),
        original
    );
    assert_eq!(
        store
            .agents
            .find_one(doc! {"_id": legacy.id.as_str()})
            .await
            .unwrap()
            .unwrap(),
        legacy_original
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn discovery_and_generation_hint_refuse_a_malformed_segmented_envelope() {
    let (client, name, store, agent) = fixture("discovery_corrupt").await;
    store
        .agents
        .update_one(
            doc! {"_id": agent.id.as_str()},
            doc! {"$set": {"agent_log_incarnation": "invalid"}},
        )
        .await
        .unwrap();
    let original = store
        .agents
        .find_one(doc! {"_id": agent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        store.agent_command_admission_generation(&agent.id).await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    assert!(matches!(
        store
            .live_agent_connections(&PageRequest::new(1, None).unwrap())
            .await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    assert_eq!(
        store
            .agents
            .find_one(doc! {"_id": agent.id.as_str()})
            .await
            .unwrap()
            .unwrap(),
        original
    );
    client.database(&name).drop().await.unwrap();
}
