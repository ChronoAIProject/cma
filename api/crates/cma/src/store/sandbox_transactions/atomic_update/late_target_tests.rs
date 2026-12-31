use super::mongo_fixture::allocation_finality;
use super::{ImageUpdateBatchDispatch, ImageUpdatePublication, ImageUpdateTargetFinality};
use crate::sandbox::worker::fenced_timeout::{Confirmed, RollbackCause, TimeoutPersistence};
use crate::store::sandbox_maintenance::mongo_integration_tests::database;
use crate::store::MongoSandboxStore;
use crate::store::IMAGE_UPDATE_READS;
use cma_core_store::sandbox_transactions::image_update_recovery::recovery_quiescence_filter;
use layer2_core::sandbox::lifecycle::OpExecPhase;
use layer2_core::sandbox::store::{SandboxEventStore, SandboxStore};
use layer2_core::sandbox::SandboxStatus;
use layer3_adapter::wire::v4::RuntimeIdentity;
use mongodb::bson::{doc, Bson, Document};

mod receiver_dispatch;
mod rollback_marker;
mod settled_rollback;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn recovery_quiescence_rejects_a_delayed_attempt_with_unchanged_lease_and_revision() {
    let (client, name, store) = database().await;
    let image = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let (_, old) = store.seed_active_image_update_fixture(&image).await;
    let (sandbox, _) = store
        .core()
        .read_image_update_target(IMAGE_UPDATE_READS, &old)
        .await
        .unwrap()
        .unwrap();
    let revision = super::signed(sandbox.revision, "fixture revision").unwrap();
    let identity = doc! {"_id": sandbox.id.as_str()};
    let events = doc! {"sandbox_id": sandbox.id.as_str()};
    let count = store
        .sandbox_events
        .count_documents(events.clone())
        .await
        .unwrap();
    let for_attempt =
        |ctx| recovery_quiescence_filter(ctx, &sandbox, doc! {"revision": revision}).unwrap();
    let now = store
        .sandbox_phases("rotating")
        .server_time_ms()
        .await
        .unwrap();
    store
        .sandboxes
        .update_one(
            identity.clone(),
            doc! {"$set": {"op_attempt": i64::from(old.attempt) + 1, "op_retry_at_ms": now}},
        )
        .await
        .unwrap();
    let mut current = old.clone();
    current.attempt += 1;
    let marker = doc! {"$set": {"fixture_recovery_receipt": true}};
    let result = store
        .sandboxes
        .update_one(for_attempt(&old), marker.clone())
        .await
        .unwrap();
    assert_eq!(result.matched_count, 0);
    let row = store.sandboxes.find_one(identity).await.unwrap().unwrap();
    assert!(!row.contains_key("fixture_recovery_receipt"));
    assert_eq!(row.get_i64("revision").unwrap(), revision);
    assert_eq!(
        store.sandbox_events.count_documents(events).await.unwrap(),
        count
    );
    let result = store
        .sandboxes
        .update_one(for_attempt(&current), marker)
        .await
        .unwrap();
    assert_eq!(result.matched_count, 1);
    client.database(&name).drop().await.unwrap();
}

