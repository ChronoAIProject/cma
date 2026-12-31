use super::*;
use crate::sandbox::store::{AgentStartupClaim, AgentStartupReady};
use layer3_adapter::wire::v4::OpenAgentCompletePayload;

#[tokio::test]
async fn get_agent_projects_current_startup_custody_without_rewriting_it() {
    use crate::sandbox::store::{AgentStore, StartupWorkFilter};

    let store = super::super::agent_admission_tests::ready_store(2).await;
    bind_fixture_runtime(store.lock().domain.sandboxes.values_mut().next().unwrap());
    let mut admission = super::super::agent_admission_tests::admission("read-startup-lease");
    admission.event_at = crate::now_rfc3339();
    let created = store.admit_agent(admission).await.unwrap();
    let id = &created.creation().agent.id;
    let pending = store.get_agent(id).await.unwrap().unwrap();
    let unclaimed = store.lock().agent_startup[id].lease.clone().unwrap();
    assert_eq!(pending.operation_lease(), Some(&unclaimed));
    assert_eq!(pending.operation_fence(), unclaimed.op_fence);
    assert!(StartupWorkFilter::can_hold(&pending));

    let (claimed, _) = super::tests::claim_for_ready(&store, &pending).await;
    let current = store.get_agent(id).await.unwrap().unwrap();
    assert_eq!(current.operation_lease(), Some(&claimed.lease));
    assert!(!StartupWorkFilter::can_hold(&current));
    assert_eq!(current.revision, pending.revision);

    let mut stale = pending;
    stale.revision += 1;
    assert_eq!(
        store.save_agent(current.revision, stale).await,
        Err(SandboxStoreError::Conflict)
    );
    let mut updated = current.clone();
    updated.revision += 1;
    store
        .save_agent(current.revision, updated.clone())
        .await
        .unwrap();
    assert_eq!(store.get_agent(id).await.unwrap(), Some(updated));
    let state = store.lock();
    assert!(state.domain.agents[id].operation_lease().is_none());
    assert_eq!(state.agent_startup[id].lease.as_ref(), Some(&claimed.lease));
}

#[tokio::test]
async fn expired_startup_allows_only_live_recovery_custody() {
    use crate::sandbox::lifecycle::OpExecPhase;
    use crate::sandbox::store::{AgentStartupPublication, AgentWorkerStore};
    use std::time::SystemTime;

    let store = super::super::agent_admission_tests::ready_store(2).await;
    bind_fixture_runtime(store.lock().domain.sandboxes.values_mut().next().unwrap());
    let mut admission = super::super::agent_admission_tests::admission("hard-deadline");
    admission.event_at = crate::rfc3339_at(SystemTime::now());
    let created = store.admit_agent(admission).await.unwrap();
    let agent = &created.creation().agent;
    let (mut claim, _) = super::tests::claim_for_ready(&store, agent).await;
    let proof = fixture_startup_proof(&store, &claim);
    let prior = store.startup_custody(&claim, None).await.unwrap().unwrap();
    assert_eq!(prior, claim.lease);

    let deadline = super::super::agent_lifecycle::startup::millis(SystemTime::now());
    claim.lease.deadline_at_ms = deadline;
    claim.lease.lease_until_ms = deadline + 60_000;
    claim
        .agent
        .hydrate_operation_lease(Some(claim.lease.clone()));
    store.lock().agent_startup.get_mut(&agent.id).unwrap().lease = Some(claim.lease.clone());

    assert_eq!(
        store.startup_recovery_custody(&claim).await.unwrap(),
        Some(claim.lease.clone())
    );
    assert!(store.startup_custody(&claim, None).await.unwrap().is_none());
    assert!(store
        .startup_custody(&claim, Some(&claim.lease))
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        store.startup_open_payload(&claim),
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        store
            .publish_startup_ready(&claim, &proof, &crate::rfc3339_at(SystemTime::now()))
            .await
            .unwrap(),
        AgentStartupPublication::Superseded
    );

    let executing = claim.clone();
    claim.lease.phase = OpExecPhase::FencingRollback;
    claim
        .agent
        .hydrate_operation_lease(Some(claim.lease.clone()));
    store.lock().agent_startup.get_mut(&agent.id).unwrap().lease = Some(claim.lease.clone());
    assert_eq!(
        store.startup_recovery_custody(&claim).await.unwrap(),
        Some(claim.lease.clone())
    );
    assert!(store.startup_custody(&claim, None).await.unwrap().is_none());
    assert!(store
        .startup_recovery_custody(&executing)
        .await
        .unwrap()
        .is_none());
    let mut different_owner = claim.clone();
    different_owner.lease.owner_member = "different-worker".into();
    assert!(store
        .startup_recovery_custody(&different_owner)
        .await
        .unwrap()
        .is_none());
    let mut different_fence = claim.clone();
    different_fence.lease.op_fence += 1;
    assert!(store
        .startup_recovery_custody(&different_fence)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        store.startup_lease_for_test(&agent.id),
        Some(claim.lease.clone())
    );

    let mut expired = claim.lease.clone();
    expired.lease_until_ms = deadline;
    store.lock().agent_startup.get_mut(&agent.id).unwrap().lease = Some(expired);
    assert!(store
        .startup_recovery_custody(&claim)
        .await
        .unwrap()
        .is_none());
}

