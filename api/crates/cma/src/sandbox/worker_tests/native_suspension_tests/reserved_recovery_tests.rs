use super::nonexecuting_recovery_tests::fenced_stalled;
use super::*;
use layer2_core::sandbox::store::{PageRequest, SandboxStore};
use layer2_core::sandbox::{SandboxUnpublishedRecoveryRequest, SandboxUnpublishedRecoveryVerifier};

const TARGET: &str = "registry.example/runtime@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

mod k1_mongo {
    use super::*;

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn legacy_missing_reservation_requires_independent_provider_request_and_quiet_worker() {
        use mongodb::bson::{doc, Document};

        for provider in [2, 3] {
            let (f, snapshot, _, _) = fenced_stalled(Some(provider)).await;
            let current = snapshot.sandbox;
            let prior = current.in_flight_operation().unwrap();
            assert_eq!(prior.op_kind, MajorOpKind::ReviveSandbox);
            assert_eq!(prior.phase, OpExecPhase::Executing);
            let mut historical = current.clone();
            historical.hydrate_operation_lease(None);
            historical.lifecycle.runtime_provision = None;
            historical.lifecycle.failed_provision = None;
            historical.lifecycle.home_recovery = None;
            historical.lifecycle.paused_notice = None;
            historical.lifecycle.next_authority = historical.lifecycle.next_authority.max(2);
            let stamp = layer2_core::now_rfc3339();
            historical.work.settle(stamp.clone());
            historical
                .transition(
                    SandboxStatus::Failed,
                    stamp,
                    Some(layer2_core::sandbox::TypedFailure {
                        class: "provisioning_failed".into(),
                        detail: "legacy startup failed".into(),
                    }),
                )
                .unwrap();
            historical.validate().unwrap();
            assert!(historical.legacy_unpublished_allocation());
            let database = f.database();
            let rows = database.collection::<Document>("sandboxes");
            let id = doc! {"_id": historical.id.as_str()};
            let written = rows.update_one(
                doc! {"_id": current.id.as_str(), "revision": i64::try_from(current.revision).unwrap()},
                doc! {
                    "$set": {
                        "record": mongodb::bson::serialize_to_bson(&historical).unwrap(),
                        "status": "failed", "revision": i64::try_from(historical.revision).unwrap(),
                        "updated_at": &historical.updated_at, "work_ready_at": &historical.work.ready_at,
                        "work_lease_expires_at": mongodb::bson::Bson::Null, "work_pending": false,
                    },
                    "$unset": {"op_lease": ""},
                },
            ).await.unwrap();
            assert_eq!(written.modified_count, 1);
            let verifier = crate::sandbox::unpublished_recovery::UnpublishedRuntimeRecovery::new(
                f.adapter(TARGET),
                "test".into(),
            );
            let fresh = f
                .store
                .unpublished_runtime_recovery_snapshot(&historical.id)
                .await
                .unwrap();
            assert_eq!(fresh.sandbox, historical);
            assert!(verifier.verify(&fresh).await.is_err());
            assert!(f
                .provider
                .backend
                .inspected_generations
                .lock()
                .unwrap()
                .is_empty());
            let aged_at = rfc3339_at(SystemTime::now() - Duration::from_secs(61));
            let aged = rows
                .update_one(
                    id,
                    doc! {"$set": {"record.updated_at": &aged_at, "updated_at": &aged_at}},
                )
                .await
                .unwrap();
            assert_eq!(aged.modified_count, 1);
            let quiet = f
                .store
                .unpublished_runtime_recovery_snapshot(&historical.id)
                .await
                .unwrap();
            assert_eq!(quiet.sandbox.updated_at, aged_at);
            let result = verifier.verify(&quiet).await;
            if provider == 2 {
                let proof = result.unwrap();
                assert_eq!(proof.observed_provision_generation, Some(2));
                assert!(proof.reserved_provision.is_none());
                proof.validate_for(&quiet).unwrap();
            } else {
                assert!(result.is_err());
            }
            assert_eq!(
                *f.provider.backend.inspected_generations.lock().unwrap(),
                vec![1, 2]
            );
            let calls = f.provider.backend.calls.snapshot();
            for action in [
                "suspend",
                "resume",
                "upgrade",
                "upgrade-retained",
                "delete-retained",
            ] {
                assert!(!calls.iter().any(|call| call == action));
            }
            assert_eq!(
                calls
                    .iter()
                    .filter(|call| call.as_str() == "create")
                    .count(),
                1
            );
            assert_eq!(
                f.store.get_sandbox(&historical.id).await.unwrap(),
                Some(quiet.sandbox)
            );
            f.finish().await;
        }
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn reserved_provider_generation_recovers_same_home_after_lost_suspend_and_upgrade_replies(
    ) {
        let (f, snapshot, workspace, now) = fenced_stalled(Some(2)).await;
        let original = snapshot.sandbox.clone();
        let source = original.lifecycle.suspended_runtime.clone().unwrap();
        let reservation = original.lifecycle.runtime_provision.clone().unwrap();
        let before = f.provider.backend.snapshot().await;
        let provider_before = f.provider.backend.request().await;
        assert_eq!(source.provision_generation, Some(1));
        assert_eq!(reservation.generation, 2);
        assert_eq!(
            reservation.operation_id,
            original.in_flight_operation().unwrap().op_id
        );
        let verifier = crate::sandbox::unpublished_recovery::UnpublishedRuntimeRecovery::new(
            f.adapter(TARGET),
            "test".into(),
        );
        let proof = verifier.verify(&snapshot).await.unwrap();
        assert_eq!(proof.runtime_generation, 1);
        assert_eq!(proof.reserved_provision.as_ref(), Some(&reservation));
        assert!(proof.boot_id.is_none());
        assert!(proof.runtime_process_absent);
        assert!(proof.conversations.is_empty());
        assert_eq!(
            *f.provider.backend.inspected_generations.lock().unwrap(),
            vec![1, 2]
        );
        let admitted = f
            .store
            .admit_unpublished_runtime_recovery(SandboxUnpublishedRecoveryRequest {
                snapshot,
                proof: proof.clone(),
                target_runtime_version: TARGET.into(),
                released_runtime: None,
                automatic: false,
                requested_at: rfc3339_at(now),
            })
            .await
            .unwrap();
        assert_eq!(admitted.lifecycle.suspended_runtime.as_ref(), Some(&source));
        assert_eq!(admitted.lifecycle.home, original.lifecycle.home);
        assert_eq!(admitted.lifecycle.runtime_generation_high_water, 2);
        assert!(admitted.lifecycle.runtime_provision.is_none());
        assert_eq!(
            admitted.retained_home_recovery().unwrap().source_generation,
            1
        );
        assert_eq!(
            crate::sandbox::runtime_attachment::retained_runtime_request(
                &admitted, &source, "test"
            )
            .unwrap()
            .generation,
            1
        );
        assert_eq!(
            crate::sandbox::runtime_attachment::recovery_runtime_request(
                &admitted, &source, "test"
            )
            .unwrap()
            .generation,
            2
        );

        // Commit only guarded quiescence. The next worker will dispatch
        // the numbered Suspend from this durable boundary.
        let before_quiescence = f.stored(&admitted.id).await;
        assert_eq!(before_quiescence, admitted);
        let claim = f.context(&admitted.id).await;
        assert_eq!(
            claim.lease.op_id,
            admitted.in_flight_operation().unwrap().op_id
        );
        f.worker(TARGET)
            .quiesce_unpublished_runtime(&f.store, &claim, before_quiescence, SystemTime::now())
            .await
            .unwrap();
        let quiesced = f.stored(&admitted.id).await;
        let state = quiesced.lifecycle.unpublished_recovery.as_ref().unwrap();
        assert_eq!(state.proof.as_ref(), &proof);
        let receipt = state.quiescence.as_ref().unwrap();
        assert_eq!(receipt.runtime_generation, 1);
        assert_eq!(receipt.runtime_id, source.runtime_id);
        assert_eq!(receipt.provider_plan_sha256, proof.provider_plan_sha256);
        assert!(!f
            .provider
            .backend
            .calls
            .snapshot()
            .contains(&"suspend".into()));

        f.provider
            .backend
            .lose_suspend
            .store(true, Ordering::SeqCst);
        f.provider.backend.lose_resume.store(true, Ordering::SeqCst);
        f.step(&admitted.id, SystemTime::now(), TARGET).await;
        let lost_suspend = f.stored(&admitted.id).await;
        assert!(!f.provider.backend.lose_suspend.load(Ordering::SeqCst));
        assert!(lost_suspend.runtime.is_none());
        assert_eq!(
            lost_suspend.lifecycle.suspended_runtime.as_ref(),
            Some(&source)
        );
        assert_eq!(lost_suspend.lifecycle.home, original.lifecycle.home);
        assert!(lost_suspend.lifecycle.runtime_provision.is_none());
        assert_eq!(
            lost_suspend.lifecycle.unpublished_recovery,
            quiesced.lifecycle.unpublished_recovery
        );
        assert!(!f
            .provider
            .backend
            .calls
            .snapshot()
            .iter()
            .any(|call| matches!(call.as_str(), "upgrade" | "upgrade-retained")));

        // Wait for the provider to apply the upgrade and lose its reply.
        for _ in 0..20 {
            if !f.provider.backend.lose_resume.load(Ordering::SeqCst) {
                break;
            }
            f.step(&admitted.id, SystemTime::now(), TARGET).await;
        }
        assert!(!f.provider.backend.lose_resume.load(Ordering::SeqCst));
        let lost_upgrade = f.stored(&admitted.id).await;
        assert_eq!(lost_upgrade.status, SandboxStatus::Rotating);
        assert!(lost_upgrade.runtime.is_none());
        assert_eq!(lost_upgrade.lifecycle.home, original.lifecycle.home);
        assert_eq!(
            lost_upgrade.retained_runtime_binding(),
            Some(source.as_ref())
        );
        assert_eq!(
            lost_upgrade.lifecycle.unpublished_recovery,
            quiesced.lifecycle.unpublished_recovery
        );
        assert_eq!(
            f.provider.backend.request().await.metadata["cma/runtime-generation"],
            "3"
        );

        let mut restored = f.stored(&admitted.id).await;
        for _ in 0..20 {
            if restored.status == SandboxStatus::Active {
                break;
            }
            f.step(&admitted.id, SystemTime::now(), TARGET).await;
            restored = f.stored(&admitted.id).await;
        }
        assert_eq!(restored.status, SandboxStatus::Active);
        let runtime = restored.runtime.as_ref().unwrap();
        assert_eq!(runtime.runtime_id, source.runtime_id);
        assert_eq!(runtime.provision_generation, Some(3));
        assert_eq!(runtime.runtime_version, TARGET);
        assert_eq!(restored.lifecycle.runtime_generation_high_water, 3);
        assert_eq!(restored.lifecycle.home, original.lifecycle.home);
        assert!(restored.lifecycle.suspended_runtime.is_none());
        assert!(restored.lifecycle.runtime_provision.is_none());
        assert!(!f.provider.backend.lose_resume.load(Ordering::SeqCst));
        assert_eq!(
            f.store.get_workspace(&workspace.id).await.unwrap().unwrap(),
            workspace
        );
        assert!(f
            .store
            .list_agents(&restored.owner, &PageRequest::default())
            .await
            .unwrap()
            .items
            .is_empty());
        let after = f.provider.backend.snapshot().await;
        assert_eq!(after.workspaces, before.workspaces);
        assert_eq!(after.worktrees, before.worktrees);
        assert_eq!(after.homes, before.homes);
        assert!(after.agents.is_empty());
        let provider_after = f.provider.backend.request().await;
        assert_eq!(provider_after.volumes, provider_before.volumes);
        assert_eq!(provider_after.metadata["cma/runtime-generation"], "3");
        let calls = f.provider.backend.calls.snapshot();
        let suspend = calls.iter().position(|call| call == "suspend").unwrap();
        assert_eq!(calls[suspend - 1], "inspect-nonexecuting");
        let verified = calls
            .iter()
            .position(|call| call == "verify-suspended")
            .unwrap();
        let upgraded = calls
            .iter()
            .position(|call| call == "upgrade-retained")
            .unwrap_or_else(|| {
                panic!("numbered retained upgrade missing from provider calls: {calls:?}")
            });
        assert!(
            suspend < verified && verified < upgraded,
            "provider calls were {calls:?}"
        );
        assert!(!calls.iter().any(|call| call == "upgrade"));
        assert!(
            calls[upgraded + 1..]
                .iter()
                .any(|call| call == "resume-replay"),
            "retained upgrade replay missing from provider calls: {calls:?}"
        );
        assert_eq!(calls.iter().filter(|call| *call == "suspend").count(), 1);
        assert_eq!(calls.iter().filter(|call| *call == "resume").count(), 1);
        assert_eq!(calls.iter().filter(|call| *call == "create").count(), 1);
        assert!(!calls.contains(&"delete-retained".into()));
        assert!(
            f.provider.backend.inspected_generations.lock().unwrap()[1..]
                .iter()
                .all(|generation| *generation == 2)
        );
        f.finish().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn unreserved_provider_generation_cannot_be_admitted_or_suspend_the_retained_home() {
        let (f, snapshot, workspace, _) = fenced_stalled(Some(3)).await;
        let before = snapshot.sandbox.clone();
        let provider = f.provider.backend.request().await;
        let verifier = crate::sandbox::unpublished_recovery::UnpublishedRuntimeRecovery::new(
            f.adapter(TARGET),
            "test".into(),
        );
        assert!(verifier.verify(&snapshot).await.is_err());
        assert_eq!(
            *f.provider.backend.inspected_generations.lock().unwrap(),
            vec![1, 2]
        );
        assert_eq!(f.store.get_sandbox(&before.id).await.unwrap(), Some(before));
        assert_eq!(f.provider.backend.request().await, provider);
        assert_eq!(
            f.store.get_workspace(&workspace.id).await.unwrap().unwrap(),
            workspace
        );
        let calls = f.provider.backend.calls.snapshot();
        for action in [
            "suspend",
            "resume",
            "upgrade",
            "upgrade-retained",
            "delete-retained",
        ] {
            assert!(!calls.iter().any(|call| call == action));
        }
        assert_eq!(calls.iter().filter(|call| *call == "create").count(), 1);
        f.finish().await;
    }
}
