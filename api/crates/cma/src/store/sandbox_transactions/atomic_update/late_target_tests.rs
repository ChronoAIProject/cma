use super::mongo_fixture::allocation_finality;
use super::{ImageUpdateBatchDispatch, ImageUpdatePublication, ImageUpdateTargetFinality};
use crate::sandbox::worker::fenced_timeout::{Confirmed, RollbackCause, TimeoutPersistence};
use crate::store::sandbox_maintenance::mongo_integration_tests::database;
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::lifecycle::OpExecPhase;
use layer2_core::sandbox::store::SandboxStore;
use layer2_core::sandbox::SandboxStatus;
use layer3_adapter::wire::v4::RuntimeIdentity;
use mongodb::bson::{doc, Document};

impl MongoSandboxStore {
    pub(crate) async fn exercise_image_update_late_target_callback() {
        let (client, name, store) = database().await;
        let image = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
        let (sandbox, ctx) = store.seed_active_image_update_fixture(&image).await;
        let original = sandbox.runtime.as_ref().unwrap().clone();
        let (_, target) = store.read_image_update_target(&ctx).await.unwrap().unwrap();
        assert!(store
            .read_settled_image_update(&sandbox)
            .await
            .unwrap()
            .is_none());
        assert!(store
            .matches_open_image_update(&sandbox, &image)
            .await
            .unwrap());
        assert!(!store
            .matches_open_image_update(&sandbox, &original.runtime_version)
            .await
            .unwrap());
        let home_identity = sandbox
            .lifecycle
            .home
            .as_ref()
            .unwrap()
            .attachment()
            .unwrap()
            .identity()
            .unwrap();
        let dispatch = ImageUpdateBatchDispatch {
            runtime_id: original.runtime_id.clone(),
            receiver: RuntimeIdentity {
                sandbox_id: sandbox.id.to_string(),
                generation: target.generation,
                home_identity,
                boot_id: "b".repeat(32),
            },
            payload_sha256: "c".repeat(64),
            tombstones: Vec::new(),
        };
        assert_eq!(
            store
                .confirm_image_update_batch_dispatch(&ctx, &dispatch)
                .await
                .unwrap(),
            Confirmed::Applied(())
        );
        assert_eq!(
            store
                .confirm_image_update_batch_dispatch(&ctx, &dispatch)
                .await
                .unwrap(),
            Confirmed::Replayed(())
        );
        let changed = ImageUpdateBatchDispatch {
            receiver: RuntimeIdentity {
                boot_id: "d".repeat(32),
                ..dispatch.receiver.clone()
            },
            ..ImageUpdateBatchDispatch {
                runtime_id: dispatch.runtime_id.clone(),
                receiver: dispatch.receiver.clone(),
                payload_sha256: dispatch.payload_sha256.clone(),
                tombstones: Vec::new(),
            }
        };
        assert_eq!(
            store
                .confirm_image_update_batch_dispatch(&ctx, &changed)
                .await
                .unwrap(),
            Confirmed::Superseded
        );

        let cause = RollbackCause::EffectRefused;
        assert_eq!(
            store
                .sandbox_phases("rotating")
                .mark_fencing_rollback(&ctx, Some(cause))
                .await
                .unwrap(),
            Confirmed::Applied(cause),
        );
        let mut rollback = ctx.clone();
        rollback.lease.phase = OpExecPhase::FencingRollback;
        assert!(allocation_finality(&rollback, 1).is_none());
        assert!(store
            .read_anchored_image_rollback(&rollback)
            .await
            .unwrap()
            .is_none());
        let proof = allocation_finality(&rollback, 0).unwrap();
        let finality = ImageUpdateTargetFinality {
            operation_id: target.operation_id.clone(),
            origin_fence: target.origin_fence,
            runtime_id: original.runtime_id.clone(),
            target_generation: target.generation,
            suspended_generation: original.provision_generation.unwrap(),
            closed_launch: None,
        };
        let stale = ImageUpdateTargetFinality {
            operation_id: "fixture-previous-update".into(),
            ..finality.clone()
        };
        assert!(matches!(
            store
                .reserve_anchored_image_rollback(&rollback, &proof, stale)
                .await,
            Err(layer2_core::sandbox::store::SandboxStoreError::Conflict)
        ));
        assert!(store
            .read_anchored_image_rollback(&rollback)
            .await
            .unwrap()
            .is_none());
        let before_reservation = store
            .sandbox_phases("rotating")
            .server_time_ms()
            .await
            .unwrap();
        let leg = match store
            .reserve_anchored_image_rollback(&rollback, &proof, finality.clone())
            .await
            .unwrap()
        {
            Confirmed::Applied(leg) => leg,
            other => panic!("anchor reservation was not applied: {other:?}"),
        };
        let after_reservation = store
            .sandbox_phases("rotating")
            .server_time_ms()
            .await
            .unwrap();
        assert_eq!(leg.generation, target.generation + 1);
        assert!((before_reservation + 60_000..=after_reservation + 60_000)
            .contains(&leg.deadline_at_ms));
        assert_eq!(
            store
                .reserve_anchored_image_rollback(&rollback, &proof, finality)
                .await
                .unwrap(),
            Confirmed::Replayed(leg.clone()),
        );
        assert_eq!(
            store
                .publish_image_update_paused(&rollback, original.clone(), proof, cause)
                .await
                .unwrap(),
            Confirmed::Applied(())
        );

        let before = store
            .sandboxes
            .find_one(doc! {"_id": sandbox.id.as_str()})
            .await
            .unwrap()
            .unwrap();
        let custody = Self::retained_revive_fixture_custody(&client, &name).await;
        assert_eq!(
            store
                .publish_image_update_reopen(
                    &ctx,
                    ImageUpdatePublication {
                        dispatch: &dispatch,
                        receipt_sha256: &"e".repeat(64),
                        custody: &custody,
                        credential: sandbox.credential.current.as_ref().unwrap(),
                        rollback: None,
                    },
                    |_| panic!("stale target reached receipt verification")
                )
                .await
                .unwrap(),
            Confirmed::Superseded,
        );
        assert_eq!(
            store
                .confirm_image_update_batch_dispatch(&ctx, &dispatch)
                .await
                .unwrap(),
            Confirmed::Superseded
        );
        let after: Document = store
            .sandboxes
            .find_one(doc! {"_id": sandbox.id.as_str()})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(after, before);
        let paused = store.get_sandbox(&sandbox.id).await.unwrap().unwrap();
        assert_eq!(paused.status, SandboxStatus::Paused);
        assert_eq!(paused.retained_runtime_binding(), Some(&original));
        assert_eq!(paused.lifecycle.home, sandbox.lifecycle.home);
        let settled = after.get_document("op_image_update_result").unwrap();
        assert_eq!(settled.get_str("request_id").unwrap(), target.request_id);
        assert_eq!(
            settled.get_i64("generation").unwrap() as u64,
            leg.generation
        );
        assert!(settled.get_bool("rollback").unwrap());
        let qualified = store
            .read_settled_image_update(&paused)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(qualified.operation_id, ctx.lease.op_id);
        assert_eq!(qualified.write_fence, ctx.lease.op_fence);
        assert_eq!(qualified.retry_target(), Some(image.as_str()));
        assert!(!store
            .matches_open_image_update(&paused, &image)
            .await
            .unwrap());
        client.database(&name).drop().await.unwrap();
    }
}