pub(in crate::sandbox::store::memory) fn bind_fixture_runtime(parent: &mut Sandbox) {
    parent.lifecycle.runtime_generation_high_water = 1;
    let mut home = crate::sandbox::SandboxHome::reserve(
        &parent.id,
        layer3_adapter::HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "fixture-storage".into(),
            capacity_gib: 1,
            template_name: "fixture-template".into(),
            template_generation: "fixture-generation".into(),
        },
    )
    .unwrap();
    home.bind(layer3_adapter::HomeVolumeReceipt {
        native_authority: None,
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "fixture-home".into(),
        storage_generation: "fixture-volume".into(),
    })
    .unwrap();
    parent.lifecycle.home = Some(Box::new(home));
    parent.runtime = Some(crate::sandbox::RuntimeBinding {
        runtime_id: "fixture-runtime".into(),
        boot_id: Some("a".repeat(32)),
        runtime_version: "fixture-version".into(),
        provision_generation: Some(1),
        bound_at: "2026-09-05T00:00:00Z".into(),
    });
    parent.validate().expect("valid startup fixture runtime");
}

pub(in crate::sandbox::store::memory) fn fixture_startup_proof(
    store: &InMemorySandboxStore,
    claim: &AgentStartupClaim,
) -> AgentStartupReady {
    let payload = fixture_payload(claim);
    let effect_key = &payload.rt_op_id;
    assert_ne!(claim.workspace.name, claim.workspace.id.as_str());
    let mut wrong = payload.clone();
    wrong.resources.worktree.workspace = claim.workspace.id.to_string();
    assert!(matches!(
        store.pin_startup_open(claim, &wrong),
        Err(SandboxStoreError::InvalidTransaction(_))
    ));
    let open_request_sha256 = store.pin_startup_open(claim, &payload).unwrap();
    assert_eq!(
        store.startup_open_payload(claim).unwrap().as_ref(),
        Some(&payload)
    );
    AgentStartupReady {
        agent_id: claim.agent.id.clone(),
        authority_fence: claim.lease.op_fence,
        effect_key: effect_key.clone(),
        open_request_sha256,
        runtime_generation: 1,
        conversation_id: "fixture-conversation".into(),
        worktree_path: claim.worktree.path.clone(),
        worktree_branch: format!("cma/{}-{effect_key}", claim.worktree.name),
        worktree_base_commit: claim.worktree.base_commit.clone(),
    }
}

fn fixture_payload(claim: &AgentStartupClaim) -> OpenAgentCompletePayload {
    use layer3_adapter::wire::v4::{AgentProcessPlan, AgentResourcePlan, WorktreeTarget};
    let effect_key = claim
        .lease
        .effect_keys(claim.agent.id.as_str())
        .supervisor_operation_key("open_agent_complete");
    OpenAgentCompletePayload {
        rt_op_id: effect_key.to_string(),
        resources: AgentResourcePlan {
            agent_id: layer3_adapter::AgentSlot(claim.agent.id.to_string()),
            worktree: WorktreeTarget {
                workspace: claim.workspace.name.clone(),
                name: claim.worktree.name.clone(),
            },
            base: claim.worktree.base_commit.clone(),
            files: vec![],
            symlinks: vec![],
            skills: vec![],
        },
        launch: AgentProcessPlan {
            program: "fixture-agent".into(),
            args: vec![],
            env: Default::default(),
        },
    }
}

