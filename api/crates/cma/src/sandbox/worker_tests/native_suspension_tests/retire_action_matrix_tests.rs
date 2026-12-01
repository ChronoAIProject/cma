use super::*;
use layer2_core::sandbox::{
    SandboxLifecycleAction, SandboxLifecycleResult, SandboxRotationIdentity,
};
use layer3_adapter::agent_sandbox::NativePoolControl;

#[tokio::test]
async fn advertised_retire_matches_owner_delete_for_every_status_and_operation_kind() {
    use SandboxStatus::*;
    let statuses = [
        Provisioning,
        Active,
        Pausing,
        Paused,
        Reviving,
        Rotating,
        Failed,
        Retiring,
        Retired,
    ];
    for status in statuses {
        for kind in ["none", "pause", "revive", "image_rotation"] {
            let mut f = Fixture::native().await;
            let created = f.harness.create().await;
            let mut now = start_time(&created);
            let active = f
                .drive(&created.id, &mut now, Active, &runtime_image())
                .await;
            f.harness.adapter = f.adapter(&runtime_image());
            crate::sandbox::runtime_attachment::adopt_bound_runtime(
                f.harness.adapter.as_ref(),
                &active,
                "test",
            )
            .await
            .unwrap();
            let mut candidate = active.clone();
            match kind {
                "pause" => candidate.begin_pause(rfc3339_at(now), None).unwrap(),
                "revive" => {
                    candidate = f.pause(&active, &mut now).await;
                    candidate
                        .begin_revive(SandboxReviveCause::ExplicitRequest, rfc3339_at(now))
                        .unwrap();
                }
                "image_rotation" => {
                    let identity = SandboxRotationIdentity::capture(&candidate, &[]).unwrap();
                    candidate
                        .begin_image_rotation("image-v2".into(), identity, rfc3339_at(now))
                        .unwrap();
                }
                _ => {}
            }
            candidate.status = status;
            candidate.failure = (status == Failed).then(|| layer2_core::sandbox::TypedFailure {
                class: "restore_failed".into(),
                detail: "Reopen rejected".into(),
            });
            if status == Paused {
                candidate.runtime = None;
            }
            if status == Retired {
                candidate.retired_at = Some(rfc3339_at(now));
            }
            let valid = candidate.validate().is_ok();
            let result =
                SandboxLifecycleResult::observe(&candidate, Some(&rfc3339_at(now)), now, true);
            let has_result = result.is_some();
            let advertised =
                result.is_some_and(|value| value.actions.contains(&SandboxLifecycleAction::Retire));
            let mut proposed = candidate.clone();
            let admitted = valid
                && proposed.begin_retirement(rfc3339_at(now)).is_ok()
                && proposed.validate().is_ok();
            assert_eq!(advertised, has_result && admitted, "{status:?}/{kind}");
            if !admitted {
                assert!(!advertised, "{status:?}/{kind}");
                continue;
            }
            if !advertised {
                continue;
            } // No lifecycle result on a settled state.
            let current = f.harness.stored(&active.id).await;
            candidate.revision = current.revision + 1;
            f.harness
                .store
                .save_sandbox(current.revision, candidate.clone())
                .await
                .unwrap();
            let owner = caller("owner", [Capability::DeleteOwnSandbox]);
            let deleting = f
                .harness
                .service
                .delete(&owner, &candidate.id)
                .await
                .unwrap();
            assert_eq!(deleting.status, Retiring, "{status:?}/{kind}");
            assert!(deleting.lifecycle.operation.is_none());
            assert!(deleting.work.lease.is_none());
            let retired = f
                .drive(&candidate.id, &mut now, Retired, &runtime_image())
                .await;
            assert!(retired.work.lease.is_none());
            assert!(retired.runtime.is_none());
            assert!(retired.lifecycle.home.as_ref().unwrap().released);
            assert!(f
                .adapter(&runtime_image())
                .runtime_inventory()
                .await
                .unwrap()
                .is_empty());
            assert!(f
                .backend
                .pools
                .as_ref()
                .unwrap()
                .inventory_claims()
                .await
                .unwrap()
                .is_empty());
            assert_eq!(
                f.harness
                    .service
                    .delete(&owner, &candidate.id)
                    .await
                    .unwrap(),
                retired
            );
        }
    }
}

