use super::*;

pub(super) fn retirement_fixture_lease(
    sandbox: &Sandbox,
    kind: MajorOpKind,
    member: &str,
    at_ms: i64,
) -> ActiveOpLease {
    ActiveOpLease::successor(
        sandbox.operation_lease(),
        format!("fixture:{}:{kind:?}", sandbox.id),
        kind,
        member.into(),
        at_ms,
    )
    .unwrap()
}

pub(super) fn seed_retained_retirement_predecessor(
    sandbox: &mut Sandbox,
    status: SandboxStatus,
    member: &str,
    at_ms: i64,
) {
    use layer2_core::sandbox::{
        RuntimeBinding, SandboxRuntimeUpdateRequest, SandboxRuntimeUpdateState,
    };

    let at = sandbox.created_at.clone();
    sandbox.status = SandboxStatus::Active;
    settle_fixture_sandbox_work(at.clone(), sandbox);
    if sandbox.lifecycle.home.is_none() {
        sandbox.lifecycle.home = Some(super::retirement_retry_tests::confirmed_home(
            &sandbox.id,
            "fixture-retained-home",
        ));
    }
    sandbox.lifecycle.runtime_generation_high_water = 1;
    sandbox.runtime.get_or_insert_with(|| RuntimeBinding {
        runtime_id: format!("fixture-runtime-{}", sandbox.id),
        runtime_version: runtime_image(),
        boot_id: Some("a".repeat(32)),
        provision_generation: Some(1),
        bound_at: at.clone(),
    });

    if status == SandboxStatus::Rotating {
        let target = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
        sandbox.lifecycle.runtime_update = Some(SandboxRuntimeUpdateState {
            checked_at: at.clone(),
            observed_version: target.clone(),
            request: Some(SandboxRuntimeUpdateRequest {
                target_version: target.clone(),
                requested_at: at.clone(),
                automatic: false,
                started_at: None,
                completed_at: None,
                failure: None,
                retained_transition: None,
            }),
        });
        let lease =
            retirement_fixture_lease(sandbox, MajorOpKind::UpdateSandboxImage, member, at_ms);
        sandbox
            .begin_image_rotation(target.clone(), at, lease)
            .unwrap();
        assert_eq!(
            sandbox.admitted_runtime_update_target(),
            Some(target.as_str())
        );
        return;
    }

    let pause = retirement_fixture_lease(sandbox, MajorOpKind::PauseSandbox, member, at_ms);
    sandbox
        .begin_pause(at.clone(), None, pause.clone())
        .unwrap();
    if status != SandboxStatus::Pausing {
        sandbox
            .complete_lifecycle_runtime_suspension(&pause.owner_member, pause.op_fence, at.clone())
            .unwrap();
    }
    if status == SandboxStatus::Reviving {
        let revive = retirement_fixture_lease(sandbox, MajorOpKind::ReviveSandbox, member, at_ms);
        sandbox
            .begin_revive(SandboxReviveCause::ExplicitRequest, at, revive)
            .unwrap();
    }
}

pub(super) async fn failed_revive() -> (Fixture, Sandbox, layer2_core::sandbox::Agent, SystemTime) {
    let mut fixture = Fixture::new().await;
    let created = fixture.harness.create().await;
    let mut now = start_time(&created);
    let active = fixture
        .drive(
            &created.id,
            &mut now,
            SandboxStatus::Active,
            &runtime_image(),
        )
        .await;
    fixture.harness.adapter = fixture.adapter(&runtime_image());
    crate::sandbox::runtime_attachment::adopt_bound_runtime(
        fixture.harness.adapter.as_ref(),
        &active,
        "test",
    )
    .await
    .unwrap();
    let agent = lifecycle_recovery_tests::prepare_agent(&fixture.harness, &active, now, 1).await;
    fixture
        .harness
        .store
        .create_workspace(lifecycle_recovery_tests::workspace_for(&agent, now))
        .await
        .unwrap();
    let paused = fixture.pause(&active, &mut now).await;
    fixture
        .harness
        .store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::revive(
            paused.id.clone(),
            paused.owner.clone(),
            rfc3339_at(now),
            SandboxReviveCause::ExplicitRequest,
        ))
        .await
        .unwrap();
    fixture
        .backend
        .reject_credential
        .store(true, Ordering::SeqCst);
    let failed = fixture
        .drive(
            &created.id,
            &mut now,
            SandboxStatus::Failed,
            &runtime_image(),
        )
        .await;
    assert!(failed.runtime.is_some());
    assert!(failed.lifecycle.suspended_runtime.is_none());
    // This durable flag records the old process's credential delivery.
    assert!(failed.credential.delivered);
    assert_eq!(
        fixture
            .harness
            .store
            .get_agent(&agent.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        AgentStatus::Paused
    );
    (fixture, failed, agent, now)
}

pub(super) async fn assert_seal_rollback(
    database: &mongodb::Database,
    store: &crate::store::MongoSandboxStore,
    parent: &Sandbox,
    request: &crate::sandbox::native_retire::RetireRequest<'_>,
) {
    use crate::sandbox::worker_tests::base_retirement::retirement_snapshot;
    use mongodb::bson::doc;

    let before = retirement_snapshot(database, parent).await;
    // The seal field is written after the parent, children, commands and debts.
    database
        .run_command(doc! {
            "collMod": "sandboxes",
            "validator": { "retirement_seal": { "$exists": false } }
        })
        .await
        .unwrap();
    let error = store
        .seal_retirement_with_wake(request, |_, _| panic!("aborted seal woke outbox"))
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("Document failed validation"),
        "{error}"
    );
    assert_eq!(retirement_snapshot(database, parent).await, before);
    database
        .run_command(doc! { "collMod": "sandboxes", "validator": {} })
        .await
        .unwrap();
}

