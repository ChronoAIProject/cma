use crate::sandbox::store::{
    AgentAdmissionStore, AgentLogStore, AgentStore, AgentWorkerStore, SandboxEventStore,
    WorktreeStore,
};
use crate::sandbox::{AgentLogKind, AgentStatus, SandboxEventKind, WorktreeStatus};

use super::agent_admission_tests::{admission, created, ready_store, NOW};

const MINUTE: &str = "2026-09-05T00:01:00Z";
const TWO_MINUTES: &str = "2026-09-05T00:02:00Z";

mod capacity_tests;
mod pause_fence_tests;
mod repeated_failures;
mod startup_hold_tests;

#[tokio::test]
async fn immutable_skill_material_is_fenced_and_protected_from_ordinary_saves() {
    use crate::profiles::{SkillRef, SkillSource};
    use crate::sandbox::store::{AgentStartupPublication, SandboxStoreError};
    use crate::sandbox::ResolvedAgentSkill;

    let store = lifecycle_store(1).await;
    let mut input = admission("durable-skills");
    input.profile.content.skills = vec![SkillRef {
        source: SkillSource::Ornn,
        id: crate::SkillId::new("research"),
        version: None,
    }];
    let creation = created(store.admit_agent(input).await.unwrap());
    let material = vec![ResolvedAgentSkill {
        source: SkillSource::Ornn,
        id: crate::SkillId::new("research"),
        name: Some("research".into()),
        version: "2.10".into(),
        archive_sha256: "a".repeat(64),
    }];
    let now = std::time::SystemTime::now();
    let claim = claim_startup(&store, &creation.agent, "worker", now)
        .await
        .unwrap();
    let proof = super::startup_commands::fixture_startup_proof(&store, &claim);
    let observed = claim.agent.clone();
    let mut forged = claim;
    forged.agent.work.resolved_skills = Some(material.clone());
    assert_eq!(
        store
            .publish_startup_ready(&forged, &proof, NOW)
            .await
            .unwrap(),
        AgentStartupPublication::Superseded,
    );
    assert_eq!(
        store.get_agent(&creation.agent.id).await.unwrap(),
        Some(observed)
    );
    assert_eq!(store.lock().agents[&creation.agent.id], creation.agent);
    assert_eq!(
        store
            .agent_log(&creation.agent.id, 0, 10)
            .await
            .unwrap()
            .len(),
        1
    );

    // Seed the immutable material captured by the admitted worker, then verify
    // that ordinary aggregate saves cannot substitute any part of the snapshot.
    let mut stored = creation.agent.clone();
    stored.work.resolved_skills = Some(material);
    stored
        .work
        .validate_resolved_skills(&stored.profile.content.skills)
        .unwrap();
    store
        .lock()
        .agents
        .insert(stored.id.clone(), stored.clone());
    let mut observed = stored.clone();
    observed.hydrate_operation_lease(Some(forged.lease));
    for variant in ["missing", "version", "digest", "name", "owner", "selection"] {
        let mut changed = stored.clone();
        changed.revision += 1;
        match variant {
            "missing" => changed.work.resolved_skills = None,
            "version" => changed.work.resolved_skills.as_mut().unwrap()[0].version = "9.0".into(),
            "digest" => {
                changed.work.resolved_skills.as_mut().unwrap()[0].archive_sha256 = "b".repeat(64)
            }
            "name" => {
                changed.work.resolved_skills.as_mut().unwrap()[0].name = Some("replacement".into())
            }
            "owner" => changed.owner = crate::SubjectId::new("different-owner"),
            "selection" => changed.profile.content.skills[0].version = Some("9.0".into()),
            _ => unreachable!(),
        }
        assert_eq!(
            store.save_agent(stored.revision, changed).await,
            Err(SandboxStoreError::Conflict),
            "{variant}"
        );
        assert_eq!(
            store.get_agent(&stored.id).await.unwrap(),
            Some(observed.clone())
        );
        assert_eq!(store.lock().agents[&stored.id], stored);
    }
    let mut unchanged = stored.clone();
    unchanged.revision += 1;
    store
        .save_agent(stored.revision, unchanged.clone())
        .await
        .unwrap();
    observed.revision = unchanged.revision;
    assert_eq!(store.get_agent(&stored.id).await.unwrap(), Some(observed));
    assert_eq!(store.lock().agents[&stored.id], unchanged);
}

