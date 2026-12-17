//! Real owner-scoped Agent writes must retain known-aborted fence errors.
use super::*;
use crate::store::sandbox_mongo::{MongoSandboxStore, TRANSACTION_ATTEMPTS};
use layer2_core::agent_ownership::Authority;
use layer2_core::sandbox::store::AgentStore;
use layer2_core::sandbox::Agent;
use std::sync::Arc;
use std::time::Duration;

#[path = "fence_mongo_tests/fixture.rs"]
mod fixture;
use fixture::Fixture;

fn mutation(agent: &Agent) -> Agent {
    let mut next = agent.clone();
    next.revision += 1;
    next.updated_at = layer2_core::now_rfc3339();
    next
}

fn starts(commands: &[Document]) -> Vec<&Document> {
    commands
        .iter()
        .filter(|command| matches!(command.get_bool("startTransaction"), Ok(true)))
        .collect()
}

fn assert_fresh(commands: &[Document], count: usize) {
    let started = starts(commands);
    assert_eq!(started.len(), count);
    for (index, command) in started.iter().enumerate() {
        for earlier in &started[..index] {
            assert!(
                command.get_document("lsid").unwrap() != earlier.get_document("lsid").unwrap()
                    || command.get_i64("txnNumber").unwrap()
                        != earlier.get_i64("txnNumber").unwrap(),
                "a known-aborted ownership snapshot must not be reused"
            );
        }
    }
}

#[tokio::test]
#[ignore = "requires disposable replica set via CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn ownership_fence_known_abort_retries_actual_agent_write_without_changing_token() {
    let f = Fixture::new().await;
    let before = f.snapshot().await;
    let next = mutation(&f.agent);
    f.fault("update", 1, false, false).await;
    let result = f
        .authority
        .run(f.store.save_agent(f.agent.revision, next.clone()))
        .await;
    let commands = f.clear().await;
    let after = f.snapshot().await;
    let owner = f.independent.owner(&f.agent.id).await.unwrap().unwrap();
    f.cleanup().await;
    result
        .unwrap()
        .expect("known-aborted owner fence must retry the Agent transaction");
    assert_fresh(&commands, 2);
    assert_eq!(after.0, next);
    assert_eq!(
        after.1,
        before.1 + 1,
        "aborted member fence cannot accumulate"
    );
    assert_eq!(after.2, before.2 + 1, "only one exact owner fence commits");
    assert_eq!(owner.token, f.authority.token);
}

async fn ownership_fence_exhaustion_and_unknown_commit_never_publish_or_rebase_case(unknown: bool) {
    let f = Fixture::new().await;
    let before = f.snapshot().await;
    f.fault(
        if unknown {
            "commitTransaction"
        } else {
            "update"
        },
        0,
        unknown,
        false,
    )
    .await;
    let result = tokio::time::timeout(
        Duration::from_secs(10),
        f.authority
            .run(f.store.save_agent(f.agent.revision, mutation(&f.agent))),
    )
    .await;
    let commands = f.clear().await;
    let after = f.snapshot().await;
    f.cleanup().await;
    let result = result
        .expect("owner fence retry must remain bounded")
        .unwrap();
    if unknown {
        assert!(matches!(result, Err(SandboxStoreError::Unavailable(_))));
    } else {
        // Preserve this family's existing known-abort exhaustion contract.
        assert_eq!(result, Err(SandboxStoreError::Conflict));
    }
    assert_fresh(&commands, if unknown { 1 } else { TRANSACTION_ATTEMPTS });
    assert_eq!(after, before, "no partial Agent or ownership publication");
}

#[tokio::test]
#[ignore = "requires disposable replica set via CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn ownership_fence_rechecks_member_and_exact_epoch_after_known_abort() {
    let f = Fixture::new().await;
    let next = mutation(&f.agent);
    let count = f.fault("update", 1, false, true).await;
    let pending = tokio::spawn({
        let store = f.store.clone();
        let authority = f.authority.clone();
        let revision = f.agent.revision;
        async move { authority.run(store.save_agent(revision, next)).await }
    });
    f.wait_for_fault(count).await;
    f.independent.heartbeat("original", true).await.unwrap();
    f.independent.release(&f.authority.token).await.unwrap();
    f.independent
        .register(fixture::member("successor"))
        .await
        .unwrap();
    let successor = f
        .independent
        .acquire(&f.agent.id, "successor")
        .await
        .unwrap()
        .unwrap();
    let result = pending.await.unwrap();
    let commands = f.clear().await;
    let after = f.snapshot().await;
    let owner = f.independent.owner(&f.agent.id).await.unwrap().unwrap();
    f.cleanup().await;
    assert_eq!(result.unwrap(), Err(SandboxStoreError::Conflict));
    assert_fresh(&commands, 2);
    assert_eq!(
        after.0, f.agent,
        "old token cannot publish into the new epoch"
    );
    assert!(successor.token.epoch > f.authority.token.epoch);
    assert_eq!(owner.token, successor.token);
}

