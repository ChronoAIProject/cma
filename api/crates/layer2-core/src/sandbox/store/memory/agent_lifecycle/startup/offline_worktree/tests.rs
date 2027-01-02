use super::*;
use crate::agent_ownership::{ScopedCandidate, WorkScope};
use crate::sandbox::store::memory::agent_admission_tests::{admission, ready_store};
use crate::sandbox::store::memory::startup_commands::{
    bind_fixture_runtime, fixture_startup_proof,
};
use crate::sandbox::store::{AgentAdmissionStore, AgentWorkerStore};

#[tokio::test]
async fn offline_worktree_materialization_qualifies_original_open() {
    let store = ready_store(2).await;
    let mut request = admission("offline-worktree");
    request.event_at = crate::now_rfc3339();
    let admitted = store.admit_agent(request).await.unwrap();
    let id = &admitted.creation().agent.id;
    {
        let mut state = store.lock();
        let sandbox = state.sandboxes.values_mut().next().unwrap();
        bind_fixture_runtime(sandbox);
        let runtime = sandbox.runtime.take();
        sandbox.status = SandboxStatus::Paused;
        assert_eq!(materialization(&state, id), Ok(None));
        assert_locked_rows_and_absent_startup(&mut state, id);
        let sandbox = state.sandboxes.values_mut().next().unwrap();
        sandbox.runtime = runtime;
        sandbox.status = SandboxStatus::Active;
    }

    let claim = claim_startup(&store, &admitted.creation().agent).await;
    let proof = fixture_startup_proof(&store, &claim);
    assert_pinned_open(&mut store.lock(), &claim, &proof.effect_key);

    assert_eq!(
        store
            .publish_startup_ready(&claim, &proof, &crate::now_rfc3339())
            .await
            .unwrap(),
        AgentStartupPublication::Committed
    );
    assert_ready_proofs(&mut store.lock(), &claim, &proof.effect_key);
}

fn assert_locked_rows_and_absent_startup(state: &mut State, id: &crate::ids::AgentId) {
    let captured = state.agents[id].clone();
    let tree = state.worktrees[&captured.worktree_id].clone();
    let check = |state: &State| {
        offline_worktree_materialization(
            state,
            &captured,
            &state.workspaces[&captured.workspace_id],
            &tree,
        )
    };
    assert_eq!(check(state), Ok(None));

    state.agents.get_mut(id).unwrap().revision += 1;
    assert_eq!(check(state), Err(SandboxStoreError::Conflict));
    state.agents.remove(id).unwrap();
    assert_eq!(check(state), Err(SandboxStoreError::Conflict));
    state.agents.insert(id.clone(), captured.clone());

    state.worktrees.get_mut(&tree.id).unwrap().revision += 1;
    assert_eq!(check(state), Err(SandboxStoreError::Conflict));
    state.worktrees.remove(&tree.id).unwrap();
    assert_eq!(check(state), Err(SandboxStoreError::Conflict));
    state.worktrees.insert(tree.id.clone(), tree);

    let startup = state.agent_startup.remove(id).unwrap();
    let removed = state.worktrees.get_mut(&captured.worktree_id).unwrap();
    let original_status = removed.status;
    removed.status = WorktreeStatus::Removed;
    let branch = removed.branch.clone();
    assert_eq!(materialization(state, id), Ok(None));
    state
        .worktrees
        .get_mut(&captured.worktree_id)
        .unwrap()
        .branch = "cma/other".into();
    assert_eq!(materialization(state, id), Err(SandboxStoreError::Conflict));
    let removed = state.worktrees.get_mut(&captured.worktree_id).unwrap();
    removed.status = original_status;
    removed.branch = branch;
    state.agent_startup.insert(id.clone(), startup);
}

fn assert_pinned_open(state: &mut State, claim: &AgentStartupClaim, key: &str) {
    let id = &claim.agent.id;
    let sandbox = state.sandboxes.get_mut(&claim.sandbox.id).unwrap();
    let runtime = sandbox.runtime.take();
    sandbox.status = SandboxStatus::Paused;
    let expected = Ok(Some(key.to_owned()));
    assert_eq!(materialization(state, id), expected);

    // A claimed startup without its pin has no admissible absence proof.
    let pin = state.agent_startup.get_mut(id).unwrap().open.take();
    assert_eq!(materialization(state, id), Err(SandboxStoreError::Conflict));
    state.agent_startup.get_mut(id).unwrap().open = pin;

    // Stop can settle startup custody while its dispatched Open stays pinned.
    let lease = state.agent_startup.get_mut(id).unwrap().lease.take();
    assert_eq!(materialization(state, id), expected);
    state.agent_startup.get_mut(id).unwrap().lease = lease;

    let tree = state.worktrees.get_mut(&claim.worktree.id).unwrap();
    tree.base_commit.push('0');
    assert_eq!(materialization(state, id), Err(SandboxStoreError::Conflict));
    state
        .worktrees
        .insert(claim.worktree.id.clone(), claim.worktree.clone());

    replace_home(state, &claim.sandbox);
    assert_eq!(materialization(state, id), Err(SandboxStoreError::Conflict));

    let sandbox = state.sandboxes.get_mut(&claim.sandbox.id).unwrap();
    sandbox
        .lifecycle
        .home
        .clone_from(&claim.sandbox.lifecycle.home);
    sandbox.runtime = runtime;
    sandbox.status = SandboxStatus::Active;
}

