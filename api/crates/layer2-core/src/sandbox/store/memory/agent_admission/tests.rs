use super::*;

#[tokio::test]
async fn startup_probe_and_exclusion_distinguish_a_takeover() {
    use crate::agent_ownership::{WorkScope, PROTOCOL_VERSION};
    use crate::sandbox::store::{
        AgentWorkDiscovery, AgentWorkerStore, PendingAgentWork, StartupWorkFilter,
    };
    use std::{
        collections::{BTreeMap, BTreeSet},
        time::SystemTime,
    };

    let store = super::super::agent_admission_tests::ready_store(2).await;
    let admission = super::super::agent_admission_tests::admission("startup-probe");
    let created = store.admit_agent(admission).await.unwrap();
    let agent = &created.creation().agent;
    let parent = BTreeSet::from([agent.sandbox_id.clone()]);
    let held = BTreeSet::from([agent.id.clone()]);
    let buckets = [crate::sandbox_shard_id(agent.sandbox_id.as_str())];
    let scope = WorkScope {
        member_instance_id: "initial",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    let now = SystemTime::now();
    let none = BTreeSet::new();
    let probe = AgentWorkDiscovery::new(&none, StartupWorkFilter::Probe(&agent.sandbox_id));
    let exclude = AgentWorkDiscovery::new(&held, StartupWorkFilter::Exclude(&parent));
    assert!(store
        .due_in(&scope, now, None, 1, probe)
        .await
        .unwrap()
        .candidates
        .is_empty());
    super::startup_commands::bind_fixture_runtime(
        store.lock().domain.sandboxes.get_mut(&agent.sandbox_id).unwrap(),
    );
    let page = store.due_in(&scope, now, None, 1, probe).await.unwrap();
    assert_eq!(page.candidates.len(), 1);
    assert!(store
        .due_in(&scope, now, None, 1, exclude)
        .await
        .unwrap()
        .candidates
        .is_empty());
    let cooldowns = BTreeMap::from([(
        agent.id.clone(),
        PendingAgentWork::from_agent(agent).unwrap(),
    )]);
    let cooling = AgentWorkDiscovery {
        acquisition_cooldowns: Some(&cooldowns),
        ..probe
    };
    assert!(store
        .due_in(&scope, now, None, 1, cooling)
        .await
        .unwrap()
        .candidates
        .is_empty());
    let first = store
        .claim_in(&scope, &page.candidates[0], now, None)
        .await
        .map_err(|error| error.store_error)
        .unwrap()
        .unwrap();
    store
        .lock()
        .agent_startup
        .get_mut(&agent.id)
        .unwrap()
        .lease
        .as_mut()
        .unwrap()
        .lease_until_ms = 0;
    let different = WorkScope {
        member_instance_id: "takeover",
        ..scope
    };
    assert!(store
        .due_in(&different, now, None, 1, probe)
        .await
        .unwrap()
        .candidates
        .is_empty());
    let due = store
        .due_in(&different, now, None, 1, exclude)
        .await
        .unwrap();
    let second = store
        .claim_in(&different, &due.candidates[0], now, None)
        .await
        .map_err(|error| error.store_error)
        .unwrap()
        .unwrap();
    assert_eq!(second.lease.op_fence, first.lease.op_fence + 1);
    assert_eq!(
        second.lease.originating_fence(),
        first.lease.originating_fence()
    );
}