mod b5b_mongo_contracts {
    use super::super::retirement_case6::{
        exercise_advertised_retirement, exercise_agent_only_process_finality,
        exercise_process_loss, open_manager, seed_accepted_mint,
    };
    use super::*;
    use crate::sandbox::native_retire::{
        RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
    };
    use crate::sandbox::worker_tests::base_retirement::retirement_snapshot;
    use crate::store::outbox_debts::DebtPayload;
    use crate::store::{MongoRegistrationCapacityStore, MongoSandboxStore};
    use layer2_core::sandbox::store::{
        SandboxAdmission, SandboxAdmissionName, SandboxAdmissionResult, SandboxAdmissionStore,
        SandboxStore, WorkspaceStore,
    };
    use layer2_core::{sandbox_shard_id, CompensationDebtKind, DeterministicKeyTree};
    use mongodb::bson::{doc, DateTime, Document};

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn b5b_process_loss_after_seal_replays_three_debts_and_no_receiver_close() {
        let test = concat!(
            module_path!(),
            "::b5b_process_loss_after_seal_replays_three_debts_and_no_receiver_close"
        );
        Box::pin(exercise_process_loss(test)).await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn advertised_retire_matches_owner_delete_for_every_status_and_operation_kind() {
        Box::pin(exercise_advertised_retirement()).await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn b5b_agent_only_stop_still_validates_exact_process_finality() {
        Box::pin(exercise_agent_only_process_finality()).await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn b5b_old_creator_receipt_cannot_publish_after_retire() {
        use crate::sandbox::worker::fenced_timeout::{
            Confirmed, OperationContext, OperationResource, QuiescenceTarget,
        };
        use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};

        let (database, seed) = MongoSandboxStore::open_routed_retirement_fixture().await;
        let relay = "http://127.0.0.1:1";
        let (creator, first) = open_manager(&database, "fixture-creator", relay.into()).await;
        let (retirer, second) = open_manager(&database, "fixture-deleter", relay.into()).await;
        let mut original = Fixture::new().await.harness.create().await;
        original.lifecycle.home = Some(super::super::retirement_retry_tests::confirmed_home(
            &original.id,
            "fixture-create-home",
        ));
        original.lifecycle.runtime_generation_high_water = 1;
        seed.create_sandbox(original.clone()).await.unwrap();
        let now = SystemTime::now();
        let agent = lifecycle_queue_tests::ready_agent(&original, now);
        let workspace = lifecycle_recovery_tests::workspace_for(&agent, now);
        seed.create_workspace(workspace.clone()).await.unwrap();
        let now_ms = DateTime::now().timestamp_millis();
        let lease = ActiveOpLease::successor(
            None,
            format!("create:{}", original.id),
            MajorOpKind::ProvisionSandbox,
            "fixture-creator".into(),
            now_ms,
        )
        .unwrap();
        let context = OperationContext {
            sandbox_id: original.id.clone(),
            resource: OperationResource::Sandbox,
            lease,
            owner_epoch: 1,
            runtime_generation: 1,
            attempt: 0,
            quiescence_target: QuiescenceTarget::Allocation {
                allocation_id: "fixture-original-allocation".into(),
                claim: None,
                controller: None,
            },
        };
        let route = seed
            .seed_b5_owned_route(&database, &original, "stale-create", "d")
            .await
            .1;
        seed_accepted_mint(&database, &original, "fixture-original-create-mint").await;
        let rows = database.collection::<Document>("sandboxes");
        let filter = doc! { "_id": original.id.as_str() };
        assert_eq!(rows.update_one(filter.clone(), doc! { "$set": {
            "op_lease": mongodb::bson::serialize_to_document(&context.lease).unwrap(),
            "owner_epoch": 1_i64, "runtime_generation": 1_i64,
            "op_quiescence_target": mongodb::bson::serialize_to_document(&context.quiescence_target).unwrap(),
            "op_attempt": 0_i64,
            "shard_id": i32::from(layer2_core::sandbox_shard_id(original.id.as_str())),
        }}).await.unwrap().matched_count, 1);
        let phases = creator.sandbox_phases("provisioning");
        let workspace_id = layer2_core::WorkspaceId::generate();
        let receipt_key = context.keys().supervisor_operation_key("bootstrap");
        let write = phases.prepare_phase_c(&context, doc! { "$set": {
            "status": "active", "runtime_generation": 1_i64,
            "runtime_version": runtime_image(),
            "record.runtime": {
                "runtime_id": "fixture-delayed-runtime", "runtime_version": runtime_image(),
                "provision_generation": 1_i64, "bound_at": &original.created_at,
            },
        } }, doc! { "workspace_id": workspace_id.as_str(), "bootstrap_key": receipt_key.as_str() }).unwrap();
        let mut session = database.client().start_session().await.unwrap();
        session.start_transaction().await.unwrap();
        assert_eq!(
            phases
                .publish_terminal_in_session(&write, &mut session)
                .await
                .unwrap(),
            Confirmed::Applied(())
        );
        session.abort_transaction().await.unwrap();
        let before = retirement_snapshot(&database, &original).await;
        assert_eq!(before.parent.get_str("status").unwrap(), "provisioning");
        assert!(before.debts.is_empty());
        let request = RetireRequest {
            sandbox_id: &original.id,
            owner: &original.owner,
            op_id: "fixture-retire-before-create-reply",
            member: "fixture-deleter",
            now_ms,
        };
        let RetirementOutcome::Sealed(receipt) = retirer.seal_retirement(&request).await.unwrap()
        else {
            panic!("retirement must preempt the held create receipt");
        };
        assert_eq!(receipt.op_fence, context.lease.op_fence + 1);
        let committed = retirement_snapshot(&database, &original).await;
        assert_eq!(committed.parent.get_str("status").unwrap(), "retiring");
        assert_eq!(
            committed.parent.get("runtime_version"),
            before.parent.get("runtime_version")
        );
        assert_eq!(committed.hierarchy["workspaces"].len(), 1);
        let removed = retirer.get_workspace(&workspace.id).await.unwrap().unwrap();
        assert_eq!(
            removed.status,
            layer2_core::sandbox::WorkspaceStatus::Removed
        );
        assert_eq!(removed.revision, workspace.revision + 1);
        assert_eq!(committed.debts.len(), 3);
        let writer = retirer.outbox_debts();
        let debts = writer
            .due_in(&[sandbox_shard_id(original.id.as_str())], now_ms, 4)
            .await
            .unwrap();
        assert_eq!(debts.len(), 3);
        let keys =
            DeterministicKeyTree::new(original.id.as_str(), &receipt.op_id, receipt.op_fence);
        for kind in [
            CompensationDebtKind::CredentialRevoke,
            CompensationDebtKind::ChannelUnbind,
            CompensationDebtKind::HomeStorageRelease,
        ] {
            let debt = debts.iter().find(|debt| debt.kind == kind).unwrap();
            assert_eq!(debt.debt_key, keys.compensation_debt_key(kind));
            assert_eq!(debt.origin_fence, Some(receipt.op_fence));
            if let DebtPayload::Channels(targets) = &debt.payload {
                assert_eq!(kind, CompensationDebtKind::ChannelUnbind);
                assert_eq!(targets, std::slice::from_ref(&route));
            }
        }
        session.start_transaction().await.unwrap();
        assert_eq!(
            phases
                .publish_terminal_in_session(&write, &mut session)
                .await
                .unwrap(),
            Confirmed::StaleFence
        );
        session.commit_transaction().await.unwrap();
        assert!(retirer
            .get_workspace(&workspace_id)
            .await
            .unwrap()
            .is_none());
        assert_eq!(retirement_snapshot(&database, &original).await, committed);
        assert_eq!(
            retirer.seal_retirement(&request).await.unwrap(),
            RetirementOutcome::Replayed(receipt)
        );
        assert_eq!(retirement_snapshot(&database, &original).await, committed);
        first.drain().await.unwrap();
        second.drain().await.unwrap();
        database.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn two_managers_delete_then_create_at_disk_ceiling() {
        use crate::sandbox::worker_tests::retirement_checkpoint_tests::settle_single_retirement_home;

        let (database, seed) = MongoSandboxStore::open_routed_retirement_fixture().await;
        MongoRegistrationCapacityStore::open(database.client(), database.name(), true)
            .await
            .unwrap();
        let relay = "http://127.0.0.1:1";
        let (left, first) = open_manager(&database, "fixture-first-manager", relay.into()).await;
        let (right, second) = open_manager(&database, "fixture-second-manager", relay.into()).await;
        let left = left.as_ref().clone().with_global_sandbox_limit(1);
        let right = right.as_ref().clone().with_global_sandbox_limit(1);
        let member = seed
            .seed_native_retirement_fixture("sbx_b5b_at_capacity")
            .await;
        let parent = seed.get_sandbox(&member.sandbox_id).await.unwrap().unwrap();
        let fixture = Fixture::new().await;
        let build_admission = async |name: &str| {
            let mut sandbox = fixture.harness.create().await;
            sandbox.owner.clone_from(&parent.owner);
            sandbox.name = name.into();
            let at = sandbox.created_at.clone();
            SandboxAdmission::new(sandbox, SandboxAdmissionName::Allocate(name.into()), 1, at)
                .unwrap()
        };
        let first_admission = build_admission("first replacement").await;
        let second_admission = build_admission("second replacement").await;
        let now_ms = DateTime::now().timestamp_millis();
        let request = RetireRequest {
            sandbox_id: &parent.id,
            owner: &parent.owner,
            op_id: "fixture-retire-at-capacity",
            member: "fixture-first-manager",
            now_ms,
        };
        let (retired, a, b) = tokio::join!(
            left.seal_retirement(&request),
            left.admit_sandbox(first_admission.clone()),
            right.admit_sandbox(second_admission.clone())
        );
        let RetirementOutcome::Sealed(receipt) = retired.unwrap() else {
            panic!("the capped owner must be able to retire");
        };
        for result in [a, b] {
            assert!(
                matches!(
                    result,
                    Err(SandboxStoreError::GlobalCapacityReached
                        | SandboxStoreError::LimitReached { .. })
                ),
                "admission while the only home is held: {result:?}"
            );
        }
        let sealed = retirement_snapshot(&database, &parent).await;
        assert!(sealed.parent.get_bool("owner_slot_released").unwrap());
        assert_eq!(sealed.quota.as_ref().unwrap().get_i64("fence").unwrap(), 1);
        assert_eq!(
            left.owner_capacity(&parent.owner)
                .await
                .unwrap()
                .retiring_released,
            1
        );
        assert_eq!(
            right
                .admit_sandbox(second_admission.clone())
                .await
                .unwrap_err(),
            SandboxStoreError::GlobalCapacityReached
        );
        let target = RetireTarget {
            sandbox_id: &parent.id,
            owner: &parent.owner,
            op_id: &receipt.op_id,
            write_fence: receipt.op_fence,
        };
        assert_eq!(
            left.publish_retirement(&target, now_ms, Duration::from_secs(60))
                .await
                .unwrap(),
            RetirementPublication::Pending
        );
        settle_single_retirement_home(&right, &parent.id, DateTime::now().timestamp_millis()).await;
        assert!(matches!(
            right
                .publish_retirement(
                    &target,
                    DateTime::now().timestamp_millis(),
                    Duration::from_secs(60)
                )
                .await
                .unwrap(),
            RetirementPublication::Retired { .. }
        ));
        let (a, b) = tokio::join!(
            left.admit_sandbox(first_admission.clone()),
            right.admit_sandbox(second_admission.clone())
        );
        let mut accepted = None;
        for (request, result) in [(first_admission, a), (second_admission, b)] {
            match result {
                Ok(SandboxAdmissionResult::Created(sandbox)) => {
                    assert!(accepted.replace((request, sandbox)).is_none())
                }
                Err(
                    SandboxStoreError::GlobalCapacityReached
                    | SandboxStoreError::LimitReached { .. },
                ) => {}
                other => panic!("unexpected replacement admission {other:?}"),
            }
        }
        let (accepted, sandbox) = accepted.expect("physical finality opens one replacement slot");
        assert_eq!(
            right.admit_sandbox(accepted).await.unwrap(),
            SandboxAdmissionResult::Existing(sandbox)
        );
        let rows = database.collection::<Document>("sandboxes");
        assert_eq!(rows.count_documents(doc! {}).await.unwrap(), 2);
        assert_eq!(
            rows.count_documents(doc! { "retired_at": mongodb::bson::Bson::Null })
                .await
                .unwrap(),
            1
        );
        let final_state = retirement_snapshot(&database, &parent).await;
        let [original] = sealed.debts.as_slice() else {
            panic!("fixture must retain its original home");
        };
        let [paid] = final_state.debts.as_slice() else {
            panic!("the replacement must not duplicate the original obligation");
        };
        for field in ["_id", "op_id", "op_fence", "payload"] {
            assert_eq!(paid.get(field), original.get(field));
        }
        assert_eq!(paid.get_str("status").unwrap(), "settled");
        first.drain().await.unwrap();
        second.drain().await.unwrap();
        database.drop().await.unwrap();
    }
}