fn assert_ready_proofs(state: &mut State, claim: &AgentStartupClaim, key: &str) {
    let id = &claim.agent.id;
    let sandbox = state.sandboxes.get_mut(&claim.sandbox.id).unwrap();
    sandbox.runtime = None;
    sandbox.status = SandboxStatus::Paused;
    let expected = Ok(Some(key.to_owned()));
    assert_eq!(materialization(state, id), expected);

    // A completed publication still refuses while any current startup lease survives.
    let record = state.agent_startup.get_mut(id).unwrap();
    record.lease = Some(claim.lease.clone());
    assert_eq!(materialization(state, id), Err(SandboxStoreError::Conflict));
    state.agent_startup.get_mut(id).unwrap().lease = None;

    let pin = state.agent_startup.get_mut(id).unwrap().open.take();
    assert_eq!(materialization(state, id), expected);
    assert_published_receipts(state, id, key);
    replace_home(state, &claim.sandbox);
    assert_eq!(materialization(state, id), Err(SandboxStoreError::Conflict));
    state
        .sandboxes
        .get_mut(&claim.sandbox.id)
        .unwrap()
        .lifecycle
        .home
        .clone_from(&claim.sandbox.lifecycle.home);

    let publication = state.agent_startup.get_mut(id).unwrap().publication.take();
    assert_eq!(materialization(state, id), Err(SandboxStoreError::Conflict));
    state.agent_startup.get_mut(id).unwrap().open = pin;
    assert_eq!(materialization(state, id), expected);

    let original = state.agents[id].work.original_open.clone().unwrap();
    for (field, replacement) in [
        ("operation_id", serde_json::json!("other-startup")),
        ("originating_fence", serde_json::json!(u64::MAX)),
        ("conversation_id", serde_json::json!("other-conversation")),
    ] {
        let mut record = serde_json::to_value(&original).unwrap();
        record["startup"][field] = replacement;
        let changed: crate::sandbox::agent_work::OriginalOpenReceipt =
            serde_json::from_value(record).unwrap();
        assert_eq!(changed.operation_id, original.operation_id);
        assert_eq!(changed.request_sha256, original.request_sha256);
        state.agents.get_mut(id).unwrap().work.original_open = Some(changed);
        assert_eq!(
            materialization(state, id),
            Err(SandboxStoreError::Conflict),
            "{field}"
        );
    }
    for (field, replacement) in [
        ("request_sha256", serde_json::json!("A".repeat(64))),
        ("completed_at", serde_json::json!("invalid")),
    ] {
        let mut record = serde_json::to_value(&original).unwrap();
        record[field] = replacement;
        let changed: crate::sandbox::agent_work::OriginalOpenReceipt =
            serde_json::from_value(record).unwrap();
        state.agents.get_mut(id).unwrap().work.original_open = Some(changed);
        assert_eq!(
            materialization(state, id),
            Err(SandboxStoreError::Conflict),
            "{field}"
        );
    }
    state.agents.get_mut(id).unwrap().work.original_open = Some(original);
    assert_eq!(materialization(state, id), expected);

    let tree = state.worktrees.get_mut(&claim.worktree.id).unwrap();
    tree.branch.push_str("-other");
    assert_eq!(materialization(state, id), Err(SandboxStoreError::Conflict));

    let tree = state.worktrees.get_mut(&claim.worktree.id).unwrap();
    tree.branch = format!("cma/{}-{key}", tree.name);
    tree.status = WorktreeStatus::Removed;
    assert_eq!(materialization(state, id), Ok(None));

    // Both branch spellings can survive a pinned Open without publication.
    state.worktrees.get_mut(&claim.worktree.id).unwrap().branch =
        format!("cma/{}", claim.worktree.name);
    assert_eq!(materialization(state, id), Ok(None));
    state.worktrees.get_mut(&claim.worktree.id).unwrap().branch = "cma/other".into();
    assert_eq!(materialization(state, id), Err(SandboxStoreError::Conflict));
    state.worktrees.get_mut(&claim.worktree.id).unwrap().branch =
        format!("cma/{}-{key}", claim.worktree.name);

    let pin = state.agent_startup.get_mut(id).unwrap().open.take();
    assert_eq!(materialization(state, id), Err(SandboxStoreError::Conflict));
    state.agent_startup.get_mut(id).unwrap().publication = publication;
    assert_eq!(materialization(state, id), Ok(None));

    replace_home(state, &claim.sandbox);
    assert_eq!(materialization(state, id), Err(SandboxStoreError::Conflict));
    let startup = state.agent_startup.get_mut(id).unwrap();
    startup.publication = None;
    startup.open = pin;
    assert_eq!(materialization(state, id), Err(SandboxStoreError::Conflict));
}