#[path = "fence_mongo_cancellation_tests.rs"]
mod cancellation;
#[path = "fence_mongo_tests_cases.rs"]
mod cases;

async fn seed_runtime_attachment(f: &Fixture) {
    use crate::store::sandbox_mongo_integration_tests::native_home_fixture::native_home;
    use layer2_core::sandbox::store::{SandboxStore, WorkspaceStore, WorktreeStore};
    use layer2_core::sandbox::{Worktree, WorktreeStatus};

    let mut sandbox = f
        .store
        .get_sandbox(&f.agent.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    sandbox.lifecycle.home = Some(Box::new(native_home(&sandbox.id)));
    let boot = "a".repeat(32);
    let runtime = sandbox.runtime.as_mut().unwrap();
    runtime.runtime_id = "agent-sandbox:member:sandbox-uid".into();
    runtime.boot_id = Some(boot.clone());
    let runtime_id = runtime.runtime_id.clone();
    let provision_generation = i64::try_from(runtime.provision_generation.unwrap()).unwrap();
    sandbox.revision += 1;
    f.store
        .save_sandbox(sandbox.revision - 1, sandbox.clone())
        .await
        .unwrap();
    let mut workspace =
        crate::store::agent_access_tools::fixtures::workspace(&sandbox, "owner-fence");
    workspace.id = f.agent.workspace_id.clone();
    f.store.create_workspace(workspace.clone()).await.unwrap();
    f.store
        .create_worktree(Worktree {
            id: f.agent.worktree_id.clone(),
            workspace_id: workspace.id.clone(),
            sandbox_id: sandbox.id,
            owner: f.agent.owner.clone(),
            name: "wt-1".into(),
            path: format!("{}/.worktrees/wt-1", workspace.path),
            branch: "cma/wt-1".into(),
            base_commit: workspace.resolved_commit.unwrap(),
            status: WorktreeStatus::Ready,
            agent_id: Some(f.agent.id.clone()),
            revision: 1,
        })
        .await
        .unwrap();
    let inserted = f
        .store
        .agents
        .update_one(
            doc! {"_id": f.agent.id.as_str(), "revision": i64::try_from(f.agent.revision).unwrap()},
            doc! {"$set": { "runtime_attachment": {
                "version": 1_i64, "runtime_id": runtime_id, "boot_id": boot,
                "provision_generation": provision_generation,
                "rt_op_id": "b".repeat(64), "authority_fence": 7_i64,
                "conversation_id": f.agent.conversation.conversation_id.as_deref().unwrap(),
                "conversation_generation": 1_i64, "stream_id": mongodb::bson::Bson::Null,
            }}},
        )
        .await
        .unwrap();
    assert_eq!(inserted.modified_count, 1);
    f.begin_command_observation();
}

#[tokio::test]
#[ignore = "requires disposable replica set via CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn connection_recovery_survives_same_member_renewal_contention() {
    let f = Fixture::new().await;
    seed_runtime_attachment(&f).await;
    let other = seed_fixture_agent(&f.independent, &AgentId("another-renewing-agent".into())).await;
    let renewing = f
        .independent
        .acquire(&other.agent_id, "original")
        .await
        .unwrap()
        .unwrap();
    let before = f.snapshot().await;
    let mut held = f.independent.client.start_session().await.unwrap();
    start_transaction(&mut held).await.unwrap();
    let write = f
        .independent
        .members
        .update_one(
            doc! {"_id": "original"},
            doc! {"$inc": {"renewal_revision": 1_i64}},
        )
        .session(&mut held)
        .await
        .unwrap();
    assert_eq!(write.matched_count, 1);
    let (observed, committed) = tokio::join!(
        f.store.read_runtime_attachment(&f.authority.token, None),
        async {
            tokio::time::sleep(Duration::from_millis(400)).await;
            commit_transaction(&mut held).await
        },
    );
    assert!(matches!(committed, CommitOutcome::Committed));
    let observed = observed.unwrap().unwrap();
    let repeated = f
        .store
        .read_runtime_attachment(&f.authority.token, None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(observed.agent, before.0);
    assert_eq!(observed.attachment, repeated.attachment);
    assert_eq!(observed.attachment.authority_fence, 7);
    assert_eq!(
        f.independent.renew(&renewing.token).await.unwrap().token,
        renewing.token
    );
    assert_eq!(
        f.independent
            .owner(&f.agent.id)
            .await
            .unwrap()
            .unwrap()
            .token,
        f.authority.token
    );
    let after = f.snapshot().await;
    assert_eq!(after, before);
    let commands = f.clear().await;
    assert_fresh(&commands, 0);
    assert_eq!(f.member_write_conflicts(), 0);
    f.cleanup().await;
}

#[tokio::test]
#[ignore = "requires disposable replica set via CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn connection_recovery_uses_no_lifecycle_write_or_commit() {
    for (command, unknown) in [("update", false), ("commitTransaction", true)] {
        let f = Fixture::new().await;
        seed_runtime_attachment(&f).await;
        let before = f.snapshot().await;
        f.fault(command, 0, unknown, false).await;
        let observed = f
            .store
            .read_runtime_attachment(&f.authority.token, None)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(observed.agent, before.0);
        assert_eq!(observed.attachment.authority_fence, 7);
        assert_eq!(f.snapshot().await, before);
        let commands = f.clear().await;
        assert_fresh(&commands, 0);
        assert_eq!(f.member_write_conflicts(), 0);
        f.cleanup().await;
    }
}

