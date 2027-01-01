use super::*;
use crate::store::sandbox_mongo::record_bson;
use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};
use layer2_core::profiles::{SkillRef, SkillSource};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::{
    AgentOperationService, AgentRuntimeConnection, AgentRuntimeError, AgentRuntimeRegistry,
    AgentRuntimeTarget,
};
use layer2_core::{AgentId, Authorization, Caller, Capability, SkillId};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn scoped_skill_claim_uses_settled_startup_fence_and_skips_malformed_row() {
    use crate::store::agent_admission::mongo_integration_tests::c3b_idle_startup_fixture;
    use layer2_core::sandbox::store::{
        AgentStartupPublication, AgentWorkDiscovery, StartupWorkFilter,
    };

    let (client, name, store, admission) = c3b_idle_startup_fixture("ready_skill").await;
    let agent = store.get_agent(&admission.agent_id).await.unwrap().unwrap();
    let shard_id = layer2_core::sandbox_shard_id(agent.sandbox_id.as_str());
    let scope = WorkScope {
        member_instance_id: "fixture-manager",
        protocol: PROTOCOL_VERSION,
        buckets: &[shard_id],
        placement_revision: 1,
    };
    let now = SystemTime::now();
    let holds = Default::default();
    let discovery = AgentWorkDiscovery::new(&holds, StartupWorkFilter::All);
    let due = store.due_in(&scope, now, None, 1, discovery).await.unwrap();
    let claim = store
        .claim_in(&scope, &due.candidates[0], now, None)
        .await
        .map_err(|error| error.store_error)
        .unwrap()
        .unwrap();
    let proof = startup::startup_ready_proof(&store, &claim).await;
    assert_eq!(
        store
            .publish_startup_ready(&claim, &proof, &layer2_core::rfc3339_at(now))
            .await
            .unwrap(),
        AgentStartupPublication::Committed
    );
    assert_ready_skill_claim(&store, &claim.agent.id, &scope).await;
    client.database(&name).drop().await.unwrap();
}

