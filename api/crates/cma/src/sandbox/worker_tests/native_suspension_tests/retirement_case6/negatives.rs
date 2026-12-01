use super::*;

pub(in crate::sandbox::worker_tests::native_suspension_tests) async fn exercise_advertised_retirement(
) {
    use crate::sandbox::native_retire::{
        RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
    };
    use crate::sandbox::worker_tests::base_retirement::retirement_snapshot;
    use crate::sandbox::worker_tests::native_suspension_tests::retirement_retry_tests::confirmed_home;
    use crate::sandbox::worker_tests::retirement_checkpoint_tests::settle_single_retirement_home;
    use crate::store::MongoSandboxStore;
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use layer2_core::sandbox::store::SandboxStore;
    use layer2_core::sandbox::{
        SandboxLifecycleAction, SandboxLifecycleResult, SandboxRotationIdentity, TypedFailure,
    };
    use mongodb::bson::{doc, DateTime, Document};

    let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
    let fixture = Fixture::new().await;
    let rows = database.collection::<Document>("sandboxes");
    let cases = [
        (
            SandboxStatus::Provisioning,
            Some(MajorOpKind::ClaimPreparedSandbox),
        ),
        (
            SandboxStatus::Provisioning,
            Some(MajorOpKind::ProvisionSandbox),
        ),
        (SandboxStatus::Active, None),
        (SandboxStatus::Pausing, Some(MajorOpKind::PauseSandbox)),
        (SandboxStatus::Paused, None),
        (SandboxStatus::Reviving, Some(MajorOpKind::ReviveSandbox)),
        (
            SandboxStatus::Rotating,
            Some(MajorOpKind::UpdateSandboxImage),
        ),
        (SandboxStatus::Failed, None),
    ];
    for (index, (status, kind)) in cases.into_iter().enumerate() {
        let mut source = fixture.harness.create().await;
        source.name = format!("fixture matrix {index}");
        let at = source.created_at.clone();
        if status != SandboxStatus::Provisioning {
            source.status = SandboxStatus::Active;
            source.work.schedule(SandboxWorkStep::None, at.clone());
        }
        match status {
            SandboxStatus::Pausing => source.begin_pause(at, None).unwrap(),
            SandboxStatus::Paused | SandboxStatus::Reviving => {
                source.lifecycle.home = Some(confirmed_home(&source.id, "fixture-matrix-home"));
                source.lifecycle.runtime_generation_high_water = 1;
                source.begin_pause(at.clone(), None).unwrap();
                source
                    .transition(SandboxStatus::Paused, at.clone(), None)
                    .unwrap();
                source.lifecycle.operation = None;
                source.work.schedule(SandboxWorkStep::None, at.clone());
                if status == SandboxStatus::Reviving {
                    source
                        .begin_revive(SandboxReviveCause::ExplicitRequest, at)
                        .unwrap();
                }
            }
            SandboxStatus::Rotating => {
                let identity = SandboxRotationIdentity::capture(&source, &[]).unwrap();
                source
                    .begin_image_rotation(runtime_image(), identity, at)
                    .unwrap();
            }
            SandboxStatus::Failed => source
                .transition(
                    status,
                    at,
                    Some(TypedFailure {
                        class: "provisioning_failed".into(),
                        detail: "synthetic retained failure".into(),
                    }),
                )
                .unwrap(),
            _ => {}
        }
        source.revision = 1;
        source.validate().unwrap();
        store.create_sandbox(source.clone()).await.unwrap();
        let now = SystemTime::now();
        let now_ms = DateTime::now().timestamp_millis();
        let lease = kind.map(|kind| {
            ActiveOpLease::successor(
                None,
                format!("fixture-predecessor-{index}"),
                kind,
                "fixture-matrix-predecessor".into(),
                now_ms,
            )
            .unwrap()
        });
        let filter = doc! { "_id": source.id.as_str() };
        if let Some(lease) = &lease {
            rows.update_one(
                filter.clone(),
                doc! {
                    "$set": { "op_lease": mongodb::bson::serialize_to_document(lease).unwrap() }
                },
            )
            .await
            .unwrap();
        }
        let current = store.get_sandbox(&source.id).await.unwrap().unwrap();
        assert_eq!(current.status, status);
        let has_action = |parent: &Sandbox, owner| {
            let result = SandboxLifecycleResult::observe(parent, None, now, owner);
            (
                result.is_some(),
                result
                    .is_some_and(|result| result.actions.contains(&SandboxLifecycleAction::Retire)),
            )
        };
        assert!(!has_action(&current, false).1);
        let (visible, advertised) = has_action(&current, true);
        let before = retirement_snapshot(&database, &source).await;
        let other = layer2_core::SubjectId::new("fixture-foreign-owner");
        let request = RetireRequest {
            sandbox_id: &source.id,
            owner: &source.owner,
            op_id: "fixture-matrix-owner-delete",
            member: "fixture-matrix-manager",
            now_ms,
        };
        assert_eq!(
            store
                .seal_retirement(&RetireRequest {
                    owner: &other,
                    ..request
                })
                .await
                .unwrap_err(),
            SandboxStoreError::NotFound
        );
        assert_eq!(retirement_snapshot(&database, &source).await, before);
        let outcome = store
            .seal_retirement_with_wake(&request, |id, _| assert_eq!(id, &source.id))
            .await;
        let sealed = matches!(outcome, Ok(RetirementOutcome::Sealed(_)));
        assert_eq!(advertised, visible && sealed, "{status:?}/{kind:?}");
        let RetirementOutcome::Sealed(receipt) = outcome.unwrap() else {
            panic!("{status:?}/{kind:?} must admit one fresh retirement");
        };
        assert_eq!(
            receipt.op_fence,
            lease.map_or(1, |lease| lease.op_fence + 1)
        );
        let retiring = store.get_sandbox(&source.id).await.unwrap().unwrap();
        assert_eq!(retiring.status, SandboxStatus::Retiring);
        assert!(!has_action(&retiring, true).1);
        let committed = retirement_snapshot(&database, &source).await;
        assert_eq!(
            store.seal_retirement(&request).await.unwrap(),
            RetirementOutcome::Replayed(receipt.clone())
        );
        assert_eq!(retirement_snapshot(&database, &source).await, committed);
        if source.lifecycle.home.is_some() {
            settle_single_retirement_home(&store, &source.id, DateTime::now().timestamp_millis())
                .await;
        }
        let target = RetireTarget {
            sandbox_id: &source.id,
            owner: &source.owner,
            op_id: &receipt.op_id,
            write_fence: receipt.op_fence,
        };
        let publication = store
            .publish_retirement(
                &target,
                DateTime::now().timestamp_millis(),
                Duration::from_secs(60),
            )
            .await
            .unwrap();
        let RetirementPublication::Retired { purge_after } = publication else {
            panic!("qualified debts must allow terminal publication");
        };
        let retired = store.get_sandbox(&source.id).await.unwrap().unwrap();
        assert_eq!(retired.status, SandboxStatus::Retired);
        assert!(!has_action(&retired, true).1);
        assert!(retired.runtime.is_none());
        assert!(retired
            .lifecycle
            .home
            .as_ref()
            .is_none_or(|home| home.released));
        assert_eq!(
            store.seal_retirement(&request).await.unwrap(),
            RetirementOutcome::Retired {
                receipt,
                purge_after
            }
        );
    }
    database.drop().await.unwrap();
}