#[tokio::test]
#[ignore = "requires disposable replica set via CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn connection_recovery_rechecks_owner_after_handoff() {
    let f = Fixture::new().await;
    seed_runtime_attachment(&f).await;
    let before = f.snapshot().await;
    let original = f
        .store
        .read_runtime_attachment(&f.authority.token, None)
        .await
        .unwrap()
        .unwrap();
    f.independent.heartbeat("original", true).await.unwrap();
    f.independent.release(&f.authority.token).await.unwrap();
    f.independent
        .register(fixture::member("successor"))
        .await
        .unwrap();
    let successor = f
        .independent
        .acquire(&f.agent.id, "successor")
        .await
        .unwrap()
        .unwrap();
    assert!(successor.token.epoch > f.authority.token.epoch);
    assert!(f
        .store
        .read_runtime_attachment(&f.authority.token, None)
        .await
        .unwrap()
        .is_none());
    let observed = f
        .store
        .read_runtime_attachment(&successor.token, None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(observed.agent, before.0);
    assert_eq!(observed.attachment, original.attachment);
    assert_eq!(
        f.independent
            .owner(&f.agent.id)
            .await
            .unwrap()
            .unwrap()
            .token,
        successor.token
    );
    let commands = f.clear().await;
    assert_fresh(&commands, 0);
    f.cleanup().await;
}