async fn lifecycle_store(limit: u8) -> super::InMemorySandboxStore {
    let store = ready_store(limit).await;
    super::startup_commands::bind_fixture_runtime(
        store.lock().sandboxes.values_mut().next().unwrap(),
    );
    store
}

fn startup_scope<'a>(member: &'a str, buckets: &'a [u16]) -> crate::agent_ownership::WorkScope<'a> {
    crate::agent_ownership::WorkScope {
        member_instance_id: member,
        protocol: crate::agent_ownership::PROTOCOL_VERSION,
        buckets,
        placement_revision: 1,
    }
}

fn startup_candidate(
    agent: &crate::sandbox::Agent,
) -> crate::agent_ownership::ScopedCandidate<crate::AgentId> {
    crate::agent_ownership::ScopedCandidate {
        id: agent.id.clone(),
        sandbox_id: agent.sandbox_id.clone(),
        shard_id: crate::sandbox_shard_id(agent.sandbox_id.as_str()),
        placement_revision: 1,
    }
}

async fn claim_startup(
    store: &super::InMemorySandboxStore,
    agent: &crate::sandbox::Agent,
    member: &str,
    now: std::time::SystemTime,
) -> Option<crate::sandbox::store::AgentStartupClaim> {
    let candidate = startup_candidate(agent);
    store
        .claim_in(
            &startup_scope(member, &[candidate.shard_id]),
            &candidate,
            now,
            None,
        )
        .await
        .map_err(|error| error.store_error)
        .unwrap()
}

fn ready_proof(
    claim: &crate::sandbox::store::AgentStartupClaim,
) -> crate::sandbox::store::AgentStartupReady {
    let effect_key = claim
        .lease
        .effect_keys(claim.agent.id.as_str())
        .supervisor_operation_key("open_agent_complete")
        .to_string();
    crate::sandbox::store::AgentStartupReady {
        agent_id: claim.agent.id.clone(),
        worktree_branch: format!("cma/{}-{effect_key}", claim.worktree.name),
        effect_key,
        open_request_sha256: "a".repeat(64),
        authority_fence: claim.lease.op_fence,
        runtime_generation: 1,
        conversation_id: "conversation-1".into(),
        worktree_path: claim.worktree.path.clone(),
        worktree_base_commit: claim.worktree.base_commit.clone(),
    }
}

#[tokio::test]
async fn due_discovery_and_claim_are_bounded_and_fenced() {
    use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
    use crate::sandbox::store::{AgentWorkDiscovery, StartupWorkFilter};
    use std::collections::BTreeSet;
    use std::time::SystemTime;

    let store = lifecycle_store(2).await;
    let first = created(store.admit_agent(admission("first-due")).await.unwrap());
    let second = created(store.admit_agent(admission("second-due")).await.unwrap());
    let now = SystemTime::now();
    let buckets = [startup_candidate(&first.agent).shard_id];
    let scope = startup_scope("worker-a", &buckets);
    let holds = BTreeSet::new();
    assert_eq!(
        store
            .due_in(
                &scope,
                now,
                None,
                1,
                AgentWorkDiscovery::new(&holds, StartupWorkFilter::All)
            )
            .await
            .unwrap()
            .candidates
            .len(),
        1
    );
    let claimed = claim_startup(&store, &first.agent, "worker-a", now)
        .await
        .unwrap();
    assert_eq!(claimed.lease.owner_member, "worker-a");
    assert_eq!(claimed.lease.op_fence, 1);
    assert_eq!(claimed.lease.op_kind, MajorOpKind::StartAgent);
    assert_eq!(claimed.lease.phase, OpExecPhase::Executing);
    assert!(claim_startup(&store, &first.agent, "worker-b", now)
        .await
        .is_none());
    assert_eq!(
        store
            .due_in(
                &scope,
                now,
                None,
                2,
                AgentWorkDiscovery::new(&holds, StartupWorkFilter::All)
            )
            .await
            .unwrap()
            .candidates,
        vec![startup_candidate(&second.agent)],
    );

    let takeover = claim_startup(
        &store,
        &first.agent,
        "worker-b",
        now + ActiveOpLease::LEASE_DURATION,
    )
    .await
    .unwrap();
    assert_eq!(takeover.lease.owner_member, "worker-b");
    assert_eq!(takeover.lease.op_fence, 2);
    assert_eq!(takeover.lease.op_id, claimed.lease.op_id);
    assert_eq!(takeover.lease.originating_fence(), claimed.lease.op_fence);
    assert_eq!(takeover.agent.operation_lease(), Some(&takeover.lease));
    let mut expected_agent = claimed.agent.clone();
    expected_agent.hydrate_operation_lease(Some(takeover.lease.clone()));
    assert_eq!(takeover.agent, expected_agent);
}