impl MongoSandboxStore {
    pub(crate) async fn exercise_image_update_late_target_callback() {
        let (client, name, store) = database().await;
        let image = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
        let (sandbox, ctx) = store.seed_active_image_update_fixture(&image).await;
        let original = sandbox.runtime.as_ref().unwrap().clone();
        let reader = MongoSandboxStore::open(&client, &name).await.unwrap();
        let persisted = reader.get_sandbox(&sandbox.id).await.unwrap().unwrap();
        assert_eq!(persisted.status, SandboxStatus::Rotating);
        assert_eq!(persisted.in_flight_operation(), Some(&ctx.lease));
        assert_eq!(
            persisted.lifecycle.rollback_image.as_deref(),
            Some(original.runtime_version.as_str())
        );
        let (rotating, target) = store
            .core()
            .read_image_update_target(IMAGE_UPDATE_READS, &ctx)
            .await
            .unwrap()
            .unwrap();
        assert!(store
            .read_settled_image_update(&sandbox)
            .await
            .unwrap()
            .is_none());
        assert!(store
            .matches_open_image_update(&rotating, &image)
            .await
            .unwrap());
        assert!(!store
            .matches_open_image_update(&rotating, &original.runtime_version)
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
                .core()
                .confirm_image_update_batch_dispatch(IMAGE_UPDATE_READS, &ctx, &dispatch)
                .await
                .unwrap(),
            Confirmed::Applied(())
        );
        assert!(store
            .core()
            .read_image_update_receiver_dispatch(IMAGE_UPDATE_READS, &ctx)
            .await
            .unwrap()
            .is_none());
        assert_eq!(
            store
                .core()
                .confirm_image_update_batch_dispatch(IMAGE_UPDATE_READS, &ctx, &dispatch)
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
                .core()
                .confirm_image_update_batch_dispatch(IMAGE_UPDATE_READS, &ctx, &changed)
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
            .core()
            .read_anchored_image_rollback(IMAGE_UPDATE_READS, &rollback)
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
                .core()
                .reserve_anchored_image_rollback(IMAGE_UPDATE_READS, &rollback, &proof, stale)
                .await,
            Err(layer2_core::sandbox::store::SandboxStoreError::Conflict)
        ));
        assert!(store
            .core()
            .read_anchored_image_rollback(IMAGE_UPDATE_READS, &rollback)
            .await
            .unwrap()
            .is_none());
        let before_reservation = store
            .sandbox_phases("rotating")
            .server_time_ms()
            .await
            .unwrap();
        let leg = match store
            .core()
            .reserve_anchored_image_rollback(
                IMAGE_UPDATE_READS,
                &rollback,
                &proof,
                finality.clone(),
            )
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
                .core()
                .reserve_anchored_image_rollback(IMAGE_UPDATE_READS, &rollback, &proof, finality)
                .await
                .unwrap(),
            Confirmed::Replayed(leg.clone()),
        );
        let stale_rollback = rollback;
        let rollback = store.take_over_image_update_fixture(&stale_rollback).await;
        let proof = allocation_finality(&rollback, 0).unwrap();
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
        let events = store.sandbox_events(&sandbox.id, 0, 200).await.unwrap();
        for (publisher, reason, expected) in [
            (&stale_rollback, cause, Confirmed::StaleFence),
            (&rollback, RollbackCause::Deadline, Confirmed::Superseded),
            (&rollback, cause, Confirmed::Replayed(())),
        ] {
            let proof = allocation_finality(publisher, 0).unwrap();
            assert_eq!(
                store
                    .publish_image_update_paused(publisher, original.clone(), proof, reason)
                    .await
                    .unwrap(),
                expected,
            );
            assert_eq!(
                store
                    .sandboxes
                    .find_one(doc! {"_id": sandbox.id.as_str()})
                    .await
                    .unwrap(),
                Some(before.clone()),
            );
            assert_eq!(
                store.sandbox_events(&sandbox.id, 0, 200).await.unwrap(),
                events,
            );
        }
        let receipt = before.get_document("op_image_update_result").unwrap();
        for (field, value) in [
            (
                "op_image_update_result.receipt_sha256",
                Bson::Array(vec![receipt["receipt_sha256"].clone()]),
            ),
            (
                "op_image_update_result.operation_id",
                Bson::Array(vec![receipt["operation_id"].clone()]),
            ),
            (
                "op_image_update_result.rollback",
                Bson::Array(vec![receipt["rollback"].clone()]),
            ),
            (
                "op_image_update_result.generation",
                Bson::Double(f64::from(i32::try_from(leg.generation).unwrap())),
            ),
            (
                "owner_epoch",
                Bson::Array(vec![before["owner_epoch"].clone()]),
            ),
            ("op_committed_phase", Bson::String("executing".into())),
        ] {
            let id = doc! { "_id": sandbox.id.as_str() };
            let malformed = store
                .sandboxes
                .find_one_and_update(id.clone(), doc! { "$set": { field: value } })
                .return_document(mongodb::options::ReturnDocument::After)
                .await
                .unwrap()
                .unwrap();
            let proof = allocation_finality(&rollback, 0).unwrap();
            assert_eq!(
                store
                    .publish_image_update_paused(&rollback, original.clone(), proof, cause)
                    .await
                    .unwrap(),
                Confirmed::Superseded,
                "{field}",
            );
            assert_eq!(
                store.sandboxes.find_one(id.clone()).await.unwrap(),
                Some(malformed),
                "{field}",
            );
            assert_eq!(
                store.sandbox_events(&sandbox.id, 0, 200).await.unwrap(),
                events,
                "{field}",
            );
            store
                .sandboxes
                .replace_one(id, before.clone())
                .await
                .unwrap();
        }
        let mut late_target = rollback.clone();
        late_target.lease.phase = OpExecPhase::Executing;
        let custody = Self::retained_revive_fixture_custody(&client, &name).await;
        assert_eq!(
            store
                .publish_image_update_reopen(
                    &late_target,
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
                .core()
                .confirm_image_update_batch_dispatch(IMAGE_UPDATE_READS, &late_target, &dispatch)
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
        assert_eq!(qualified.write_fence, rollback.lease.op_fence);
        assert_eq!(qualified.retry_target(), Some(image.as_str()));
        assert!(!store
            .matches_open_image_update(&paused, &image)
            .await
            .unwrap());
        client.database(&name).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn image_update_publication_refuses_a_257th_paused_agent() {
    use crate::store::agents::agent_document;
    use crate::store::sandbox_maintenance::mongo_integration_tests::ready_agent;
    use layer2_core::sandbox::store::{SandboxStoreError, MAX_SANDBOX_LIFECYCLE_AGENTS};
    use layer2_core::sandbox::AgentStatus;

    let (client, name, store) = database().await;
    let image = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let (original, ctx) = store.seed_active_image_update_fixture(&image).await;
    let (rotating, target) = store
        .core()
        .read_image_update_target(IMAGE_UPDATE_READS, &ctx)
        .await
        .unwrap()
        .unwrap();
    let dispatch = ImageUpdateBatchDispatch {
        runtime_id: target.original.runtime_id.clone(),
        receiver: RuntimeIdentity {
            sandbox_id: ctx.sandbox_id.to_string(),
            generation: target.generation,
            home_identity: rotating
                .lifecycle
                .home
                .as_ref()
                .unwrap()
                .attachment()
                .unwrap()
                .identity()
                .unwrap(),
            boot_id: "b".repeat(32),
        },
        payload_sha256: "c".repeat(64),
        tombstones: Vec::new(),
    };
    assert_eq!(
        store
            .core()
            .confirm_image_update_batch_dispatch(IMAGE_UPDATE_READS, &ctx, &dispatch)
            .await
            .unwrap(),
        Confirmed::Applied(()),
    );

    let mut participants = (0..=MAX_SANDBOX_LIFECYCLE_AGENTS)
        .map(|index| {
            let mut agent = ready_agent(&rotating, &format!("agt-b4-page-{index:03}"));
            agent.status = AgentStatus::Paused;
            agent_document(&agent).unwrap()
        })
        .collect::<Vec<_>>();
    let overflow = participants.pop().unwrap();
    store.agents.insert_many(participants).await.unwrap();
    let custody = MongoSandboxStore::retained_revive_fixture_custody(&client, &name).await;
    let receipt = "e".repeat(64);
    let publication = || ImageUpdatePublication {
        dispatch: &dispatch,
        receipt_sha256: &receipt,
        custody: &custody,
        credential: original.credential.current.as_ref().unwrap(),
        rollback: None,
    };
    let identity = doc! {"_id": ctx.sandbox_id.as_str()};
    let before = store
        .sandboxes
        .find_one(identity.clone())
        .await
        .unwrap()
        .unwrap();
    let verified = SandboxStoreError::InvalidTransaction("fixture verified the full cohort");
    assert_eq!(
        store
            .publish_image_update_reopen(&ctx, publication(), |snapshot| {
                assert_eq!(snapshot.agents.len(), MAX_SANDBOX_LIFECYCLE_AGENTS);
                assert_eq!(
                    snapshot.agents.first().unwrap().id.as_str(),
                    "agt-b4-page-000"
                );
                assert_eq!(
                    snapshot.agents.last().unwrap().id.as_str(),
                    "agt-b4-page-255"
                );
                Err(verified.clone())
            })
            .await,
        Err(verified),
    );

    store.agents.insert_one(overflow).await.unwrap();
    assert_eq!(
        store
            .publish_image_update_reopen(&ctx, publication(), |_| {
                panic!("an overflowing cohort reached receipt verification");
            })
            .await,
        Err(SandboxStoreError::Conflict),
    );
    assert_eq!(
        store.sandboxes.find_one(identity).await.unwrap(),
        Some(before)
    );
    client.database(&name).drop().await.unwrap();
}