pub(super) async fn revive_owner_fixture(
    store: &MongoSandboxStore,
    active: layer2_core::sandbox::Sandbox,
    agents: Vec<Agent>,
) -> (
    layer2_core::sandbox::Sandbox,
    Vec<Agent>,
    layer2_core::sandbox::store::SandboxLifecycleMutation,
) {
    use crate::store::sandbox_controls::atomic_pause_revive::SameImageRevive;
    use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
    use crate::store::sandbox_mongo_integration_tests::sandbox_lifecycle_tests::{
        assert_parked_cohort, stage_pause,
    };
    use layer2_core::sandbox::{
        store::{
            SandboxLifecycleAgentMutation, SandboxLifecycleAgentScope,
            SandboxLifecycleExecutionStore, SandboxLifecycleMutation, SandboxMutationGuard,
        },
        AgentLogKind, AgentStatus, SandboxEventKind, SandboxReviveCause, SandboxStatus,
    };
    let at = layer2_core::now_rfc3339();
    let mut session = store.client.start_session().await.unwrap();
    let (transaction, pausing, pause) =
        stage_pause(store, &mut session, &active, "owner-pause", &at)
            .await
            .unwrap();
    assert!(matches!(
        commit_transaction(transaction).await,
        CommitOutcome::Committed
    ));
    assert_parked_cohort(store, &agents, &pause).await;
    let mut paused = pausing.clone();
    paused
        .complete_lifecycle_runtime_suspension(&pause.owner_member, pause.op_fence, at.clone())
        .unwrap();
    store
        .commit_sandbox_lifecycle(SandboxLifecycleMutation {
            guard: SandboxMutationGuard::capture(&pausing),
            sandbox: paused.clone(),
            agents: Vec::new(),
            agent_scope: SandboxLifecycleAgentScope::Touched,
            appended_at: at.clone(),
            events: vec![SandboxEventKind::StatusChanged {
                from: SandboxStatus::Pausing,
                to: SandboxStatus::Paused,
            }],
        })
        .await
        .unwrap();
    start_transaction(&mut session).await.unwrap();
    let (reviving, revive) = store
        .admit_same_image_revive(
            &mut session,
            &paused,
            SameImageRevive {
                operation_id: "owner-revive",
                owner_member: "fixture-worker",
                owner_epoch: 1,
                cause: SandboxReviveCause::ExplicitRequest,
                at: &at,
                pending_followup_update: None,
            },
        )
        .await
        .unwrap();
    assert!(matches!(
        commit_transaction(&mut session).await,
        CommitOutcome::Committed
    ));
    let generation = reviving.lifecycle.runtime_generation_high_water;
    let mut binding = reviving
        .lifecycle
        .suspended_runtime
        .as_deref()
        .unwrap()
        .clone();
    binding.boot_id = Some("b".repeat(32));
    binding.provision_generation = Some(generation);
    binding.bound_at = at.clone();
    let mut next = reviving.clone();
    next.publish_same_image_revival(&revive, binding, at.clone())
        .unwrap();
    let mut parked = Vec::new();
    let mut changes = Vec::new();
    let mut events = vec![
        SandboxEventKind::StatusChanged {
            from: SandboxStatus::Reviving,
            to: SandboxStatus::Active,
        },
        SandboxEventKind::Revived,
    ];
    for agent in agents {
        let previous = store.get_agent(&agent.id).await.unwrap().unwrap();
        assert_eq!(previous.status, AgentStatus::Paused);
        let mut ready = previous.clone();
        ready.conversation.runtime_generation = Some(generation);
        ready.conversation.last_seq += 2;
        ready
            .transition(AgentStatus::Ready, at.clone(), None)
            .unwrap();
        changes.push(SandboxLifecycleAgentMutation {
            expected_revision: previous.revision,
            logs: vec![
                AgentLogKind::ConversationOpened {
                    conversation_id: ready.conversation.conversation_id.clone().unwrap(),
                    runtime_generation: generation,
                },
                AgentLogKind::StatusChanged {
                    from: AgentStatus::Paused,
                    to: AgentStatus::Ready,
                },
            ],
            agent: ready,
        });
        events.push(SandboxEventKind::AgentStatusChanged {
            agent_id: previous.id.clone(),
            from: AgentStatus::Paused,
            to: AgentStatus::Ready,
        });
        parked.push(previous);
    }
    let mut mutation = SandboxLifecycleMutation {
        guard: SandboxMutationGuard::capture(&reviving),
        sandbox: next,
        agents: changes,
        agent_scope: SandboxLifecycleAgentScope::RestoreParticipants,
        appended_at: at,
        events,
    };
    // Numbered pause children belong to the retained publisher. The generic
    // lifecycle writer must reject them even before owner fencing is enabled.
    assert_eq!(
        store.commit_sandbox_lifecycle(mutation.clone()).await,
        Err(SandboxStoreError::Conflict)
    );
    // Settled children keep the last allocated fence but no executing lease.
    let legacy = store
        .agents
        .update_many(
            doc! {
                "sandbox_id": reviving.id.as_str(), "status": "paused",
                "op_lease.op_kind": "pause_sandbox", "op_lease.op_id": &pause.op_id,
                "op_lease.owner_member": &pause.owner_member,
            },
            doc! {"$unset": {
                "op_lease.op_id": "", "op_lease.op_kind": "", "op_lease.owner_member": "",
                "op_lease.lease_until_ms": "", "op_lease.deadline_at_ms": "",
                "op_lease.phase": "", "op_lease.admitted_fence": "",
            }},
        )
        .await
        .unwrap();
    assert_eq!(legacy.modified_count, parked.len() as u64);
    for (previous, change) in parked.iter_mut().zip(&mut mutation.agents) {
        previous.hydrate_operation_lease(None);
        change.agent.hydrate_operation_lease(None);
        assert!(previous.work.is_settled());
        assert!(previous.operation_fence() > 0);
    }
    (reviving, parked, mutation)
}
