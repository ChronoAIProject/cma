use std::collections::{BTreeMap, BTreeSet};
use std::time::SystemTime;

use layer2_core::{
    agent_ownership::{Member, OwnershipStore, WorkScope, PROTOCOL_VERSION},
    sandbox::{
        lifecycle::ActiveOpLease,
        store::{
            AgentAdmission, AgentAdmissionResult, AgentAdmissionStore, AgentStore,
            AgentWorkDiscovery, AgentWorkerStore, PendingAgentWork, StartupWorkFilter,
            WorkspaceStore,
        },
        AgentOrigin, WorkspaceStatus, WorkspaceWorkState, WorkspaceWorkStep,
    },
    AgentId, WorktreeId,
};
use mongodb::bson::{doc, Document};

use crate::store::{
    agent_ownership::MongoAgentOwnership, sandbox_maintenance::mongo_integration_tests::fixture,
};

use super::{mongo_fixture::Fixture, workspace_lane::pending_workspace};

pub(super) async fn assert_agent_lane(scope: &WorkScope<'_>, members: usize) {
    let test = Fixture::new().await;
    let due_at = "2026-09-06T00:00:00Z";
    let mut parents = BTreeMap::new();
    let mut cases = vec![
        ("sbx-e2-16", "agt_e2_local_1", due_at),
        ("sbx-e2-16", "agt_e2_local_2", due_at),
        ("sbx-e2-47", "agt_e2_local_3", due_at),
    ];
    if members > 1 {
        cases.extend([
            ("sbx-e2-01", "agt_e2_foreign_1", "2026-09-05T00:00:00Z"),
            ("sbx-e2-03", "agt_e2_foreign_2", "2026-09-05T00:00:00Z"),
        ]);
    }
    let mut admitted = BTreeMap::new();
    for (parent_id, id, ready_at) in cases {
        if let std::collections::btree_map::Entry::Vacant(entry) = parents.entry(parent_id) {
            let (sandbox, example_agent) = fixture(&test.store, parent_id).await;
            let mut workspace =
                pending_workspace(&sandbox, &format!("workspace-{parent_id}"), due_at);
            workspace.status = WorkspaceStatus::Ready;
            workspace.work = WorkspaceWorkState::new(WorkspaceWorkStep::None, due_at.into());
            workspace.ready_at = Some(due_at.into());
            workspace.resolved_commit = Some("a".repeat(40));
            test.store
                .create_workspace(workspace.clone())
                .await
                .unwrap();
            entry.insert((workspace, example_agent.profile, example_agent.capabilities));
        }
        let (workspace, profile, capabilities) = &parents[parent_id];
        let admission = AgentAdmission {
            binding: None,
            created_by: None,
            owner: workspace.owner.clone(),
            workspace_id: workspace.id.clone(),
            agent_id: AgentId(id.into()),
            worktree_id: WorktreeId(format!("wkt_{id}")),
            profile: profile.clone(),
            capabilities: capabilities.clone(),
            title: None,
            first_message: None,
            origin: AgentOrigin::Manual,
            creation_key: format!("startup-{id}"),
            event_at: ready_at.into(),
        };
        let result = test.store.admit_agent(admission).await.unwrap();
        assert!(matches!(result, AgentAdmissionResult::Created(_)));
        let row = test
            .db
            .collection::<Document>("agents")
            .find_one(doc! { "_id": id })
            .await
            .unwrap()
            .unwrap();
        admitted.insert(id, row.get_document("op_lease").unwrap().clone());
    }

    let now = SystemTime::now();
    let holds = BTreeSet::new();
    let filter = AgentWorkDiscovery::new(&holds, StartupWorkFilter::All);
    test.take_commands("agents");
    let mut cursor = None;
    let mut discovered = Vec::new();
    for id in ["agt_e2_local_1", "agt_e2_local_2", "agt_e2_local_3"] {
        let page = test
            .store
            .due_in(scope, now, cursor.as_ref(), 1, filter)
            .await
            .unwrap();
        assert_eq!(page.candidates.len(), 1);
        let candidate = page.candidates.into_iter().next().unwrap();
        assert_eq!(candidate.id.as_str(), id);
        assert!(scope.accepts(&candidate));
        cursor = page.next;
        discovered.push(candidate);
    }
    assert!(cursor.is_none());
    assert_eq!(discovered[0].sandbox_id, discovered[1].sandbox_id);
    assert_ne!(discovered[1].sandbox_id, discovered[2].sandbox_id);
    assert_eq!(
        test.assert_scoped_queries("Agent", members, "agents", scope.buckets)
            .await,
        3
    );

    let candidate = &discovered[0];
    assert_owner_aware_discovery(&test, scope, members, &candidate.id, &discovered[1].id).await;

    let record = test.store.get_agent(&candidate.id).await.unwrap().unwrap();
    let pending = PendingAgentWork::from_agent(&record).unwrap();
    let cooldowns = BTreeMap::from([(candidate.id.clone(), pending)]);
    test.take_commands("agents");
    let paced = AgentWorkDiscovery {
        acquisition_cooldowns: Some(&cooldowns),
        ..filter
    };
    let page = test.store.due_in(scope, now, None, 1, paced).await.unwrap();
    assert_eq!(page.candidates.len(), 1);
    assert_eq!(page.candidates[0].id, discovered[1].id);
    assert_eq!(
        test.assert_scoped_queries("Agent paced", members, "agents", scope.buckets)
            .await,
        1
    );

    let stale = WorkScope {
        placement_revision: scope.placement_revision + 1,
        ..*scope
    };
    assert!(test
        .store
        .claim_in(&stale, candidate, now, None)
        .await
        .map_err(|error| error.store_error)
        .unwrap()
        .is_none());
    assert!(test.take_commands("agents").is_empty());
    let contender = WorkScope {
        member_instance_id: "fixture-contending-agent",
        ..*scope
    };
    let (left, right) = tokio::join!(
        test.store.claim_in(scope, candidate, now, None),
        test.store.claim_in(&contender, candidate, now, None),
    );
    let (winner, member) = match (
        left.map_err(|error| error.store_error).unwrap(),
        right.map_err(|error| error.store_error).unwrap(),
    ) {
        (Some(winner), None) => (winner, scope.member_instance_id),
        (None, Some(winner)) => (winner, contender.member_instance_id),
        _ => panic!("exactly one guarded Agent claim must commit"),
    };
    assert_eq!(winner.agent.id, candidate.id);
    assert_eq!(winner.sandbox.id, candidate.sandbox_id);
    assert_eq!(winner.lease.owner_member, member);
    let original = &admitted[candidate.id.as_str()];
    assert_eq!(winner.lease.op_id, original.get_str("op_id").unwrap());
    assert_eq!(
        winner.lease.deadline_at_ms,
        original.get_i64("deadline_at_ms").unwrap()
    );
    assert_eq!(winner.lease.op_fence, 1);
    let persisted = test
        .db
        .collection::<Document>("agents")
        .find_one(doc! {"_id": candidate.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let durable_lease: ActiveOpLease = mongodb::bson::deserialize_from_document(
        persisted.get_document("op_lease").unwrap().clone(),
    )
    .unwrap();
    assert_eq!(durable_lease, winner.lease);
    test.db.drop().await.unwrap();
}

async fn assert_owner_aware_discovery(
    test: &Fixture,
    scope: &WorkScope<'_>,
    members: usize,
    first: &AgentId,
    next: &AgentId,
) {
    let ownership = MongoAgentOwnership::open(test.db.client(), test.db.name())
        .await
        .unwrap();
    let routed = test
        .store
        .clone()
        .enable_agent_ownership(scope.member_instance_id.into())
        .await
        .unwrap();
    let foreign = "fixture-former-agent-owner";
    ownership
        .register(Member {
            instance_id: foreign.into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "https://example.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 8,
        })
        .await
        .unwrap();
    let lease = ownership.acquire(first, foreign).await.unwrap().unwrap();
    assert_eq!(lease.token.instance_id, foreign);
    test.take_commands("agents");

    let holds = BTreeSet::new();
    let page = routed
        .due_in(
            scope,
            SystemTime::now(),
            None,
            1,
            AgentWorkDiscovery::new(&holds, StartupWorkFilter::All),
        )
        .await
        .unwrap();
    assert_eq!(page.candidates.len(), 1);
    assert_eq!(&page.candidates[0].id, next);
    assert_eq!(
        test.assert_scoped_queries("Agent ownership-aware", members, "agents", scope.buckets)
            .await,
        1
    );
    ownership.release(&lease.token).await.unwrap();
}