#[tokio::test]
async fn memory_startup_checkout_conflict_keeps_the_original_journal() {
    use crate::sandbox::store::SandboxStoreError;

    let store = lifecycle_store(1).await;
    let created = created(
        store
            .admit_agent(admission("checkout-revision"))
            .await
            .unwrap(),
    );
    let id = &created.agent.id;
    let tree_id = &created.worktree.id;
    let candidate = startup_candidate(&created.agent);
    let buckets = [candidate.shard_id];
    let scope = startup_scope("worker", &buckets);
    let now = std::time::SystemTime::now();
    let original = store.startup_lease_for_test(id).unwrap();
    let resolved = {
        let mut state = store.lock();
        let tree = state.worktrees.get_mut(tree_id).unwrap();
        tree.base_commit.clear();
        tree.revision = u64::MAX;
        state.workspaces[&created.agent.workspace_id]
            .resolved_commit
            .clone()
            .unwrap()
    };

    let error = store.claim_in(&scope, &candidate, now, None).await;
    assert!(matches!(error, Err(error) if error.store_error == SandboxStoreError::Conflict));
    assert_eq!(store.startup_lease_for_test(id), Some(original.clone()));
    let tree = store.get_worktree(tree_id).await.unwrap().unwrap();
    assert!(tree.base_commit.is_empty());
    assert_eq!(tree.revision, u64::MAX);

    store.lock().worktrees.get_mut(tree_id).unwrap().revision = u64::MAX - 1;
    let claim = store
        .claim_in(&scope, &candidate, now, None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claim.lease.op_id, original.op_id);
    assert_eq!(claim.lease.owner_member, "worker");
    assert_eq!(claim.worktree.base_commit, resolved);
    assert_eq!(claim.worktree.revision, u64::MAX);
    assert_eq!(
        store.get_worktree(tree_id).await.unwrap(),
        Some(claim.worktree)
    );
    assert_eq!(store.startup_lease_for_test(id), Some(claim.lease));
}

#[tokio::test]
async fn stale_holder_cannot_publish_after_lease_takeover() {
    use crate::sandbox::lifecycle::ActiveOpLease;
    use crate::sandbox::store::AgentStartupPublication;
    use std::time::SystemTime;

    let store = lifecycle_store(1).await;
    let creation = created(store.admit_agent(admission("stale-holder")).await.unwrap());
    let now = SystemTime::now();
    let stale = claim_startup(&store, &creation.agent, "worker-a", now)
        .await
        .unwrap();
    let later = now + ActiveOpLease::LEASE_DURATION;
    let current = claim_startup(&store, &creation.agent, "worker-b", later)
        .await
        .unwrap();

    assert_eq!(
        store
            .publish_startup_ready(&stale, &ready_proof(&stale), &crate::rfc3339_at(later))
            .await
            .unwrap(),
        AgentStartupPublication::StaleFence
    );
    assert_eq!(
        store.get_agent(&creation.agent.id).await.unwrap(),
        Some(current.agent.clone())
    );
    assert_eq!(store.lock().agents[&creation.agent.id], creation.agent);
    assert_eq!(
        store.startup_custody(&current, None).await.unwrap(),
        Some(current.lease)
    );
    assert_eq!(
        store.get_worktree(&creation.worktree.id).await.unwrap(),
        Some(creation.worktree)
    );
}

