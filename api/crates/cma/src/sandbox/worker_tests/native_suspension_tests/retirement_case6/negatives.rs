use super::faults::RecordingRetirementProvider;
use super::*;

pub(in crate::sandbox::worker_tests::native_suspension_tests) async fn exercise_advertised_retirement(
) {
    use crate::sandbox::native_retire::{
        RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
    };
    use crate::sandbox::worker_tests::base_retirement::retirement_snapshot;
    use crate::sandbox::worker_tests::native_suspension_tests::retirement_tests::{
        retirement_fixture_lease, seed_retained_retirement_predecessor,
    };
    use crate::sandbox::worker_tests::retirement_checkpoint_tests::settle_single_retirement_home;
    use crate::store::{outbox_debts::DebtPayload, MongoSandboxStore};
    use layer2_core::sandbox::lifecycle::MajorOpKind;
    use layer2_core::sandbox::store::SandboxStore;
    use layer2_core::sandbox::{SandboxLifecycleAction, SandboxLifecycleResult, TypedFailure};
    use mongodb::bson::{doc, serialize_to_document, DateTime, Document};

    let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
    let fixture = Fixture::new().await;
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
        let (mut source, existing_revision) = if status == SandboxStatus::Active {
            let seed = store
                .seed_native_retirement_fixture("sbx_b5b_matrix_active")
                .await;
            let source = store.get_sandbox(&seed.sandbox_id).await.unwrap().unwrap();
            let revision = source.revision;
            (source, Some(revision))
        } else {
            (fixture.harness.create().await, None)
        };
        source.name = format!("fixture matrix {index}");
        let at = source.created_at.clone();
        let now = SystemTime::now();
        let now_ms = DateTime::now().timestamp_millis();
        let admitted_at_ms = i64::try_from(seconds_from_rfc3339(&at).unwrap()).unwrap() * 1_000;
        let member = "fixture-matrix-predecessor";
        let provider = match status {
            SandboxStatus::Pausing
            | SandboxStatus::Paused
            | SandboxStatus::Reviving
            | SandboxStatus::Rotating => {
                seed_retained_retirement_predecessor(&mut source, status, member, admitted_at_ms);
                None
            }
            SandboxStatus::Provisioning => {
                let lease =
                    retirement_fixture_lease(&source, kind.unwrap(), member, admitted_at_ms);
                source.hydrate_operation_lease(Some(lease));
                None
            }
            SandboxStatus::Active => Some(RecordingRetirementProvider::new(&mut source).await),
            SandboxStatus::Failed => {
                source
                    .transition(
                        status,
                        at,
                        Some(TypedFailure {
                            class: "provisioning_failed".into(),
                            detail: "synthetic retained failure".into(),
                        }),
                    )
                    .unwrap();
                None
            }
            _ => unreachable!(),
        };
        let lease = source.operation_lease().cloned();
        assert_eq!(
            source.in_flight_operation().map(|lease| lease.op_kind),
            kind
        );
        source.revision = existing_revision.map_or(1, |revision| revision + 1);
        source.validate().unwrap();
        if let Some(revision) = existing_revision {
            store.save_sandbox(revision, source.clone()).await.unwrap();
        } else {
            store.create_sandbox(source.clone()).await.unwrap();
        }
        if let Some(lease) = &lease {
            // The numbered lease is persisted beside the aggregate record.
            let update = database
                .collection::<Document>("sandboxes")
                .update_one(
                    doc! {
                        "_id": source.id.as_str(), "status": status.as_str(),
                        "revision": i64::try_from(source.revision).unwrap(),
                        "op_lease": {"$exists": false},
                    },
                    doc! {"$set": {"op_lease": serialize_to_document(lease).unwrap()}},
                )
                .await
                .unwrap();
            assert_eq!(update.modified_count, 1);
        }
        let current = store.get_sandbox(&source.id).await.unwrap().unwrap();
        assert_eq!(current.status, status);
        assert_eq!(
            current.operation_lease(),
            lease.as_ref(),
            "{status:?}/{kind:?}"
        );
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
        if let Some(provider) = provider {
            let now = DateTime::now().timestamp_millis();
            let debts = store
                .outbox_debts()
                .due_in(
                    &[layer2_core::sandbox_shard_id(source.id.as_str())],
                    now,
                    10,
                )
                .await
                .unwrap();
            let [home] = debts.as_slice() else {
                panic!("expected one native Home debt");
            };
            let DebtPayload::Home(target) = &home.payload else {
                panic!("expected the original native Home");
            };
            assert_eq!(target.home, source.lifecycle.home.as_ref().unwrap().request);
            assert_eq!(home.origin_fence, Some(receipt.op_fence));
            provider
                .settle_original_home(&store, home, request.member, now)
                .await;
        } else if source.lifecycle.home.is_some() {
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
