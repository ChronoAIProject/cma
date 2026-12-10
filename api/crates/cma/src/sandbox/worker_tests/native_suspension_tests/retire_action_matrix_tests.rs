use super::retirement_tests::{retirement_fixture_lease, seed_retained_retirement_predecessor};
use super::*;
use layer2_core::sandbox::store::SandboxStore;
use layer2_core::sandbox::{SandboxLifecycleAction, SandboxLifecycleResult};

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
        for kind in [
            None,
            Some(MajorOpKind::PauseSandbox),
            Some(MajorOpKind::ReviveSandbox),
            Some(MajorOpKind::UpdateSandboxImage),
        ] {
            let fixture = Fixture::new().await;
            let created = fixture.harness.create().await;
            let now = start_time(&created);
            let at = rfc3339_at(now);
            let mut candidate = created.clone();
            let now_ms = i64::try_from(
                now.duration_since(SystemTime::UNIX_EPOCH)
                    .unwrap()
                    .as_millis(),
            )
            .unwrap();
            let predecessor_status = match kind {
                Some(MajorOpKind::PauseSandbox) => Pausing,
                Some(MajorOpKind::ReviveSandbox) => Reviving,
                Some(MajorOpKind::UpdateSandboxImage) => Rotating,
                None => Paused,
                _ => unreachable!(),
            };
            seed_retained_retirement_predecessor(
                &mut candidate,
                predecessor_status,
                "fixture-predecessor",
                now_ms,
            );
            if kind.is_none() {
                candidate.hydrate_operation_lease(None);
            }
            candidate.status = status;
            candidate.failure = (status == Failed).then(|| layer2_core::sandbox::TypedFailure {
                class: "restore_failed".into(),
                detail: "Reopen rejected".into(),
            });
            if status == Retired {
                candidate.retired_at = Some(at.clone());
            }
            let valid = candidate.validate().is_ok();
            let result = SandboxLifecycleResult::observe(&candidate, Some(&at), now, true);
            let visible = result.is_some();
            let advertised =
                result.is_some_and(|value| value.actions.contains(&SandboxLifecycleAction::Retire));
            let mut proposed = candidate.clone();
            let retirement = retirement_fixture_lease(
                &candidate,
                MajorOpKind::RetireSandbox,
                "fixture-retirer",
                now_ms,
            );
            let admitted = valid
                && proposed.begin_retirement(at, retirement.clone()).is_ok()
                && proposed.validate().is_ok();
            assert_eq!(advertised, visible && admitted, "{status:?}/{kind:?}");
            if !advertised {
                continue;
            }
            candidate.revision = created.revision + 1;
            fixture
                .harness
                .store
                .save_sandbox(created.revision, candidate.clone())
                .await
                .unwrap();
            let owner = caller("owner", [Capability::DeleteOwnSandbox]);
            let deleting = fixture
                .harness
                .service
                .delete(&owner, &candidate.id)
                .await
                .unwrap();
            assert_eq!(deleting.status, Retiring, "{status:?}/{kind:?}");
            let lease = deleting.in_flight_operation().unwrap();
            assert_eq!(lease.op_kind, MajorOpKind::RetireSandbox);
            assert_eq!(lease.op_fence, retirement.op_fence);
            assert!(candidate
                .operation_lease()
                .is_none_or(|previous| previous.op_id != lease.op_id));
            assert!(deleting.work.lease.is_none());
            assert_eq!(deleting.lifecycle.home, candidate.lifecycle.home);
            assert_eq!(
                fixture
                    .harness
                    .service
                    .delete(&owner, &candidate.id)
                    .await
                    .unwrap(),
                deleting
            );
        }
    }
}

mod b5b_mongo_contracts {
    use super::super::retirement_case6::{
        exercise_advertised_retirement, exercise_agent_only_process_finality,
        exercise_process_loss, exercise_two_managers_at_disk_ceiling, open_manager,
        seed_accepted_mint,
    };
    use super::*;
    use crate::sandbox::native_retire::{RetireRequest, RetirementOutcome};
    use crate::sandbox::worker_tests::base_retirement::retirement_snapshot;
    use crate::store::outbox_debts::DebtPayload;
    use crate::store::MongoSandboxStore;
    use layer2_core::sandbox::store::{SandboxStore, WorkspaceStore};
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
        seed_accepted_mint(
            &database,
            &original,
            "mint_00000000-0000-4000-8000-000000000037",
        )
        .await;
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
        Box::pin(exercise_two_managers_at_disk_ceiling()).await;
    }
}