#[tokio::test]
async fn ready_publication_updates_every_artifact_atomically() {
    use crate::sandbox::store::AgentStartupPublication;
    use std::time::SystemTime;

    let store = lifecycle_store(1).await;
    let creation = created(
        store
            .admit_agent(admission("ready-publication"))
            .await
            .unwrap(),
    );
    let now = SystemTime::now();
    let claim = claim_startup(&store, &creation.agent, "worker", now)
        .await
        .unwrap();
    let proof = super::startup_commands::fixture_startup_proof(&store, &claim);
    let at = crate::rfc3339_at(now);
    assert_eq!(
        store
            .publish_startup_ready(&claim, &proof, &at)
            .await
            .unwrap(),
        AgentStartupPublication::Committed,
    );
    let agent = store.get_agent(&claim.agent.id).await.unwrap().unwrap();
    assert_eq!(agent.status, AgentStatus::Ready);
    assert_eq!(
        agent.conversation.conversation_id.as_deref(),
        Some(proof.conversation_id.as_str())
    );
    assert_eq!(
        agent.conversation.runtime_generation,
        Some(proof.runtime_generation)
    );
    assert_eq!(agent.revision, claim.agent.revision + 1);
    assert!(store.startup_custody(&claim, None).await.unwrap().is_none());

    let mut expected_tree = claim.worktree.clone();
    expected_tree.branch.clone_from(&proof.worktree_branch);
    expected_tree
        .base_commit
        .clone_from(&proof.worktree_base_commit);
    expected_tree.transition(WorktreeStatus::Ready).unwrap();
    assert_eq!(
        store.get_worktree(&expected_tree.id).await.unwrap(),
        Some(expected_tree)
    );

    let logs = store.agent_log(&agent.id, 0, 10).await.unwrap();
    assert_eq!(logs.len(), 3);
    assert_eq!(
        logs[1].kind,
        AgentLogKind::ConversationOpened {
            conversation_id: proof.conversation_id,
            runtime_generation: proof.runtime_generation,
        }
    );
    assert_eq!(
        logs[2].kind,
        AgentLogKind::StatusChanged {
            from: AgentStatus::Starting,
            to: AgentStatus::Ready,
        }
    );
    let events = store
        .sandbox_events(&agent.sandbox_id, 0, 10)
        .await
        .unwrap();
    assert_eq!(events.len(), 3);
    assert_eq!(
        events[2].kind,
        SandboxEventKind::AgentStatusChanged {
            agent_id: agent.id,
            from: AgentStatus::Starting,
            to: AgentStatus::Ready,
        }
    );
}

#[tokio::test]
async fn publication_rejects_an_incorrect_agent_log_high_water_mark() {
    use crate::sandbox::store::SandboxStoreError;
    use std::time::SystemTime;

    let store = lifecycle_store(1).await;
    let creation = created(
        store
            .admit_agent(admission("incorrect-log-high-water"))
            .await
            .unwrap(),
    );
    store
        .lock()
        .agents
        .get_mut(&creation.agent.id)
        .unwrap()
        .conversation
        .last_seq += 1;
    let now = SystemTime::now();
    let claim = claim_startup(&store, &creation.agent, "worker", now)
        .await
        .unwrap();
    let proof = super::startup_commands::fixture_startup_proof(&store, &claim);
    assert_eq!(
        store
            .publish_startup_ready(&claim, &proof, &crate::rfc3339_at(now))
            .await,
        Err(SandboxStoreError::SequenceConflict),
    );
    assert_eq!(
        store.get_agent(&creation.agent.id).await.unwrap(),
        Some(claim.agent)
    );
    let mut expected = creation.agent.clone();
    expected.conversation.last_seq += 1;
    assert_eq!(store.lock().agents[&creation.agent.id], expected);
    assert_eq!(
        store
            .agent_log(&creation.agent.id, 0, 10)
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn late_worktree_conflict_rolls_back_agent_log_and_event() {
    use crate::sandbox::store::AgentStartupPublication;
    use std::time::SystemTime;

    let store = lifecycle_store(1).await;
    let creation = created(store.admit_agent(admission("rollback")).await.unwrap());
    let now = SystemTime::now();
    let claim = claim_startup(&store, &creation.agent, "worker", now)
        .await
        .unwrap();
    let proof = super::startup_commands::fixture_startup_proof(&store, &claim);
    let mut changed_tree = claim.worktree.clone();
    changed_tree.revision += 1;
    store
        .lock()
        .worktrees
        .insert(changed_tree.id.clone(), changed_tree.clone());

    assert_eq!(
        store
            .publish_startup_ready(&claim, &proof, &crate::rfc3339_at(now))
            .await
            .unwrap(),
        AgentStartupPublication::Superseded,
    );
    assert_eq!(
        store.get_agent(&creation.agent.id).await.unwrap(),
        Some(claim.agent.clone())
    );
    assert_eq!(
        store.get_worktree(&changed_tree.id).await.unwrap(),
        Some(changed_tree)
    );
    assert_eq!(
        store
            .agent_log(&creation.agent.id, 0, 10)
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        store
            .sandbox_events(&creation.agent.sandbox_id, 0, 10)
            .await
            .unwrap()
            .len(),
        2
    );
}