#[cfg(test)]
mod b5_mongo_contracts {
    use super::super::retirement_retry_tests::{confirmed_home, mongo};
    use super::*;
    use crate::sandbox::native_retire::{RetireRequest, RetirementOutcome};
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, SandboxStatus};
    use layer2_core::sandbox::store::SandboxStore;
    use layer2_core::{CompensationDebtKind, DeterministicKeyTree};
    use mongodb::bson::{doc, Document};

    const NOW: i64 = 1_800_000_000_000;
    const MEMBER: &str = "test-manager";

    async fn seed_prepared_mint(database: &mongodb::Database, parent: &Sandbox, op_id: &str) {
        database
            .collection::<Document>("sandbox_credential_issuance")
            .insert_one(doc! {
                "_id": parent.id.as_str(), "record": {
                    "operation_id": op_id, "sandbox_id": parent.id.as_str(),
                    "owner": parent.owner.as_str(), "generation": 1_i64,
                    "identity": { "kind": "prepared", "provider_identity": "a".repeat(64),
                                  "request_digest": "b".repeat(64) },
                    "original_holder": MEMBER, "original_fence": 1_i64,
                    "created_at": &parent.created_at, "next_check_at": &parent.created_at,
                    "state": "accepted",
                },
            })
            .await
            .unwrap();
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn retirement_reads_current_policy_when_it_sets_the_purge_deadline() {
        use crate::agent_manager::shard_router::DispatchRouting;

        let (database, store) = mongo().await;
        let member = "live-policy-worker";
        let store = Arc::new(store.enable_agent_ownership(member.into()).await.unwrap());
        let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
        let created = harness.create().await;
        let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
        let now = SystemTime::UNIX_EPOCH + Duration::from_millis(u64::try_from(now_ms).unwrap());
        store.create_sandbox(created.clone()).await.unwrap();
        let sealed = store
            .retire_owner_sandbox(&created, &layer2_core::rfc3339_at(now), |id, outcome| {
                assert_eq!(id, &created.id);
                assert!(matches!(outcome, RetirementOutcome::Sealed(_)));
            })
            .await
            .unwrap();
        assert_eq!(
            store.get_sandbox(&created.id).await.unwrap().unwrap(),
            sealed
        );
        assert_eq!(sealed.status, SandboxStatus::Retiring);
        assert!(sealed.purge_after.is_none());

        let source = Arc::new(MutablePolicy(Mutex::new(harness.policy.clone())));
        let worker = harness.worker_with_policy_source(
            member,
            harness.credentials.clone(),
            Duration::from_secs(60),
            source.clone(),
        );
        worker.install_sealed_retirements(store.clone()).unwrap();
        source
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .retention_grace = Duration::from_secs(120);
        assert_eq!(
            worker
                .run_due_in(now, &DispatchRouting::fixture())
                .await
                .unwrap(),
            1
        );
        let retired = store.get_sandbox(&created.id).await.unwrap().unwrap();
        assert_eq!(retired.status, SandboxStatus::Retired);
        assert_eq!(
            retired.purge_after,
            Some(rfc3339_at(now + Duration::from_secs(120)))
        );
        database.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn retirement_across_restart_preserves_history_without_snapshot_cleanup() {
        let (database, store) = mongo().await;
        crate::sandbox::worker_tests::retirement_checkpoint_tests::retirement_across_restart_preserves_history_without_snapshot_cleanup(database, store).await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
    async fn retirement_wake_requires_an_exact_seal_after_an_unknown_commit() {
        super::super::retirement_retry_tests::exercise_retirement_commit_uncertainty().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn retirement_replays_reserved_mints() {
        crate::sandbox::worker_tests::base_retirement::exercise_retirement_mint_reservation().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn unreachable_runtime_seals_every_child_command_trigger_and_three_debts() {
        Box::pin(exercise_owned_route_retirement(false)).await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn b5_all_three_debts_commit_with_fence_and_owner_slot_release() {
        Box::pin(exercise_owned_route_retirement(true)).await;
    }

    async fn exercise_owned_route_retirement(check_rollback: bool) {
        use crate::sandbox::worker_tests::base_retirement::retirement_snapshot;
        use crate::store::outbox_debts::UnbindTarget;
        use layer2_core::sandbox::binding::{BindingState, BindingStore};
        use layer2_core::sandbox::store::WorktreeStore;
        use layer2_core::sandbox::{Worktree, WorktreeStatus};

        let (database, store) =
            crate::store::MongoSandboxStore::open_routed_retirement_fixture().await;
        let member = store
            .seed_native_retirement_fixture("sbx_unreachable_retire")
            .await;
        let parent = store
            .get_sandbox(&member.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        let member = store
            .seed_native_retirement_fixture("sbx_other_retire")
            .await;
        let sibling = store
            .get_sandbox(&member.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        let (bot, route) = store
            .seed_b5_owned_route(&database, &parent, "retiring", "a")
            .await;
        let (other_bot, other_route) = store
            .seed_b5_owned_route(&database, &sibling, "sibling", "b")
            .await;
        seed_prepared_mint(&database, &parent, "route-retirement-mint").await;

        let now = SystemTime::now();
        let mut agent = lifecycle_queue_tests::ready_agent(&parent, now);
        let workspace = lifecycle_recovery_tests::workspace_for(&agent, now);
        store.create_workspace(workspace.clone()).await.unwrap();
        let mut commands = Vec::new();
        for (name, startup) in [("queued", false), ("starting", true)] {
            agent.id = layer2_core::AgentId::generate();
            agent.worktree_id = layer2_core::WorktreeId::generate();
            agent.creation_key = format!("fixture-{name}");
            agent.conversation.conversation_id = Some(format!("fixture-{name}-conversation"));
            agent.conversation.runtime_generation =
                parent.runtime.as_ref().unwrap().provision_generation;
            store
                .create_worktree(Worktree {
                    id: agent.worktree_id.clone(),
                    workspace_id: workspace.id.clone(),
                    sandbox_id: parent.id.clone(),
                    owner: parent.owner.clone(),
                    name: name.into(),
                    path: format!("{}/.worktrees/{name}", workspace.path),
                    branch: format!("cma/{name}"),
                    base_commit: "a".repeat(40),
                    status: WorktreeStatus::Ready,
                    agent_id: Some(agent.id.clone()),
                    revision: 1,
                })
                .await
                .unwrap();
            store.create_agent(agent.clone()).await.unwrap();
            let command = store.seed_b5_command(&parent, &agent, startup).await;
            commands.push(command.receipt.envelope.command_id);
            if startup {
                let mut starting = agent.clone();
                starting.status = AgentStatus::Starting;
                starting.work.ready_at = rfc3339_at(now);
                store.seed_b5_claimed_start(&starting).await;
            }
        }

        let bots = database.collection::<Document>("bots");
        let read_bot = |id: &str| bots.find_one(doc! { "_id": id });
        let before_bot = read_bot(&bot).await.unwrap().unwrap();
        let sibling_bot = read_bot(&other_bot).await.unwrap().unwrap();
        let before_binding = store.binding(&route.binding_id).await.unwrap().unwrap();
        let sibling_binding = store
            .binding(&other_route.binding_id)
            .await
            .unwrap()
            .unwrap();
        let before = retirement_snapshot(&database, &parent).await;
        assert!(before.debts.is_empty());
        assert_eq!(before.hierarchy["agents"].len(), 2);
        assert_eq!(before.hierarchy["worktrees"].len(), 2);
        let before_commands = &before.hierarchy["agent_commands"];
        assert_eq!(before_commands.len(), 2);
        assert!(before_commands
            .iter()
            .any(|row| row.get_str("status").unwrap() == "pending_startup"));
        let capacity = store.owner_capacity(&parent.owner).await.unwrap();
        assert_eq!(capacity.counts, [(parent.status, 2)]);
        assert_eq!(capacity.retiring_released, 0);
        let request = RetireRequest {
            sandbox_id: &parent.id,
            owner: &parent.owner,
            op_id: "fixture-retire-routed",
            member: MEMBER,
            now_ms: mongodb::bson::DateTime::now().timestamp_millis(),
        };
        if check_rollback {
            assert_seal_rollback(&database, &store, &parent, &request).await;
            assert_eq!(read_bot(&bot).await.unwrap(), Some(before_bot));
            assert_eq!(
                store.binding(&route.binding_id).await.unwrap(),
                Some(before_binding.clone())
            );
        }
        let mut wakes = Vec::new();
        let RetirementOutcome::Sealed(receipt) = store
            .seal_retirement_with_wake(&request, |id, _| wakes.push(id.clone()))
            .await
            .unwrap()
        else {
            panic!("expected a fresh retirement seal");
        };
        assert_eq!(wakes.as_slice(), std::slice::from_ref(&parent.id));
        let retained = store.get_sandbox(&parent.id).await.unwrap().unwrap();
        assert_eq!(
            retained.status,
            layer2_core::sandbox::SandboxStatus::Retiring
        );
        assert_eq!(retained.runtime, parent.runtime);
        let retired_binding = store.binding(&route.binding_id).await.unwrap().unwrap();
        assert_eq!(retired_binding.state, BindingState::Retired);
        assert_eq!(retired_binding.revision, before_binding.revision + 1);
        let sealed_bot = read_bot(&bot).await.unwrap().unwrap();
        assert_eq!(sealed_bot.get_i64("route_retirement_sequence").unwrap(), 1);
        assert_eq!(read_bot(&other_bot).await.unwrap(), Some(sibling_bot));
        assert_eq!(
            store.binding(&other_route.binding_id).await.unwrap(),
            Some(sibling_binding)
        );

        let committed = retirement_snapshot(&database, &parent).await;
        assert_eq!(receipt.op_fence, 1);
        assert!(committed.parent.get_bool("owner_slot_released").unwrap());
        assert_eq!(
            committed.quota.as_ref().unwrap().get_i64("fence").unwrap(),
            1
        );
        let capacity = store.owner_capacity(&parent.owner).await.unwrap();
        assert_eq!(capacity.counts, [(parent.status, 1)]);
        assert_eq!(capacity.retiring_released, 1);
        for (collection, status, count) in [
            ("workspaces", "removed", 1),
            ("worktrees", "removed", 2),
            ("agents", "deleted", 2),
            ("agent_commands", "interrupted", 2),
        ] {
            let rows = &committed.hierarchy[collection];
            assert_eq!(rows.len(), count);
            assert!(rows
                .iter()
                .all(|row| row.get_str("status").unwrap() == status));
        }
        assert!(commands
            .iter()
            .all(|id| committed.hierarchy["agent_commands"]
                .iter()
                .any(|row| row.get_str("_id").unwrap() == id.as_str())));
        assert_eq!(committed.debts.len(), 3);
        let keys = DeterministicKeyTree::new(parent.id.as_str(), &receipt.op_id, receipt.op_fence);
        for kind in [
            CompensationDebtKind::CredentialRevoke,
            CompensationDebtKind::ChannelUnbind,
            CompensationDebtKind::HomeStorageRelease,
        ] {
            let key = keys.compensation_debt_key(kind);
            let row = committed
                .debts
                .iter()
                .find(|row| row.get_str("_id").unwrap() == key)
                .unwrap();
            assert_eq!(row.get_str("op_id").unwrap(), request.op_id);
            assert_eq!(
                row.get_i64("op_fence").unwrap(),
                i64::try_from(receipt.op_fence).unwrap()
            );
            assert_eq!(row.get_str("status").unwrap(), "pending");
            if kind == CompensationDebtKind::ChannelUnbind {
                let targets = row
                    .get_document("payload")
                    .unwrap()
                    .get_array("targets")
                    .unwrap();
                let targets: Vec<UnbindTarget> = mongodb::bson::deserialize_from_bson(
                    mongodb::bson::Bson::Array(targets.clone()),
                )
                .unwrap();
                assert_eq!(targets.as_slice(), std::slice::from_ref(&route));
            }
        }
        assert_eq!(
            store.seal_retirement(&request).await.unwrap(),
            RetirementOutcome::Replayed(receipt)
        );
        assert_eq!(retirement_snapshot(&database, &parent).await, committed);
        assert_eq!(read_bot(&bot).await.unwrap(), Some(sealed_bot));
        assert_eq!(
            store.binding(&route.binding_id).await.unwrap(),
            Some(retired_binding)
        );
        database.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn retirement_refuses_quarantined_and_inconsistent_parent_rows() {
        use crate::sandbox::native_retire::{RetireTarget, RetirementPublication};
        use crate::sandbox::worker_tests::base_retirement::retirement_snapshot;
        use crate::sandbox::worker_tests::retirement_checkpoint_tests::settle_single_retirement_home;

        let (database, store) = mongo().await;
        let mut parent = Fixture::new().await.harness.create().await;
        parent.lifecycle.home = Some(confirmed_home(&parent.id, "fixture-validation-home"));
        parent.lifecycle.runtime_generation_high_water = 1;
        store.create_sandbox(parent.clone()).await.unwrap();
        let parents = database.collection::<Document>("sandboxes");
        let filter = doc! { "_id": parent.id.as_str() };
        let quarantine = "retained_sandbox_quarantine";
        let fault =
            doc! { "reason": "invalid_retained_sandbox", "detected_at": &parent.created_at };
        let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
        let request = RetireRequest {
            sandbox_id: &parent.id,
            owner: &parent.owner,
            op_id: "fixture-validated-retirement",
            member: MEMBER,
            now_ms,
        };
        let source = retirement_snapshot(&database, &parent).await;
        for damage in [
            doc! { (quarantine): &fault },
            doc! { "work_pending": !source.parent.get_bool("work_pending").unwrap() },
        ] {
            parents
                .update_one(filter.clone(), doc! { "$set": damage })
                .await
                .unwrap();
            let rejected = retirement_snapshot(&database, &parent).await;
            assert!(matches!(
                store
                    .seal_retirement_with_wake(&request, |_, _| panic!(
                        "invalid parent woke outbox"
                    ))
                    .await,
                Err(SandboxStoreError::Corrupt(_))
            ));
            assert_eq!(retirement_snapshot(&database, &parent).await, rejected);
            parents
                .replace_one(filter.clone(), source.parent.clone())
                .await
                .unwrap();
        }
        let mut wakes = 0;
        let RetirementOutcome::Sealed(receipt) = store
            .seal_retirement_with_wake(&request, |_, _| wakes += 1)
            .await
            .unwrap()
        else {
            panic!("the repaired aggregate must seal");
        };
        assert_eq!(wakes, 1);
        let settled_at = mongodb::bson::DateTime::now().timestamp_millis();
        settle_single_retirement_home(&store, &parent.id, settled_at).await;
        let target = RetireTarget {
            sandbox_id: &parent.id,
            owner: &parent.owner,
            op_id: &receipt.op_id,
            write_fence: receipt.op_fence,
        };
        let retention = Duration::from_secs(60);
        let settled = retirement_snapshot(&database, &parent).await;
        for damage in [
            doc! { (quarantine): &fault },
            doc! { "runtime_version": "fixture-inconsistent-projection" },
        ] {
            parents
                .update_one(filter.clone(), doc! { "$set": damage })
                .await
                .unwrap();
            let rejected = retirement_snapshot(&database, &parent).await;
            assert!(matches!(
                store
                    .publish_retirement(&target, settled_at, retention)
                    .await,
                Err(SandboxStoreError::Corrupt(_))
            ));
            assert_eq!(retirement_snapshot(&database, &parent).await, rejected);
            parents
                .replace_one(filter.clone(), settled.parent.clone())
                .await
                .unwrap();
        }
        assert!(matches!(
            store
                .publish_retirement(&target, settled_at, retention)
                .await
                .unwrap(),
            RetirementPublication::Retired { .. }
        ));
        assert!(store.check_retirement_removal(&target, None).await.unwrap());
        parents
            .update_one(filter, doc! { "$set": { (quarantine): fault } })
            .await
            .unwrap();
        assert!(matches!(
            store.check_retirement_removal(&target, None).await,
            Err(SandboxStoreError::Corrupt(_))
        ));
        database.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn retirement_rolls_back_payable_debt_slot_release_and_fence_on_seal_error() {
        use crate::sandbox::worker_tests::base_retirement::retirement_snapshot;

        let (database, store) = mongo().await;
        let mut parent = Fixture::new().await.harness.create().await;
        parent.lifecycle.home = Some(confirmed_home(&parent.id, "fixture-rollback-home"));
        let at_ms =
            i64::try_from(seconds_from_rfc3339(&parent.created_at).unwrap()).unwrap() * 1_000;
        seed_retained_retirement_predecessor(&mut parent, SandboxStatus::Pausing, MEMBER, at_ms);
        parent.lifecycle.paused_notice = Some("fixture pause notice".into());
        parent.revision = 1;
        assert!(parent.lifecycle.home_recovery.is_some());
        let predecessor = parent.in_flight_operation().unwrap().clone();
        store.create_sandbox(parent.clone()).await.unwrap();
        assert_eq!(
            store.get_sandbox(&parent.id).await.unwrap(),
            Some(parent.clone())
        );
        seed_prepared_mint(&database, &parent, "rollback-test-mint").await;

        let before = retirement_snapshot(&database, &parent).await;
        assert!(before.debts.is_empty());
        let capacity = store.owner_capacity(&parent.owner).await.unwrap();
        assert_eq!(capacity.counts, [(parent.status, 1)]);
        assert_eq!(capacity.retiring_released, 0);
        let request = RetireRequest {
            sandbox_id: &parent.id,
            owner: &parent.owner,
            op_id: "test-retire-rollback",
            member: MEMBER,
            now_ms: NOW,
        };
        assert_seal_rollback(&database, &store, &parent, &request).await;
        let RetirementOutcome::Sealed(receipt) = store.seal_retirement(&request).await.unwrap()
        else {
            panic!("expected a fresh retirement seal");
        };
        assert_eq!(receipt.op_fence, predecessor.op_fence + 1);
        let committed = retirement_snapshot(&database, &parent).await;
        assert!(committed.parent.get_bool("owner_slot_released").unwrap());
        let aggregate = store.get_sandbox(&parent.id).await.unwrap().unwrap();
        assert!(aggregate.lifecycle.paused_notice.is_none());
        assert!(aggregate.lifecycle.home_recovery.is_none());
        assert_eq!(aggregate.lifecycle.home, parent.lifecycle.home);
        let capacity = store.owner_capacity(&parent.owner).await.unwrap();
        assert!(capacity.counts.is_empty());
        assert_eq!(capacity.retiring_released, 1);
        let original_release = committed
            .parent
            .get_document("owner_slot_release_origin")
            .unwrap();
        let fence = i64::try_from(receipt.op_fence).unwrap();
        assert_eq!(original_release.get_str("op_id").unwrap(), receipt.op_id);
        assert_eq!(original_release.get_i64("op_fence").unwrap(), fence);
        assert_eq!(
            committed.quota.as_ref().unwrap().get_i64("fence").unwrap(),
            1
        );
        assert_eq!(committed.debts.len(), 2);
        let keys = DeterministicKeyTree::new(parent.id.as_str(), &receipt.op_id, receipt.op_fence);
        for kind in [
            CompensationDebtKind::CredentialRevoke,
            CompensationDebtKind::HomeStorageRelease,
        ] {
            let debt = committed
                .debts
                .iter()
                .find(|debt| debt.get_str("kind").unwrap() == kind.as_str())
                .unwrap();
            assert_eq!(debt.get_str("op_id").unwrap(), receipt.op_id);
            assert_eq!(debt.get_i64("op_fence").unwrap(), fence);
            assert_eq!(debt.get_str("status").unwrap(), "pending");
            assert_eq!(
                debt.get_str("debt_key").unwrap(),
                keys.compensation_debt_key(kind).as_str()
            );
        }
        assert_eq!(
            store.seal_retirement(&request).await.unwrap(),
            RetirementOutcome::Replayed(receipt)
        );
        assert_eq!(retirement_snapshot(&database, &parent).await, committed);
        database.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn retire_preempts_each_nonterminal_state_and_replay_keeps_three_keys() {
        exercise_retirement_preemption(false).await;
        exercise_retirement_preemption(true).await;
    }

    fn preemption_parent(parent: &mut Sandbox, status: SandboxStatus) {
        use layer2_core::sandbox::TypedFailure;
        use SandboxStatus::*;

        let at = parent.created_at.clone();
        let at_ms = i64::try_from(seconds_from_rfc3339(&at).unwrap()).unwrap() * 1_000;
        match status {
            Pausing | Paused | Reviving | Rotating => {
                seed_retained_retirement_predecessor(parent, status, MEMBER, at_ms);
            }
            Failed => {
                parent
                    .transition(
                        Failed,
                        at,
                        Some(TypedFailure {
                            class: "provisioning_failed".into(),
                            detail:
                                "Sandbox creation was interrupted during the lifecycle cutover."
                                    .into(),
                        }),
                    )
                    .unwrap();
                parent.work.next_fence = 2;
            }
            Provisioning | Active => {
                let lease =
                    retirement_fixture_lease(parent, MajorOpKind::ProvisionSandbox, MEMBER, at_ms);
                parent.hydrate_operation_lease(Some(lease));
                parent.status = status;
                if status == Active {
                    settle_fixture_sandbox_work(at, parent);
                }
            }
            other => panic!("unexpected predecessor {other:?}"),
        }
        parent.revision = 1;
    }

    async fn exercise_retirement_preemption(payable: bool) {
        use crate::sandbox::worker_tests::base_retirement::retirement_snapshot;

        let (database, store) = mongo().await;
        let fixture = Fixture::new().await;
        let original = fixture.harness.create().await;
        let parents = database.collection::<Document>("sandboxes");
        for (index, status) in [
            SandboxStatus::Provisioning,
            SandboxStatus::Active,
            SandboxStatus::Pausing,
            SandboxStatus::Paused,
            SandboxStatus::Reviving,
            SandboxStatus::Rotating,
            SandboxStatus::Failed,
        ]
        .into_iter()
        .enumerate()
        {
            let mut parent = original.clone();
            parent.id = SandboxId(format!("sbx_retire_{}", status.as_str()));
            parent.name = format!("retire-{}", status.as_str());
            if payable {
                parent.lifecycle.home = Some(confirmed_home(&parent.id, "fixture-preempt-home"));
                parent.lifecycle.runtime_generation_high_water = 1;
            }
            preemption_parent(&mut parent, status);
            let predecessor = parent.operation_lease().cloned();
            let owns_home = parent.lifecycle.home.is_some();
            if status == SandboxStatus::Failed {
                parent.hydrate_owner_slot_released(true);
            }
            store.create_sandbox(parent.clone()).await.unwrap();
            let channel = if payable {
                seed_prepared_mint(&database, &parent, "preemption-test-mint").await;
                Some(seed_removed_workspace_channel(&database, &store, &parent).await)
            } else {
                None
            };
            let prior_release = (status == SandboxStatus::Failed).then(|| {
                doc! { "op_id": null, "op_fence": 1_i64 }
            });
            if let Some(origin) = &prior_release {
                parents
                    .update_one(
                        doc! { "_id": parent.id.as_str() },
                        doc! { "$set": {
                            "owner_slot_released": true,
                            "owner_slot_release_origin": origin,
                            "shard_id": i32::from(layer2_core::sandbox_shard_id(parent.id.as_str())),
                        }},
                    )
                    .await
                    .unwrap();
            }
            assert_eq!(
                store.get_sandbox(&parent.id).await.unwrap(),
                Some(parent.clone())
            );
            let request = RetireRequest {
                sandbox_id: &parent.id,
                owner: &parent.owner,
                op_id: "test-owner-retire",
                member: MEMBER,
                now_ms: NOW,
            };
            let RetirementOutcome::Sealed(receipt) = store.seal_retirement(&request).await.unwrap()
            else {
                panic!("expected fresh seal for {status:?}");
            };
            assert_eq!(
                receipt.op_fence,
                predecessor.map_or(1, |lease| lease.op_fence + 1)
            );
            let retired = store.get_sandbox(&parent.id).await.unwrap().unwrap();
            assert_eq!(
                retired.status,
                layer2_core::sandbox::SandboxStatus::Retiring
            );
            let committed = retirement_snapshot(&database, &parent).await;
            let sealed = &committed.parent;
            assert!(sealed.get_bool("owner_slot_released").unwrap());
            assert!(!sealed.get_bool("work_pending").unwrap());
            let expected_original_release = prior_release.unwrap_or_else(|| {
                doc! {
                    "op_id": &receipt.op_id,
                    "op_fence": i64::try_from(receipt.op_fence).unwrap(),
                }
            });
            assert_eq!(
                sealed.get_document("owner_slot_release_origin").unwrap(),
                &expected_original_release,
            );
            let quota_after = committed.quota.as_ref().unwrap();
            assert_eq!(
                quota_after.get_i64("fence").unwrap(),
                i64::try_from(index).unwrap() + 1
            );
            let keys =
                DeterministicKeyTree::new(parent.id.as_str(), request.op_id, receipt.op_fence);
            if let Some(channel) = channel {
                let groups: crate::store::outbox_debts::ExpectedDebtGroups =
                    mongodb::bson::deserialize_from_document(
                        sealed
                            .get_document("retirement_expected_debt_groups")
                            .unwrap()
                            .clone(),
                    )
                    .unwrap();
                use crate::store::outbox_debts::{DebtRef, ExpectedDebtGroup};
                assert_eq!(committed.debts.len(), 3);
                for (kind, group, inherited) in [
                    (
                        CompensationDebtKind::CredentialRevoke,
                        groups.credential,
                        None,
                    ),
                    (
                        CompensationDebtKind::ChannelUnbind,
                        groups.channel,
                        Some(&channel),
                    ),
                    (CompensationDebtKind::HomeStorageRelease, groups.home, None),
                ] {
                    let key = inherited
                        .map_or_else(|| keys.compensation_debt_key(kind), |debt| debt.key.clone());
                    let fence = inherited.map_or(receipt.op_fence, |debt| debt.origin_fence);
                    assert_eq!(
                        group,
                        ExpectedDebtGroup::Debts {
                            debts: vec![DebtRef {
                                key: key.clone(),
                                kind,
                                origin_fence: fence
                            }],
                        }
                    );
                    let row = committed
                        .debts
                        .iter()
                        .find(|row| row.get_str("_id").unwrap() == key)
                        .unwrap();
                    assert_eq!(row.get_str("kind").unwrap(), kind.as_str());
                    assert_eq!(row.get_str("status").unwrap(), "pending");
                    assert_eq!(
                        row.get_i64("op_fence").unwrap(),
                        i64::try_from(fence).unwrap()
                    );
                }
                assert!(sealed
                    .get_array("retirement_no_effect_proofs")
                    .unwrap()
                    .is_empty());
            } else {
                assert_eq!(committed.debts.len(), usize::from(owns_home));
                let proofs = sealed.get_array("retirement_no_effect_proofs").unwrap();
                assert_eq!(proofs.len(), 3 - usize::from(owns_home));
                let groups = sealed
                    .get_document("retirement_expected_debt_groups")
                    .unwrap();
                for (kind, group) in [
                    (CompensationDebtKind::CredentialRevoke, "credential"),
                    (CompensationDebtKind::ChannelUnbind, "channel"),
                    (CompensationDebtKind::HomeStorageRelease, "home"),
                ] {
                    if owns_home && kind == CompensationDebtKind::HomeStorageRelease {
                        let debt = &committed.debts[0];
                        assert_eq!(debt.get_str("kind").unwrap(), kind.as_str());
                        assert_eq!(
                            debt.get_str("_id").unwrap(),
                            keys.compensation_debt_key(kind).as_str()
                        );
                        assert_eq!(
                            debt.get_i64("op_fence").unwrap(),
                            i64::try_from(receipt.op_fence).unwrap()
                        );
                        assert_eq!(
                            groups
                                .get_document(group)
                                .unwrap()
                                .get_str("disposition")
                                .unwrap(),
                            "debts"
                        );
                        continue;
                    }
                    let expected =
                        keys.compensation_effect_key(kind, "no_effect", parent.owner.as_str());
                    let saved = groups.get_document(group).unwrap();
                    assert_eq!(saved.get_str("disposition").unwrap(), "no_effect");
                    assert_eq!(saved.get_str("evidence_id").unwrap(), expected.as_str());
                    assert!(proofs.iter().any(|proof| {
                        let row = proof.as_document().unwrap();
                        row.get_str("kind").ok() == Some(kind.as_str())
                            && row.get_str("evidence_id").ok() == Some(expected.as_str())
                            && row.get_str("owner_id").ok() == Some(parent.owner.as_str())
                            && row.get_str("sandbox_id").ok() == Some(parent.id.as_str())
                            && row.get_str("op_id").ok() == Some(request.op_id)
                            && row.get_i64("origin_fence").ok()
                                == Some(i64::try_from(receipt.op_fence).unwrap())
                    }));
                }
            }
            assert_eq!(
                store.seal_retirement(&request).await.unwrap(),
                RetirementOutcome::Replayed(receipt)
            );
            assert_eq!(retirement_snapshot(&database, &parent).await, committed);
        }
        database.drop().await.unwrap();
    }

    async fn seed_removed_workspace_channel(
        database: &mongodb::Database,
        store: &crate::store::MongoSandboxStore,
        parent: &Sandbox,
    ) -> crate::store::outbox_debts::DebtRef {
        use crate::store::outbox_debts::{
            DebtRef, DebtResource, DebtWriter, InsertOutcome, Origin, PendingIntent, UnbindTarget,
        };
        use layer2_core::sandbox::{store::WorkspaceStore as _, WorkspaceStatus};

        let at = start_time(parent);
        let agent = lifecycle_queue_tests::ready_agent(parent, at);
        let mut workspace = lifecycle_recovery_tests::workspace_for(&agent, at);
        workspace.status = WorkspaceStatus::Removed;
        workspace.removed_at = Some(rfc3339_at(at));
        store.create_workspace(workspace.clone()).await.unwrap();
        let lease = ActiveOpLease::successor(
            None,
            "fixture-remove-workspace".into(),
            MajorOpKind::RemoveWorkspace,
            MEMBER.into(),
            NOW - 1,
        )
        .unwrap();
        let origin = Origin {
            resource: DebtResource::Workspace(workspace.id.clone()),
            sandbox_id: parent.id.clone(),
            owner_id: parent.owner.clone(),
            op_id: lease.op_id.clone(),
            op_fence: lease.op_fence,
            write_fence: lease.op_fence,
        };
        let mut session = database.client().start_session().await.unwrap();
        session.start_transaction().await.unwrap();
        let update = database
            .collection::<Document>("workspaces")
            .update_one(
                doc! { "_id": workspace.id.as_str() },
                doc! { "$set": { "op_lease": mongodb::bson::serialize_to_document(&lease).unwrap() } },
            )
            .session(&mut session)
            .await
            .unwrap();
        assert_eq!(update.matched_count, 1);
        let results = store
            .outbox_debts()
            .upsert_pending(
                &mut session,
                &origin,
                &[PendingIntent::ChannelUnbind(vec![UnbindTarget {
                    channel_id: "fixture-channel".into(),
                    connection_ref: "fixture-connection".into(),
                    binding_id: "fixture-binding".into(),
                    version: 1,
                }])],
                NOW,
            )
            .await
            .unwrap();
        assert_eq!(results, [InsertOutcome::Inserted]);
        session.commit_transaction().await.unwrap();
        let kind = CompensationDebtKind::ChannelUnbind;
        DebtRef {
            key: origin.debt_key(kind),
            kind,
            origin_fence: origin.op_fence,
        }
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn retired_and_erasure_require_settled_debts_and_physical_finality() {
        use crate::sandbox::native_retire::{RetireTarget, RetirementPublication};
        use layer2_core::sandbox::store::SandboxStoreError;
        let (database, store) = mongo().await;
        let fixture = Fixture::new().await;
        let parent = fixture.harness.create().await;
        store.create_sandbox(parent.clone()).await.unwrap();
        let request = RetireRequest {
            sandbox_id: &parent.id,
            owner: &parent.owner,
            op_id: "test-finality",
            member: MEMBER,
            now_ms: NOW,
        };
        let mut fresh_wakes = 0;
        let RetirementOutcome::Sealed(receipt) = store
            .seal_retirement_with_wake(&request, |id, outcome| {
                assert_eq!(id, &parent.id);
                assert!(matches!(outcome, RetirementOutcome::Sealed(_)));
                fresh_wakes += 1;
            })
            .await
            .unwrap()
        else {
            panic!("expected fresh retirement");
        };
        assert_eq!(fresh_wakes, 1);
        let target = RetireTarget {
            sandbox_id: &parent.id,
            owner: &parent.owner,
            op_id: &receipt.op_id,
            write_fence: receipt.op_fence,
        };
        assert!(!store.check_retirement_removal(&target, None).await.unwrap());
        let parents = database.collection::<Document>("sandboxes");
        let filter = doc! { "_id": parent.id.as_str() };
        let row = parents.find_one(filter.clone()).await.unwrap().unwrap();
        let slot_release = row
            .get_document("owner_slot_release_origin")
            .unwrap()
            .clone();
        let proofs = row
            .get_array("retirement_no_effect_proofs")
            .unwrap()
            .clone();
        let unrelated = proofs
            .iter()
            .filter(|proof| {
                proof.as_document().unwrap().get_str("kind").unwrap() != "home_storage_release"
            })
            .cloned()
            .collect::<Vec<_>>();
        parents
            .update_one(
                filter.clone(),
                doc! { "$set": {
                    "retirement_no_effect_proofs": unrelated
                }},
            )
            .await
            .unwrap();
        assert_eq!(
            store
                .publish_retirement(&target, NOW, Duration::from_secs(60))
                .await
                .unwrap(),
            RetirementPublication::Pending,
        );
        let row = parents.find_one(filter.clone()).await.unwrap().unwrap();
        assert_eq!(row.get_str("status").unwrap(), "retiring");
        assert!(!store.check_retirement_removal(&target, None).await.unwrap());
        assert!(row
            .get("purge_after")
            .is_none_or(|value| *value == mongodb::bson::Bson::Null));
        let mut mismatched = proofs.clone();
        let home_proof = mismatched
            .iter_mut()
            .find_map(|value| match value {
                mongodb::bson::Bson::Document(proof)
                    if proof.get_str("kind").unwrap() == "home_storage_release" =>
                {
                    Some(proof)
                }
                _ => None,
            })
            .unwrap();
        home_proof.insert("origin_fence", i64::try_from(receipt.op_fence).unwrap() + 1);
        parents
            .update_one(
                filter.clone(),
                doc! { "$set": { "retirement_no_effect_proofs": mismatched } },
            )
            .await
            .unwrap();
        assert_eq!(
            store
                .publish_retirement(&target, NOW, Duration::from_secs(60))
                .await
                .unwrap(),
            RetirementPublication::Pending,
        );
        let predecessor: ActiveOpLease =
            mongodb::bson::deserialize_from_document(row.get_document("op_lease").unwrap().clone())
                .unwrap();
        let successor = predecessor
            .take_over("replacement-manager".into(), NOW + 5_000)
            .unwrap();
        parents
            .update_one(
                filter.clone(),
                doc! { "$set": {
                    "retirement_no_effect_proofs": proofs,
                    "op_lease": mongodb::bson::serialize_to_document(&successor).unwrap(),
                }},
            )
            .await
            .unwrap();
        assert_eq!(
            store
                .publish_retirement(&target, NOW, Duration::from_secs(60))
                .await
                .unwrap(),
            RetirementPublication::StaleFence,
        );
        let target = RetireTarget {
            write_fence: successor.op_fence,
            ..target
        };
        assert_eq!(
            store.seal_retirement(&request).await.unwrap(),
            RetirementOutcome::Replayed(receipt.clone()),
        );
        let accepted = store
            .publish_retirement(&target, NOW, Duration::from_secs(60))
            .await
            .unwrap();
        assert!(matches!(accepted, RetirementPublication::Retired { .. }));
        let row = parents.find_one(filter.clone()).await.unwrap().unwrap();
        assert_eq!(row.get_str("status").unwrap(), "retired");
        assert_eq!(
            row.get_document("owner_slot_release_origin").unwrap(),
            &slot_release
        );
        assert!(store.check_retirement_removal(&target, None).await.unwrap());
        let deadline = row.get_str("purge_after").unwrap();
        parents
            .update_one(
                filter.clone(),
                doc! { "$set": { "retired_at": "1970-01-01T00:00:00Z" } },
            )
            .await
            .unwrap();
        for retention_now in [None, Some(deadline)] {
            assert!(matches!(
                store.check_retirement_removal(&target, retention_now).await,
                Err(SandboxStoreError::Corrupt(_))
            ));
        }
        parents
            .update_one(
                filter.clone(),
                doc! { "$set": { "retired_at": row.get_str("retired_at").unwrap() } },
            )
            .await
            .unwrap();
        assert!(store.check_retirement_removal(&target, None).await.unwrap());
        assert!(!store
            .check_retirement_removal(&target, Some("1970-01-01T00:00:00Z"))
            .await
            .unwrap());
        assert!(store
            .check_retirement_removal(&target, Some(deadline))
            .await
            .unwrap());
        for (instant, allowed) in [
            ("2027-01-15T09:00:59.999+01:00", false),
            ("2027-01-15T09:01:00+01:00", true),
            ("2027-01-15T07:01:00.001-01:00", true),
        ] {
            assert_eq!(
                store
                    .check_retirement_removal(&target, Some(instant))
                    .await
                    .unwrap(),
                allowed,
            );
        }
        assert!(store
            .check_retirement_removal(&target, Some("invalid"))
            .await
            .is_err());
        assert_eq!(
            store
                .seal_retirement_with_wake(
                    &RetireRequest {
                        now_ms: NOW + 50_000,
                        ..request
                    },
                    |_, _| panic!("terminal retirement replay must leave the outbox unwoken"),
                )
                .await
                .unwrap(),
            RetirementOutcome::Retired {
                receipt: receipt.clone(),
                purge_after: row.get_str("purge_after").unwrap().into(),
            }
        );
        assert_eq!(
            store
                .publish_retirement(&target, NOW + 50_000, Duration::from_secs(60))
                .await
                .unwrap(),
            accepted
        );
        assert_eq!(parents.find_one(filter).await.unwrap().unwrap(), row);
        database.drop().await.unwrap();
        super::super::retirement_retry_tests::exercise_distinct_home_finality().await;
    }
}
