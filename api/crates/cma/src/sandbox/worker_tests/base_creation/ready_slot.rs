//! Start the slot Agents a Create published through their own startup
//! admission, as the Agent worker does, so entry points that require Ready
//! Agents observe the published roster.
use super::super::native_suspension_tests::FencedNativeFixture;
use crate::store::MongoSandboxStore;
use layer2_core::agent_ownership::{Member, OwnershipCoordinator, WorkScope, PROTOCOL_VERSION};
use layer2_core::sandbox::store::{
    AgentStartupPublication, AgentStartupReady, AgentWorkDiscovery, AgentWorkerStore,
    StartupWorkFilter,
};
use layer2_core::sandbox::Sandbox;
use layer3_adapter::wire::v4::{
    AgentProcessPlan, AgentResourcePlan, OpenAgentCompletePayload, WorktreeTarget,
};
use std::sync::Arc;
use std::time::SystemTime;

const MEMBER: &str = "roster-entry-fixture";

/// Publish every due startup of `sandbox` Ready and return how many started.
pub(in crate::sandbox::worker_tests) async fn start_slot_agents(
    fixture: &FencedNativeFixture,
    sandbox: &Sandbox,
) -> usize {
    let database = fixture.database();
    let store = Arc::new(
        MongoSandboxStore::open(database.client(), database.name())
            .await
            .unwrap()
            .enable_agent_ownership(MEMBER.into())
            .await
            .unwrap(),
    );
    let ownership = OwnershipCoordinator::register(
        store.agent_ownership.as_ref().unwrap().clone(),
        Member {
            instance_id: MEMBER.into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://roster-entry-fixture.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 8,
        },
    )
    .await
    .unwrap();
    let bucket = [layer2_core::sandbox_shard_id(sandbox.id.as_str())];
    let scope = WorkScope {
        member_instance_id: MEMBER,
        protocol: PROTOCOL_VERSION,
        buckets: &bucket,
        placement_revision: 1,
    };
    let holds = Default::default();
    let due = store
        .due_in(
            &scope,
            SystemTime::now(),
            None,
            8,
            AgentWorkDiscovery::new(&holds, StartupWorkFilter::All),
        )
        .await
        .unwrap();
    let writes = store.scoped_agent_startup_writes().unwrap();
    let mut started = 0;
    for candidate in due
        .candidates
        .iter()
        .filter(|candidate| candidate.sandbox_id == sandbox.id)
    {
        let authority = ownership.acquire(&candidate.id).await.unwrap().unwrap();
        authority
            .run(async {
                let now = SystemTime::now();
                let claim = store
                    .claim_in(&scope, candidate, now, None)
                    .await
                    .map_err(|error| error.store_error)
                    .unwrap()
                    .unwrap();
                let effect_key = claim
                    .lease
                    .effect_keys(claim.agent.id.as_str())
                    .supervisor_operation_key("open_agent_complete");
                let base_commit = claim
                    .workspace
                    .resolved_commit
                    .clone()
                    .expect("a Ready Workspace records its commit");
                let payload = OpenAgentCompletePayload {
                    rt_op_id: effect_key.to_string(),
                    resources: AgentResourcePlan {
                        agent_id: layer3_adapter::AgentSlot(claim.agent.id.to_string()),
                        worktree: WorktreeTarget {
                            workspace: claim.workspace.name.clone(),
                            name: claim.worktree.name.clone(),
                        },
                        base: base_commit.clone(),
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
                writes
                    .pin_fixture_startup_open(&claim, &payload)
                    .await
                    .unwrap();
                let proof = AgentStartupReady {
                    agent_id: claim.agent.id.clone(),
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
                    conversation_id: format!("slot-{}", claim.agent.id),
                    worktree_path: claim.worktree.path.clone(),
                    worktree_branch: format!("cma/{}-{effect_key}", claim.worktree.name),
                    worktree_base_commit: base_commit,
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
        started += 1;
    }
    started
}
