//! Give the core store's work discovery the enabled features and members of this store.
use super::*;
use cma_core_store::agent_failure_pacing::discovery::{
    self as work, DiscoveryContext, StartupMembers,
};
pub(in crate::store) use cma_core_store::agent_failure_pacing::discovery::{
    pipeline_hint, DiscoveryScope,
};
use layer2_core::agent_ownership::{DuePage, ScopedCursor, WorkScope};
use layer2_core::sandbox::store::AgentWorkDiscovery;
#[cfg(test)]
use layer2_core::sandbox::store::StartupWorkFilter;
use layer2_core::AgentId;
use std::time::SystemTime;

pub(in crate::store) fn context(store: &MongoSandboxStore) -> DiscoveryContext {
    DiscoveryContext {
        inspection_park: store.agent_inspection_parking,
        ownership_hints: store.ownership_retry_hints_active(),
        hint_time: super::ownership::policy_now(store),
        readers: READERS,
    }
}

pub(in crate::store) async fn due_startup(
    store: &MongoSandboxStore,
    scope: &WorkScope<'_>,
    now: SystemTime,
    after: Option<&ScopedCursor<(String, AgentId)>>,
    limit: u16,
    filter: AgentWorkDiscovery<'_>,
) -> Result<DuePage<AgentId, (String, AgentId)>, SandboxStoreError> {
    let members = StartupMembers {
        owned: store.agent_ownership.is_some(),
        rows: store
            .client
            .database(&store.agents.namespace().db)
            .collection(crate::store::agent_ownership::MEMBERS),
        terminated: crate::store::agent_ownership::terminated_incarnation_filter(),
    };
    store
        .core()
        .due_agent_startup(scope, now, after, limit, filter, members)
        .await
}

pub(in crate::store) async fn probe_scope(
    store: &MongoSandboxStore,
    now: &str,
    include_claimed: bool,
) -> Result<DiscoveryScope, SandboxStoreError> {
    store
        .core()
        .probe_agent_work(&context(store), now, include_claimed)
        .await
}

#[cfg(test)]
pub(in crate::store) fn pipeline(
    store: &MongoSandboxStore,
    now: &str,
    limit: u16,
    holds: &std::collections::BTreeSet<AgentId>,
) -> Vec<Document> {
    filtered_pipeline(
        store,
        now,
        limit,
        AgentWorkDiscovery::new(holds, StartupWorkFilter::All),
    )
}

#[cfg(test)]
pub(in crate::store) fn filtered_pipeline(
    store: &MongoSandboxStore,
    now: &str,
    limit: u16,
    filter: AgentWorkDiscovery<'_>,
) -> Vec<Document> {
    let scope = DiscoveryScope::all(&context(store));
    filtered_pipeline_scoped(store, now, limit, filter, scope)
}

#[cfg(test)]
pub(in crate::store) fn filtered_pipeline_scoped(
    store: &MongoSandboxStore,
    now: &str,
    limit: u16,
    filter: AgentWorkDiscovery<'_>,
    scope: DiscoveryScope,
) -> Vec<Document> {
    work::filtered_pipeline_scoped(&context(store), now, limit, filter, scope)
}

#[cfg(test)]
pub(in crate::store) fn owned_pipeline(
    store: &MongoSandboxStore,
    now: &str,
    limit: u16,
    after: Option<&str>,
    holds: &std::collections::BTreeSet<AgentId>,
) -> Vec<Document> {
    filtered_owned_pipeline(
        store,
        now,
        limit,
        after,
        AgentWorkDiscovery::new(holds, StartupWorkFilter::All),
    )
}

#[cfg(test)]
pub(in crate::store) fn filtered_owned_pipeline(
    store: &MongoSandboxStore,
    now: &str,
    limit: u16,
    after: Option<&str>,
    filter: AgentWorkDiscovery<'_>,
) -> Vec<Document> {
    let scope = DiscoveryScope::all(&context(store));
    filtered_owned_pipeline_scoped(store, now, limit, after, filter, scope)
}

#[cfg(test)]
pub(in crate::store) fn filtered_owned_pipeline_scoped(
    store: &MongoSandboxStore,
    now: &str,
    limit: u16,
    after: Option<&str>,
    filter: AgentWorkDiscovery<'_>,
    scope: DiscoveryScope,
) -> Vec<Document> {
    work::filtered_owned_pipeline_scoped(&context(store), now, limit, after, filter, scope)
}

pub(in crate::store) fn filtered_owned_candidates_pipeline_scoped(
    store: &MongoSandboxStore,
    now: &str,
    limit: u16,
    after: Option<&str>,
    filter: AgentWorkDiscovery<'_>,
    scope: DiscoveryScope,
    projection: Document,
) -> Vec<Document> {
    let context = context(store);
    work::filtered_owned_candidates_pipeline_scoped(
        &context, now, limit, after, filter, scope, projection,
    )
}

#[cfg(test)]
pub(in crate::store) async fn assert_bad_startup_row_does_not_hide_next(
    store: &MongoSandboxStore,
    agent: &layer2_core::sandbox::Agent,
    scope: &layer2_core::agent_ownership::WorkScope<'_>,
    now: std::time::SystemTime,
) {
    use layer2_core::sandbox::store::AgentWorkerStore;
    let healthy_bucket = layer2_core::sandbox_shard_id(agent.sandbox_id.as_str());
    let bad_bucket = (healthy_bucket + 1) % layer2_core::SHARD_BUCKET_COUNT;
    let mut buckets = [healthy_bucket, bad_bucket];
    buckets.sort_unstable();
    let scope = layer2_core::agent_ownership::WorkScope {
        buckets: &buckets,
        ..*scope
    };
    let id = "000-incorrect-shard";
    store.agents.insert_one(mongodb::bson::doc! {
        "_id": id, "owner": agent.owner.as_str(), "sandbox_id": agent.sandbox_id.as_str(),
        "workspace_id": agent.workspace_id.as_str(), "worktree_id": "fixture-invalid-worktree",
        "creation_key": "fixture-invalid-creation", "status": "starting", "shard_id": i32::from(bad_bucket),
        "work_ready_at": &agent.work.ready_at, "op_lease": {"op_kind": "start_agent",
            "owner_member": "unclaimed", "lease_until_ms": 0_i64},
    }).await.unwrap();
    let empty = Default::default();
    let filter = AgentWorkDiscovery::new(&empty, StartupWorkFilter::All);
    let page = store.due_in(&scope, now, None, 1, filter).await.unwrap();
    assert!(page.candidates.is_empty());
    let next = page.next.expect("the skipped row consumed one scan slot");
    let page = store
        .due_in(&scope, now, Some(&next), 1, filter)
        .await
        .unwrap();
    assert_eq!(page.candidates[0].id, agent.id);
    store
        .agents
        .delete_one(mongodb::bson::doc! {"_id": id})
        .await
        .unwrap();
}