fn assert_published_receipts(state: &mut State, id: &crate::ids::AgentId, key: &str) {
    let original = state
        .agents
        .get_mut(id)
        .unwrap()
        .work
        .original_open
        .take()
        .unwrap();
    let expected = Ok(Some(key.to_owned()));
    assert_eq!(materialization(state, id), expected);

    let conversation = state.agents[id]
        .conversation
        .conversation_id
        .as_deref()
        .unwrap();
    let mut changed = original.clone();
    changed.completed_at = "1970-01-01T00:00:00Z".into();
    assert_ne!(changed.completed_at, original.completed_at);
    assert!(changed.matches(id, conversation));
    state.agents.get_mut(id).unwrap().work.original_open = Some(changed);
    assert_eq!(materialization(state, id), Err(SandboxStoreError::Conflict));

    state.agents.get_mut(id).unwrap().work.original_open = Some(original.clone());
    let publication = state
        .agent_startup
        .get_mut(id)
        .unwrap()
        .publication
        .as_mut()
        .unwrap();
    let generation = std::mem::replace(&mut publication.proof.runtime_generation, 0);
    assert_eq!(materialization(state, id), Err(SandboxStoreError::Conflict));
    state
        .agent_startup
        .get_mut(id)
        .unwrap()
        .publication
        .as_mut()
        .unwrap()
        .proof
        .runtime_generation = generation;
    assert_eq!(materialization(state, id), expected);

    let conversation = state.agents[id]
        .conversation
        .conversation_id
        .as_deref()
        .unwrap();
    assert!(original.matches(id, conversation));
    let mut bad_digest = original.clone();
    bad_digest.request_sha256 = "A".repeat(64);
    assert!(!bad_digest.matches(id, conversation));
    let mut bad_time = original.clone();
    bad_time.completed_at = "2026-02-30T00:00:00Z".into();
    assert!(!bad_time.matches(id, conversation));
    assert!(!original.matches(id, "different-conversation"));

    let legacy = crate::sandbox::agent_work::OriginalOpenReceipt::new(
        format!("agent:{id}:open:v1"),
        original.request_sha256,
        original.completed_at,
    );
    assert!(legacy.matches(id, conversation));
    let mut wrong_legacy = legacy.clone();
    wrong_legacy.operation_id.push_str("-other");
    assert!(!wrong_legacy.matches(id, conversation));
}

fn replace_home(state: &mut State, original: &Sandbox) {
    let mut other = original.clone();
    bind_fixture_runtime(&mut other);
    state
        .sandboxes
        .get_mut(&original.id)
        .unwrap()
        .lifecycle
        .home = other.lifecycle.home.take();
}

fn materialization(
    state: &State,
    id: &crate::ids::AgentId,
) -> Result<Option<String>, SandboxStoreError> {
    let agent = &state.agents[id];
    offline_worktree_materialization(
        state,
        agent,
        &state.workspaces[&agent.workspace_id],
        &state.worktrees[&agent.worktree_id],
    )
}

async fn claim_startup(store: &InMemorySandboxStore, agent: &Agent) -> AgentStartupClaim {
    let shard_id = crate::sandbox_shard_id(agent.sandbox_id.as_str());
    let scope = WorkScope {
        member_instance_id: "startup-worker",
        protocol: PROTOCOL_VERSION,
        buckets: &[shard_id],
        placement_revision: 1,
    };
    let candidate = ScopedCandidate {
        id: agent.id.clone(),
        sandbox_id: agent.sandbox_id.clone(),
        shard_id,
        placement_revision: 1,
    };
    store
        .claim_in(&scope, &candidate, SystemTime::now(), None)
        .await
        .map_err(|error| error.store_error)
        .unwrap()
        .unwrap()
}