async fn assert_ready_skill_claim(store: &MongoSandboxStore, id: &AgentId, scope: &WorkScope<'_>) {
    let ready = store.get_agent(id).await.unwrap().unwrap();
    assert_eq!(ready.status, AgentStatus::Ready);
    assert!(ready.operation_fence() > 0);
    assert!(ready.operation_lease().is_none());
    let current =
        AgentOperationService::new(Arc::new(store.clone()), Arc::new(SkillAdmissionRuntime))
            .install_skill(
                &Caller::new(
                    ready.owner.clone(),
                    Authorization::new([Capability::UseOwnSandboxes]),
                ),
                id,
                SkillRef {
                    source: SkillSource::Ornn,
                    id: SkillId::new("fixture-skill"),
                    version: Some("1.0.0".into()),
                },
            )
            .await
            .unwrap();
    let skill = current.work.pending_skill().unwrap();
    let origin = skill.origin.as_ref().unwrap();
    assert_eq!(origin.operation_id, "install-skill:1");
    assert_eq!(origin.originating_fence, ready.work.next_fence);
    let key = doc! {"_id": id.as_str()};

    let row = store.agents.find_one(key.clone()).await.unwrap().unwrap();
    let retained = row.get_document("op_lease").unwrap().clone();
    assert_eq!(retained.len(), 1);
    let mut malformed = row.clone();
    malformed.insert("_id", "000-malformed-fixture");
    malformed.insert("creation_key", "malformed-fixture");
    malformed.insert("worktree_id", "wt_malformed_fixture");
    let wrong_sandbox = (0..)
        .map(|index| format!("other-skill-parent-{index}"))
        .find(|value| {
            !scope
                .buckets
                .contains(&layer2_core::sandbox_shard_id(value))
        })
        .unwrap();
    malformed.insert("sandbox_id", wrong_sandbox);
    store.agents.insert_one(malformed).await.unwrap();

    let now = SystemTime::now();
    let candidate = store
        .due_skills_in(scope, now, 1, &Default::default())
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(&candidate.id, id);
    let operation = ActiveOpLease::successor(
        None,
        "competing-stop".into(),
        MajorOpKind::StopAgent,
        "fixture-stop-worker".into(),
        1_000,
    )
    .unwrap();
    store
        .agents
        .update_one(
            key.clone(),
            doc! {
                "$set": {"op_lease": record_bson(&operation).unwrap()},
            },
        )
        .await
        .unwrap();
    assert!(store
        .due_skills_in(scope, now, 1, &Default::default())
        .await
        .unwrap()
        .is_empty());
    let lease = Duration::from_secs(5);
    assert!(store
        .claim_skill_in(scope, &candidate, now, lease)
        .await
        .unwrap()
        .is_none());
    store
        .agents
        .update_one(
            key.clone(),
            doc! {
                "$set": {"op_lease": retained},
            },
        )
        .await
        .unwrap();
    let claimed = store
        .claim_skill_in(scope, &candidate, now, lease)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claimed.operation_fence(), current.operation_fence());
    assert!(claimed.operation_lease().is_none());
    assert_eq!(claimed.work.pending_skill(), Some(skill));
    assert!(claimed
        .work
        .owns(scope.member_instance_id, current.work.next_fence));

    // Restart Ready retains the full lease with this settlement witness. Restore
    // the unrelated skill's original work snapshot to exercise both envelopes.
    store.agents.replace_one(key.clone(), &row).await.unwrap();
    let mut restart = ActiveOpLease::successor(
        None,
        "fixture-restart".into(),
        MajorOpKind::RestartAgent,
        "fixture-restart-worker".into(),
        1_000,
    )
    .unwrap();
    restart.op_fence = current.operation_fence();
    store
        .agents
        .update_one(
            key.clone(),
            doc! {
                "$set": {"op_lease": record_bson(&restart).unwrap()},
                "$unset": {"agent_settled_operation": ""},
            },
        )
        .await
        .unwrap();
    let fence = i64::try_from(restart.op_fence).unwrap();
    for settlement in [
        None,
        Some(doc! {"operation_id": "wrong-restart", "op_fence": fence}),
        Some(doc! {"operation_id": &restart.op_id, "op_fence": fence + 1}),
    ] {
        if let Some(settlement) = settlement {
            store
                .agents
                .update_one(
                    key.clone(),
                    doc! {"$set": {"agent_settled_operation": settlement}},
                )
                .await
                .unwrap();
        }
        assert!(store
            .due_skills_in(scope, now, 1, &Default::default())
            .await
            .unwrap()
            .is_empty());
        assert!(store
            .claim_skill_in(scope, &candidate, now, lease)
            .await
            .unwrap()
            .is_none());
    }
    store.agents.update_one(
        key,
        doc! {"$set": {"agent_settled_operation": {"operation_id": &restart.op_id, "op_fence": fence}}},
    ).await.unwrap();
    assert_eq!(
        store
            .due_skills_in(scope, now, 1, &Default::default())
            .await
            .unwrap()
            .as_slice(),
        std::slice::from_ref(&candidate)
    );
    let claimed = store
        .claim_skill_in(scope, &candidate, now, lease)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claimed.operation_fence(), restart.op_fence);
    assert!(claimed.operation_lease().is_none());
    assert_eq!(claimed.work.pending_skill(), Some(skill));
}

struct SkillAdmissionRuntime;

#[async_trait::async_trait]
impl AgentRuntimeRegistry for SkillAdmissionRuntime {
    async fn resolve(
        &self,
        _target: &AgentRuntimeTarget,
    ) -> Result<AgentRuntimeConnection, AgentRuntimeError> {
        Err(AgentRuntimeError::NotFound)
    }

    async fn fence(&self, _agent: &AgentId, _fence: u64) -> Result<(), AgentRuntimeError> {
        panic!("skill admission must not fence a runtime")
    }
}