#[tokio::test]
async fn routed_open_takeover_reuses_the_exact_pin_and_committed_ready_outlives_authority() {
    use crate::agent_ownership::{ScopedCandidate, WorkScope, PROTOCOL_VERSION};
    use crate::sandbox::store::{AgentStartupPublication, AgentWorkerStore, WorktreeStore};
    use std::time::{Duration, SystemTime};
    let store = super::super::agent_admission_tests::ready_store(2).await;
    let mut admission = super::super::agent_admission_tests::admission("routed-open");
    admission.event_at = crate::now_rfc3339();
    bind_fixture_runtime(store.lock().domain.sandboxes.values_mut().next().unwrap());
    let created = store.admit_agent(admission).await.unwrap();
    let agent = &created.creation().agent;
    let shard_id = crate::sandbox_shard_id(agent.sandbox_id.as_str());
    let candidate = ScopedCandidate {
        id: agent.id.clone(),
        sandbox_id: agent.sandbox_id.clone(),
        shard_id,
        placement_revision: 1,
    };
    let first_scope = WorkScope {
        member_instance_id: "first",
        protocol: PROTOCOL_VERSION,
        buckets: &[shard_id],
        placement_revision: 1,
    };
    let first = super::tests::fixture_authority(&agent.id, first_scope.member_instance_id);
    let at = crate::now_rfc3339();
    let (claim, proof) = first
        .run(async {
            let claim = store
                .claim_in(&first_scope, &candidate, SystemTime::now(), None)
                .await
                .map_err(|error| error.store_error)
                .unwrap()
                .unwrap();
            let proof = fixture_startup_proof(&store, &claim);
            (claim, proof)
        })
        .await
        .unwrap();
    first.revoke();
    assert_eq!(
        store
            .publish_startup_ready(&claim, &proof, &at)
            .await
            .unwrap(),
        AgentStartupPublication::Superseded
    );

    store
        .lock()
        .agent_startup
        .get_mut(&agent.id)
        .unwrap()
        .lease
        .as_mut()
        .unwrap()
        .lease_until_ms = 1;
    let second_scope = WorkScope {
        member_instance_id: "second",
        ..first_scope
    };
    let second = super::tests::fixture_authority(&agent.id, second_scope.member_instance_id);
    let original_parent = store.lock().domain.sandboxes[&agent.sandbox_id].clone();
    let (taken, proof) = second
        .run(async {
            {
                let mut state = store.lock();
                let parent = state.domain.sandboxes.get_mut(&agent.sandbox_id).unwrap();
                bind_fixture_runtime(parent);
            }
            let take = || {
                store.claim_in(
                    &second_scope,
                    &candidate,
                    SystemTime::now() + Duration::from_millis(5),
                    None,
                )
            };
            let changed = take()
                .await
                .map_err(|error| error.store_error)
                .unwrap()
                .unwrap();
            let payload = fixture_payload(&claim);
            assert_eq!(fixture_payload(&changed), payload);
            let mut changed_proof = proof.clone();
            changed_proof.authority_fence = changed.lease.op_fence;
            assert!(store.startup_open_payload(&changed).is_err());
            assert!(store.pin_startup_open(&changed, &payload).is_err());
            assert_eq!(
                store
                    .publish_startup_ready(&changed, &changed_proof, &at)
                    .await
                    .unwrap(),
                AgentStartupPublication::Superseded
            );

            {
                let mut state = store.lock();
                let mut parent = original_parent.clone();
                parent.runtime.as_mut().unwrap().boot_id = Some("b".repeat(32));
                state.domain.sandboxes.insert(agent.sandbox_id.clone(), parent);
                state
                    .agent_startup
                    .get_mut(&agent.id)
                    .unwrap()
                    .lease
                    .as_mut()
                    .unwrap()
                    .lease_until_ms = 1;
            }
            let rebooted = take()
                .await
                .map_err(|error| error.store_error)
                .unwrap()
                .unwrap();
            assert_eq!(fixture_payload(&rebooted), payload);
            assert!(store.startup_open_payload(&rebooted).is_err());

            {
                let mut state = store.lock();
                state
                    .domain
                    .sandboxes
                    .insert(agent.sandbox_id.clone(), original_parent);
                state
                    .agent_startup
                    .get_mut(&agent.id)
                    .unwrap()
                    .lease
                    .as_mut()
                    .unwrap()
                    .lease_until_ms = 1;
            }
            let mut renamed_tree = claim.worktree.clone();
            renamed_tree.name = "wt-999".into();
            renamed_tree.path = format!(
                "{}/{}",
                claim.worktree.path.rsplit_once('/').unwrap().0,
                renamed_tree.name
            );
            renamed_tree.branch = format!("cma/{}", renamed_tree.name);
            renamed_tree.revision += 1;
            store
                .save_worktree(claim.worktree.revision, renamed_tree.clone())
                .await
                .unwrap();
            let renamed = take()
                .await
                .map_err(|error| error.store_error)
                .unwrap()
                .unwrap();
            assert_eq!(renamed.worktree, renamed_tree);
            assert_eq!(renamed.workspace, claim.workspace);
            assert_eq!(renamed.sandbox, claim.sandbox);
            assert_eq!(
                renamed.lease.originating_fence(),
                claim.lease.originating_fence()
            );
            assert_eq!(
                store.startup_open_payload(&renamed),
                Err(SandboxStoreError::Conflict)
            );
            assert_eq!(
                store.pin_startup_open(&renamed, &fixture_payload(&renamed)),
                Err(SandboxStoreError::Conflict)
            );
            let mut renamed_proof = proof.clone();
            renamed_proof.authority_fence = renamed.lease.op_fence;
            renamed_proof.worktree_path.clone_from(&renamed_tree.path);
            renamed_proof.worktree_branch =
                format!("cma/{}-{}", renamed_tree.name, renamed_proof.effect_key);
            assert_eq!(
                store
                    .publish_startup_ready(&renamed, &renamed_proof, &at)
                    .await
                    .unwrap(),
                AgentStartupPublication::Superseded
            );
            let mut restored_tree = claim.worktree.clone();
            restored_tree.revision = renamed_tree.revision + 1;
            store
                .save_worktree(renamed_tree.revision, restored_tree)
                .await
                .unwrap();
            store
                .lock()
                .agent_startup
                .get_mut(&agent.id)
                .unwrap()
                .lease
                .as_mut()
                .unwrap()
                .lease_until_ms = 1;
            let taken = take()
                .await
                .map_err(|error| error.store_error)
                .unwrap()
                .unwrap();
            assert!(taken.lease.op_fence > claim.lease.op_fence);
            assert_eq!(
                taken.lease.originating_fence(),
                claim.lease.originating_fence()
            );
            assert_eq!(store.startup_open_payload(&taken).unwrap(), Some(payload));
            let ready = fixture_startup_proof(&store, &taken);
            assert_eq!(ready.open_request_sha256, proof.open_request_sha256);
            assert_eq!(
                store
                    .publish_startup_ready(&taken, &ready, &at)
                    .await
                    .unwrap(),
                AgentStartupPublication::Committed
            );
            (taken, ready)
        })
        .await
        .unwrap();
    second.revoke();
    assert_eq!(
        store
            .publish_startup_ready(&taken, &proof, &at)
            .await
            .unwrap(),
        AgentStartupPublication::Replayed
    );
    let mut wrong_epoch = taken.clone();
    wrong_epoch.receiver_epoch = Some(taken.receiver_epoch.unwrap() + 1);
    assert_eq!(
        store
            .publish_startup_ready(&wrong_epoch, &proof, &at)
            .await
            .unwrap(),
        AgentStartupPublication::Superseded
    );
}
